//! Pictures of files and folders, drawn by Jelly as SVG: a glass folder with
//! what it holds looking out of it, and a shape of its own for each kind of
//! file, so a song, a film and a package are told apart before their names
//! are read. Words and data only, nothing of GPUI: `ui::art` shows them.
//!
//! All are on a 128 square and stand on the same ground line (112). Below
//! [`SMALL`] pixels a picture keeps its outline and one bold glyph: fine
//! lines there would be grey mist.

use std::fmt::Write;

/// Below this many pixels, the bold drawing.
pub const SMALL: f32 = 36.0;

/// A colour, as the palette has them.
pub type Rgb = [u8; 3];

/// A `data:` address for the bytes of a PNG, JPEG or WebP; `None` for
/// anything else.
pub fn data(bytes: &[u8]) -> Option<String> {
    let kind = match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, ..] => "jpeg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => return None,
    };
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = format!("data:image/{kind};base64,");
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - three.len()));
        for at in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * at) & 63) as usize] as char;
            out.push(if at <= three.len() { letter } else { '=' });
        }
    }
    Some(out)
}

/// What a picture is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Lines of words.
    Text,
    /// Words with a heading and a picture.
    Document,
    Sheet,
    Slides,
    Pdf,
    Book,
    Code,
    Picture,
    Film,
    Music,
    Archive,
    /// An installer or a program: something that unpacks into an app.
    Package,
    Disc,
    Font,
    Key,
    /// Nothing known about it.
    Unknown,
}

impl Kind {
    pub const ALL: [Kind; 16] = [
        Kind::Text,
        Kind::Document,
        Kind::Sheet,
        Kind::Slides,
        Kind::Pdf,
        Kind::Book,
        Kind::Code,
        Kind::Picture,
        Kind::Film,
        Kind::Music,
        Kind::Archive,
        Kind::Package,
        Kind::Disc,
        Kind::Font,
        Kind::Key,
        Kind::Unknown,
    ];

    /// Where a picture has room for its ending's letters (`.pdf`), as a
    /// part of its size: the middle of the line, from the top left. None
    /// where the shape says enough.
    pub fn words_at(self) -> Option<[f32; 2]> {
        match self {
            Kind::Pdf | Kind::Unknown => Some([0.5, 0.735]),
            _ => None,
        }
    }
}

/// What looks out of a folder: a colour for a file, a page of text by where
/// its lines begin and how long they are (parts of its width), or a picture
/// (a PNG or JPEG as a `data:` address).
#[derive(Clone, Debug, PartialEq)]
pub enum Peek {
    Sheet(Rgb),
    Page(Rgb, Vec<[f32; 2]>),
    Picture(String, Rgb),
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Part way from `a` to `b`.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

const WHITE: Rgb = [255, 255, 255];
const NIGHT: Rgb = [18, 20, 28];

fn light(c: Rgb, by: f32) -> String {
    hex(mix(c, WHITE, by))
}

fn deep(c: Rgb, by: f32) -> String {
    hex(mix(c, NIGHT, by))
}

fn svg(defs: &str, body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="128" height="128" viewBox="0 0 128 128"><defs>{defs}</defs>{body}</svg>"#
    )
}

/// A fill from `top` to `bottom`.
fn fade(id: &str, top: &str, bottom: &str) -> String {
    format!(
        r#"<linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>"#
    )
}

/// The edge of glass: bright on top, nearly gone below.
const RIM: &str = r##"<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".85"/><stop offset=".5" stop-color="#fff" stop-opacity=".28"/><stop offset="1" stop-color="#fff" stop-opacity=".45"/></linearGradient>"##;

/// The shade under a picture, soft without a filter: two flat ovals.
const GROUND: &str = r##"<ellipse cx="64" cy="113" rx="46" ry="3.6" fill="#000" opacity=".10"/><ellipse cx="64" cy="112.5" rx="40" ry="2.2" fill="#000" opacity=".12"/>"##;

/// The folder's two leaves. The back stands up at the right, the front at
/// the left, so what is inside is seen between them.
const BACK: &str = "M8 34a10 10 0 0 1 10-10h38c5 0 8-1.500 11.500-5l3-3c3.500-3.500 6.500-5 11.500-5h28a10 10 0 0 1 10 10v73a10 10 0 0 1-10 10h-92a10 10 0 0 1-10-10z";
const FRONT: &str = "M5 64a10 10 0 0 1 10-10h37c5 0 8.500 1.800 12 5l3 2.800c3.500 3.200 7 5.200 12 5.200h34a10 10 0 0 1 10 10v25a10 10 0 0 1-10 10h-98a10 10 0 0 1-10-10z";

/// Where the up to three things in a folder stand, the nearest last: from the
/// left, from the top, and how wide.
const STACK: [[f32; 3]; 3] = [[11.0, 26.0, 96.0], [16.0, 34.0, 99.0], [11.0, 42.5, 107.0]];
/// They reach down behind the front leaf, nearly to its foot.
const FOOT: f32 = 105.0;

/// One thing in a folder, as it stands there.
fn standing(defs: &mut String, at: usize, peek: &Peek) -> String {
    let [x, y, w] = STACK[at];
    let h = FOOT - y;
    let edge = format!(
        r##"<rect x="{}" y="{}" width="{}" height="{}" rx="7.400" fill="none" stroke="#fff" stroke-width="1.200" opacity=".6"/>"##,
        x + 0.6,
        y + 0.6,
        w - 1.2,
        h - 1.2
    );
    let card = |fill: &str| {
        format!(r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{fill}"/>"##)
    };
    match peek {
        Peek::Sheet(c) => {
            *defs += &fade(&format!("s{at}"), &light(*c, 0.55), &light(*c, 0.12));
            card(&format!("url(#s{at})")) + &edge
        }
        Peek::Page(c, lines) => {
            *defs += &fade(&format!("s{at}"), "#ffffff", &light(*c, 0.62));
            let mut page = card(&format!("url(#s{at})"));
            let (left, room) = (x + 8.0, w - 16.0);
            for (row, [from, long]) in lines.iter().enumerate().filter(|(_, l)| l[1] > 0.0) {
                let _ = write!(
                    page,
                    r##"<rect x="{}" y="{}" width="{}" height="2.200" rx="1.100" fill="{}"/>"##,
                    left + room * from,
                    y + 5.0 + 4.6 * row as f32,
                    (room * long).max(2.6),
                    if row == 0 { hex(*c) } else { light(*c, 0.35) }
                );
            }
            page + &edge
        }
        Peek::Picture(data, c) => {
            let _ = write!(
                defs,
                r#"<clipPath id="p{at}"><rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8"/></clipPath>"#
            );
            format!(
                r##"<g clip-path="url(#p{at})">{}<image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="xMidYMid slice" xlink:href="{data}"/></g>{edge}"##,
                card(&hex(*c))
            )
        }
    }
}

/// A folder of glass in its colour, with up to three things standing in it,
/// the nearest last: sharp above its front leaf, out of focus through it.
/// Empty, nothing does: seen before it is opened.
pub fn folder(colour: Rgb, inside: &[Peek], small: bool) -> String {
    leaves(colour, inside, small, 0.22)
}

/// [`folder`], with `tint` of its colour over what is seen through the front.
fn leaves(colour: Rgb, inside: &[Peek], small: bool, tint: f32) -> String {
    let mut defs = String::from(RIM);
    defs += &fade("back", &light(colour, 0.10), &deep(colour, 0.30));
    defs += &fade("front", &light(colour, 0.34), &hex(colour));
    let mut body = String::from(GROUND);
    if small {
        // Too small for glass: two leaves, and that there is something.
        let _ = write!(
            body,
            r##"<path d="{BACK}" fill="url(#back)"/><path d="{BACK}" fill="none" stroke="url(#rim)" stroke-width="3" opacity=".7"/>"##
        );
        if let Some(peek) = inside.last() {
            body += &standing(&mut defs, 2, peek);
        }
        let _ = write!(
            body,
            r##"<path d="{FRONT}" fill="url(#front)"/><path d="{FRONT}" fill="none" stroke="url(#rim)" stroke-width="3.400"/>"##
        );
        return svg(&defs, &body);
    }
    let peeks = &inside[inside.len().saturating_sub(3)..];
    let stack: String = (peeks.iter().enumerate())
        .map(|(at, peek)| standing(&mut defs, at + 3 - peeks.len(), peek))
        .collect();
    // Each leaf is seen once: the back one ends where the front begins.
    let _ = write!(
        defs,
        r##"<clipPath id="over"><path clip-rule="evenodd" d="M0 0h128v128h-128z{FRONT}"/></clipPath>"##
    );
    let _ = write!(
        body,
        r##"<g clip-path="url(#over)"><path d="{BACK}" fill="url(#back)" opacity=".62"/><path d="{BACK}" fill="none" stroke="#fff" stroke-opacity=".72" stroke-width="1.800"/>{stack}</g>"##
    );
    if stack.is_empty() {
        let _ = write!(body, r##"<path d="{FRONT}" fill="url(#front)" opacity=".86"/>"##);
    } else {
        // Only what is above the front leaf is sharp; through it the same
        // things are out of focus, over a little of the folder's colour.
        let _ = write!(
            defs,
            r##"<clipPath id="leaf"><path d="{FRONT}"/></clipPath><filter id="frost" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="4.200"/></filter><linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".34"/><stop offset=".45" stop-color="#fff" stop-opacity=".06"/><stop offset="1" stop-color="#fff" stop-opacity=".12"/></linearGradient>"##
        );
        let _ = write!(
            body,
            r##"<g clip-path="url(#leaf)"><path d="{FRONT}" fill="url(#front)" opacity=".80"/><g filter="url(#frost)" opacity=".90">{stack}</g><path d="{FRONT}" fill="url(#front)" opacity="{tint}"/><path d="{FRONT}" fill="url(#sheen)"/></g>"##
        );
    }
    let _ = write!(
        body,
        r##"<path d="{FRONT}" fill="none" stroke="#fff" stroke-opacity=".88" stroke-width="2"/>"##
    );
    svg(&defs, &body)
}

/// A sheet of paper with its corner turned, and its outline.
const PAGE: &str = "M22 24a10 10 0 0 1 10-10h42l32 32v56a10 10 0 0 1-10 10h-64a10 10 0 0 1-10-10z";
const FOLD: &str = "M74 14l32 32h-22a10 10 0 0 1-10-10z";

fn page(defs: &mut String, colour: Rgb, inner: &str) -> String {
    *defs += &fade("paper", "#ffffff", &light(colour, 0.80));
    *defs += &fade("fold", &light(colour, 0.30), &hex(colour));
    format!(
        r##"{GROUND}<path d="{PAGE}" fill="url(#paper)"/><path d="{PAGE}" fill="none" stroke="{}" stroke-opacity=".28" stroke-width="1"/>{inner}<path d="M74 14v22a10 10 0 0 0 10 10h22l-4 5h-20a13 13 0 0 1-13-13v-24z" fill="#0b0d14" opacity=".07"/><path d="{FOLD}" fill="url(#fold)"/><path d="M74.800 16v20a9.200 9.200 0 0 0 9.200 9.200h20" fill="none" stroke="#fff" stroke-opacity=".6" stroke-width="1.200"/>"##,
        deep(colour, 0.35)
    )
}

/// Lines of words: `[x, y, width]` each.
fn lines(of: &[[f32; 3]], tall: f32, fill: &str, opacity: f32) -> String {
    of.iter().fold(String::new(), |mut all, [x, y, w]| {
        let _ = write!(all, r#"<rect x="{x}" y="{y}" width="{w}" height="{tall}" rx="{}" fill="{fill}" opacity="{opacity}"/>"#, tall / 2.0);
        all
    })
}

/// A file of a kind, in its colour.
pub fn file(kind: Kind, colour: Rgb, small: bool) -> String {
    let mut defs = String::from(RIM);
    let (c, dark, pale) = (hex(colour), deep(colour, 0.30), light(colour, 0.55));
    let body = match kind {
        Kind::Text => {
            let inner = match small {
                true => lines(
                    &[[36.0, 58.0, 56.0], [36.0, 74.0, 56.0], [36.0, 90.0, 34.0]],
                    8.0,
                    &c,
                    1.0,
                ),
                false => {
                    lines(&[[36.0, 36.0, 26.0], [36.0, 47.0, 30.0]], 4.5, &c, 0.55)
                        + &lines(
                            &[
                                [36.0, 60.0, 56.0],
                                [36.0, 71.0, 56.0],
                                [36.0, 82.0, 56.0],
                                [36.0, 93.0, 32.0],
                            ],
                            4.5,
                            &c,
                            0.55,
                        )
                }
            };
            page(&mut defs, colour, &inner)
        }
        Kind::Document => {
            let inner = match small {
                true => {
                    format!(r##"<rect x="36" y="54" width="56" height="22" rx="5" fill="{c}"/>"##)
                        + &lines(&[[36.0, 86.0, 56.0]], 8.0, &c, 0.6)
                }
                false => {
                    lines(&[[36.0, 32.0, 28.0]], 7.0, &c, 1.0)
                        + &lines(&[[36.0, 46.0, 30.0]], 4.5, &c, 0.45)
                        + &format!(
                            r##"<rect x="36" y="57" width="26" height="22" rx="4" fill="{c}" opacity=".9"/><path d="M36 74l7-7 6 6 4-4 9 8v-2a4 4 0 0 1-4 4h-18a4 4 0 0 1-4-4z" fill="#fff" opacity=".75"/><circle cx="55" cy="63.500" r="2.300" fill="#fff" opacity=".9"/>"##
                        )
                        + &lines(
                            &[
                                [68.0, 58.0, 24.0],
                                [68.0, 67.0, 24.0],
                                [68.0, 76.0, 16.0],
                                [36.0, 87.0, 56.0],
                                [36.0, 97.0, 38.0],
                            ],
                            4.5,
                            &c,
                            0.45,
                        )
                }
            };
            page(&mut defs, colour, &inner)
        }
        Kind::Sheet => {
            let inner = match small {
                true => format!(
                    r##"<rect x="36" y="54" width="56" height="44" rx="6" fill="{c}"/><path d="M36 76h56M64 54v44" stroke="#fff" stroke-width="5"/>"##
                ),
                false => format!(
                    r##"<rect x="35" y="54" width="58" height="46" rx="6" fill="#fff" stroke="{c}" stroke-width="2"/><path d="M35 60a6 6 0 0 1 6-6h46a6 6 0 0 1 6 6v5.500h-58z" fill="{c}"/><path d="M35 77h58M35 88.500h58M54.500 65v35M74 65v35" stroke="{c}" stroke-opacity=".45" stroke-width="1.600"/><rect x="55.500" y="78" width="17.700" height="9.700" fill="{c}" opacity=".35"/>{}"##,
                    lines(&[[36.0, 32.0, 28.0], [36.0, 43.0, 18.0]], 4.5, &c, 0.5)
                ),
            };
            page(&mut defs, colour, &inner)
        }
        Kind::Slides => {
            defs += &fade("face", &light(colour, 0.25), &c);
            // A slide on its stand: wide, unlike a page.
            let detail = match small {
                true => format!(
                    r##"<rect x="30" y="66" width="14" height="22" rx="4" fill="#fff"/><rect x="52" y="54" width="14" height="34" rx="4" fill="#fff"/><rect x="74" y="42" width="14" height="46" rx="4" fill="#fff"/>"##
                ),
                false => format!(
                    r##"{}<path d="M28 88h72" stroke="#fff" stroke-opacity=".5" stroke-width="2" stroke-linecap="round"/><rect x="34" y="70" width="11" height="16" rx="3" fill="#fff" opacity=".7"/><rect x="50" y="62" width="11" height="24" rx="3" fill="#fff" opacity=".85"/><rect x="66" y="52" width="11" height="34" rx="3" fill="#fff"/><circle cx="92" cy="46" r="9" fill="#fff" opacity=".3"/><path d="M92 46v-9a9 9 0 0 1 9 9z" fill="#fff"/>"##,
                    lines(&[[28.0, 37.0, 34.0]], 6.0, "#fff", 0.95)
                ),
            };
            format!(
                r##"{GROUND}<path d="M64 96v8M44 111l8-15M84 111l-8-15" stroke="{dark}" stroke-width="5" stroke-linecap="round"/><rect x="12" y="24" width="104" height="74" rx="11" fill="url(#face)"/><rect x="12.900" y="24.900" width="102.200" height="72.200" rx="10.100" fill="none" stroke="url(#rim)" stroke-width="1.800"/>{detail}"##
            )
        }
        Kind::Pdf => {
            let inner = match small {
                true => format!(r##"<rect x="22" y="66" width="84" height="30" fill="{c}"/>"##),
                false => {
                    lines(
                        &[[36.0, 34.0, 26.0], [36.0, 45.0, 30.0], [36.0, 60.0, 56.0]],
                        4.5,
                        &c,
                        0.4,
                    ) + &format!(
                        r##"<rect x="16" y="78" width="96" height="32" rx="8" fill="{c}"/><rect x="16.700" y="78.700" width="94.600" height="30.600" rx="7.300" fill="none" stroke="#fff" stroke-opacity=".4" stroke-width="1.400"/>"##
                    )
                }
            };
            page(&mut defs, colour, &inner)
        }
        Kind::Book => {
            defs += &fade("face", &light(colour, 0.22), &c);
            let title = if small {
                lines(&[[50.0, 40.0, 38.0]], 9.0, "#fff", 0.95)
            } else {
                lines(&[[50.0, 36.0, 40.0], [50.0, 47.0, 26.0]], 5.5, "#fff", 0.92)
            };
            format!(
                r##"{GROUND}<path d="M22 26a12 12 0 0 1 12-12h64a8 8 0 0 1 8 8v82a8 8 0 0 1-8 8h-64a12 12 0 0 1-12-12z" fill="{dark}"/><path d="M27 98a7 7 0 0 1 7-7h70v14h-70a7 7 0 0 1-7-7z" fill="#fff"/><path d="M36 95.500h66M36 100h66" stroke="{dark}" stroke-opacity=".25" stroke-width="1.300"/><path d="M22 26a12 12 0 0 1 12-12h64a8 8 0 0 1 8 8v69h-72a12 12 0 0 0-12 9z" fill="url(#face)"/><path d="M37 14v77" stroke="#0b0d14" stroke-opacity=".18" stroke-width="2.400"/><path d="M40 14.900h58a7.100 7.100 0 0 1 7.100 7.100v68" fill="none" stroke="#fff" stroke-opacity=".45" stroke-width="1.600"/>{title}<path d="M84 62h12v29l-6-5-6 5z" fill="#fff" opacity=".9"/>"##
            )
        }
        Kind::Code => {
            defs += &fade("face", "#343a47", "#1f232c");
            let glyph = match small {
                true => format!(
                    r##"<path d="M50 52l-18 18 18 18M78 52l18 18-18 18" fill="none" stroke="{c}" stroke-width="10" stroke-linecap="round" stroke-linejoin="round"/>"##
                ),
                false => {
                    lines(
                        &[[26.0, 52.0, 20.0], [40.0, 74.0, 16.0], [26.0, 96.0, 12.0]],
                        5.0,
                        &c,
                        1.0,
                    ) + &lines(
                        &[[50.0, 52.0, 34.0], [34.0, 63.0, 24.0], [60.0, 74.0, 32.0]],
                        5.0,
                        "#fff",
                        0.42,
                    ) + &lines(&[[62.0, 63.0, 18.0], [34.0, 85.0, 34.0]], 5.0, &pale, 0.85)
                }
            };
            format!(
                r##"{GROUND}<rect x="12" y="20" width="104" height="92" rx="13" fill="url(#face)"/><path d="M12 33a13 13 0 0 1 13-13h78a13 13 0 0 1 13 13v7h-104z" fill="#fff" opacity=".09"/><rect x="12.900" y="20.900" width="102.200" height="90.200" rx="12.100" fill="none" stroke="url(#rim)" stroke-width="1.600" opacity=".55"/>{}{glyph}"##,
                if small {
                    String::new()
                } else {
                    format!(
                        r##"<circle cx="25" cy="30" r="3" fill="{c}"/><circle cx="35" cy="30" r="3" fill="#fff" opacity=".35"/><circle cx="45" cy="30" r="3" fill="#fff" opacity=".35"/>"##
                    )
                }
            )
        }
        Kind::Picture => {
            defs += &fade("sky", &light(colour, 0.62), &light(colour, 0.20));
            defs += r#"<clipPath id="view"><rect x="19" y="29" width="90" height="74" rx="6"/></clipPath>"#;
            format!(
                r##"{GROUND}<rect x="12" y="22" width="104" height="90" rx="12" fill="#fff"/><g clip-path="url(#view)"><rect x="19" y="29" width="90" height="74" fill="url(#sky)"/><circle cx="86" cy="50" r="{}" fill="#fff" opacity=".95"/><path d="M8 103l32-38a6 6 0 0 1 9 0l34 38z" fill="{c}"/><path d="M54 103l22-24a6 6 0 0 1 9 0l28 26z" fill="{dark}"/></g><rect x="12.500" y="22.500" width="103" height="89" rx="11.500" fill="none" stroke="#0b0d14" stroke-opacity=".12"/>"##,
                if small { 11 } else { 8 }
            )
        }
        Kind::Film => {
            defs += &fade("face", &light(colour, 0.22), &deep(colour, 0.12));
            // Notches down both edges, as film has.
            let holes = if small {
                String::new()
            } else {
                (0..5).fold(String::new(), |mut all, at| {
                    let y = 32.0 + 15.4 * at as f32;
                    for x in [18.0, 101.0] {
                        let _ = write!(all, r##"<rect x="{x}" y="{y}" width="9" height="8" rx="2.600" fill="#0b0d14" opacity=".42"/>"##);
                    }
                    all
                })
            };
            let r = if small { 0.0 } else { 21.0 };
            format!(
                r##"{GROUND}<rect x="12" y="24" width="104" height="88" rx="12" fill="url(#face)"/>{holes}<circle cx="64" cy="68" r="{r}" fill="#fff" opacity=".22"/><circle cx="64" cy="68" r="{r}" fill="none" stroke="#fff" stroke-opacity=".5" stroke-width="1.400"/><path d="{}" fill="#fff" stroke="#fff" stroke-width="4" stroke-linejoin="round"/><rect x="12.900" y="24.900" width="102.200" height="86.200" rx="11.100" fill="none" stroke="url(#rim)" stroke-width="1.800"/>"##,
                if small { "M50 46v44l36-22z" } else { "M58.500 59v18l15-9z" }
            )
        }
        Kind::Music => {
            defs += &fade("face", &light(colour, 0.25), &c);
            defs += &fade("disc", "#667085", "#343b49");
            let disc = if small {
                String::new()
            } else {
                format!(
                    r##"<circle cx="80" cy="67" r="37" fill="url(#disc)"/><circle cx="80" cy="67" r="30" fill="none" stroke="#fff" stroke-opacity=".12"/><circle cx="80" cy="67" r="24" fill="none" stroke="#fff" stroke-opacity=".10"/><circle cx="80" cy="67" r="36.300" fill="none" stroke="#fff" stroke-opacity=".35" stroke-width="1.300"/>"##
                )
            };
            let (x, w) = if small { (16, 96) } else { (10, 84) };
            let note = if small { "translate(64 68) scale(1.450)" } else { "translate(52 69)" };
            format!(
                r##"{GROUND}{disc}<rect x="{x}" y="{}" width="{w}" height="{}" rx="12" fill="url(#face)"/><rect x="{}" y="{}" width="{}" height="{}" rx="11.100" fill="none" stroke="url(#rim)" stroke-width="1.800"/><g transform="{note}"><path d="M-9 -22l27 -6v34" fill="none" stroke="#fff" stroke-width="6" stroke-linejoin="round" stroke-linecap="round"/><path d="M-9 -22v36" stroke="#fff" stroke-width="6" stroke-linecap="round"/><circle cx="-16" cy="15" r="10" fill="#fff"/><circle cx="11" cy="8" r="10" fill="#fff"/></g>"##,
                if small { 18 } else { 26 },
                if small { 94 } else { 86 },
                x as f32 + 0.9,
                if small { 18.9 } else { 26.9 },
                w as f32 - 1.8,
                if small { 92.2 } else { 84.2 },
            )
        }
        Kind::Archive => {
            defs += &fade("face", &light(colour, 0.30), &c);
            // A bound bundle, its zip half down.
            let teeth = if small {
                r##"<path d="M64 20v40" stroke="#fff" stroke-width="10" stroke-dasharray="7 5"/>"##
                    .to_string()
            } else {
                (0..7).fold(String::new(), |mut all, at| {
                    let (x, y) = (if at % 2 == 0 { 57.5 } else { 64.5 }, 21.0 + 6.0 * at as f32);
                    let _ = write!(all, r##"<rect x="{x}" y="{y}" width="6" height="4" rx="1.400" fill="#fff" opacity=".95"/>"##);
                    all
                })
            };
            format!(
                r##"{GROUND}<rect x="18" y="16" width="92" height="96" rx="14" fill="url(#face)"/><rect x="53" y="16" width="22" height="96" fill="#0b0d14" opacity=".14"/>{teeth}<rect x="54" y="62" width="20" height="28" rx="7" fill="#fff"/><rect x="60" y="74" width="8" height="10" rx="3" fill="{dark}"/><rect x="18.900" y="16.900" width="90.200" height="94.200" rx="13.100" fill="none" stroke="url(#rim)" stroke-width="1.800"/>"##
            )
        }
        Kind::Package => {
            defs += &fade("top", &light(colour, 0.62), &light(colour, 0.40));
            defs += &fade("left", &light(colour, 0.22), &c);
            defs += &fade("right", &c, &deep(colour, 0.28));
            // A box seen from its corner, taped shut.
            let tape = if small {
                String::new()
            } else {
                r##"<path d="M41 27l47 24v15l-10 5v-15l-47-24z" fill="#fff" opacity=".55"/><path d="M24 80l14 7M24 88l9 4.500" stroke="#fff" stroke-opacity=".7" stroke-width="3" stroke-linecap="round"/>"##.to_string()
            };
            format!(
                r##"{GROUND}<path d="M64 60l48-24v48a7 7 0 0 1-4 6.300l-41 20.500a7 7 0 0 1-3 .7z" fill="url(#right)"/><path d="M64 60l-48-24v48a7 7 0 0 0 4 6.300l41 20.500a7 7 0 0 0 3 .7z" fill="url(#left)"/><path d="M16.500 35.500l44-21.500a8 8 0 0 1 7 0l44 21.500a.6.6 0 0 1 0 1l-47.500 23.700-47.500-23.700a.6.6 0 0 1 0-1z" fill="url(#top)"/>{tape}<path d="M64 60v50" stroke="#fff" stroke-opacity=".5" stroke-width="{}"/><path d="M17 36.500l47 23.500 47-23.500" fill="none" stroke="#fff" stroke-opacity=".75" stroke-width="{}" stroke-linejoin="round"/>"##,
                if small { 5 } else { 1 },
                if small { 6.0 } else { 1.6 }
            )
        }
        Kind::Disc => {
            defs += &format!(
                r##"<linearGradient id="face" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{}"/><stop offset=".45" stop-color="{}"/><stop offset=".55" stop-color="#ffffff"/><stop offset="1" stop-color="{c}"/></linearGradient>"##,
                light(colour, 0.75),
                light(colour, 0.35)
            );
            format!(
                r##"{GROUND}<circle cx="64" cy="63" r="49" fill="url(#face)"/><circle cx="64" cy="63" r="48.100" fill="none" stroke="url(#rim)" stroke-width="1.800"/><circle cx="64" cy="63" r="19" fill="#fff" opacity=".55"/><circle cx="64" cy="63" r="{}" fill="{dark}"/>"##,
                if small { 12 } else { 8 }
            )
        }
        Kind::Font => {
            // "Aa", drawn: a picture never waits for a font.
            let inner = format!(
                r##"<g fill="none" stroke="{c}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"><path d="M34 98l14-40 14 40M39 85h18"/><circle cx="80" cy="87" r="10.500"/><path d="M90.500 76v22"/></g>"##,
                if small { 9.0 } else { 6.0 }
            );
            page(&mut defs, colour, &inner)
        }
        Kind::Key => {
            let inner = format!(
                r##"<g transform="translate(64 78)"><path d="M-20 0a12 12 0 1 0 24 0a12 12 0 1 0 -24 0M4 0h20v10M15 0v8" fill="none" stroke="{c}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/></g>"##,
                if small { 9.0 } else { 6.5 }
            );
            page(&mut defs, colour, &inner)
        }
        Kind::Unknown => page(&mut defs, colour, ""),
    };
    svg(&defs, &body)
}

/// A place: the glyph of what it is for on a folder's front, for the folders
/// everyone has (Downloads, Music). `glyph` is a path on a 256 square.
pub fn place(colour: Rgb, inside: &[Peek], glyph: &str, small: bool) -> String {
    // More colour under the white glyph: what stands behind may be paper.
    let art = leaves(colour, inside, small, 0.60);
    let mark = format!(
        r##"<g transform="translate({} {}) scale({})" fill="#fff" opacity=".95">{glyph}</g></svg>"##,
        if small { 41.0 } else { 49.0 },
        if small { 66.0 } else { 74.0 },
        if small { 0.18 } else { 0.118 }
    );
    art.trim_end_matches("</svg>").to_string() + &mark
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_carried_whole() {
        let png = [0x89, b'P', b'N', b'G', 1, 2, 3, 4];
        assert_eq!(data(&png).unwrap(), "data:image/png;base64,iVBORwECAwQ=");
        assert_eq!(data(&png[..7]).unwrap(), "data:image/png;base64,iVBORwECAw==");
        assert_eq!(data(&png[..6]).unwrap(), "data:image/png;base64,iVBORwEC");
        assert_eq!(data(b"<svg"), None);
    }

    #[test]
    fn a_folder_shows_what_it_holds() {
        let sheet = |c| Peek::Sheet([c; 3]);
        let empty = folder([90, 169, 242], &[], false);
        assert!(!empty.contains("frost"), "nothing shines through an empty one");
        let four = [sheet(1), sheet(60), sheet(120), sheet(180)];
        let full = folder([90, 169, 242], &four, false);
        assert_eq!(full.matches(r#"rx="8""#).count(), 6, "the three nearest, sharp and frosted");
        assert_eq!(folder([90, 169, 242], &four, true).matches(r#"rx="8""#).count(), 1);
    }
}
