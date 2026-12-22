//! What a key does on a screen, when the focused control does not want it.

use super::grid::Move;

/// A key and what was held down with it. The names are gpui's: `a`, `enter`,
/// `pagedown`, `menu`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Key<'a> {
    pub name: &'a str,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// What the Clips screen does for a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClips {
    Go(Move),
    /// Go there and tick everything on the way.
    Extend(Move),
    Open,
    Preview,
    Tick {
        range: bool,
    },
    TickAll,
    Delete,
    /// Stop whatever is going on.
    Escape,
    Menu,
}

impl OnClips {
    pub fn of(key: Key, selecting: bool) -> Option<Self> {
        // AltGr is Ctrl and Alt to Windows. With it, keys type characters.
        if key.alt || key.win {
            return None;
        }
        let direction = match key.name {
            "left" => Some(Move::Left),
            "right" => Some(Move::Right),
            "up" => Some(Move::Up),
            "down" => Some(Move::Down),
            "pageup" => Some(Move::PageUp),
            "pagedown" => Some(Move::PageDown),
            "home" => Some(Move::First),
            "end" => Some(Move::Last),
            _ => None,
        };
        match key.name {
            _ if direction.is_some() => {
                direction.map(|to| if key.shift { Self::Extend(to) } else { Self::Go(to) })
            }
            "a" if key.ctrl && !key.shift => Some(Self::TickAll),
            "f10" if key.shift => Some(Self::Menu),
            _ if key.ctrl => None,
            "menu" => Some(Self::Menu),
            // In Select mode a clip is not opened by accident.
            "enter" if !selecting => Some(Self::Open),
            "space" if selecting => Some(Self::Tick { range: key.shift }),
            "space" => Some(Self::Preview),
            "delete" => Some(Self::Delete),
            "escape" => Some(Self::Escape),
            _ => None,
        }
    }
}

/// What the page of a clip does for a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnPage {
    PlayPause,
    /// To the clip before this one, or to the one after it.
    Previous,
    Next,
    Louder,
    Quieter,
    /// Where the playhead is.
    SetIn,
    SetOut,
    Export,
    Delete,
    /// Stop whatever is going on.
    Escape,
}

impl OnPage {
    pub fn of(key: Key) -> Option<Self> {
        // With AltGr, E types a euro sign on a Turkish keyboard.
        if key.alt || key.win {
            return None;
        }
        match (key.name, key.ctrl, key.shift) {
            ("e", true, false) => Some(Self::Export),
            (_, true, _) => None,
            ("i", _, false) => Some(Self::SetIn),
            ("o", _, false) => Some(Self::SetOut),
            ("space", ..) => Some(Self::PlayPause),
            ("left", ..) => Some(Self::Previous),
            ("right", ..) => Some(Self::Next),
            ("up", ..) => Some(Self::Louder),
            ("down", ..) => Some(Self::Quieter),
            ("delete", ..) => Some(Self::Delete),
            ("escape", ..) => Some(Self::Escape),
            _ => None,
        }
    }

    /// Whether holding the key down does it again and again.
    pub fn repeats(self) -> bool {
        matches!(self, Self::Previous | Self::Next | Self::Louder | Self::Quieter)
    }
}

/// What a key does to a point in time that has the keyboard: the playhead, or an
/// end of the trim. All other keys are the page's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnHandle {
    Back,
    Forth,
    Start,
    End,
}

impl OnHandle {
    pub fn of(key: Key) -> Option<Self> {
        match key.name {
            _ if key.ctrl || key.alt || key.win => None,
            "left" => Some(Self::Back),
            "right" => Some(Self::Forth),
            "home" => Some(Self::Start),
            "end" => Some(Self::End),
            _ => None,
        }
    }

    /// Where that leads from `at`, between 0 and `length`.
    pub fn apply(self, at: u64, step: u64, length: u64) -> u64 {
        match self {
            Self::Back => at.saturating_sub(step),
            Self::Forth => at.saturating_add(step).min(length),
            Self::Start => 0,
            Self::End => length,
        }
    }
}

/// What a key does to a slider that has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnSlider {
    Less,
    More,
    /// Ten steps.
    MuchLess,
    MuchMore,
    Least,
    Most,
}

impl OnSlider {
    pub fn of(key: Key) -> Option<Self> {
        match key.name {
            _ if key.ctrl || key.alt || key.win => None,
            "left" | "down" => Some(Self::Less),
            "right" | "up" => Some(Self::More),
            "pagedown" => Some(Self::MuchLess),
            "pageup" => Some(Self::MuchMore),
            "home" => Some(Self::Least),
            "end" => Some(Self::Most),
            _ => None,
        }
    }
}

/// What a key does to a number between two buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnStepper {
    Less,
    More,
    Least,
    Most,
}

impl OnStepper {
    pub fn of(key: Key) -> Option<Self> {
        match key.name {
            _ if key.ctrl || key.alt || key.win => None,
            "down" => Some(Self::Less),
            "up" => Some(Self::More),
            "home" => Some(Self::Least),
            "end" => Some(Self::Most),
            _ => None,
        }
    }
}

/// What a key does among a few things of which one is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnChoice {
    Previous,
    Next,
    First,
    Last,
}

impl OnChoice {
    pub fn of(key: Key) -> Option<Self> {
        match key.name {
            _ if key.ctrl || key.alt || key.win => None,
            "left" | "up" => Some(Self::Previous),
            "right" | "down" => Some(Self::Next),
            "home" => Some(Self::First),
            "end" => Some(Self::Last),
            _ => None,
        }
    }

    /// Which of `count` that is. There is none beyond the ends.
    pub fn apply(self, at: usize, count: usize) -> usize {
        let last = count.saturating_sub(1);
        match self {
            Self::Previous => at.saturating_sub(1).min(last),
            Self::Next => at.saturating_add(1).min(last),
            Self::First => 0,
            Self::Last => last,
        }
    }
}

/// What the Screenshots screen does for a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnShots {
    Go(Move),
    Open,
    Delete,
    /// Stop whatever is going on.
    Escape,
    Menu,
}

impl OnShots {
    /// As among the clips, without what only clips have.
    pub fn of(key: Key) -> Option<Self> {
        match OnClips::of(key, false)? {
            OnClips::Go(to) => Some(Self::Go(to)),
            OnClips::Open => Some(Self::Open),
            OnClips::Delete => Some(Self::Delete),
            OnClips::Escape => Some(Self::Escape),
            OnClips::Menu => Some(Self::Menu),
            OnClips::Extend(_) | OnClips::Preview | OnClips::Tick { .. } | OnClips::TickAll => None,
        }
    }
}

/// What a key does while a screenshot is shown large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnViewer {
    Previous,
    Next,
    Delete,
    /// Stop whatever is going on.
    Escape,
}

impl OnViewer {
    pub fn of(key: Key) -> Option<Self> {
        match key.name {
            _ if key.ctrl || key.alt || key.win => None,
            "left" => Some(Self::Previous),
            "right" => Some(Self::Next),
            "delete" => Some(Self::Delete),
            "escape" => Some(Self::Escape),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ctrl-shift-a`, as gpui writes it.
    fn key(text: &str) -> Key<'_> {
        let mut parts = text.split('-').rev();
        let name = parts.next().unwrap();
        let held: Vec<&str> = parts.collect();
        let held = |key| held.contains(&key);
        let (ctrl, alt) = (held("ctrl"), held("alt"));
        Key { name, ctrl, alt, shift: held("shift"), win: held("win") }
    }

    fn of(text: &str, selecting: bool) -> Option<OnClips> {
        OnClips::of(key(text), selecting)
    }

    #[test]
    fn the_keys_do_what_the_spec_says() {
        for (text, expected) in [
            ("left", OnClips::Go(Move::Left)),
            ("right", OnClips::Go(Move::Right)),
            ("up", OnClips::Go(Move::Up)),
            ("down", OnClips::Go(Move::Down)),
            ("pageup", OnClips::Go(Move::PageUp)),
            ("pagedown", OnClips::Go(Move::PageDown)),
            ("home", OnClips::Go(Move::First)),
            ("end", OnClips::Go(Move::Last)),
            ("shift-right", OnClips::Extend(Move::Right)),
            ("shift-end", OnClips::Extend(Move::Last)),
            ("ctrl-a", OnClips::TickAll),
            ("delete", OnClips::Delete),
            ("escape", OnClips::Escape),
            ("menu", OnClips::Menu),
            ("shift-f10", OnClips::Menu),
        ] {
            assert_eq!(of(text, false), Some(expected), "{text}");
            assert_eq!(of(text, true), Some(expected), "{text} in Select mode");
        }
    }

    #[test]
    fn select_mode_ticks_with_space_and_opens_nothing() {
        assert_eq!(of("enter", false), Some(OnClips::Open));
        assert_eq!(of("enter", true), None);
        assert_eq!(of("space", false), Some(OnClips::Preview));
        assert_eq!(of("space", true), Some(OnClips::Tick { range: false }));
        assert_eq!(of("shift-space", true), Some(OnClips::Tick { range: true }));
    }

    #[test]
    fn keys_that_mean_something_else_are_left_alone() {
        for text in [
            "ctrl-alt-a",
            "alt-a",
            "ctrl-shift-a",
            "a",
            "alt-left",
            "alt-f10",
            "f10",
            "ctrl-delete",
            "ctrl-enter",
            "win-left",
            "alt-space",
            "ctrl-e",
            "tab",
            "x",
        ] {
            assert_eq!(of(text, false), None, "{text}");
            assert_eq!(of(text, true), None, "{text} in Select mode");
        }
    }

    #[test]
    fn the_keys_of_the_page() {
        for (text, expected) in [
            ("space", OnPage::PlayPause),
            ("left", OnPage::Previous),
            ("right", OnPage::Next),
            ("up", OnPage::Louder),
            ("down", OnPage::Quieter),
            ("i", OnPage::SetIn),
            ("o", OnPage::SetOut),
            ("ctrl-e", OnPage::Export),
            ("delete", OnPage::Delete),
            ("escape", OnPage::Escape),
        ] {
            assert_eq!(OnPage::of(key(text)), Some(expected), "{text}");
        }
    }

    #[test]
    fn nothing_is_exported_by_typing_a_euro_sign() {
        for text in [
            "ctrl-alt-e",
            "e",
            "ctrl-shift-e",
            "win-e",
            "ctrl-i",
            "alt-o",
            "shift-i",
            "ctrl-left",
            "win-left",
            "alt-space",
            "enter",
            "tab",
            "f",
        ] {
            assert_eq!(OnPage::of(key(text)), None, "{text}");
        }
    }

    #[test]
    fn a_handle_leaves_the_other_keys_to_the_page() {
        assert_eq!(OnHandle::of(key("left")), Some(OnHandle::Back));
        assert_eq!(OnHandle::of(key("shift-right")), Some(OnHandle::Forth));
        assert_eq!(OnHandle::of(key("home")), Some(OnHandle::Start));
        assert_eq!(OnHandle::of(key("end")), Some(OnHandle::End));
        for text in ["up", "down", "space", "i", "escape", "alt-left", "ctrl-home"] {
            assert_eq!(OnHandle::of(key(text)), None, "{text}");
        }
        assert_eq!(OnHandle::Back.apply(1000, 5000, 60_000), 0);
        assert_eq!(OnHandle::Back.apply(10_000, 5000, 60_000), 5000);
        assert_eq!(OnHandle::Forth.apply(59_000, 5000, 60_000), 60_000);
        assert_eq!(OnHandle::Start.apply(10_000, 5000, 60_000), 0);
        assert_eq!(OnHandle::End.apply(10_000, 5000, 60_000), 60_000);
        assert_eq!(OnHandle::Forth.apply(0, 5000, 0), 0, "a clip without a length");
    }

    #[test]
    fn a_slider_takes_all_arrows() {
        for (text, expected) in [
            ("left", OnSlider::Less),
            ("down", OnSlider::Less),
            ("right", OnSlider::More),
            ("up", OnSlider::More),
            ("pagedown", OnSlider::MuchLess),
            ("pageup", OnSlider::MuchMore),
            ("home", OnSlider::Least),
            ("end", OnSlider::Most),
        ] {
            assert_eq!(OnSlider::of(key(text)), Some(expected), "{text}");
        }
        assert_eq!(OnSlider::of(key("space")), None);
        assert_eq!(OnSlider::of(key("ctrl-left")), None);
    }

    /// Left and right belong to the caret in the number.
    #[test]
    fn a_number_goes_up_and_down() {
        for (text, expected) in [
            ("down", OnStepper::Less),
            ("up", OnStepper::More),
            ("home", OnStepper::Least),
            ("end", OnStepper::Most),
        ] {
            assert_eq!(OnStepper::of(key(text)), Some(expected), "{text}");
        }
        for text in ["left", "right", "pageup", "enter", "ctrl-up", "alt-down", "5"] {
            assert_eq!(OnStepper::of(key(text)), None, "{text}");
        }
    }

    #[test]
    fn a_choice_moves_to_its_neighbour() {
        for (text, from, to) in [
            ("right", 0, 1),
            ("down", 1, 2),
            ("down", 2, 2),
            ("left", 2, 1),
            ("up", 0, 0),
            ("home", 2, 0),
            ("end", 0, 2),
        ] {
            let on = OnChoice::of(key(text)).unwrap();
            assert_eq!(on.apply(from, 3), to, "{text}");
        }
        assert_eq!(OnChoice::of(key("space")), None);
        assert_eq!(OnChoice::of(key("alt-down")), None);
        assert_eq!(OnChoice::Next.apply(0, 0), 0, "an empty list");
    }

    #[test]
    fn screenshots_know_fewer_keys_than_clips() {
        for (text, expected) in [
            ("left", OnShots::Go(Move::Left)),
            ("pagedown", OnShots::Go(Move::PageDown)),
            ("end", OnShots::Go(Move::Last)),
            ("enter", OnShots::Open),
            ("delete", OnShots::Delete),
            ("escape", OnShots::Escape),
            ("menu", OnShots::Menu),
            ("shift-f10", OnShots::Menu),
        ] {
            assert_eq!(OnShots::of(key(text)), Some(expected), "{text}");
        }
        for text in ["shift-right", "space", "ctrl-a", "tab", "alt-f8", "x"] {
            assert_eq!(OnShots::of(key(text)), None, "{text}");
        }
    }

    #[test]
    fn one_screenshot_after_the_other() {
        for (text, expected) in [
            ("left", OnViewer::Previous),
            ("right", OnViewer::Next),
            ("delete", OnViewer::Delete),
            ("escape", OnViewer::Escape),
        ] {
            assert_eq!(OnViewer::of(key(text)), Some(expected), "{text}");
        }
        for text in ["up", "enter", "space", "alt-left", "ctrl-delete"] {
            assert_eq!(OnViewer::of(key(text)), None, "{text}");
        }
    }
}
