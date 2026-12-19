//! The tray: apps that live in the background (Discord, Steam, Telegram,
//! nm-applet) show an icon and a menu over StatusNotifierItem. The shell is
//! the watcher, unless another program already is, and always a host.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, connection::Builder},
    fdo::RequestNameFlags,
    interface,
    message::{Header, Type},
    object_server::SignalEmitter,
    zvariant::{OwnedObjectPath, OwnedValue, Structure, Value},
};

use crate::{
    link::{News, Teller},
    notices::Icon,
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Where it is on the bus.
    pub name: String,
    pub path: String,
    pub title: String,
    pub icon: Option<Icon>,
    /// The path of its menu, if it has one.
    pub menu: Option<String>,
    /// A click should show the menu: the app does nothing else with one.
    pub only_menu: bool,
}

/// A line of an app's menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: i32,
    pub label: String,
    pub separator: bool,
    pub enabled: bool,
    /// A checkmark or radio button, and whether it is on.
    pub check: Option<bool>,
    pub submenu: bool,
    pub children: Vec<Entry>,
}

/// Passive items are there but have nothing to say now.
fn shown(status: &str) -> bool {
    status != "Passive"
}

/// What an item registers as, made `name/path`: a bus name alone means the
/// usual path, a path alone means the caller's own name.
fn entry(service: &str, sender: &str) -> String {
    if service.starts_with('/') {
        format!("{sender}{service}")
    } else if service.contains('/') {
        service.into()
    } else {
        format!("{service}{ITEM_PATH}")
    }
}

/// An entry as `(name, path)`; another watcher may list bare names.
fn split(entry: &str) -> (&str, &str) {
    match entry.find('/') {
        Some(at) => entry.split_at(at),
        None => (entry, ITEM_PATH),
    }
}

/// The largest of the app's pictures, ARGB32 in network byte order, as RGBA.
fn pixmap(pictures: &[(i32, i32, Vec<u8>)]) -> Option<(u32, u32, Vec<u8>)> {
    let whole = |(w, h, data): &&(i32, i32, Vec<u8>)| {
        *w > 0 && *h > 0 && data.len() >= *w as usize * *h as usize * 4
    };
    let (w, h, data) = pictures.iter().filter(whole).max_by_key(|(w, _, _)| *w)?;
    let pixels = data.as_chunks::<4>().0.iter().take(*w as usize * *h as usize);
    let rgba = pixels.flat_map(|[a, r, g, b]| [*r, *g, *b, *a]).collect();
    Some((*w as u32, *h as u32, rgba))
}

/// `_File` is "File", `__` is "_".
fn label(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '_' {
            out.push(c);
        } else if chars.peek() == Some(&'_') {
            out.push(chars.next().unwrap_or('_'));
        }
    }
    out
}

/// Values inside variants, as often as they are wrapped.
fn bare<'b, 'a>(value: &'b Value<'a>) -> &'b Value<'a> {
    match value {
        Value::Value(inner) => bare(inner),
        value => value,
    }
}

/// A node of a dbusmenu layout, `(ia{sv}av)`; `None` if it is hidden.
fn layout(node: &Value) -> Option<Entry> {
    let Value::Structure(node) = bare(node) else { return None };
    let [id, Value::Dict(props), Value::Array(children)] = node.fields() else { return None };
    let Value::I32(id) = bare(id) else { return None };
    let prop = |name: &str| {
        let mut all = props.iter();
        all.find(|(key, _)| matches!(bare(key), Value::Str(k) if k.as_str() == name))
            .map(|(_, value)| bare(value))
    };
    let text = |name| match prop(name) {
        Some(Value::Str(text)) => text.as_str(),
        _ => "",
    };
    let flag = |name| match prop(name) {
        Some(Value::Bool(on)) => *on,
        _ => true,
    };
    if !flag("visible") {
        return None;
    }
    let check = matches!(text("toggle-type"), "checkmark" | "radio")
        .then(|| matches!(prop("toggle-state"), Some(Value::I32(1))));
    let children: Vec<Entry> = children.inner().iter().filter_map(layout).collect();
    Some(Entry {
        id: *id,
        label: label(text("label")),
        separator: text("type") == "separator",
        enabled: flag("enabled"),
        check,
        submenu: text("children-display") == "submenu" || !children.is_empty(),
        children,
    })
}

/// Looks up icon names: the shell's app icons, and the folder the app
/// names for its own.
fn find(name: &str, theme: &str, icons: &HashMap<String, PathBuf>) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return Some(name.into());
    }
    // shortcut: only the app's folder itself, not a theme inside it; read
    // its hicolor folders too if an app turns up that needs it.
    let own = ["png", "svg"].iter().map(|kind| Path::new(theme).join(format!("{name}.{kind}")));
    let mut own = own.filter(|_| !theme.is_empty());
    own.find(|path| path.exists()).or_else(|| icons.get(name).cloned())
}

/// Bytes of a picture as gpui shows it.
fn picture(value: &OwnedValue) -> Option<Icon> {
    let pictures = Vec::<(i32, i32, Vec<u8>)>::try_from(value.try_clone().ok()?).ok()?;
    let (w, h, rgba) = pixmap(&pictures)?;
    crate::notices::rgba_icon(w, h, &rgba)
}

fn item(bus: &Connection, entry: &str, icons: &HashMap<String, PathBuf>) -> Option<Item> {
    let (name, path) = split(entry);
    let reply = bus.call_method(Some(name), path, Some(PROPERTIES), "GetAll", &ITEM).ok()?;
    let props: HashMap<String, OwnedValue> = reply.body().deserialize().ok()?;
    let text = |key: &str| {
        let text = props.get(key).and_then(|value| value.downcast_ref::<String>().ok());
        text.filter(|text| !text.is_empty())
    };
    let status = text("Status").unwrap_or_default();
    if !shown(&status) {
        return None;
    }
    let calls = status == "NeedsAttention"
        && (text("AttentionIconName").is_some() || props.contains_key("AttentionIconPixmap"));
    let (named, pixels) = match calls {
        true => ("AttentionIconName", "AttentionIconPixmap"),
        false => ("IconName", "IconPixmap"),
    };
    let theme = text("IconThemePath").unwrap_or_default();
    let icon = text(named).and_then(|icon| find(&icon, &theme, icons)).map(Icon::File);
    let icon = icon.or_else(|| picture(props.get(pixels)?));
    let tip = props.get("ToolTip").and_then(|tip| {
        let (_, _, title, _) =
            <(String, Vec<(i32, i32, Vec<u8>)>, String, String)>::try_from(tip.try_clone().ok()?)
                .ok()?;
        Some(title).filter(|title| !title.is_empty())
    });
    let menu = props.get("Menu").and_then(|menu| {
        let menu = OwnedObjectPath::try_from(menu.try_clone().ok()?).ok()?;
        Some(menu.to_string()).filter(|menu| menu != "/" && menu != "/NO_DBUSMENU")
    });
    let only_menu = props.get("ItemIsMenu").and_then(|v| v.downcast_ref::<bool>().ok());
    Some(Item {
        name: name.into(),
        path: path.into(),
        title: text("Title").or(tip).or_else(|| text("Id")).unwrap_or_else(|| name.into()),
        icon,
        menu,
        only_menu: only_menu.unwrap_or(false),
    })
}

/// The watcher, for when no other program is one: it keeps the list of
/// items and lets go of those whose app leaves the bus.
struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

impl Watcher {
    fn items(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.items.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: &str,
    ) {
        let sender = header.sender().map(|name| name.to_string()).unwrap_or_default();
        let entry = entry(service, &sender);
        let new = {
            let mut items = self.items();
            let new = !items.contains(&entry);
            if new {
                items.push(entry.clone());
            }
            new
        };
        if new {
            let _ = emitter.emit(WATCHER, "StatusNotifierItemRegistered", &entry).await;
        }
    }

    /// The shell is the host; others are welcome, and need no bookkeeping.
    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items().clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// Becomes the watcher, or waits in line for when the one there leaves.
fn serve_watcher() -> zbus::Result<Connection> {
    let items = Arc::new(Mutex::new(Vec::new()));
    let watcher = Watcher { items: items.clone() };
    let bus = Builder::session()?.serve_at(WATCHER_PATH, watcher)?.build()?;
    bus.request_name_with_flags(WATCHER, RequestNameFlags::AllowReplacement.into())?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .build();
    let (leavers, emitter) = (MessageIterator::for_match_rule(rule, &bus, None)?, bus.clone());
    std::thread::spawn(move || {
        for signal in leavers.flatten() {
            let Ok((name, _, new)) = signal.body().deserialize::<(String, String, String)>() else {
                continue;
            };
            if !new.is_empty() {
                continue;
            }
            let gone: Vec<String> = {
                let mut items = items.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let (gone, kept) = items.drain(..).partition(|entry| split(entry).0 == name);
                *items = kept;
                gone
            };
            for entry in gone {
                let unregistered = "StatusNotifierItemUnregistered";
                let _ =
                    emitter.emit_signal(None::<&str>, WATCHER_PATH, WATCHER, unregistered, &entry);
            }
        }
    });
    Ok(bus)
}

/// Apps for a test's pictures: they are on no bus, so clicks do nothing.
pub fn sample() -> Vec<Item> {
    let app = |title: &str| Item {
        name: format!("test.{title}"),
        path: ITEM_PATH.into(),
        title: title.into(),
        icon: None,
        menu: Some("/MenuBar".into()),
        only_menu: false,
    };
    ["Discord", "Steam", "Syncthing", "Nextcloud"].map(app).into()
}

pub fn watch(tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = listen(&tell) {
            log::warn!("no tray: {error}");
        }
    });
}

fn listen(tell: &Teller) -> zbus::Result<()> {
    // Held for as long as the shell runs.
    let _watcher =
        serve_watcher().inspect_err(|error| log::warn!("not the tray's watcher: {error}"));
    // A hung app must not hold up the others.
    let bus = Builder::session()?.method_timeout(Duration::from_secs(2)).build()?;
    let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    bus.request_name(host.as_str())?;
    let watcher_moved = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, WATCHER)?
        .build();
    let lists = MatchRule::builder().msg_type(Type::Signal).interface(WATCHER)?.build();
    let items = MatchRule::builder().msg_type(Type::Signal).interface(ITEM)?.build();
    let (wake, woken) = std::sync::mpsc::channel();
    let kinds = [(Wake::Watcher, watcher_moved), (Wake::List, lists), (Wake::Item(None), items)];
    for (kind, rule) in kinds {
        let (signals, wake) = (MessageIterator::for_match_rule(rule, &bus, None)?, wake.clone());
        std::thread::spawn(move || {
            signals.into_iter().flatten().all(|message| {
                let kind = match &kind {
                    // Which app changed: only its item is read again.
                    Wake::Item(_) => {
                        Wake::Item(message.header().sender().map(|name| name.to_string()))
                    }
                    other => other.clone(),
                };
                wake.send(kind).is_ok()
            });
        });
    }
    let icons = crate::apps::tray_icons();
    let (mut last, mut host_told) = (None, false);
    // Each entry's item as last read, with the app's unique name.
    let mut known: HashMap<String, (Option<String>, Option<Item>)> = HashMap::new();
    let mut wakes = vec![Wake::List];
    let mut last_list: Vec<String> = Vec::new();
    loop {
        if !host_told {
            let told = bus.call_method(
                Some(WATCHER),
                WATCHER_PATH,
                Some(WATCHER),
                "RegisterStatusNotifierHost",
                &host,
            );
            host_told = told.is_ok();
        }
        if wakes.iter().any(|w| matches!(w, Wake::Watcher)) {
            known.clear();
        }
        // An app's own signal reads its item again; a sender that is no
        // item known, or a change of the list, reads the list.
        let senders: Vec<&String> = wakes
            .iter()
            .filter_map(|w| if let Wake::Item(Some(s)) = w { Some(s) } else { None })
            .collect();
        let whole = wakes.iter().any(|w| !matches!(w, Wake::Item(Some(_))))
            || senders.iter().any(|s| !known.values().any(|(owner, _)| owner.as_ref() == Some(*s)));
        let list: Vec<String> = match whole {
            true => bus
                .call_method(
                    Some(WATCHER),
                    WATCHER_PATH,
                    Some(PROPERTIES),
                    "Get",
                    &(WATCHER, "RegisteredStatusNotifierItems"),
                )
                .ok()
                .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok())
                .and_then(|list| Vec::<String>::try_from(list).ok())
                .unwrap_or_default(),
            false => last_list.clone(),
        };
        known.retain(|entry, _| list.contains(entry));
        for entry in &list {
            let stale = match known.get(entry) {
                None => true,
                Some((owner, _)) => senders.iter().any(|s| owner.as_ref() == Some(*s)),
            };
            if stale {
                let owner = owner_of(&bus, split(entry).0);
                known.insert(entry.clone(), (owner, item(&bus, entry, &icons)));
            }
        }
        last_list = list;
        let now: Vec<Item> =
            last_list.iter().filter_map(|entry| known.get(entry)?.1.clone()).collect();
        if last.as_ref() != Some(&now) {
            last = Some(now.clone());
            if tell.unbounded_send(News::Tray(now)).is_err() {
                return Ok(());
            }
        }
        let Ok(first) = woken.recv() else { return Ok(()) };
        // Apps send several changes at once; none read while unseen.
        crate::theme::wait_seen();
        // cost: 80 ms once per burst of tray signals, to read them as one.
        std::thread::sleep(Duration::from_millis(80));
        wakes = std::iter::once(first).chain(woken.try_iter()).collect();
        host_told &= !wakes.iter().any(|w| matches!(w, Wake::Watcher));
    }
}

/// What woke the tray: the watcher came or went, its list changed, or an
/// app (by its unique name) changed its item.
#[derive(Clone)]
enum Wake {
    Watcher,
    List,
    Item(Option<String>),
}

/// The unique name that owns `name` now: an item's signals come from it.
fn owner_of(bus: &Connection, name: &str) -> Option<String> {
    if name.starts_with(':') {
        return Some(name.to_string());
    }
    let reply = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &name,
        )
        .ok()?;
    reply.body().deserialize::<String>().ok()
}

// Asked of an item. These block, so not for the main thread.

/// A click (`Activate`) or a middle click (`SecondaryActivate`); `false` if
/// the app does not do that.
pub fn activate(item: &Item, method: &str) -> bool {
    let call = Connection::session().and_then(|bus| {
        bus.call_method(Some(item.name.as_str()), item.path.as_str(), Some(ITEM), method, &(0, 0))
    });
    call.is_ok()
}

pub fn scroll(item: &Item, delta: i32) {
    let call = Connection::session().and_then(|bus| {
        let what = (delta, "vertical");
        bus.call_method(Some(item.name.as_str()), item.path.as_str(), Some(ITEM), "Scroll", &what)
    });
    if let Err(error) = call {
        log::warn!("{} did not scroll: {error}", item.title);
    }
}

/// What is under `parent` in the item's menu, made up to date first.
pub fn menu(item: &Item, parent: i32) -> Option<Vec<Entry>> {
    read_menu(&Connection::session().ok()?, item, parent)
}

fn read_menu(bus: &Connection, item: &Item, parent: i32) -> Option<Vec<Entry>> {
    let path = item.menu.as_deref()?;
    let name = Some(item.name.as_str());
    let _ = bus.call_method(name, path, Some(MENU), "AboutToShow", &parent);
    let none: &[&str] = &[];
    let reply = bus.call_method(name, path, Some(MENU), "GetLayout", &(parent, -1, none)).ok()?;
    let body = reply.body();
    let body: Structure = body.deserialize().ok()?;
    Some(layout(body.fields().get(1)?)?.children)
}

pub fn click(item: &Item, id: i32) {
    let call = Connection::session().and_then(|bus| {
        let path = item.menu.as_deref().unwrap_or("/");
        let what = (id, "clicked", Value::from(0i32), 0u32);
        bus.call_method(Some(item.name.as_str()), path, Some(MENU), "Event", &what)
    });
    if let Err(error) = call {
        log::warn!("{}'s menu did not listen: {error}", item.title);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_turn_from_argb_to_rgba_and_the_largest_wins() {
        let small = (1, 1, vec![0xff, 1, 2, 3]);
        let large = (2, 1, vec![0x80, 10, 20, 30, 0x00, 40, 50, 60]);
        let (w, h, rgba) = pixmap(&[small.clone(), large]).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, [10, 20, 30, 0x80, 40, 50, 60, 0]);
        let short = (4, 4, vec![0; 8]);
        assert_eq!(pixmap(&[short.clone(), small]).unwrap().2, [1, 2, 3, 0xff], "too few bytes");
        assert_eq!(pixmap(&[short]), None);
        assert_eq!(pixmap(&[]), None);
    }

    fn node(
        id: i32,
        props: Vec<(&'static str, Value<'static>)>,
        children: Vec<Value<'static>>,
    ) -> Value<'static> {
        let props: HashMap<&'static str, Value<'static>> = props.into_iter().collect();
        // Children come wrapped in variants, as on the bus.
        let children: Vec<Value<'static>> =
            children.into_iter().map(|child| Value::Value(Box::new(child))).collect();
        Value::from(Structure::from((id, props, children)))
    }

    #[test]
    fn menus_are_read_from_their_layout() {
        let menu = node(
            0,
            vec![("children-display", Value::from("submenu"))],
            vec![
                node(1, vec![("label", Value::from("_Open Discord"))], vec![]),
                node(2, vec![("type", Value::from("separator"))], vec![]),
                node(
                    3,
                    vec![
                        ("label", Value::from("Mute")),
                        ("toggle-type", Value::from("checkmark")),
                        ("toggle-state", Value::from(1i32)),
                    ],
                    vec![],
                ),
                node(
                    4,
                    vec![("label", Value::from("Gone")), ("visible", Value::from(false))],
                    vec![],
                ),
                node(
                    5,
                    vec![("label", Value::from("Status")), ("enabled", Value::from(false))],
                    vec![node(6, vec![("label", Value::from("Away"))], vec![])],
                ),
            ],
        );
        let root = layout(&menu).unwrap();
        assert!(root.submenu);
        let ids: Vec<i32> = root.children.iter().map(|entry| entry.id).collect();
        assert_eq!(ids, [1, 2, 3, 5], "the hidden one is left out");
        let [open, line, mute, status] = &root.children[..] else { unreachable!() };
        assert_eq!((open.label.as_str(), open.enabled, open.check), ("Open Discord", true, None));
        assert!(line.separator && !open.separator);
        assert_eq!(mute.check, Some(true));
        assert!(!status.enabled && status.submenu);
        assert_eq!(status.children[0].label, "Away");
        assert_eq!(layout(&Value::from(3i32)), None, "not a layout");
    }

    struct FakeItem;

    #[interface(name = "org.kde.StatusNotifierItem")]
    impl FakeItem {
        #[zbus(property)]
        fn status(&self) -> &str {
            "NeedsAttention"
        }
        #[zbus(property)]
        fn id(&self) -> &str {
            "discord"
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
            vec![(1, 1, vec![0xff, 1, 2, 3])]
        }
        #[zbus(property)]
        fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from("/MenuBar").unwrap()
        }
    }

    struct FakeMenu;

    #[interface(name = "com.canonical.dbusmenu")]
    impl FakeMenu {
        fn about_to_show(&self, _id: i32) -> bool {
            false
        }
        #[allow(clippy::type_complexity)]
        fn get_layout(
            &self,
            parent: i32,
            _depth: i32,
            _names: Vec<String>,
        ) -> (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) {
            let owned = |value: Value<'static>| OwnedValue::try_from(value).unwrap();
            let quit = node(9, vec![("label", Value::from("_Quit"))], vec![]);
            (1, (parent, HashMap::new(), vec![owned(quit)]))
        }
    }

    #[test]
    fn an_item_and_its_menu_are_read_over_the_bus() {
        let bus = crate::fakebus::Bus::new();
        let app = bus.connect();
        app.object_server().at(ITEM_PATH, FakeItem).unwrap();
        app.object_server().at("/MenuBar", FakeMenu).unwrap();
        let name = app.unique_name().unwrap().to_string();
        let item = item(&bus.connect(), &entry(&name, ""), &HashMap::new()).unwrap();
        assert_eq!((item.title.as_str(), item.menu.as_deref()), ("discord", Some("/MenuBar")));
        assert!(matches!(item.icon, Some(Icon::Pixels(_))), "no attention icon: the usual one");
        let entries = read_menu(&bus.connect(), &item, 0).unwrap();
        assert_eq!(
            entries.iter().map(|e| (e.id, e.label.as_str())).collect::<Vec<_>>(),
            [(9, "Quit")]
        );
    }

    #[test]
    fn mnemonics_are_dropped() {
        assert_eq!(label("_File"), "File");
        assert_eq!(label("snake__case"), "snake_case");
        assert_eq!(label("plain"), "plain");
    }

    #[test]
    fn passive_items_are_not_shown() {
        assert!(shown("Active"));
        assert!(shown("NeedsAttention"));
        assert!(shown(""), "an app that never says");
        assert!(!shown("Passive"));
    }

    #[test]
    fn items_are_known_by_name_and_path() {
        assert_eq!(
            entry("/org/ayatana/NotificationItem/discord", ":1.5"),
            ":1.5/org/ayatana/NotificationItem/discord"
        );
        assert_eq!(
            entry("org.kde.StatusNotifierItem-9-1", ":1.5"),
            "org.kde.StatusNotifierItem-9-1/StatusNotifierItem"
        );
        assert_eq!(entry(":1.7/Item", ":1.5"), ":1.7/Item");
        assert_eq!(split(":1.5/org/x"), (":1.5", "/org/x"));
        assert_eq!(
            split("org.kde.StatusNotifierItem-9-1"),
            ("org.kde.StatusNotifierItem-9-1", ITEM_PATH)
        );
    }
}
