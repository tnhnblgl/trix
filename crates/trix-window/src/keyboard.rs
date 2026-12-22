//! Which keys are down, by what is printed on them.

use std::rc::Rc;

use gpui::Keystroke;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

use crate::model::hotkey::Down;

/// Asked while a key press is being handled. The tests have one that believes
/// what gpui says.
pub type Keyboard = Rc<dyn Fn(&Keystroke) -> Down>;

pub fn of_windows() -> Keyboard {
    Rc::new(|_| {
        // Windows calls these keys by the capital letter that is on them.
        let letters = (b'0'..=b'9').chain(b'A'..=b'Z');
        let down = letters.filter(|letter| is_down(VIRTUAL_KEY((*letter).into())));
        Down {
            ctrl: is_down(VK_CONTROL),
            alt: is_down(VK_MENU),
            shift: is_down(VK_SHIFT),
            win: is_down(VK_LWIN) || is_down(VK_RWIN),
            letters: down.map(|letter| char::from(letter.to_ascii_lowercase())).collect(),
        }
    })
}

/// At the time of the message that is being handled, not of right now.
fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows::Win32::UI::Input::KeyboardAndMouse::{SetKeyboardState, VK_NUMPAD1};

    use super::*;
    use crate::model::hotkey::read;

    /// What this thread believes to be down. No other one hears of it.
    fn pretend(keys: &[VIRTUAL_KEY]) {
        let mut state = [0; 256];
        for key in keys {
            state[usize::from(key.0)] = 0x80;
        }
        unsafe { SetKeyboardState(&state) }.unwrap();
    }

    /// Whether that is what they make, by gpui's name for the last one. Somebody may
    /// be typing on this computer, and Windows mixes that in. So it is tried again.
    fn make(keys: &[VIRTUAL_KEY], name: &str, combination: Option<&str>) -> bool {
        let keystroke = Keystroke { key: name.to_string(), ..Default::default() };
        (0..100).any(|_| {
            pretend(keys);
            let found = read(name, &of_windows()(&keystroke));
            let right = found.ok().as_deref() == combination;
            if !right {
                std::thread::sleep(Duration::from_millis(5));
            }
            right
        })
    }

    #[test]
    fn keys_go_by_what_is_printed_on_them() {
        let (one, i) = (VIRTUAL_KEY(b'1'.into()), VIRTUAL_KEY(b'I'.into()));
        assert!(make(&[VK_CONTROL, VK_SHIFT, one], "!", Some("ctrl+shift+1")));
        assert!(make(&[VK_MENU, VK_RWIN, i], "i", Some("alt+win+i")));
        // On a Turkish keyboard İ has a key of its own, and gpui calls both `i`.
        assert!(make(&[VK_CONTROL], "i", None));
        // The recorder does not listen to that one.
        assert!(make(&[VK_CONTROL, VK_NUMPAD1], "1", None));
        assert!(make(&[], "f9", Some("f9")));
    }
}
