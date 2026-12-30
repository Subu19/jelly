//! The one file that touches LocalSend's engine, so an update of it is
//! read here and nowhere else.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use bytes::Bytes;
use futures_util::StreamExt;
use localsend::{
    crypto::cert::{fingerprint_from_cert_der, generate_self_signed},
    discovery::{
        DEFAULT_DISCOVERY_TIMEOUT, DeviceChannel, DeviceIdentity, DeviceLogEvent, DiscoveredDevice,
        DiscoveryConfig, DiscoveryEvent, DiscoveryHandle, HttpChannel, StatefulDevice,
    },
    http::{
        client::{ClientError, v2::LsHttpClientV2},
        dto_v2::{PrepareUploadRequestDtoV2, RegisterDtoV2},
        server::{
            ServerConfigV2, ServerHandle, TlsConfig,
            common::save::FileUploadTarget,
            start_with_port,
            v2::{PrepareUploadDecisionV2, ServerEventV2, SessionEndReasonV2},
            web::WebConfig,
        },
        state::ClientInfo,
    },
    model::{
        discovery::{DeviceType, PROTOCOL_VERSION_V2, ProtocolType},
        transfer::{FileContent, FileDto, FileMetadata},
    },
    multicast::{
        DEFAULT_MULTICAST_GROUP, DEFAULT_MULTICAST_GROUP_V6, DEFAULT_PORT, MulticastDevice,
    },
    reqwest,
    util::interface::{InterfaceFilter, local_interface_addresses},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// A text up to this long comes as words, a longer one as a file.
const TEXT_BYTES: u64 = 64 << 10;
/// Said when a device is not there to send to.
pub const AWAY: &str = "It cannot be reached";
/// More than this is nobody's home but someone's flood.
const DEVICES: usize = 50;
const GRACE: Duration = Duration::from_secs(1);

/// What the other side is told about this computer.
#[derive(Clone)]
pub struct Me {
    pub name: String,
    model: Option<String>,
    cert: String,
    key: String,
    fingerprint: String,
    port: u16,
}

impl Me {
    /// The certificate is who this computer is to others: it is made once and
    /// kept, readable by the user alone.
    pub fn load(dir: &Path, name: String, port: Option<u16>) -> Result<Me, String> {
        let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
        let kept = fs::read_to_string(&cert_path)
            .and_then(|cert| Ok((cert, fs::read_to_string(&key_path)?)));
        let (cert, key) = match kept {
            Ok(kept) => kept,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let new = generate_self_signed().map_err(|err| format!("{err:#}"))?;
                fs::create_dir_all(dir)
                    .and_then(|()| secret(&key_path, &new.private_key_pem))
                    .and_then(|()| secret(&cert_path, &new.certificate_pem))
                    .map_err(|err| format!("{}: {err}", dir.display()))?;
                (new.certificate_pem, new.private_key_pem)
            }
            Err(err) => return Err(format!("{}: {err}", dir.display())),
        };
        let fingerprint =
            fingerprint(&cert).ok_or_else(|| format!("{} is damaged", cert_path.display()))?;
        let model = fs::read_to_string("/sys/class/dmi/id/product_name").ok();
        let model = model.map(|model| model.trim().to_string()).filter(|model| !model.is_empty());
        Ok(Me { name, model, cert, key, fingerprint, port: port.unwrap_or(DEFAULT_PORT) })
    }

    fn told(&self) -> RegisterDtoV2 {
        RegisterDtoV2 {
            alias: self.name.clone(),
            version: PROTOCOL_VERSION_V2.into(),
            device_model: self.model.clone(),
            device_type: Some(DeviceType::Desktop),
            fingerprint: self.fingerprint.clone(),
            port: self.port,
            protocol: ProtocolType::Https,
            download: false,
        }
    }

    /// Speaks only to the device with this fingerprint, if it is given.
    fn client(
        &self,
        only: Option<String>,
        timeout: Option<Duration>,
    ) -> Result<LsHttpClientV2, String> {
        LsHttpClientV2::try_new(&self.key, &self.cert, only, timeout).map_err(|err| err.to_string())
    }
}

fn secret(path: &Path, text: &str) -> io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file =
        fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(text.as_bytes())
}

fn fingerprint(cert: &str) -> Option<String> {
    pem::parse(cert).ok().map(|cert| fingerprint_from_cert_der(cert.contents()))
}

/// Who sends, and how to reach them.
#[derive(Clone, Debug)]
pub struct Sender {
    pub name: String,
    /// Proven by its certificate. None: it could be anyone.
    pub fingerprint: Option<String>,
    pub ip: IpAddr,
    host: String,
    port: u16,
    protocol: ProtocolType,
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub sha256: Option<String>,
}

pub struct Answer(oneshot::Sender<PrepareUploadDecisionV2>);

impl Answer {
    pub fn decline(self) {
        let _ = self.0.send(PrepareUploadDecisionV2::Decline);
    }

    /// False: the sender has gone.
    pub fn accept(self, ids: HashSet<String>) -> bool {
        self.0.send(PrepareUploadDecisionV2::Accept(ids)).is_ok()
    }

    /// The words came with the question, nothing more is to be sent.
    pub fn accept_text(self) -> bool {
        self.accept(HashSet::new())
    }
}

/// Where the engine puts what arrives of a file, and what it is told in the end.
pub struct Inlet(oneshot::Sender<FileUploadTarget>);

pub struct Outcome(oneshot::Sender<Result<(), String>>);

impl Inlet {
    pub fn open(self) -> Option<(mpsc::Receiver<Bytes>, Outcome)> {
        let (binary_tx, chunks) = mpsc::channel(16);
        let (done, result_rx) = oneshot::channel();
        self.0.send(FileUploadTarget::Stream { binary_tx, result_rx }).ok()?;
        Some((chunks, Outcome(done)))
    }
}

impl Outcome {
    pub fn tell(self, result: Result<(), String>) {
        let _ = self.0.send(result);
    }
}

/// What comes from the network.
pub enum Heard {
    Question {
        id: String,
        from: Sender,
        files: HashMap<String, Offer>,
        text: Option<String>,
        answer: Answer,
    },
    /// The one who asked is gone, or thought better of it.
    Withdrawn {
        id: String,
    },
    File {
        session: String,
        file: String,
        inlet: Inlet,
    },
    Ended {
        session: String,
        cancelled: bool,
    },
    /// The receiver of what we send wants no more of it.
    Refused {
        host: String,
        session: String,
    },
    /// This device is near, or still is: its fingerprint.
    Device(String),
    /// A look around is over: who did not answer it is no longer near.
    Looked,
    /// Nothing is heard any more, until started again.
    Deaf(String),
}

/// The port open and the devices near: exists only while Drop is on.
pub struct Net {
    me: Arc<Me>,
    server: Arc<ServerHandle>,
    stop_server: Option<oneshot::Sender<()>>,
    radar: Arc<DiscoveryHandle>,
    /// When the last look around that has ended began.
    looked: Arc<Mutex<Option<SystemTime>>>,
    tell_looked: mpsc::Sender<()>,
    stop_radar: Option<oneshot::Sender<()>>,
}

impl Net {
    pub async fn start<E: From<Heard> + Send + 'static>(
        me: Arc<Me>,
        to: mpsc::Sender<E>,
    ) -> Result<Net, String> {
        let (event_tx, mut events) = mpsc::channel(16);
        let (stop_server, stopped) = oneshot::channel();
        let server = start_with_port(
            me.port,
            Some(TlsConfig { cert: me.cert.clone(), private_key: me.key.clone() }),
            ClientInfo {
                alias: me.name.clone(),
                version: PROTOCOL_VERSION_V2.into(),
                device_model: me.model.clone(),
                device_type: Some(DeviceType::Desktop),
                token: me.fingerprint.clone(),
            },
            None,
            // The sums are checked in files.rs, before a file gets its place.
            Some(ServerConfigV2 { pin: None, verify_checksums: false, event_tx }),
            WebConfig::default(),
            stopped,
        )
        .await
        .map_err(|err| format!("{err:#}"))?;

        let (found_tx, mut found) = mpsc::channel(16);
        let (tell_looked, mut looks) = mpsc::channel(1);
        let (stop_radar, stopped) = oneshot::channel();
        let told = me.told();
        let radar = localsend::discovery::start(
            DiscoveryConfig {
                group: DEFAULT_MULTICAST_GROUP,
                group_v6: Some(DEFAULT_MULTICAST_GROUP_V6),
                port: DEFAULT_PORT,
                interface_filter: InterfaceFilter::default(),
                device: MulticastDevice {
                    alias: told.alias,
                    version: told.version,
                    device_model: told.device_model,
                    device_type: told.device_type,
                    fingerprint: told.fingerprint,
                    port: told.port,
                    protocol: told.protocol,
                    download: false,
                },
                identity: DeviceIdentity {
                    cert_pem: me.cert.clone(),
                    private_key_pem: me.key.clone(),
                },
                timeout: DEFAULT_DISCOVERY_TIMEOUT,
                event_tx: Some(found_tx),
            },
            stopped,
        )
        .await;
        let radar = Arc::new(radar);
        if let Some(err) = radar.multicast_error() {
            log::warn!("No announcements are heard: {err:#}");
        }

        // Ends by itself when both the server and the radar have stopped.
        let (near, own) = (Arc::downgrade(&radar), me.fingerprint.clone());
        tokio::spawn(async move {
            loop {
                let heard = tokio::select! {
                    Some(event) = events.recv() => match event {
                        ServerEventV2::Register { ip, info } => {
                            if let Some(radar) = near.upgrade().filter(|_| info.fingerprint != own) {
                                let device = device(ip.to_string(), info);
                                tokio::spawn(async move { radar.observe_inbound(device).await });
                            }
                            continue;
                        }
                        event => heard(event),
                    },
                    Some(event) = found.recv() => match event {
                        DiscoveryEvent::Discovered { device } | DiscoveryEvent::Updated { device } => {
                            Some(Heard::Device(device.fingerprint))
                        },
                        DiscoveryEvent::Unreachable { device, error } => {
                            log::info!("{:?} is near but does not answer: {error}", device.alias);
                            None
                        }
                        DiscoveryEvent::MulticastFailed => Some(Heard::Deaf("No announcements are heard".into())),
                    },
                    Some(()) = looks.recv() => Some(Heard::Looked),
                    else => return,
                };
                if let Some(heard) = heard
                    && to.send(heard.into()).await.is_err()
                {
                    return;
                }
            }
        });
        Ok(Net {
            me,
            server: Arc::new(server),
            stop_server: Some(stop_server),
            radar,
            looked: Arc::default(),
            tell_looked,
            stop_radar: Some(stop_radar),
        })
    }

    pub async fn stop(mut self) {
        let _ = self.stop_server.take().map(|stop| stop.send(()));
        let _ = self.stop_radar.take().map(|stop| stop.send(()));
        // So the port is free again for the next start.
        let _ = tokio::time::timeout(GRACE, self.server.wait_stopped()).await;
        let _ = tokio::time::timeout(GRACE, self.radar.wait_stopped()).await;
    }

    /// Says hello once; who is near answers.
    pub fn hello(&self) {
        let radar = self.radar.clone();
        tokio::spawn(async move { radar.announce().await });
    }

    /// Looks around once: says hello, and where no one answers that, knocks
    /// on every door of the local network.
    pub fn look(&self) {
        let (radar, port) = (self.radar.clone(), DEFAULT_PORT);
        let (looked, tell) = (self.looked.clone(), self.tell_looked.clone());
        tokio::spawn(async move {
            let began = SystemTime::now();
            let own = local_interface_addresses(&InterfaceFilter::default()).unwrap_or_default();
            if let Err(err) =
                radar.discover_staged(Vec::new(), own, port, ProtocolType::Https, GRACE).await
            {
                // It asked nobody, so nobody failed to answer.
                return log::warn!("Looking for devices: {err}");
            }
            *looked.lock().unwrap_or_else(|err| err.into_inner()) = Some(began);
            let _ = tell.send(()).await;
        });
    }

    /// Who is near: heard from since the last look around, those `first` is
    /// true of before the others.
    pub fn devices(&self, first: impl Fn(&str) -> bool) -> Vec<Near> {
        let looked = *self.looked.lock().unwrap_or_else(|err| err.into_inner());
        let here = |near: &Near| near.proven() && looked.is_none_or(|at| near.heard_since(at));
        let mut near: Vec<Near> = self.radar.devices().into_iter().map(Near).filter(here).collect();
        near.sort_by_key(|near| !first(near.fingerprint()));
        near.truncate(DEVICES);
        near
    }

    pub fn device(&self, fingerprint: &str) -> Option<Near> {
        self.radar.device_by_fingerprint(fingerprint).map(Near).filter(Near::proven)
    }

    /// Takes no more of what this sender sends, and tells it.
    pub fn cancel(&self, session: String, from: Sender) {
        let (server, me) = (self.server.clone(), self.me.clone());
        tokio::spawn(async move {
            server.cancel_v2_session(&session).await;
            let only = from.fingerprint.filter(|_| from.protocol == ProtocolType::Https);
            if let Ok(client) = me.client(only, Some(Duration::from_secs(5))) {
                let _ = client.cancel(from.protocol, &from.host, from.port, &session).await;
            }
        });
    }
}

fn device(host: String, info: RegisterDtoV2) -> DiscoveredDevice {
    DiscoveredDevice {
        alias: info.alias,
        version: info.version,
        device_model: info.device_model,
        device_type: info.device_type,
        fingerprint: info.fingerprint,
        channel: DeviceChannel::Http(HttpChannel {
            host,
            port: info.port,
            protocol: info.protocol,
        }),
        download: info.download,
    }
}

fn heard(event: ServerEventV2) -> Option<Heard> {
    Some(match event {
        ServerEventV2::PrepareUpload {
            session_id,
            ip,
            info,
            sender_fingerprint,
            files,
            decision_tx,
        } => Heard::Question {
            id: session_id,
            from: Sender {
                name: info.alias,
                fingerprint: sender_fingerprint,
                ip: ip.ip,
                host: ip.to_string(),
                port: info.port,
                protocol: info.protocol,
            },
            text: text(&files),
            files: files
                .into_iter()
                .map(|(id, file)| {
                    let FileDto { file_name: name, size, file_type: mime, sha256, .. } = file;
                    (id, Offer { name, size, mime, sha256 })
                })
                .collect(),
            answer: Answer(decision_tx),
        },
        ServerEventV2::PrepareUploadAborted { session_id } => Heard::Withdrawn { id: session_id },
        ServerEventV2::FileUpload { session_id, file_id, target_tx, .. } => {
            Heard::File { session: session_id, file: file_id, inlet: Inlet(target_tx) }
        }
        ServerEventV2::SessionEnd { session_id, reason } => {
            Heard::Ended { session: session_id, cancelled: reason == SessionEndReasonV2::Cancelled }
        }
        ServerEventV2::CancelReceived { ip, session_id } => {
            Heard::Refused { host: ip.to_string(), session: session_id }
        }
        ServerEventV2::ListenerFailed { error } => Heard::Deaf(error),
        ServerEventV2::Register { .. } => return None,
    })
}

/// A lone text, whose words came along with the question.
fn text(files: &HashMap<String, FileDto>) -> Option<String> {
    let mut all = files.values();
    let (Some(file), None) = (all.next(), all.next()) else { return None };
    let words = file.preview.as_ref()?;
    let is_text = file.file_type == "text" || file.file_type.starts_with("text/");
    (is_text && file.size <= TEXT_BYTES && words.len() as u64 <= TEXT_BYTES).then(|| words.clone())
}

/// A device that can be sent to.
#[derive(Clone)]
pub struct Near(StatefulDevice);

impl Near {
    /// It showed the certificate its name is tied to. Others are not shown
    /// and nothing is sent to them: anyone may claim a fingerprint over plain
    /// HTTP, that of a trusted phone too.
    fn proven(&self) -> bool {
        let channel = self.0.get_best_channel();
        let https = channel
            .is_some_and(|DeviceChannel::Http(channel)| channel.protocol == ProtocolType::Https);
        self.0.verified && https && self.fingerprint().len() <= 128
    }

    /// The engine never forgets a device, but keeps when each was heard.
    fn heard_since(&self, at: SystemTime) -> bool {
        self.0.logs.iter().rev().any(|log| {
            log.timestamp >= at && !matches!(log.event, DeviceLogEvent::OutboundFailed { .. })
        })
    }

    pub fn name(&self) -> &str {
        &self.0.device.alias
    }

    pub fn fingerprint(&self) -> &str {
        &self.0.device.fingerprint
    }

    pub fn model(&self) -> &str {
        self.0.device.device_model.as_deref().unwrap_or_default()
    }

    pub fn kind(&self) -> &'static str {
        match self.0.device.device_type {
            Some(DeviceType::Mobile) => "mobile",
            Some(DeviceType::Web) => "web",
            Some(DeviceType::Headless | DeviceType::Server) => "server",
            _ => "desktop",
        }
    }
}

pub enum Parcel {
    Text(String),
    /// Each with the name it is sent under and its size.
    Files(Vec<(PathBuf, String, u64)>),
}

/// How sending goes on, for whoever shows it.
pub enum Step {
    /// The other side said yes, to this many bytes.
    Accepted {
        host: String,
        session: String,
        bytes: u64,
    },
    Sent(u64),
}

/// Sends, and says why not. `refused` stops it as `stop` does, but the other
/// side knows already.
pub async fn send(
    me: Arc<Me>,
    to: Near,
    parcel: Parcel,
    stop: CancellationToken,
    refused: CancellationToken,
    step: impl Fn(Step) + Clone + Send + Sync + 'static,
) -> Result<(), String> {
    let http = to.0.get_best_channel().and_then(|channel| channel.http()).ok_or(AWAY)?.clone();
    let only = (http.protocol == ProtocolType::Https).then(|| to.fingerprint().to_string());
    let client = me.client(only, None)?;

    let mut sources: HashMap<String, FileContent> = HashMap::new();
    let mut files = HashMap::new();
    match parcel {
        Parcel::Text(words) => {
            let file = FileDto {
                id: "0".into(),
                file_name: "text.txt".into(),
                size: words.len() as u64,
                file_type: "text/plain".into(),
                sha256: None,
                preview: Some(words.clone()),
                metadata: None,
            };
            let (tx, rx) = mpsc::channel(1);
            let _ = tx.try_send(Bytes::from(words));
            sources.insert("0".into(), FileContent::Stream(rx));
            files.insert("0".into(), file);
        }
        Parcel::Files(all) => {
            for (n, (path, name, size)) in all.into_iter().enumerate() {
                let file = FileDto {
                    id: n.to_string(),
                    file_type: mime_guess::from_path(&path).first_or_octet_stream().to_string(),
                    metadata: FileMetadata::from_path(&path),
                    file_name: name,
                    size,
                    sha256: None,
                    preview: None,
                };
                sources.insert(n.to_string(), FileContent::Path(path));
                files.insert(n.to_string(), file);
            }
        }
    }
    let is_text = files.values().any(|file| file.preview.is_some());

    let ask = PrepareUploadRequestDtoV2 { info: me.told(), files: files.clone() };
    let either = stop.child_token();
    let _both = {
        let (either, refused) = (either.clone(), refused.clone());
        AbortOnDrop(tokio::spawn(async move {
            refused.cancelled().await;
            either.cancel();
        }))
    };
    let answer = client
        .prepare_upload(http.protocol, &http.host, http.port, None, ask, None, either.clone())
        .await
        .map_err(why)?;
    let Some(session) = answer.response else {
        return if is_text { Ok(()) } else { Err("Nothing was accepted".into()) };
    };
    let bytes = session.files.keys().filter_map(|id| files.get(id)).map(|file| file.size).sum();
    step(Step::Accepted { host: http.host.clone(), session: session.session_id.clone(), bytes });

    let mut ids: Vec<_> = session.files.iter().collect();
    ids.sort_by_key(|(id, _)| id.parse::<usize>().unwrap_or(usize::MAX));
    for (id, token) in ids {
        let content = sources.remove(id).ok_or("The answer made no sense")?;
        let step = step.clone();
        let body = content.into_stream().inspect(move |chunk| {
            if let Ok(chunk) = chunk {
                step(Step::Sent(chunk.len() as u64));
            }
        });
        let body = reqwest::Body::wrap_stream(body);
        let sent = client
            .upload(
                http.protocol,
                &http.host,
                http.port,
                None,
                &session.session_id,
                id,
                token,
                body,
                either.clone(),
            )
            .await;
        if let Err(err) = sent {
            if !refused.is_cancelled() {
                let quick = me.client(None, Some(Duration::from_secs(5)));
                if let Ok(quick) = quick {
                    let _ = quick
                        .cancel(http.protocol, &http.host, http.port, &session.session_id)
                        .await;
                }
            }
            // It was there a moment ago: it let go, or the network did.
            return Err(if err.is_unreachable() { "It stopped half way".into() } else { why(err) });
        }
    }
    Ok(())
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn why(err: ClientError) -> String {
    match err {
        ClientError::Cancelled => "Cancelled".into(),
        ClientError::StatusCode(err) => match err.status {
            401 => "It asks for a PIN".into(),
            403 => "Declined".into(),
            409 => "It is busy with another transfer".into(),
            429 => "It wants fewer questions".into(),
            status => format!("It answered with an error ({status})"),
        },
        err if err.is_unreachable() => {
            log::info!("Not reached: {err}");
            AWAY.into()
        }
        err => err.to_string(),
    }
}
