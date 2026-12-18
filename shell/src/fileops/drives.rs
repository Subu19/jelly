//! Disks and drives: what is mounted and what could be, from UDisks2 on the
//! system bus, with signals when a drive comes or goes. Without UDisks2 the
//! list comes from `/proc/self/mountinfo`, and drives cannot be mounted.

use std::{
    collections::HashMap,
    ffi::OsString,
    io::{Read, Seek},
    os::{fd::AsRawFd, unix::ffi::OsStringExt},
    path::{Path, PathBuf},
    time::Duration,
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const UDISKS: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

/// Interfaces and their properties, by object path, as `GetManagedObjects` gives them.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// The UDisks2 object, or "mount:" and the mount point without UDisks2.
    pub id: String,
    pub label: String,
    pub device: PathBuf,
    /// Where it is mounted, if it is.
    pub mount: Option<PathBuf>,
    /// "ext4", "ntfs", "vfat".
    pub fs: String,
    pub size: u64,
    /// Free space, when mounted.
    pub free: Option<u64>,
    /// A USB stick, an SD card: things that come and go.
    pub removable: bool,
    pub ejectable: bool,
    /// Part of this computer, which a sidebar may keep apart.
    pub system: bool,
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

/// Drives from mounts alone: one per device, at its shortest mount point.
pub fn from_mounts(mounts: &[Mount]) -> Vec<Drive> {
    let mut drives: Vec<Drive> = Vec::new();
    for mount in mounts {
        let same = |drive: &&mut Drive| drive.device.as_os_str() == mount.source.as_str();
        if let Some(known) = drives.iter_mut().find(same) {
            if known
                .mount
                .as_ref()
                .is_some_and(|point| point.as_os_str().len() > mount.point.as_os_str().len())
            {
                known.mount = Some(mount.point.clone());
            }
            continue;
        }
        let removable = mount.point.starts_with("/run/media") || mount.point.starts_with("/media");
        drives.push(Drive {
            id: format!("mount:{}", mount.point.display()),
            label: String::new(),
            device: mount.source.clone().into(),
            mount: Some(mount.point.clone()),
            fs: mount.fs.clone(),
            size: 0,
            free: None,
            removable,
            ejectable: false,
            system: !removable,
        });
    }
    for drive in &mut drives {
        let point = drive.mount.clone().unwrap_or_default();
        drive.label = match point.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => "Computer".into(),
        };
    }
    drives
}

fn get<'a>(
    objects: &'a Objects,
    path: &str,
    interface: &str,
) -> Option<&'a HashMap<String, OwnedValue>> {
    let (_, interfaces) = objects.iter().find(|(object, _)| object.as_str() == path)?;
    interfaces.get(interface)
}

fn flag(props: Option<&HashMap<String, OwnedValue>>, name: &str) -> bool {
    props
        .and_then(|props| props.get(name))
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false)
}

fn text(props: &HashMap<String, OwnedValue>, name: &str) -> String {
    props.get(name).and_then(|value| value.downcast_ref::<String>().ok()).unwrap_or_default()
}

/// A NUL-ended byte string, as UDisks2 writes paths.
fn bytes_path(bytes: Vec<u8>) -> PathBuf {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    PathBuf::from(OsString::from_vec(bytes[..end].to_vec()))
}

/// Every filesystem UDisks2 knows that is not to be hidden.
pub fn from_udisks(objects: &Objects) -> Vec<Drive> {
    let mut drives = Vec::new();
    for (object, interfaces) in objects {
        let (Some(block), Some(filesystem)) = (interfaces.get(BLOCK), interfaces.get(FILESYSTEM))
        else {
            continue;
        };
        if text(block, "IdUsage") != "filesystem" || flag(Some(block), "HintIgnore") {
            continue;
        }
        let owned = |name: &str| block.get(name).and_then(|value| value.try_clone().ok());
        let device = owned("Device").and_then(|v| Vec::<u8>::try_from(v).ok()).map(bytes_path);
        let points = filesystem.get("MountPoints").and_then(|value| value.try_clone().ok());
        let points = points.and_then(|v| Vec::<Vec<u8>>::try_from(v).ok()).unwrap_or_default();
        let mount = points.into_iter().map(bytes_path).min_by_key(|point| point.as_os_str().len());
        let drive = owned("Drive").and_then(|v| OwnedObjectPath::try_from(v).ok());
        let drive = drive.and_then(|path| get(objects, path.as_str(), DRIVE));
        let size = block.get("Size").and_then(|value| u64::try_from(value).ok()).unwrap_or(0);
        let removable = flag(drive, "Removable") || flag(drive, "MediaRemovable");
        let removable = removable || drive.is_some_and(|d| text(d, "ConnectionBus") == "usb");
        let label =
            [text(block, "IdLabel"), text(block, "HintName")].into_iter().find(|l| !l.is_empty());
        let label =
            label.or_else(|| mount.as_ref()?.file_name().map(|n| n.to_string_lossy().into()));
        let label = match (label, &mount) {
            (Some(label), _) => label,
            (None, Some(point)) if point == Path::new("/") => "Computer".into(),
            _ => format!("{} Volume", super::human_size(size)),
        };
        drives.push(Drive {
            id: object.to_string(),
            label,
            device: device.unwrap_or_default(),
            mount,
            fs: text(block, "IdType"),
            size,
            free: None,
            removable,
            ejectable: flag(drive, "Ejectable") || flag(drive, "CanPowerOff"),
            system: flag(Some(block), "HintSystem") && !removable,
        });
    }
    drives.sort_by_key(|drive| (!drive.system, drive.mount.is_none(), drive.label.to_lowercase()));
    drives
}

fn managed(bus: &Connection) -> zbus::Result<Objects> {
    let reply = bus.call_method(
        Some(UDISKS),
        ROOT,
        Some("org.freedesktop.DBus.ObjectManager"),
        "GetManagedObjects",
        &(),
    )?;
    reply.body().deserialize()
}

fn with_space(mut drives: Vec<Drive>) -> Vec<Drive> {
    for drive in &mut drives {
        if let Some(point) = &drive.mount
            && let Some((size, free)) = super::disk_space(point)
        {
            drive.free = Some(free);
            if drive.size == 0 {
                drive.size = size;
            }
        }
    }
    drives
}

fn list_on(bus: Option<&Connection>) -> Vec<Drive> {
    let found = bus.map(managed);
    match found {
        Some(Ok(objects)) => with_space(from_udisks(&objects)),
        _ => with_space(from_mounts(&mounts())),
    }
}

/// Every drive now. Asks the system bus: not for the UI thread.
pub fn list() -> Vec<Drive> {
    list_on(Connection::system().ok().as_ref())
}

/// Calls `tell` with the list now and each time it changes, from a thread of
/// its own, until `tell` returns false.
pub fn watch(mut tell: impl FnMut(Vec<Drive>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let bus = Connection::system().ok();
        let signals = bus.as_ref().and_then(|bus| {
            managed(bus).ok()?;
            let rule = MatchRule::builder().msg_type(Type::Signal).sender(UDISKS).ok()?.build();
            MessageIterator::for_match_rule(rule, bus, None).ok()
        });
        let mut last = list_on(bus.as_ref());
        if !tell(last.clone()) {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        match signals {
            Some(signals) => {
                std::thread::spawn(move || signals.into_iter().all(|_| wake.send(()).is_ok()));
            }
            None => {
                std::thread::spawn(move || watch_mountinfo(|| wake.send(()).is_ok()));
            }
        }
        while woken.recv().is_ok() {
            // A drive arrives as a burst of signals.
            std::thread::sleep(Duration::from_millis(300));
            while woken.try_recv().is_ok() {}
            let now = list_on(bus.as_ref());
            if now != last {
                last = now.clone();
                if !tell(now) {
                    return;
                }
            }
        }
    });
}

/// The kernel marks mountinfo when a mount comes or goes.
fn watch_mountinfo(mut changed: impl FnMut() -> bool) {
    let Ok(mut file) = std::fs::File::open("/proc/self/mountinfo") else { return };
    let mut skip = String::new();
    loop {
        let _ = file.rewind().and_then(|()| file.read_to_string(&mut skip));
        skip.clear();
        let mut poll = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLPRI, revents: 0 };
        // SAFETY: one valid descriptor that lives through the call.
        if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if !changed() {
            return;
        }
    }
}

/// What UDisks2 said went wrong, in words.
fn trouble(error: zbus::Error) -> String {
    if let zbus::Error::MethodError(name, message, _) = &error {
        let name = name.as_str();
        if name.ends_with("DeviceBusy") {
            return "It is busy: close the files and apps that use it, then try again".into();
        }
        if name.ends_with("NotAuthorizedCanObtain") || name.ends_with("NotAuthorized") {
            return "Not allowed to do that".into();
        }
        if let Some(message) = message {
            return message.clone();
        }
    }
    error.to_string()
}

fn options() -> HashMap<&'static str, Value<'static>> {
    HashMap::new()
}

fn udisks(id: &str) -> Result<Connection, String> {
    if id.starts_with("mount:") {
        return Err("Drives can only be opened and closed with UDisks2 running".into());
    }
    Connection::system().map_err(|error| error.to_string())
}

/// Mounts a filesystem; where it went.
pub fn mount(id: &str) -> Result<PathBuf, String> {
    let bus = udisks(id)?;
    let reply = bus.call_method(Some(UDISKS), id, Some(FILESYSTEM), "Mount", &(options(),));
    let point: String = reply.and_then(|r| r.body().deserialize()).map_err(trouble)?;
    Ok(point.into())
}

pub fn unmount(id: &str) -> Result<(), String> {
    let bus = udisks(id)?;
    bus.call_method(Some(UDISKS), id, Some(FILESYSTEM), "Unmount", &(options(),))
        .map_err(trouble)?;
    Ok(())
}

/// Unmounts every filesystem of the drive this one is on, then ejects it or
/// powers it off.
pub fn eject(id: &str) -> Result<(), String> {
    let bus = udisks(id)?;
    let objects = managed(&bus).map_err(trouble)?;
    let block = get(&objects, id, BLOCK).ok_or("That drive is gone")?;
    let drive = block.get("Drive").and_then(|v| v.try_clone().ok());
    let drive =
        drive.and_then(|v| OwnedObjectPath::try_from(v).ok()).ok_or("It is not on a drive")?;
    for (object, interfaces) in &objects {
        let on_drive =
            interfaces.get(BLOCK).and_then(|b| b.get("Drive")).and_then(|v| v.try_clone().ok());
        let on_drive = on_drive.and_then(|v| OwnedObjectPath::try_from(v).ok());
        let mounted = interfaces
            .get(FILESYSTEM)
            .and_then(|f| f.get("MountPoints"))
            .and_then(|v| v.try_clone().ok());
        let mounted =
            mounted.and_then(|v| Vec::<Vec<u8>>::try_from(v).ok()).is_some_and(|p| !p.is_empty());
        if on_drive.as_ref() == Some(&drive) && mounted {
            unmount(object.as_str())?;
        }
    }
    let props = get(&objects, drive.as_str(), DRIVE);
    let method = if flag(props, "Ejectable") { "Eject" } else { "PowerOff" };
    bus.call_method(Some(UDISKS), drive.as_str(), Some(DRIVE), method, &(options(),))
        .map_err(trouble)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::ObjectPath;

    const MOUNTINFO: &str = "\
22 1 259:2 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@
23 22 259:2 /@home /home rw,noatime shared:2 - btrfs /dev/nvme0n1p2 rw,subvol=/@home
24 22 0:5 / /dev rw,nosuid shared:3 - devtmpfs devtmpfs rw
25 22 7:0 / /snap/core/1 ro shared:4 - squashfs /dev/loop0 ro
26 22 8:1 / /run/media/subu/My\\040Stick rw shared:5 - vfat /dev/sda1 rw
27 22 259:1 / /boot rw shared:6 - vfat /dev/nvme0n1p1 rw
";

    #[test]
    fn mountinfo_gives_real_disks_once_each() {
        let all = parse_mountinfo(MOUNTINFO);
        assert_eq!(all.len(), 6);
        assert_eq!(all[4].point, PathBuf::from("/run/media/subu/My Stick"), "\\040 is a space");
        let real: Vec<Mount> = all
            .into_iter()
            .filter(|m| m.source.starts_with("/dev/") && !m.source.starts_with("/dev/loop"))
            .collect();
        let drives = from_mounts(&real);
        let points: Vec<_> = drives.iter().map(|d| d.mount.clone().unwrap()).collect();
        assert_eq!(points, [PathBuf::from("/"), "/run/media/subu/My Stick".into(), "/boot".into()]);
        assert_eq!(drives[0].label, "Computer");
        assert!(drives[1].removable && !drives[1].system);
        assert_eq!(drives[1].label, "My Stick");
        assert!(parse_mountinfo("garbage line\n").is_empty());
    }

    fn value(value: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(value).unwrap()
    }

    fn path(text: &'static str) -> Value<'static> {
        Value::from(ObjectPath::try_from(text).unwrap())
    }

    #[test]
    fn udisks_objects_become_drives() {
        let stick_drive = "/org/freedesktop/UDisks2/drives/Stick";
        let props = |pairs: Vec<(&str, Value<'static>)>| -> HashMap<String, OwnedValue> {
            pairs.into_iter().map(|(k, v)| (k.to_string(), value(v))).collect()
        };
        let block = |device: &str, label: &str, drive: &'static str, system: bool| {
            props(vec![
                ("Device", Value::from(format!("{device}\0").into_bytes())),
                ("IdLabel", Value::from(label.to_string())),
                ("IdType", Value::from("vfat")),
                ("IdUsage", Value::from("filesystem")),
                ("Size", Value::from(16_000_000_000u64)),
                ("Drive", path(drive)),
                ("HintIgnore", Value::from(false)),
                ("HintSystem", Value::from(system)),
                ("HintName", Value::from("")),
            ])
        };
        let mounted = |points: Vec<&str>| {
            let points: Vec<Vec<u8>> =
                points.iter().map(|p| format!("{p}\0").into_bytes()).collect();
            props(vec![("MountPoints", Value::from(points))])
        };
        let mut objects: Objects = HashMap::new();
        let mut add = |object: &'static str,
                       interfaces: Vec<(&str, HashMap<String, OwnedValue>)>| {
            let interfaces =
                interfaces.into_iter().map(|(name, p)| (name.to_string(), p)).collect();
            objects.insert(ObjectPath::try_from(object).unwrap().into(), interfaces);
        };
        add(
            "/org/freedesktop/UDisks2/block_devices/sda1",
            vec![
                (BLOCK, block("/dev/sda1", "STICK", stick_drive, false)),
                (FILESYSTEM, mounted(vec!["/run/media/u/STICK"])),
            ],
        );
        add(
            stick_drive,
            vec![(
                DRIVE,
                props(vec![
                    ("Removable", Value::from(true)),
                    ("Ejectable", Value::from(true)),
                    ("ConnectionBus", Value::from("usb")),
                ]),
            )],
        );
        add(
            "/org/freedesktop/UDisks2/block_devices/sdb1",
            vec![(BLOCK, block("/dev/sdb1", "Data", "/", true)), (FILESYSTEM, mounted(vec![]))],
        );
        let mut swap = block("/dev/sdb2", "", "/", true);
        swap.insert("IdUsage".into(), value(Value::from("other")));
        add("/org/freedesktop/UDisks2/block_devices/sdb2", vec![(BLOCK, swap)]);
        let drives = from_udisks(&objects);
        assert_eq!(drives.len(), 2, "swap has no filesystem");
        let stick = drives.iter().find(|d| d.label == "STICK").unwrap();
        assert_eq!(stick.device, PathBuf::from("/dev/sda1"));
        assert_eq!(stick.mount, Some(PathBuf::from("/run/media/u/STICK")));
        assert!(stick.removable && stick.ejectable && !stick.system);
        let data = drives.iter().find(|d| d.label == "Data").unwrap();
        assert_eq!(data.mount, None);
        assert!(data.system && !data.removable && !data.ejectable);
        assert_eq!(drives[0].label, "Data", "the computer's own first");
    }
}
