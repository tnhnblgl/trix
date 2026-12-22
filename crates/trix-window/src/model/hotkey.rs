//! A combination of keys, read off the keyboard in the recorder's spelling.
//!
//! The recorder takes letters, digits and the function keys. The names gpui has
//! for keys will not do for the first two: it calls Shift+1 `!`, and a Turkish
//! keyboard's ı and İ are both `i` to it. So Windows is asked which keys are
//! down.

/// The keys that are down, as printed on them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Down {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// `a` to `z` and `0` to `9`. The digits over the letters, not those of the
    /// number pad: they are other keys to Windows, and the recorder does not
    /// listen to them.
    pub letters: Vec<char>,
}

impl Down {
    /// What is held down so far, always in the same order: one combination must
    /// not have two spellings.
    pub fn held(&self) -> Vec<&'static str> {
        let held =
            [(self.ctrl, "ctrl"), (self.alt, "alt"), (self.shift, "shift"), (self.win, "win")];
        held.into_iter().filter_map(|(down, name)| down.then_some(name)).collect()
    }
}

const TOO_SHORT: &str = "Hold Ctrl, Alt or Win with a letter or a digit.";
const NOT_USABLE: &str = "Only A to Z, 0 to 9 and F1 to F24 can be used.";

/// What the key `name`, by gpui's name for it, makes of the keys that are down:
/// a combination like `ctrl+alt+f10`, or why it is none.
pub fn read(name: &str, down: &Down) -> Result<String, &'static str> {
    let function = name.strip_prefix('f').and_then(|number| number.parse::<u8>().ok());
    let key = if function.is_some_and(|number| (1..=24).contains(&number)) {
        name.to_string()
    } else {
        // Another one may still be down from walking around in the game.
        let pressed = down.letters.iter().find(|letter| name.chars().eq([**letter]));
        let letter = pressed.or(down.letters.first()).ok_or(NOT_USABLE)?;
        // The recorder would take Shift+A. Then there would be no capital A any
        // more, in any program.
        if !(down.ctrl || down.alt || down.win) {
            return Err(TOO_SHORT);
        }
        letter.to_string()
    };
    let mut parts = down.held();
    parts.push(&key);
    Ok(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ctrl-shift-a` as the keys that are down for it.
    fn down(held: &str, letters: &str) -> Down {
        let is_held = |name| held.split('-').any(|key| key == name);
        Down {
            ctrl: is_held("ctrl"),
            alt: is_held("alt"),
            shift: is_held("shift"),
            win: is_held("win"),
            letters: letters.chars().collect(),
        }
    }

    #[test]
    fn a_combination_is_spelled_as_the_recorder_reads_it() {
        assert_eq!(read("f10", &down("alt", "")).as_deref(), Ok("alt+f10"));
        assert_eq!(read("f10", &down("", "")).as_deref(), Ok("f10"));
        assert_eq!(read("f24", &down("win", "")).as_deref(), Ok("win+f24"));
        assert_eq!(read("e", &down("ctrl", "e")).as_deref(), Ok("ctrl+e"));
        let all = down("win-shift-alt-ctrl", "");
        assert_eq!(read("f10", &all).as_deref(), Ok("ctrl+alt+shift+win+f10"));
    }

    /// Whatever the keyboard types with it.
    #[test]
    fn a_key_goes_by_what_is_printed_on_it() {
        assert_eq!(read("!", &down("ctrl-shift", "1")).as_deref(), Ok("ctrl+shift+1"));
        assert_eq!(read("/", &down("ctrl-shift", "7")).as_deref(), Ok("ctrl+shift+7"));
        assert_eq!(read("€", &down("ctrl-alt", "e")).as_deref(), Ok("ctrl+alt+e"));
        // Of two that are down, the one that was pressed just now.
        assert_eq!(read("q", &down("ctrl", "wq")).as_deref(), Ok("ctrl+q"));
    }

    #[test]
    fn what_cannot_be_a_hotkey_says_why() {
        assert_eq!(read("a", &down("", "a")), Err(TOO_SHORT));
        assert_eq!(read("A", &down("shift", "a")), Err(TOO_SHORT));
        for name in ["space", "enter", "up", "insert", "ş", "f25", "f0", "f", "1"] {
            assert_eq!(read(name, &down("ctrl", "")), Err(NOT_USABLE), "{name}");
        }
    }

    /// Alt goes down before F10 does. Nothing may be made of it yet, but it can
    /// be shown.
    #[test]
    fn what_is_held_is_known_before_the_rest_follows() {
        assert_eq!(down("alt", "").held(), ["alt"]);
        assert_eq!(down("shift-ctrl", "").held(), ["ctrl", "shift"]);
        assert_eq!(down("", "a").held(), [""; 0]);
    }

    /// The recorder's own tests say what it reads. This one says that nothing
    /// else is written.
    #[test]
    fn the_recorder_knows_every_part() {
        let source = include_str!("../../../trix-core/src/control.rs");
        for part in ["ctrl", "alt", "shift", "win"] {
            assert!(source.contains(&format!("{part:?}")), "{part}");
        }
        assert!(source.contains("1..=24"), "f1 to f24");
    }
}
