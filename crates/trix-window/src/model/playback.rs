//! What the video of a page is to do, and where its playhead stands.
//!
//! The player answers late. What it says about a moment before the last seek is
//! about another place, so every seek has a number, and the player says which
//! one was the last it has carried out.

/// Times are milliseconds from the beginning of the clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playback {
    /// 0 as long as nobody knows it.
    length: u64,
    at: u64,
    /// The user wants it to play.
    on: bool,
    seeks: u32,
    /// The playhead is being dragged.
    held: bool,
    /// Nobody can see the window.
    hidden: bool,
}

impl Playback {
    /// Plays as soon as it can. `length` is what the library says, 0 if it does
    /// not know.
    pub fn new(length: u64, hidden: bool) -> Self {
        Self { length, at: 0, on: true, seeks: 0, held: false, hidden }
    }

    /// What the button shows. It does not change while the playhead is dragged.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// What the video is to do right now.
    pub fn runs(&self) -> bool {
        self.on && !self.held && !self.hidden
    }

    pub fn at(&self) -> u64 {
        self.at
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    /// The number of the last seek. The video is to be there.
    pub fn seeks(&self) -> u32 {
        self.seeks
    }

    fn is_at_the_end(&self) -> bool {
        self.length > 0 && self.at >= self.length
    }

    // What the user does.

    /// At the end it starts over.
    pub fn toggle(&mut self) {
        if !self.on && self.is_at_the_end() {
            self.seek(0);
        }
        self.on = !self.on;
    }

    pub fn seek(&mut self, to: u64) {
        // Nowhere to go as long as the length is not known.
        if self.length > 0 {
            self.at = to.min(self.length);
            self.seeks += 1;
        }
    }

    /// The playhead is taken, and everything stands still until it is let go of.
    pub fn hold(&mut self) {
        self.held = true;
    }

    pub fn let_go(&mut self) {
        self.held = false;
        // It would start over.
        self.on &= !self.is_at_the_end();
    }

    /// The window was minimised, or is back.
    pub fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    // What the player says.

    /// The length of the file itself. What the library says goes first, because
    /// the recorder trims by that.
    pub fn opened(&mut self, length: u64) {
        if self.length == 0 {
            self.length = length;
        }
    }

    /// `seek` is the last one it has carried out. Says whether the playhead moves.
    pub fn reached(&mut self, at: u64, seek: u32) -> bool {
        if seek != self.seeks || self.held {
            return false;
        }
        let at = if self.length > 0 { at.min(self.length) } else { at };
        std::mem::replace(&mut self.at, at) != at
    }

    pub fn ended(&mut self, seek: u32) {
        if seek == self.seeks && !self.held {
            self.at = self.length;
            self.on = false;
        }
    }

    /// It cannot be played.
    pub fn stop(&mut self) {
        self.on = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing_at(at: u64) -> Playback {
        let mut playback = Playback::new(12_000, false);
        assert!(playback.reached(at, 0));
        playback
    }

    #[test]
    fn it_plays_at_once_and_stops_at_the_end() {
        let mut playback = Playback::new(12_000, false);
        assert!(playback.is_on() && playback.runs());
        assert!(playback.reached(5700, 0));
        assert_eq!(playback.at(), 5700);
        assert!(!playback.reached(5700, 0), "nothing new");
        // The file may be a picture shorter than the library says.
        playback.reached(11_983, 0);
        playback.ended(0);
        assert_eq!(playback.at(), 12_000);
        assert!(!playback.is_on() && !playback.runs());
    }

    #[test]
    fn the_button_pauses_goes_on_and_starts_over() {
        let mut playback = playing_at(5000);
        playback.toggle();
        assert!(!playback.runs());
        playback.toggle();
        assert!(playback.runs());
        assert_eq!((playback.at(), playback.seeks()), (5000, 0));

        playback.ended(0);
        playback.toggle();
        assert!(playback.runs());
        assert_eq!((playback.at(), playback.seeks()), (0, 1));
    }

    #[test]
    fn the_last_pictures_can_still_be_paused() {
        // The file is a little longer than the library says.
        let mut playback = playing_at(12_010);
        assert_eq!(playback.at(), 12_000);
        playback.toggle();
        assert_eq!((playback.is_on(), playback.at(), playback.seeks()), (false, 12_000, 0));
    }

    #[test]
    fn what_was_before_the_last_seek_does_not_count() {
        let mut playback = playing_at(5000);
        playback.seek(9000);
        assert_eq!(playback.at(), 9000);
        assert!(playback.runs(), "a seek does not stop it");
        assert!(!playback.reached(5033, 0), "from before");
        playback.ended(0);
        assert_eq!((playback.at(), playback.is_on()), (9000, true));
        assert!(playback.reached(9033, 1));
        playback.seek(99_000);
        assert_eq!(playback.at(), 12_000);
    }

    #[test]
    fn it_stands_still_while_the_playhead_is_dragged() {
        let mut playback = playing_at(5000);
        playback.hold();
        playback.seek(7000);
        assert!(!playback.runs() && playback.is_on());
        assert!(!playback.reached(7033, 1));
        playback.seek(7500);
        playback.let_go();
        assert!(playback.runs());
        assert_eq!(playback.at(), 7500);

        // Paused before, paused afterwards.
        playback.toggle();
        playback.hold();
        playback.seek(2000);
        playback.let_go();
        assert!(!playback.runs());
        assert_eq!(playback.at(), 2000);
    }

    #[test]
    fn dragged_to_the_end_it_stays_there() {
        let mut playback = playing_at(5000);
        playback.hold();
        playback.seek(12_000);
        playback.let_go();
        assert_eq!((playback.is_on(), playback.at()), (false, 12_000));
        // Back from there it waits for the button.
        playback.seek(3000);
        assert!(!playback.runs());
    }

    #[test]
    fn it_waits_while_nobody_can_see_it() {
        let mut playback = playing_at(5000);
        playback.hide(true);
        assert!(!playback.runs());
        playback.hide(false);
        assert!(playback.runs());

        playback.toggle();
        playback.hide(true);
        playback.hide(false);
        assert!(!playback.runs(), "it was paused before");
        assert!(!Playback::new(12_000, true).runs(), "opened while nobody looks");
    }

    #[test]
    fn a_clip_the_library_knows_nothing_about_has_a_length_of_its_own() {
        let mut playback = Playback::new(0, false);
        playback.seek(3000);
        assert_eq!((playback.at(), playback.seeks()), (0, 0));
        playback.opened(8000);
        playback.seek(3000);
        assert_eq!((playback.at(), playback.seeks()), (3000, 1));
        playback.opened(9000);
        assert_eq!(playback.length(), 8000);

        let mut known = Playback::new(12_000, false);
        known.opened(11_983);
        assert_eq!(known.length(), 12_000);
    }
}
