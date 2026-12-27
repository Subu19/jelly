//! What strangers may do, as plain functions: who is asked about, what a file
//! may be called, and how often one device may ask.

use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

/// Who may send to this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Receive {
    /// Everyone, and each is asked about.
    #[default]
    Everyone,
    /// Only the devices the user trusts.
    Trusted,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ask,
    /// A trusted device: comes in without asking.
    Take,
    Refuse,
}

pub fn judge(receive: Receive, trusted: bool, muted: bool, from: IpAddr) -> Verdict {
    match receive {
        Receive::Off => Verdict::Refuse,
        _ if !near(from) => Verdict::Refuse,
        _ if trusted => Verdict::Take,
        Receive::Trusted => Verdict::Refuse,
        Receive::Everyone if muted => Verdict::Refuse,
        Receive::Everyone => Verdict::Ask,
    }
}

/// Not from the internet. An IPv6 address does not tell: the firewall does.
fn near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(_) => true,
    }
}

/// Whether anyone may join a Wi-Fi, from what NetworkManager says of it: its
/// flags, and those of WPA and RSN together. "Enhanced open" (OWE) hides what
/// is said, but lets everyone in.
pub fn open(flags: u32, security: u32) -> bool {
    const PRIVACY: u32 = 0x1;
    // PSK, 802.1X, SAE, Suite B.
    const KEYS: u32 = 0x100 | 0x200 | 0x400 | 0x2000;
    let wep = flags & PRIVACY != 0 && security == 0;
    security & KEYS == 0 && !wep
}

/// Characters that would let a name lie about itself: control characters, and
/// those that turn the writing around (`gpj.exe` shown as `exe.jpg`).
fn lies(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Words from another device, safe to show on one line.
pub fn shown(text: &str, most: usize) -> String {
    let clean: String = text.chars().map(|c| if lies(c) { ' ' } else { c }).collect();
    let clean = clean.trim();
    match clean.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &clean[..end]),
        None => clean.to_string(),
    }
}

/// Room is left for ` (12)` and `.part` below the 255 bytes a name may have.
const NAME_BYTES: usize = 230;
const DEPTH: usize = 16;

/// Where a sent file goes below the folder: one or more plain names, never a
/// way out of it.
pub fn path_of(name: &str) -> Vec<String> {
    let mut parts: Vec<String> = name.split(['/', '\\']).filter_map(plain).collect();
    if parts.is_empty() {
        parts.push("File".into());
    }
    // Too deep: the file itself matters, not all its folders.
    if parts.len() > DEPTH {
        parts.drain(1..parts.len() - (DEPTH - 1));
    }
    parts
}

fn plain(part: &str) -> Option<String> {
    let clean: String = part.chars().filter(|c| !lies(*c)).collect();
    // No hidden files: the user should see what came. `.` and `..` go too.
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        return None;
    }
    if clean.len() <= NAME_BYTES {
        return Some(clean.into());
    }
    // Cut before the ending, which says what it is.
    let (stem, end) = split(clean);
    let end = if end.len() > 20 { "" } else { end };
    let mut at = NAME_BYTES - end.len();
    while !stem.is_char_boundary(at.min(stem.len())) {
        at -= 1;
    }
    Some(format!("{}{end}", &stem[..at.min(stem.len())]))
}

fn split(name: &str) -> (&str, &str) {
    match name.rfind('.').filter(|&at| at > 0) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    }
}

/// `photo.jpg`, `photo (2).jpg`, …
pub fn numbered(name: &str, n: usize) -> String {
    let (stem, end) = split(name);
    if n < 2 { name.into() } else { format!("{stem} ({n}){end}") }
}

const NAGS: usize = 3;
const NAG_WINDOW: Duration = Duration::from_secs(10 * 60);
pub const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Keeps one device from asking again and again.
#[derive(Default)]
pub struct Nags {
    refused: HashMap<String, Vec<Instant>>,
    muted: HashMap<String, Instant>,
}

impl Nags {
    /// The user said no, or did not answer.
    pub fn refused(&mut self, who: &str, now: Instant) {
        self.refused.retain(|_, at| at.iter().any(|&at| now - at < NAG_WINDOW));
        let times = self.refused.entry(who.into()).or_default();
        times.retain(|&at| now - at < NAG_WINDOW);
        times.push(now);
        if times.len() >= NAGS {
            self.mute(who, now + NAG_WINDOW);
        }
    }

    pub fn mute(&mut self, who: &str, until: Instant) {
        self.muted.insert(who.into(), until);
    }

    pub fn forget(&mut self, who: &str) {
        self.refused.remove(who);
        self.muted.remove(who);
    }

    pub fn muted(&mut self, who: &str, now: Instant) -> bool {
        self.muted.retain(|_, until| *until > now);
        self.muted.contains_key(who)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 9));

    #[test]
    fn only_a_trusted_device_comes_in_unasked() {
        use Verdict::*;
        assert_eq!(judge(Receive::Everyone, false, false, HOME), Ask);
        assert_eq!(judge(Receive::Everyone, true, false, HOME), Take);
        assert_eq!(judge(Receive::Everyone, false, true, HOME), Refuse);
        assert_eq!(judge(Receive::Trusted, false, false, HOME), Refuse);
        assert_eq!(judge(Receive::Trusted, true, false, HOME), Take);
        assert_eq!(judge(Receive::Off, true, false, HOME), Refuse);
        assert_eq!(judge(Receive::Everyone, true, false, "8.8.8.8".parse().unwrap()), Refuse);
        assert_eq!(
            judge(Receive::Everyone, true, false, "::ffff:8.8.8.8".parse().unwrap()),
            Refuse
        );
    }

    #[test]
    fn a_wifi_without_a_password_is_open() {
        assert!(open(0, 0));
        assert!(open(1, 0x800 | 0x88), "enhanced open");
        assert!(!open(1, 0), "WEP");
        assert!(!open(1, 0x188) && !open(1, 0x488) && !open(1, 0x288));
        assert!(!open(1, 0x800 | 0x400), "a password as well");
    }

    #[test]
    fn a_name_never_leads_out_of_the_folder() {
        assert_eq!(path_of("../../etc/passwd"), ["etc", "passwd"]);
        assert_eq!(path_of("/etc/passwd"), ["etc", "passwd"]);
        assert_eq!(path_of("..\\..\\win.ini"), ["win.ini"]);
        assert_eq!(path_of(".bashrc"), ["bashrc"]);
        assert_eq!(path_of("..."), ["File"]);
        assert_eq!(path_of(""), ["File"]);
        assert_eq!(path_of("a\0b\n.txt"), ["ab.txt"]);
        assert_eq!(path_of("trip/day 1/a.jpg"), ["trip", "day 1", "a.jpg"]);
        assert_eq!(path_of("photo\u{202e}gpj.exe"), ["photogpj.exe"]);
        let deep = path_of(&"d/".repeat(500));
        assert_eq!(deep.len(), DEPTH);
    }

    #[test]
    fn a_long_name_keeps_its_ending() {
        let name = &path_of(&format!("{}.jpg", "é".repeat(400)))[0];
        assert!(name.len() <= NAME_BYTES && name.ends_with("é.jpg"), "{name}");
        assert!(path_of(&format!("a.{}", "é".repeat(400)))[0].len() <= NAME_BYTES);
    }

    #[test]
    fn a_taken_name_is_numbered() {
        assert_eq!(numbered("photo.jpg", 1), "photo.jpg");
        assert_eq!(numbered("photo.jpg", 2), "photo (2).jpg");
        assert_eq!(numbered("Makefile", 3), "Makefile (3)");
    }

    #[test]
    fn who_asks_too_often_is_muted_for_a_while() {
        let (mut nags, now) = (Nags::default(), Instant::now());
        nags.refused("a", now);
        nags.refused("a", now);
        assert!(!nags.muted("a", now));
        nags.refused("a", now);
        assert!(nags.muted("a", now) && !nags.muted("b", now));
        assert!(!nags.muted("a", now + NAG_WINDOW));
    }

    #[test]
    fn what_is_shown_is_one_short_line() {
        assert_eq!(shown("My\nPhone\u{202e}", 40), "My Phone");
        assert_eq!(shown("abcdef", 3), "abc…");
    }
}
