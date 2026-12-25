//! Cross-platform keyboard chord parsing and OS key-code translation.
//!
//! Accepts the key names LLMs most commonly emit (`Enter`, `Return`, `Escape`,
//! `Esc`, `Ctrl+s`, `Control+Shift+P`, `Alt+F4`, `Win+r`, `Cmd+c`, `ArrowDown`,
//! `Down`, `F5`, single characters, and `+` itself as `Ctrl++`).

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Meta,
}

impl Modifier {
    pub fn name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Ctrl",
            Modifier::Shift => "Shift",
            Modifier::Alt => "Alt",
            Modifier::Meta => "Meta",
        }
    }

    #[cfg(target_os = "windows")]
    pub fn win_vk(self) -> (u16, bool) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
        };
        match self {
            Modifier::Ctrl => (VK_CONTROL, false),
            Modifier::Shift => (VK_SHIFT, false),
            Modifier::Alt => (VK_MENU, false),
            Modifier::Meta => (VK_LWIN, true),
        }
    }

    #[cfg(target_os = "linux")]
    pub fn x11_name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Control_L",
            Modifier::Shift => "Shift_L",
            Modifier::Alt => "Alt_L",
            Modifier::Meta => "Super_L",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Insert,
    Space,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    CapsLock,
    PrintScreen,
    Pause,
    Apps,
    VolumeMute,
    VolumeDown,
    VolumeUp,
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    F(u8),
    ModifierOnly(Modifier),
}

impl Key {
    pub fn display_name(self) -> String {
        match self {
            Key::Char(c) => c.to_string(),
            Key::Enter => "Enter".into(),
            Key::Tab => "Tab".into(),
            Key::Escape => "Escape".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Space => "Space".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PageUp".into(),
            Key::PageDown => "PageDown".into(),
            Key::CapsLock => "CapsLock".into(),
            Key::PrintScreen => "PrintScreen".into(),
            Key::Pause => "Pause".into(),
            Key::Apps => "Apps".into(),
            Key::VolumeMute => "VolumeMute".into(),
            Key::VolumeDown => "VolumeDown".into(),
            Key::VolumeUp => "VolumeUp".into(),
            Key::MediaPlayPause => "MediaPlayPause".into(),
            Key::MediaNext => "MediaNext".into(),
            Key::MediaPrev => "MediaPrev".into(),
            Key::F(n) => format!("F{n}"),
            Key::ModifierOnly(m) => m.name().into(),
        }
    }

    /// Returns `(virtual_key, is_extended)` for Win32 `SendInput`.
    #[cfg(target_os = "windows")]
    pub fn win_vk(self) -> Option<(u16, bool)> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            VK_APPS, VK_BACK, VK_CAPITAL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME,
            VK_INSERT, VK_LEFT, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
            VK_NEXT, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7,
            VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RETURN,
            VK_RIGHT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE,
            VK_VOLUME_UP,
        };
        match self {
            Key::Enter => Some((VK_RETURN, false)),
            Key::Tab => Some((VK_TAB, false)),
            Key::Escape => Some((VK_ESCAPE, false)),
            Key::Backspace => Some((VK_BACK, false)),
            Key::Delete => Some((VK_DELETE, true)),
            Key::Insert => Some((VK_INSERT, true)),
            Key::Space => Some((VK_SPACE, false)),
            Key::Up => Some((VK_UP, true)),
            Key::Down => Some((VK_DOWN, true)),
            Key::Left => Some((VK_LEFT, true)),
            Key::Right => Some((VK_RIGHT, true)),
            Key::Home => Some((VK_HOME, true)),
            Key::End => Some((VK_END, true)),
            Key::PageUp => Some((VK_PRIOR, true)),
            Key::PageDown => Some((VK_NEXT, true)),
            Key::CapsLock => Some((VK_CAPITAL, false)),
            Key::PrintScreen => Some((VK_SNAPSHOT, true)),
            Key::Pause => Some((VK_PAUSE, false)),
            Key::Apps => Some((VK_APPS, true)),
            Key::VolumeMute => Some((VK_VOLUME_MUTE, true)),
            Key::VolumeDown => Some((VK_VOLUME_DOWN, true)),
            Key::VolumeUp => Some((VK_VOLUME_UP, true)),
            Key::MediaPlayPause => Some((VK_MEDIA_PLAY_PAUSE, true)),
            Key::MediaNext => Some((VK_MEDIA_NEXT_TRACK, true)),
            Key::MediaPrev => Some((VK_MEDIA_PREV_TRACK, true)),
            Key::F(n) if (1..=24).contains(&n) => Some((VK_F1 + u16::from(n - 1), false)),
            Key::F(_) => None,
            Key::ModifierOnly(m) => Some(m.win_vk()),
            Key::Char(c) => {
                if c.is_ascii_alphabetic() {
                    Some((c.to_ascii_uppercase() as u16, false))
                } else if c.is_ascii_digit() {
                    Some((c as u16, false))
                } else {
                    let vk = match c {
                        ';' | ':' => VK_OEM_1,
                        '+' | '=' => VK_OEM_PLUS,
                        ',' | '<' => VK_OEM_COMMA,
                        '-' | '_' => VK_OEM_MINUS,
                        '.' | '>' => VK_OEM_PERIOD,
                        '/' | '?' => VK_OEM_2,
                        '`' | '~' => VK_OEM_3,
                        '[' | '{' => VK_OEM_4,
                        '\\' | '|' => VK_OEM_5,
                        ']' | '}' => VK_OEM_6,
                        '\'' | '"' => VK_OEM_7,
                        _ => return None,
                    };
                    Some((vk, false))
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn x11_name(self) -> String {
        match self {
            Key::Char('+') => "plus".into(),
            Key::Char('-') => "minus".into(),
            Key::Char('_') => "underscore".into(),
            Key::Char('=') => "equal".into(),
            Key::Char('/') => "slash".into(),
            Key::Char('?') => "question".into(),
            Key::Char('\\') => "backslash".into(),
            Key::Char('|') => "bar".into(),
            Key::Char('.') => "period".into(),
            Key::Char('>') => "greater".into(),
            Key::Char(',') => "comma".into(),
            Key::Char('<') => "less".into(),
            Key::Char(';') => "semicolon".into(),
            Key::Char(':') => "colon".into(),
            Key::Char('\'') => "apostrophe".into(),
            Key::Char('"') => "quotedbl".into(),
            Key::Char('[') => "bracketleft".into(),
            Key::Char('{') => "braceleft".into(),
            Key::Char(']') => "bracketright".into(),
            Key::Char('}') => "braceright".into(),
            Key::Char('`') => "grave".into(),
            Key::Char('~') => "asciitilde".into(),
            Key::Char('!') => "exclam".into(),
            Key::Char('@') => "at".into(),
            Key::Char('#') => "numbersign".into(),
            Key::Char('$') => "dollar".into(),
            Key::Char('%') => "percent".into(),
            Key::Char('^') => "asciicircum".into(),
            Key::Char('&') => "ampersand".into(),
            Key::Char('*') => "asterisk".into(),
            Key::Char('(') => "parenleft".into(),
            Key::Char(')') => "parenright".into(),
            Key::Char(' ') => "space".into(),
            Key::Char(c) => c.to_string(),
            Key::Enter => "Return".into(),
            Key::Tab => "Tab".into(),
            Key::Escape => "Escape".into(),
            Key::Backspace => "BackSpace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Space => "space".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "Prior".into(),
            Key::PageDown => "Next".into(),
            Key::CapsLock => "Caps_Lock".into(),
            Key::PrintScreen => "Print".into(),
            Key::Pause => "Pause".into(),
            Key::Apps => "Menu".into(),
            Key::VolumeMute => "XF86AudioMute".into(),
            Key::VolumeDown => "XF86AudioLowerVolume".into(),
            Key::VolumeUp => "XF86AudioRaiseVolume".into(),
            Key::MediaPlayPause => "XF86AudioPlay".into(),
            Key::MediaNext => "XF86AudioNext".into(),
            Key::MediaPrev => "XF86AudioPrev".into(),
            Key::F(n) => format!("F{n}"),
            Key::ModifierOnly(m) => m.x11_name().into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChord {
    pub modifiers: Vec<Modifier>,
    pub key: Key,
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{}+", m.name())?;
        }
        write!(f, "{}", self.key.display_name())
    }
}

/// Parses a modifier name (`ctrl`, `control`, `shift`, `alt`, `option`, `meta`, `win`, `super`, `cmd`, `command`).
pub fn parse_modifier(raw: &str) -> Option<Modifier> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(Modifier::Ctrl),
        "shift" => Some(Modifier::Shift),
        "alt" | "option" | "opt" => Some(Modifier::Alt),
        "meta" | "win" | "windows" | "super" | "cmd" | "command" => Some(Modifier::Meta),
        _ => None,
    }
}

/// Parses a single key name (including standalone modifiers for `key_down` / `key_up`).
pub fn parse_single_key(raw: &str) -> Result<Key, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("key is empty".into());
    }
    if let Some(m) = parse_modifier(trimmed) {
        return Ok(Key::ModifierOnly(m));
    }
    parse_non_modifier_key(trimmed)
}

/// Parses a key chord such as `Enter`, `Ctrl+s`, `Ctrl+Shift+P`, `Alt+F4`, `Win`, or `Ctrl++`.
pub fn parse_chord(raw: &str) -> Result<KeyChord, String> {
    let combo = raw.trim();
    if combo.is_empty() {
        return Err("key chord is empty".into());
    }

    // Standalone modifier tap (e.g. `Win` to open the Start menu).
    if let Some(m) = parse_modifier(combo) {
        return Ok(KeyChord {
            modifiers: Vec::new(),
            key: Key::ModifierOnly(m),
        });
    }

    // `+` alone or trailing `++` (e.g. `Ctrl++`) represents the literal plus key.
    let (mods_str, key_str) = match combo.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None if combo == "+" => ("", "+"),
        None => match combo.rsplit_once('+') {
            Some((mods, key)) => (mods, key),
            None => ("", combo),
        },
    };

    let mut modifiers = Vec::new();
    for part in mods_str.split('+').filter(|p| !p.trim().is_empty()) {
        let Some(m) = parse_modifier(part) else {
            return Err(format!(
                "\"{}\" is not a valid modifier (expected Ctrl, Shift, Alt, or Meta/Win/Cmd)",
                part.trim()
            ));
        };
        if !modifiers.contains(&m) {
            modifiers.push(m);
        }
    }

    let key = parse_non_modifier_key(key_str.trim())?;
    Ok(KeyChord { modifiers, key })
}

fn parse_non_modifier_key(raw: &str) -> Result<Key, String> {
    if raw == " " {
        return Ok(Key::Space);
    }
    let lower = raw.to_ascii_lowercase();
    let named = match lower.as_str() {
        "enter" | "return" | "ret" => Some(Key::Enter),
        "tab" => Some(Key::Tab),
        "escape" | "esc" => Some(Key::Escape),
        "backspace" | "back" | "bs" => Some(Key::Backspace),
        "delete" | "del" => Some(Key::Delete),
        "insert" | "ins" => Some(Key::Insert),
        "space" | "spacebar" => Some(Key::Space),
        "up" | "arrowup" => Some(Key::Up),
        "down" | "arrowdown" => Some(Key::Down),
        "left" | "arrowleft" => Some(Key::Left),
        "right" | "arrowright" => Some(Key::Right),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" | "page_up" | "pgup" | "prior" => Some(Key::PageUp),
        "pagedown" | "page_down" | "pgdn" | "next" => Some(Key::PageDown),
        "capslock" | "caps_lock" => Some(Key::CapsLock),
        "printscreen" | "print_screen" | "prtsc" | "snapshot" => Some(Key::PrintScreen),
        "pause" | "break" => Some(Key::Pause),
        "apps" | "menu" | "contextmenu" => Some(Key::Apps),
        "volumemute" | "mute" => Some(Key::VolumeMute),
        "volumedown" => Some(Key::VolumeDown),
        "volumeup" => Some(Key::VolumeUp),
        "mediaplaypause" | "playpause" => Some(Key::MediaPlayPause),
        "medianext" | "nexttrack" => Some(Key::MediaNext),
        "mediaprev" | "prevtrack" => Some(Key::MediaPrev),
        _ => None,
    };
    if let Some(key) = named {
        return Ok(key);
    }

    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u8>() {
            if (1..=24).contains(&n) {
                return Ok(Key::F(n));
            }
        }
    }

    let mut chars = raw.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(Key::Char(c)),
        _ => Err(format!("unknown key \"{raw}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chords_and_aliases() {
        let chord = parse_chord("Ctrl+Shift+s").unwrap();
        assert_eq!(chord.modifiers, vec![Modifier::Ctrl, Modifier::Shift]);
        assert_eq!(chord.key, Key::Char('s'));
        assert_eq!(chord.to_string(), "Ctrl+Shift+s");

        assert_eq!(parse_chord("Return").unwrap().key, Key::Enter);
        assert_eq!(parse_chord("Esc").unwrap().key, Key::Escape);
        assert_eq!(parse_chord("ArrowDown").unwrap().key, Key::Down);
        assert_eq!(parse_chord("pgup").unwrap().key, Key::PageUp);
        assert_eq!(parse_chord("F12").unwrap().key, Key::F(12));
        assert_eq!(parse_chord("f24").unwrap().key, Key::F(24));
    }

    #[test]
    fn parses_plus_and_standalone_modifiers() {
        let zoom = parse_chord("Control++").unwrap();
        assert_eq!(zoom.modifiers, vec![Modifier::Ctrl]);
        assert_eq!(zoom.key, Key::Char('+'));

        assert_eq!(parse_chord("+").unwrap().key, Key::Char('+'));

        let win = parse_chord("Win").unwrap();
        assert!(win.modifiers.is_empty());
        assert_eq!(win.key, Key::ModifierOnly(Modifier::Meta));

        assert_eq!(
            parse_single_key("alt").unwrap(),
            Key::ModifierOnly(Modifier::Alt)
        );
    }

    #[test]
    fn deduplicates_modifiers_and_rejects_invalid_keys() {
        let dup = parse_chord("Ctrl+Control+c").unwrap();
        assert_eq!(dup.modifiers, vec![Modifier::Ctrl]);
        assert_eq!(dup.key, Key::Char('c'));

        assert!(parse_chord("").is_err());
        assert!(parse_chord("Hyper+a").is_err());
        assert!(parse_chord("F25").is_err());
        assert!(parse_chord("NotAKey").is_err());
    }
}
