//! Jelly's colors for other programs (Alacritty and yazi), and the sizes the
//! compositor's glass and the shell's drawing share.

/// The pill at rest, and every bar piece beside it.
pub const PILL_HEIGHT: f32 = 34.0;
/// The corners of a panel of the island.
pub const PANEL_RADIUS: f32 = 26.0;
/// The corners of a notification below the pill.
pub const DROP_RADIUS: f32 = 22.0;
/// The corners of a window, unless the config says otherwise.
pub const WINDOW_RADIUS: f32 = 14.0;
/// The corners of a popover: a menu or a list of choices that grows out of
/// a control in one of the shell's windows. Its surface is the popover edge
/// to edge, and the compositor lays Panel glass behind it at these corners.
pub const POPOVER_RADIUS: f32 = 18.0;
/// Between a button and the menu that pours out of it. The menu's popup
/// covers the button, this and the menu, so the compositor cuts it here.
pub const POPOVER_GAP: f32 = 6.0;
/// The master in the middle of an empty workspace.
pub const CENTRE_SIZE: f32 = 250.0;

/// The corners of a rounded thing `inset` inside one with `outer` corners:
/// the same centre, so the gap between them is even all the way round.
/// Never larger than that, and never sharp.
pub const fn nested(outer: f32, inset: f32) -> f32 {
    (outer - inset).max(2.0)
}

/// Dark glass with a cool tint, and light ink on it.
const BACKGROUND: &str = "#0f1418";
const INK: &str = "#dfe6ea";
const QUIET: &str = "#3a444c";
const NORMAL: [&str; 8] =
    ["#1b2228", "#e46a6a", "#8fcf8a", "#e8c46a", "#6aa7e8", "#c68be8", "#6ad1d1", "#c8d0d6"];
const BRIGHT: [&str; 8] =
    ["#3a444c", "#ff8585", "#a8e6a2", "#ffd885", "#8cc0ff", "#dba6ff", "#8ae8e8", "#f2f6f8"];

/// Writes a color as `#rrggbb`.
fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Settings for Alacritty. `user` is the user's own Alacritty file, if any:
/// it is read first, so their font and keys stay and only colors and the
/// window change.
pub fn alacritty(accent: [u8; 3], user: Option<&str>) -> String {
    let import = match user {
        Some(path) => format!("[general]\nimport = [{}]\n\n", toml::Value::from(path)),
        None => String::new(),
    };
    let names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    let colors = |shades: [&str; 8]| {
        let lines = names.iter().zip(shades).map(|(name, c)| format!("{name} = \"{c}\"\n"));
        lines.collect::<String>()
    };
    let accent = hex(accent);
    format!(
        "# Written by Jelly from its accent color. Changes here are lost;\n\
         # put your own settings in your Alacritty file, which is read first.\n\n\
         {import}\
         [window]\nopacity = 0.80\nblur = true\npadding = {{ x = 14, y = 12 }}\n\
         dynamic_padding = true\n\n\
         [colors.primary]\nbackground = \"{BACKGROUND}\"\nforeground = \"{INK}\"\n\n\
         [colors.cursor]\ncursor = \"{accent}\"\ntext = \"{BACKGROUND}\"\n\n\
         [colors.selection]\nbackground = \"{accent}\"\ntext = \"{BACKGROUND}\"\n\n\
         [colors.normal]\n{}\n[colors.bright]\n{}",
        colors(NORMAL),
        colors(BRIGHT),
    )
}

/// The colors of yazi, the file manager.
pub fn yazi(accent: [u8; 3]) -> String {
    let accent = hex(accent);
    format!(
        "# Written by Jelly from its accent color.\n\n\
         [mgr]\ncwd = {{ fg = \"{accent}\" }}\n\
         border_style = {{ fg = \"{QUIET}\" }}\n\n\
         [mode]\nnormal_main = {{ fg = \"{BACKGROUND}\", bg = \"{accent}\", bold = true }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCENT: [u8; 3] = [0xff, 0xb5, 0x70];

    #[test]
    fn alacritty_settings_are_valid_and_use_the_accent() {
        let text = alacritty(ACCENT, Some("/home/someone/.config/alacritty/alacritty.toml"));
        let parsed: toml::Table = toml::from_str(&text).unwrap();
        let import = &parsed["general"]["import"];
        assert_eq!(import[0].as_str(), Some("/home/someone/.config/alacritty/alacritty.toml"));
        assert_eq!(parsed["colors"]["cursor"]["cursor"].as_str(), Some("#ffb570"));
        assert_eq!(parsed["window"]["blur"].as_bool(), Some(true));
        let opacity = parsed["window"]["opacity"].as_float().unwrap();
        assert!(opacity > 0.6 && opacity < 0.95, "{opacity}");
        assert_eq!(parsed["colors"]["normal"].as_table().unwrap().len(), 8);
        assert_eq!(parsed["colors"]["bright"].as_table().unwrap().len(), 8);
    }

    #[test]
    fn without_a_user_file_nothing_is_imported() {
        let parsed: toml::Table = toml::from_str(&alacritty(ACCENT, None)).unwrap();
        assert!(!parsed.contains_key("general"));
    }

    #[test]
    fn a_rounded_thing_inside_another_keeps_an_even_gap() {
        assert_eq!(nested(PANEL_RADIUS, 12.0), 14.0);
        assert_eq!(nested(WINDOW_RADIUS, 4.0), 10.0);
        // Deep inside, a corner stays a little round rather than sharp.
        assert_eq!(nested(10.0, 20.0), 2.0);
    }

    #[test]
    fn yazi_colors_are_valid_and_use_the_accent() {
        let parsed: toml::Table = toml::from_str(&yazi(ACCENT)).unwrap();
        assert_eq!(parsed["mgr"]["cwd"]["fg"].as_str(), Some("#ffb570"));
    }
}
