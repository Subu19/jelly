//! Disks, drives, phones and network places: what GIO's volume monitor sees
//! (through GVfs: USB disks, phones over MTP, network shares), with news when
//! one comes or goes. The monitor and mounting work only on a GLib main loop,
//! so they live on one thread of their own that runs it; every call here
//! hands its work to that thread and waits. Which disks are mounted at all
//! (for their trashes) still comes from `/proc/self/mountinfo`, because the
//! monitor leaves out the system's own.

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
    sync::{Once, mpsc},
    time::Duration,
};

use gio::{glib, prelude::*};

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// The device ("/dev/sdb1"), else the volume's UUID or name; a mount
    /// without a volume (a network share) by its URI.
    pub id: String,
    pub label: String,
    pub device: PathBuf,
    /// Where it is mounted, if it is.
    pub mount: Option<PathBuf>,
    /// "ext4", "ntfs", "vfat", when mounted.
    pub fs: String,
    /// When mounted.
    pub size: u64,
    pub free: Option<u64>,
    /// A USB stick, a phone, a share: things that come and go.
    pub removable: bool,
    pub ejectable: bool,
    /// Part of this computer, which a sidebar may keep apart.
    pub system: bool,
}

const GONE: &str = "That drive is gone";

type Watcher = Box<dyn FnMut(Vec<Drive>) -> bool>;
type Reply = Box<dyn FnOnce(Result<Option<PathBuf>, String>) + Send>;

thread_local! {
    // Only ever used on the drives thread: each watcher and what it last got.
    static WATCHERS: RefCell<Vec<(Vec<Drive>, Watcher)>> = const { RefCell::new(Vec::new()) };
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `work` on the drives thread, starting it the first time.
fn on_loop(work: impl FnOnce(&gio::VolumeMonitor) + Send + 'static) {
    static START: Once = Once::new();
    START.call_once(|| {
        let (ready, started) = mpsc::channel();
        let thread = std::thread::Builder::new().name("drives".into()).spawn(move || {
            // The monitor sends its signals on the default context, so this
            // thread owns it; nothing else in the shell runs GLib's loop.
            let context = glib::MainContext::default();
            let Ok(_owner) = context.acquire() else {
                return log::warn!("GLib's main context is taken: no drives");
            };
            let monitor = gio::VolumeMonitor::get();
            for signal in [
                "volume-added",
                "volume-removed",
                "volume-changed",
                "mount-added",
                "mount-removed",
                "mount-changed",
                "drive-connected",
                "drive-disconnected",
                "drive-changed",
            ] {
                monitor.connect_local(signal, false, |_| {
                    soon();
                    None
                });
            }
            let _ = ready.send(());
            glib::MainLoop::new(Some(&context), false).run();
        });
        if thread.is_ok() {
            let _ = started.recv();
        }
    });
    glib::MainContext::default().invoke(move || work(&gio::VolumeMonitor::get()));
}

/// A drive arrives as a burst of signals: one new list after it.
fn soon() {
    if PENDING.replace(true) {
        return;
    }
    glib::timeout_add_local_once(Duration::from_millis(300), || {
        PENDING.set(false);
        let now = list_on(&gio::VolumeMonitor::get());
        WATCHERS.with_borrow_mut(|watchers| {
            watchers.retain_mut(|(last, tell)| {
                *last == now || {
                    *last = now.clone();
                    tell(now.clone())
                }
            })
        });
    });
}

fn volume_id(volume: &gio::Volume) -> String {
    let id = volume.identifier("unix-device").or_else(|| volume.uuid());
    id.unwrap_or_else(|| volume.name()).into()
}

fn drive(
    id: String,
    label: glib::GString,
    device: Option<glib::GString>,
    mount: Option<gio::Mount>,
    disk: Option<gio::Drive>,
    ejectable: bool,
) -> Drive {
    let root = mount.as_ref().map(|mount| mount.root());
    // Asks the disk, or the network: a share that died would hold this
    // thread for good, so the network gets a few seconds.
    let fs = root.as_ref().and_then(|root| {
        let cancel = gio::Cancellable::new();
        if !root.has_uri_scheme("file") {
            let late = cancel.clone();
            // cost: a query has no deadline of its own; one sleeping thread
            // per network drive asked, for 3 s, only while drives are read.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                late.cancel();
            });
        }
        root.query_filesystem_info("filesystem::*", Some(&cancel)).ok()
    });
    let removable = disk.as_ref().is_none_or(|d| d.is_removable() || d.is_media_removable());
    Drive {
        id,
        label: label.into(),
        device: device.map(|device| PathBuf::from(device.as_str())).unwrap_or_default(),
        mount: root.and_then(|root| root.path()),
        fs: fs
            .as_ref()
            .and_then(|fs| fs.attribute_string("filesystem::type"))
            .unwrap_or_default()
            .into(),
        size: fs.as_ref().map_or(0, |fs| fs.attribute_uint64("filesystem::size")),
        free: fs
            .filter(|fs| fs.has_attribute("filesystem::free"))
            .map(|fs| fs.attribute_uint64("filesystem::free")),
        removable,
        ejectable: ejectable || mount.is_some_and(|mount| mount.can_eject()),
        system: !removable,
    }
}

fn list_on(monitor: &gio::VolumeMonitor) -> Vec<Drive> {
    let mut drives: Vec<Drive> = monitor
        .volumes()
        .iter()
        .map(|volume| {
            let device = volume.identifier("unix-device");
            let (mount, disk) = (volume.get_mount(), volume.drive());
            drive(volume_id(volume), volume.name(), device, mount, disk, volume.can_eject())
        })
        .collect();
    for mount in monitor.mounts() {
        if mount.volume().is_none() && !mount.is_shadowed() {
            let (id, name, disk) = (mount.root().uri().into(), mount.name(), mount.drive());
            drives.push(drive(id, name, None, Some(mount.clone()), disk, false));
        }
    }
    drives.sort_by_key(|drive| (!drive.system, drive.mount.is_none(), drive.label.to_lowercase()));
    drives
}

/// Every drive now. Waits for the drives thread: not for the UI thread.
pub fn list() -> Vec<Drive> {
    let (give, take) = mpsc::channel();
    on_loop(move |monitor| {
        let _ = give.send(list_on(monitor));
    });
    take.recv().unwrap_or_default()
}

/// Calls `tell` with the list now and each time it changes, from the drives
/// thread, until `tell` returns false.
pub fn watch(mut tell: impl FnMut(Vec<Drive>) -> bool + Send + 'static) {
    on_loop(move |monitor| {
        let now = list_on(monitor);
        if tell(now.clone()) {
            WATCHERS.with_borrow_mut(|watchers| watchers.push((now, Box::new(tell))));
        }
    });
}

/// Hands `work` to the drives thread and waits for what it replies.
fn call(
    work: impl FnOnce(&gio::VolumeMonitor, Reply) + Send + 'static,
) -> Result<Option<PathBuf>, String> {
    let (give, take) = mpsc::channel();
    on_loop(move |monitor| {
        work(
            monitor,
            Box::new(move |done| {
                let _ = give.send(done);
            }),
        )
    });
    take.recv().unwrap_or_else(|_| Err("Drives cannot be reached".into()))
}

// shortcut: no password prompt, so a locked drive or share fails with a
// message; upgrade with a dialog that answers ask-password.
/// What mounting may ask: every question is answered no, and remembered.
fn operation() -> (gio::MountOperation, Rc<Cell<bool>>) {
    let operation = gio::MountOperation::new();
    let asked = Rc::new(Cell::new(false));
    let password = asked.clone();
    operation.connect_ask_password(move |operation, _, _, _, _| {
        password.set(true);
        operation.reply(gio::MountOperationResult::Aborted);
    });
    operation.connect_local("ask-question", false, |values| {
        let operation = values[0].get::<gio::MountOperation>().ok()?;
        operation.reply(gio::MountOperationResult::Aborted);
        None
    });
    (operation, asked)
}

/// What went wrong, in words.
fn trouble(error: glib::Error, asked: &Cell<bool>) -> String {
    if asked.get() {
        return "It needs a password, and Files cannot ask for one yet".into();
    }
    if error.matches(gio::IOErrorEnum::Busy) {
        return "It is busy: close the files and apps that use it, then try again".into();
    }
    if error.matches(gio::IOErrorEnum::PermissionDenied) {
        return "Not allowed to do that".into();
    }
    error.message().into()
}

fn find_volume(monitor: &gio::VolumeMonitor, id: &str) -> Option<gio::Volume> {
    monitor.volumes().into_iter().find(|volume| volume_id(volume) == id)
}

fn find_mount(monitor: &gio::VolumeMonitor, id: &str) -> Option<gio::Mount> {
    let of_volume = find_volume(monitor, id).and_then(|volume| volume.get_mount());
    of_volume.or_else(|| monitor.mounts().into_iter().find(|mount| mount.root().uri() == id))
}

/// Mounts a drive; where it went.
pub fn mount(id: &str) -> Result<PathBuf, String> {
    let id = id.to_string();
    let point = call(move |monitor, reply| {
        let Some(volume) = find_volume(monitor, &id) else { return reply(Err(GONE.into())) };
        let (operation, asked) = operation();
        let mounted = volume.clone();
        volume.mount(
            gio::MountMountFlags::NONE,
            Some(&operation),
            gio::Cancellable::NONE,
            move |done| {
                reply(done.map_err(|error| trouble(error, &asked)).and_then(|()| {
                    let point = mounted.get_mount().and_then(|mount| mount.root().path());
                    point.map(Some).ok_or_else(|| "It opened, but has no folder to show".into())
                }))
            },
        );
    })?;
    point.ok_or_else(|| GONE.into())
}

pub fn unmount(id: &str) -> Result<(), String> {
    let id = id.to_string();
    call(move |monitor, reply| {
        let Some(mount) = find_mount(monitor, &id) else { return reply(Err(GONE.into())) };
        let (operation, asked) = operation();
        let flags = gio::MountUnmountFlags::NONE;
        mount.unmount_with_operation(
            flags,
            Some(&operation),
            gio::Cancellable::NONE,
            move |done| reply(done.map(|()| None).map_err(|error| trouble(error, &asked))),
        );
    })
    .map(drop)
}

/// Unmounts everything on the drive this one is on, then ejects it or powers
/// it off; a share or phone is let go.
pub fn eject(id: &str) -> Result<(), String> {
    let id = id.to_string();
    call(move |monitor, reply| {
        let (operation, asked) = operation();
        let (flags, none) = (gio::MountUnmountFlags::NONE, gio::Cancellable::NONE);
        let done = move |done: Result<(), glib::Error>| {
            reply(done.map(|()| None).map_err(|error| trouble(error, &asked)))
        };
        if let Some(volume) = find_volume(monitor, &id) {
            volume.eject_with_operation(flags, Some(&operation), none, done);
        } else if let Some(mount) = find_mount(monitor, &id) {
            mount.eject_with_operation(flags, Some(&operation), none, done);
        } else {
            done(Err(glib::Error::new(gio::IOErrorEnum::NotFound, GONE)));
        }
    })
    .map(drop)
}

/// One line of `/proc/self/mountinfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub source: String,
    pub point: PathBuf,
    pub fs: String,
}

/// Mount points are written with `\040` for a space, and so on.
fn octal(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = bytes.get(at + 1..at + 4).and_then(|digits| {
            let digits = std::str::from_utf8(digits).ok()?;
            u8::from_str_radix(digits, 8).ok()
        });
        match (bytes[at], code) {
            (b'\\', Some(byte)) => {
                out.push(byte);
                at += 4;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    PathBuf::from(OsString::from_vec(out))
}

pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let Some(dash) = fields.iter().position(|field| *field == "-") else { continue };
        let (Some(point), Some(fs), Some(source)) =
            (fields.get(4), fields.get(dash + 1), fields.get(dash + 2))
        else {
            continue;
        };
        mounts.push(Mount {
            source: octal(source).display().to_string(),
            point: octal(point),
            fs: fs.to_string(),
        });
    }
    mounts
}

/// Mounts of real disks, not of the kernel's own filesystems or of loop files.
pub fn mounts() -> Vec<Mount> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let real =
        |mount: &Mount| mount.source.starts_with("/dev/") && !mount.source.starts_with("/dev/loop");
    parse_mountinfo(&text).into_iter().filter(real).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTINFO: &str = "\
22 1 259:2 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@
24 22 0:5 / /dev rw,nosuid shared:3 - devtmpfs devtmpfs rw
26 22 8:1 / /run/media/subu/My\\040Stick rw shared:5 - vfat /dev/sda1 rw
";

    #[test]
    fn mountinfo_is_read() {
        let all = parse_mountinfo(MOUNTINFO);
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].point, PathBuf::from("/run/media/subu/My Stick"), "\\040 is a space");
        assert_eq!((all[2].source.as_str(), all[2].fs.as_str()), ("/dev/sda1", "vfat"));
        assert!(parse_mountinfo("garbage line\n").is_empty());
    }

    #[test]
    fn drives_come_from_their_own_thread_and_a_gone_one_says_so() {
        let (tell, told) = mpsc::channel();
        watch(move |drives| tell.send(drives).is_ok());
        let first = told.recv_timeout(Duration::from_secs(10)).expect("the list now");
        assert_eq!(first, list());
        assert_eq!(mount("no such drive"), Err(GONE.into()));
        assert_eq!(unmount("no such drive"), Err(GONE.into()));
        assert_eq!(eject("no such drive"), Err(GONE.into()));
    }
}
