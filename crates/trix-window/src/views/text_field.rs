//! A text field of one line. What the keys do to the text is decided by
//! [`Edit`]; this draws it and brings it the keys, the mouse, the clipboard and
//! what an input method says.
//!
//! The frame around it, its size and its type are up to whoever shows it.

use std::ops::Range;

use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, ContentMask, Context, DispatchPhase, Div, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point, Render, Role, ShapedLine,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill,
    point, prelude::*, px, relative, size,
};

use super::menu::{Item, Menu, MenuEvent, at_pointer};
use super::theme::*;
use crate::model::edit::{By, Edit, Toward};

pub struct TextField {
    edit: Edit,
    label: SharedString,
    focus: FocusHandle,
    /// The text as it was drawn last, and where its beginning was.
    drawn: Option<(ShapedLine, Bounds<Pixels>)>,
    /// How much of the beginning is out of sight, because the text is longer
    /// than the field.
    out: Pixels,
    /// Caret and width for which `out` is right.
    out_for: Option<(usize, Pixels)>,
    /// The left button went down on it and is still held.
    dragging: bool,
    menu: Option<(Entity<Menu>, Point<Pixels>)>,
}

pub enum TextFieldEvent {
    /// Enter, or the keyboard went elsewhere.
    Finished,
    /// Esc.
    Cancelled,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    /// Has the keyboard at once, with everything selected.
    pub fn new(
        label: impl Into<SharedString>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        cx.on_blur(&focus, window, |field, _, cx| {
            // Its own menu only borrows the keyboard.
            if field.menu.is_none() {
                cx.emit(TextFieldEvent::Finished);
            }
        })
        .detach();
        Self {
            edit: Edit::new(text),
            label: label.into(),
            focus,
            drawn: None,
            out: px(0.0),
            out_for: None,
            dragging: false,
            menu: None,
        }
    }

    /// As if that had been typed over what was selected.
    pub fn typed(mut self, text: &str) -> Self {
        self.edit.insert(text);
        self
    }

    pub fn text(&self) -> &str {
        self.edit.text()
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Keys belong to it. Its menu counts as well.
    pub fn has_keyboard(&self, window: &Window) -> bool {
        self.menu.is_some() || self.focus.is_focused(window)
    }

    // What the user does.

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let held = key.modifiers;
        // AltGr is Ctrl and Alt to Windows. With it, keys type characters.
        if held.alt || held.platform {
            return;
        }
        let by = if held.control { By::Word } else { By::Letter };
        match (key.key.as_str(), held.control, held.shift) {
            ("left", _, select) => self.edit.step(Toward::Start, by, select),
            ("right", _, select) => self.edit.step(Toward::End, by, select),
            ("home", _, select) => self.edit.step(Toward::Start, By::Line, select),
            ("end", _, select) => self.edit.step(Toward::End, By::Line, select),
            ("a", true, false) => self.edit.select_all(),
            ("backspace", ..) => self.edit.erase(Toward::Start, by),
            ("delete", false, true) | ("x", true, false) => self.cut(cx),
            ("delete", ..) => self.edit.erase(Toward::End, by),
            ("c", true, false) | ("insert", true, false) => self.copy(cx),
            ("v", true, false) | ("insert", false, true) => self.paste(cx),
            ("z", true, false) => self.edit.undo(),
            ("y", true, false) | ("z", true, true) => self.edit.redo(),
            ("enter", ..) => cx.emit(TextFieldEvent::Finished),
            ("escape", ..) => cx.emit(TextFieldEvent::Cancelled),
            ("menu", false, false) | ("f10", false, true) => {
                let caret = self.x_of(self.edit.caret());
                let at = self.drawn.as_ref().map(|(_, bounds)| bounds.bottom_left());
                self.open_menu(at.unwrap_or_default() + point(caret, px(S1)), true, window, cx);
            }
            // Everything else may type something. Windows is only asked what
            // once nobody wanted the key.
            _ => return,
        }
        cx.stop_propagation();
        self.changed(window, cx);
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.edit.cut() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let text = self.edit.selected_text();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = text_to_paste(cx) {
            self.edit.insert(&text);
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Not for what is around it: a double click selects a word and opens
        // nothing.
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        let at = self.offset_at(event.position.x);
        match event.click_count {
            1 => self.edit.go(at, event.modifiers.shift),
            2 => self.edit.select_word(at),
            _ => self.edit.select_all(),
        }
        self.dragging = event.click_count == 1;
        self.changed(window, cx);
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.dragging &= event.dragging();
        if self.dragging {
            self.edit.go(self.offset_at(event.position.x), true);
            self.changed(window, cx);
        }
    }

    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nothing_selected = self.edit.selection().is_empty();
        let items = vec![
            Item::new("Cut").keys("Ctrl+X").resting(nothing_selected),
            Item::new("Copy").keys("Ctrl+C").resting(nothing_selected),
            Item::new("Paste").keys("Ctrl+V").resting(text_to_paste(cx).is_none()),
            Item::new("Select all").keys("Ctrl+A").resting(self.text().is_empty()),
        ];
        window.focus(&self.focus, cx);
        let menu = cx.new(|cx| Menu::new(items, by_key, window, cx));
        cx.subscribe_in(&menu, window, |field, _, event, window, cx| {
            field.menu = None;
            match event {
                MenuEvent::Chosen(0) => field.cut(cx),
                MenuEvent::Chosen(1) => field.copy(cx),
                MenuEvent::Chosen(2) => field.paste(cx),
                MenuEvent::Chosen(_) => field.edit.select_all(),
                MenuEvent::Closed => {}
            }
            // The keyboard may have gone somewhere else than back here.
            if !field.focus.is_focused(window) {
                cx.emit(TextFieldEvent::Finished);
            }
            field.changed(window, cx);
        })
        .detach();
        self.menu = Some((menu, at));
        cx.notify();
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    // Between places in the text and places on the screen.

    /// From the left edge of the field.
    fn x_of(&self, offset: usize) -> Pixels {
        self.drawn.as_ref().map_or(px(0.0), |(line, _)| line.x_for_index(offset) - self.out)
    }

    fn offset_at(&self, x: Pixels) -> usize {
        let Some((line, bounds)) = &self.drawn else { return 0 };
        line.closest_index_for_x(x - bounds.left() + self.out)
    }

    /// Scrolls the text so that the caret is in sight. Not before it has moved:
    /// a long title is shown from its beginning.
    fn follow_caret(&mut self, line: &ShapedLine, width: Pixels) {
        let now = (self.edit.caret(), width);
        if self.out_for.is_some_and(|before| before != now) {
            let caret = line.x_for_index(now.0);
            self.out = self.out.min(caret).max(caret + CARET - width);
        }
        self.out = self.out.min(line.width() + CARET - width).max(px(0.0));
        self.out_for = Some(now);
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.edit.from_utf16(range.start)..self.edit.from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.edit.to_utf16(range.start)..self.edit.to_utf16(range.end)
    }
}

fn text_to_paste(cx: &App) -> Option<String> {
    cx.read_from_clipboard()?.text().filter(|text| !text.is_empty())
}

/// What an input method asks for and does. It counts in UTF-16.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        *actual = Some(self.range_to_utf16(&range));
        self.text().get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.edit.selection()),
            reversed: self.edit.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range);
        self.edit.go(range.start, false);
        self.edit.go(range.end, true);
        self.changed(window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.edit.to_utf16(self.text().len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit.marked().map(|range| self.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.compose_no_more();
        self.changed(window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.range_from_utf16(&range));
        self.edit.replace(range, text);
        self.changed(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.range_from_utf16(&range));
        // Counted inside what is put in.
        let inside = Edit::new(text);
        let selected = selected.map_or(text.len()..text.len(), |range| {
            inside.from_utf16(range.start)..inside.from_utf16(range.end)
        });
        self.edit.compose(range, text, selected);
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        Some(Bounds::from_corners(
            point(bounds.left() + self.x_of(range.start), bounds.top()),
            point(bounds.left() + self.x_of(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.edit.to_utf16(self.offset_at(point.x)))
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("text")
            .debug_selector(|| "text".to_string())
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .aria_value(self.text().to_string())
            .track_focus(&self.focus)
            .w_full()
            .cursor_text()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_aux_click(cx.listener(|field, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if event.is_right_click() {
                    field.open_menu(event.position(), false, window, cx);
                }
            }))
            .child(Line(cx.entity()))
            .children(self.menu.as_ref().map(|(menu, at)| at_pointer(menu, *at)))
    }
}

/// A title or a name while it is being changed. Its letters stay where they were.
pub fn in_place(field: &Entity<TextField>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .mx(px(-6.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .bg(BACKGROUND)
        .shadow(vec![ring(ACCENT, 1.0)])
        .child(field.clone())
}

/// How wide the caret is. It does not blink: that would draw the window twice a
/// second.
const CARET: Pixels = px(1.5);

/// The text itself.
struct Line(Entity<TextField>);

struct Drawn {
    line: ShapedLine,
    /// The caret, or what is behind the selected text.
    mark: Option<PaintQuad>,
    origin: Point<Pixels>,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        // As high as the same text is outside of a field.
        style.size.height = window.pixel_snap(window.line_height()).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Drawn {
        let style = window.text_style();
        let size_of_type = style.font_size.to_pixels(window.rem_size());
        let field = self.0.read(cx);
        let text = SharedString::from(field.text().to_string());
        let marked = field.edit.marked().unwrap_or(0..0);
        // What an input method has not finished yet is underlined.
        let run = |len: usize, composing: bool| TextRun {
            len,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: composing.then(|| UnderlineStyle {
                color: Some(style.color),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: None,
        };
        let mut runs = vec![
            run(marked.start, false),
            run(marked.len(), true),
            run(text.len().saturating_sub(marked.end), false),
        ];
        runs.retain(|run| run.len > 0);
        let line = window.text_system().shape_line(text, size_of_type, &runs, None);

        let (selection, caret, out, focused) = self.0.update(cx, |field, _| {
            field.follow_caret(&line, bounds.size.width);
            let focused = field.focus.is_focused(window) || field.menu.is_some();
            (field.edit.selection(), field.edit.caret(), field.out, focused)
        });
        let origin = point(bounds.left() - out, bounds.top());
        let x = |offset| origin.x + line.x_for_index(offset);
        let mark = if selection.is_empty() {
            let caret = Bounds::new(point(x(caret), bounds.top()), size(CARET, bounds.size.height));
            fill(caret, Hsla::from(TEXT))
        } else {
            let (start, end) = (x(selection.start), x(selection.end));
            let behind =
                Bounds::from_corners(point(start, bounds.top()), point(end, bounds.bottom()));
            fill(behind, Hsla::from(ACCENT.at(0x73)))
        };
        Drawn { line, mark: focused.then_some(mark), origin }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Drawn,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(mark) = drawn.mark.take() {
                window.paint_quad(mark);
            }
            let height = window.line_height();
            // A letter that cannot be drawn is not worth a crash.
            let _ = drawn.line.paint(drawn.origin, height, TextAlign::Left, None, window, cx);
        });
        self.0.update(cx, |field, _| field.drawn = Some((drawn.line.clone(), bounds)));

        // The pointer may leave the field while the button is held.
        let field = self.0.downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = field.update(cx, |field, cx| field.drag(event, window, cx));
            }
        });
    }
}
