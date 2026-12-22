//! The text in a text field of one line: what is selected, what the keys do to
//! it, and how to take that back.
//!
//! Offsets are bytes, always between two characters as a person sees them.
//! Windows counts in UTF-16, so whatever an input method says goes through
//! [`Edit::from_utf16`].

use std::ops::Range;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation as _};

/// How far a key goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Letter,
    Word,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toward {
    Start,
    End,
}

/// What a change was. Letters that are typed one after the other are taken back
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Typing,
    Erasing,
    Composing,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    text: String,
    anchor: usize,
    caret: usize,
}

#[derive(Debug, Clone)]
pub struct Edit {
    text: String,
    /// The selection goes from here to the caret, in either direction.
    anchor: usize,
    caret: usize,
    /// What an input method has not finished yet.
    marked: Option<Range<usize>>,
    last: Option<Kind>,
    before: Vec<Step>,
    after: Vec<Step>,
}

impl Edit {
    /// With everything selected, so that typing begins anew.
    pub fn new(text: &str) -> Self {
        let text = one_line(text);
        Self {
            anchor: 0,
            caret: text.len(),
            text,
            marked: None,
            last: None,
            before: Vec::new(),
            after: Vec::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// The caret is at the beginning of the selection.
    pub fn is_reversed(&self) -> bool {
        self.caret < self.anchor
    }

    pub fn selected_text(&self) -> &str {
        self.text.get(self.selection()).unwrap_or_default()
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    // Moving.

    /// Puts the caret somewhere. With `select`, the selection goes along.
    pub fn go(&mut self, to: usize, select: bool) {
        self.caret = self.on_boundary(to);
        if !select {
            self.anchor = self.caret;
        }
        self.last = None;
    }

    pub fn step(&mut self, toward: Toward, by: By, select: bool) {
        let selection = self.selection();
        let to = match toward {
            // An arrow first leaves the selection, on the side it points to.
            Toward::Start if !select && by == By::Letter && !selection.is_empty() => {
                selection.start
            }
            Toward::End if !select && by == By::Letter && !selection.is_empty() => selection.end,
            _ => self.beyond(toward, by),
        };
        self.go(to, select);
    }

    pub fn select_all(&mut self) {
        self.go(0, false);
        self.go(self.text.len(), true);
    }

    /// What a double click selects.
    pub fn select_word(&mut self, at: usize) {
        let words = self.text.split_word_bound_indices();
        let word = words.take_while(|(start, _)| *start <= at).last();
        if let Some(word) = word.map(|(start, word)| start..start + word.len()) {
            self.go(word.start, false);
            self.go(word.end, true);
        }
    }

    /// The place a key leads to from the caret.
    fn beyond(&self, toward: Toward, by: By) -> usize {
        let mut words = self
            .text
            .split_word_bound_indices()
            .filter(|(_, word)| !word.trim().is_empty())
            .map(|(start, _)| start);
        match (by, toward) {
            (By::Letter, Toward::Start) => self.letter_before(self.caret),
            (By::Letter, Toward::End) => self.letter_after(self.caret),
            (By::Word, Toward::Start) => {
                words.take_while(|start| *start < self.caret).last().unwrap_or(0)
            }
            (By::Word, Toward::End) => {
                words.find(|start| *start > self.caret).unwrap_or(self.text.len())
            }
            (By::Line, Toward::Start) => 0,
            (By::Line, Toward::End) => self.text.len(),
        }
    }

    fn letter_before(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor.prev_boundary(&self.text, 0).ok().flatten().unwrap_or(0)
    }

    fn letter_after(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor.next_boundary(&self.text, 0).ok().flatten().unwrap_or(self.text.len())
    }

    /// The same offset, or the next one before it that does not split a letter.
    fn on_boundary(&self, offset: usize) -> usize {
        if offset >= self.text.len() {
            return self.text.len();
        }
        let starts = self.text.grapheme_indices(true).map(|(start, _)| start);
        starts.take_while(|start| *start <= offset).last().unwrap_or(0)
    }

    // Changing.

    /// Types or pastes: the text takes the place of what is selected.
    pub fn insert(&mut self, text: &str) {
        self.replace(None, text);
    }

    /// What an input method or Windows puts in: in `range`, or in the place of
    /// what was being composed, or of what is selected.
    pub fn replace(&mut self, range: Option<Range<usize>>, text: &str) {
        let composed = self.marked.take();
        let kind = match (&composed, &range) {
            (Some(_), _) => Kind::Composing,
            (None, None) if text.graphemes(true).nth(1).is_none() => Kind::Typing,
            _ => Kind::Other,
        };
        let range = range.or(composed).unwrap_or(self.selection());
        self.change(kind, range, &one_line(text));
        if kind == Kind::Composing {
            self.last = None;
        }
    }

    /// Shows what an input method has so far. `selected` is inside `text`.
    pub fn compose(&mut self, range: Option<Range<usize>>, text: &str, selected: Range<usize>) {
        let range = range.or(self.marked.clone()).unwrap_or(self.selection());
        let start = self.on_boundary(range.start);
        if self.marked.is_none() {
            self.last = None;
        }
        self.change(Kind::Composing, range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let inside = |offset: usize| start + offset.min(text.len());
        self.anchor = inside(selected.start);
        self.caret = inside(selected.end);
    }

    /// What was being composed is fine as it is.
    pub fn compose_no_more(&mut self) {
        self.marked = None;
        self.last = None;
    }

    pub fn erase(&mut self, toward: Toward, by: By) {
        let range = if self.selection().is_empty() {
            let to = self.beyond(toward, by);
            self.caret.min(to)..self.caret.max(to)
        } else {
            self.selection()
        };
        self.change(Kind::Erasing, range, "");
    }

    /// Takes the selected text out, for the clipboard.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text().to_string();
        if text.is_empty() {
            return None;
        }
        self.change(Kind::Other, self.selection(), "");
        Some(text)
    }

    fn change(&mut self, kind: Kind, range: Range<usize>, new: &str) {
        let (start, end) = (self.on_boundary(range.start), range.end.min(self.text.len()));
        let end = if self.text.is_char_boundary(end) { end.max(start) } else { start };
        if start == end && new.is_empty() {
            return;
        }
        if self.last != Some(kind) || kind == Kind::Other {
            self.before.push(self.now());
        }
        self.last = Some(kind);
        self.after.clear();
        self.text.replace_range(start..end, new);
        self.caret = start + new.len();
        self.anchor = self.caret;
    }

    fn now(&self) -> Step {
        Step { text: self.text.clone(), anchor: self.anchor, caret: self.caret }
    }

    pub fn undo(&mut self) {
        if let Some(step) = self.before.pop() {
            self.after.push(self.now());
            self.back_to(step);
        }
    }

    pub fn redo(&mut self) {
        if let Some(step) = self.after.pop() {
            self.before.push(self.now());
            self.back_to(step);
        }
    }

    fn back_to(&mut self, step: Step) {
        self.text = step.text;
        self.anchor = step.anchor;
        self.caret = step.caret;
        self.marked = None;
        self.last = None;
    }

    // Windows' way of counting.

    pub fn to_utf16(&self, offset: usize) -> usize {
        let before = self.text.char_indices().take_while(|(at, _)| *at < offset);
        before.map(|(_, letter)| letter.len_utf16()).sum()
    }

    pub fn from_utf16(&self, offset: usize) -> usize {
        let mut counted = 0;
        for (at, letter) in self.text.char_indices() {
            if counted >= offset {
                return at;
            }
            counted += letter.len_utf16();
        }
        self.text.len()
    }
}

/// A title has no lines. What is pasted may.
fn one_line(text: &str) -> String {
    text.split(char::is_control).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with `|` at the caret and `[` at the other end of the selection.
    fn shown(edit: &Edit) -> String {
        let mut text = edit.text().to_string();
        let mut marks = [(edit.caret, '|'), (edit.anchor, '[')];
        marks.sort();
        for (at, mark) in marks.into_iter().rev() {
            if mark == '|' || edit.anchor != edit.caret {
                text.insert(at, mark);
            }
        }
        text
    }

    fn at(text: &str, caret: usize) -> Edit {
        let mut edit = Edit::new(text);
        edit.go(caret, false);
        edit
    }

    #[test]
    fn a_rename_begins_with_everything_selected() {
        let mut edit = Edit::new("clip_1");
        assert_eq!(shown(&edit), "[clip_1|");
        edit.insert("A");
        edit.insert("ce");
        assert_eq!(shown(&edit), "Ace|");
    }

    #[test]
    fn arrows_move_by_what_a_person_calls_a_letter() {
        // An accent of its own, a family and a flag.
        let mut edit = at("e\u{301}👨‍👩‍👧🇹🇷x", 0);
        let mut places = vec![0];
        while edit.caret() < edit.text().len() {
            edit.step(Toward::End, By::Letter, false);
            places.push(edit.caret());
        }
        assert_eq!(places, [0, 3, 21, 29, 30]);
        for place in places.iter().rev() {
            assert_eq!(edit.caret(), *place);
            edit.step(Toward::Start, By::Letter, false);
        }
        assert_eq!(edit.caret(), 0);
        edit.go(10, false);
        assert_eq!(edit.caret(), 3, "never into the middle of one");
    }

    #[test]
    fn words_begin_where_windows_says_they_do() {
        let text = "Ace on  Ascent, 4v1";
        let mut edit = at(text, 0);
        for expected in [4, 8, 14, 16, 19, 19] {
            edit.step(Toward::End, By::Word, false);
            assert_eq!(edit.caret(), expected);
        }
        for expected in [16, 14, 8, 4, 0, 0] {
            edit.step(Toward::Start, By::Word, false);
            assert_eq!(edit.caret(), expected);
        }
        edit.select_word(9);
        assert_eq!(shown(&edit), "Ace on  [Ascent|, 4v1");
        edit.select_word(text.len());
        assert_eq!(edit.selected_text(), "4v1");
        let mut empty = Edit::new("");
        empty.select_word(0);
        assert_eq!(shown(&empty), "|");
    }

    #[test]
    fn shift_takes_the_selection_along() {
        let mut edit = at("abcdef", 3);
        edit.step(Toward::Start, By::Letter, true);
        edit.step(Toward::Start, By::Letter, true);
        assert_eq!(shown(&edit), "a|bc[def");
        assert!(edit.is_reversed());
        edit.step(Toward::End, By::Line, true);
        assert_eq!(shown(&edit), "abc[def|");
        edit.step(Toward::Start, By::Letter, false);
        assert_eq!(shown(&edit), "abc|def", "an arrow only leaves the selection");
        edit.select_all();
        edit.step(Toward::End, By::Letter, false);
        assert_eq!(shown(&edit), "abcdef|");
        edit.select_all();
        edit.step(Toward::Start, By::Line, false);
        assert_eq!(shown(&edit), "|abcdef");
    }

    #[test]
    fn erasing_takes_the_selection_or_what_is_beside_the_caret() {
        let mut edit = at("one two three", 7);
        edit.erase(Toward::Start, By::Letter);
        assert_eq!(shown(&edit), "one tw| three");
        edit.erase(Toward::Start, By::Word);
        assert_eq!(shown(&edit), "one | three");
        edit.erase(Toward::End, By::Word);
        assert_eq!(shown(&edit), "one |three");
        edit.erase(Toward::End, By::Letter);
        assert_eq!(shown(&edit), "one |hree");
        edit.select_all();
        edit.erase(Toward::End, By::Letter);
        assert_eq!(shown(&edit), "|");
        edit.erase(Toward::Start, By::Letter);
        edit.erase(Toward::End, By::Word);
        assert_eq!(shown(&edit), "|");
    }

    #[test]
    fn what_is_pasted_becomes_one_line() {
        let mut edit = at("ab", 1);
        edit.insert("one\r\ntwo\t\tthree\n");
        assert_eq!(shown(&edit), "aone two three|b");
        edit.insert("\u{1b}");
        assert_eq!(shown(&edit), "aone two three|b");
        assert_eq!(Edit::new("a\nb").text(), "a b");
    }

    #[test]
    fn cutting_hands_out_what_it_takes() {
        let mut edit = Edit::new("Ace on Ascent");
        edit.select_word(0);
        assert_eq!(edit.cut().as_deref(), Some("Ace"));
        assert_eq!(shown(&edit), "| on Ascent");
        assert_eq!(edit.cut(), None);
    }

    #[test]
    fn what_was_typed_in_one_go_is_taken_back_in_one_go() {
        let mut edit = Edit::new("old");
        for letter in ["n", "e", "w"] {
            edit.insert(letter);
        }
        edit.erase(Toward::Start, By::Letter);
        edit.erase(Toward::Start, By::Letter);
        assert_eq!(shown(&edit), "n|");
        edit.undo();
        assert_eq!(shown(&edit), "new|");
        edit.undo();
        assert_eq!(shown(&edit), "[old|");
        edit.undo();
        assert_eq!(shown(&edit), "[old|");
        edit.redo();
        assert_eq!(shown(&edit), "new|");
        edit.redo();
        edit.redo();
        assert_eq!(shown(&edit), "n|");
        edit.undo();
        edit.insert("s");
        edit.redo();
        assert_eq!(shown(&edit), "news|", "nothing to repeat after something new");
        // The caret was moved in between.
        edit.go(0, false);
        edit.insert("x");
        edit.insert("y");
        edit.undo();
        assert_eq!(shown(&edit), "|news");
    }

    #[test]
    fn an_input_method_composes_in_place() {
        let mut edit = at("ab", 1);
        edit.compose(None, "に", 3..3);
        assert_eq!((shown(&edit).as_str(), edit.marked()), ("aに|b", Some(1..4)));
        edit.compose(None, "にほ", 0..3);
        assert_eq!((shown(&edit).as_str(), edit.marked()), ("a[に|ほb", Some(1..7)));
        edit.replace(None, "日本");
        assert_eq!((shown(&edit).as_str(), edit.marked()), ("a日本|b", None));
        edit.undo();
        assert_eq!(shown(&edit), "a|b", "the whole word at once");
        edit.compose(None, "に", 3..3);
        edit.compose(None, "", 0..0);
        assert_eq!((shown(&edit).as_str(), edit.marked()), ("a|b", None));
        edit.compose(None, "に", 3..3);
        edit.compose_no_more();
        edit.insert("x");
        assert_eq!(shown(&edit), "aにx|b");
    }

    #[test]
    fn windows_counts_otherwise() {
        let edit = Edit::new("a👍ü日");
        for (bytes, units) in [(0, 0), (1, 1), (5, 3), (7, 4), (10, 5)] {
            assert_eq!(edit.to_utf16(bytes), units);
            assert_eq!(edit.from_utf16(units), bytes);
        }
        assert_eq!(edit.from_utf16(2), 5, "half of a pair");
        assert_eq!(edit.from_utf16(99), 10);
    }

    /// Whatever an input method claims, nothing may break.
    #[test]
    fn ranges_from_outside_are_made_to_fit() {
        for start in 0..14 {
            for end in 0..14 {
                let mut edit = Edit::new("a👍ü日");
                edit.replace(Some(start..end), "x");
                edit.compose(Some(start..end), "yz", end..start);
                edit.erase(Toward::Start, By::Word);
                assert!(edit.caret() <= edit.text().len());
            }
        }
    }
}
