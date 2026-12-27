//! What strangers may do, as plain functions: who is asked about, what a file
//! may be called, and how often one device may ask.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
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

pub fn judge(receive: Receive, trusted: bool, muted: bool, near: bool) -> Verdict {
    match receive {
        Receive::Off => Verdict::Refuse,
        _ if !near => Verdict::Refuse,
        _ if trusted => Verdict::Take,
        Receive::Trusted => Verdict::Refuse,
        Receive::Everyone if muted => Verdict::Refuse,
        Receive::Everyone => Verdict::Ask,
    }
}

/// Not from the internet. An IPv6 address of the same network begins like one
/// of this computer's `own`.
pub fn near(ip: IpAddr, own: &[Ipv6Addr]) -> bool {
    let begins = |ip: &Ipv6Addr| ip.to_bits() >> 64;
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unicast_link_local()
                || ip.is_unique_local()
                || own.iter().any(|own| begins(own) == begins(&ip))
        }
    }
}

/// The addresses in `/proc/net/if_inet6`.
pub fn own_v6(text: &str) -> Vec<Ipv6Addr> {
    let address = |line: &str| u128::from_str_radix(line.split_whitespace().next()?, 16).ok();
    text.lines().filter_map(address).map(Ipv6Addr::from_bits).collect()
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
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{61c}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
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

/// A file's name: cut in the middle, as its ending says what it is.
pub fn shown_name(name: &str, most: usize) -> String {
    let clean = shown(name, usize::MAX);
    let count = clean.chars().count();
    if count <= most {
        return clean;
    }
    let end = most / 3;
    let start: String = clean.chars().take(most - end).collect();
    let end: String = clean.chars().skip(count - end).collect();
    format!("{start}…{end}")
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
/// So many from anyone, and only trusted devices are heard for a while: a new
/// name, certificate and address cost a stranger nothing.
const NAGS_IN_ALL: usize = 6;
const ANYONE: &str = "";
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
    pub fn refused(&mut self, who: &[String], now: Instant) {
        self.refused.retain(|_, at| at.iter().any(|&at| now - at < NAG_WINDOW));
        for who in who.iter().map(String::as_str).chain([ANYONE]) {
            let times = self.refused.entry(who.into()).or_default();
            times.retain(|&at| now - at < NAG_WINDOW);
            times.push(now);
            if times.len() >= if who == ANYONE { NAGS_IN_ALL } else { NAGS } {
                self.muted.insert(who.into(), now + NAG_WINDOW);
            }
        }
    }

    pub fn mute(&mut self, who: &[String], until: Instant) {
        self.muted.extend(who.iter().map(|who| (who.clone(), until)));
    }

    pub fn forget(&mut self, who: &[String]) {
        for who in who.iter().map(String::as_str).chain([ANYONE]) {
            self.refused.remove(who);
            self.muted.remove(who);
        }
    }

    pub fn muted(&mut self, who: &[String], now: Instant) -> bool {
        self.muted.retain(|_, until| *until > now);
        self.muted.contains_key(ANYONE) || who.iter().any(|who| self.muted.contains_key(who))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_trusted_device_comes_in_unasked() {
        use Verdict::*;
        assert_eq!(judge(Receive::Everyone, false, false, true), Ask);
        assert_eq!(judge(Receive::Everyone, true, false, true), Take);
        assert_eq!(judge(Receive::Everyone, false, true, true), Refuse);
        assert_eq!(judge(Receive::Trusted, false, false, true), Refuse);
        assert_eq!(judge(Receive::Trusted, true, false, true), Take);
        assert_eq!(judge(Receive::Off, true, false, true), Refuse);
        assert_eq!(judge(Receive::Everyone, true, false, false), Refuse);
    }

    #[test]
    fn the_internet_is_not_near() {
        let list = "20010db8000100020000000000000009 02 40 00 80 wlan0\n\
                    fe800000000000000000000000000001 02 40 20 80 wlan0\n";
        let own = own_v6(list);
        assert_eq!(own.len(), 2);
        let near = |ip: &str| near(ip.parse().unwrap(), &own);
        assert!(near("192.168.1.9") && near("fe80::9") && near("fd00::1") && near("127.0.0.1"));
        assert!(near("2001:db8:1:2::77"), "the same network");
        assert!(!near("2001:db8:1:3::77") && !near("8.8.8.8") && !near("::ffff:8.8.8.8"));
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
        let who = |name: &str| [name.to_string()];
        nags.refused(&who("a"), now);
        nags.refused(&who("a"), now);
        assert!(!nags.muted(&who("a"), now));
        nags.refused(&who("a"), now);
        assert!(nags.muted(&who("a"), now) && !nags.muted(&who("b"), now));
        assert!(!nags.muted(&who("a"), now + NAG_WINDOW));
        // Each under a new name.
        ["c", "d", "e"].iter().for_each(|name| nags.refused(&who(name), now));
        assert!(nags.muted(&who("f"), now), "enough from anyone");
        nags.forget(&who("f"));
        assert!(!nags.muted(&who("f"), now), "the user let one in");
    }

    #[test]
    fn what_is_shown_is_one_short_line() {
        assert_eq!(shown("My\nPhone\u{202e}", 40), "My Phone");
        assert_eq!(shown("abcdef", 3), "abc…");
        assert_eq!(shown("a\u{2028}b\u{61c}c", 9), "a b c");
        assert_eq!(
            shown_name(&format!("holiday.jpg{}.desktop", " ".repeat(99)), 24),
            "holiday.jpg     ….desktop"
        );
    }
}
