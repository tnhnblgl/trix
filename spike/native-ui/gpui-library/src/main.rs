//! Phase 0 spike: Trix's library screen in direction A ("Studio"), drawn
//! with gpui and fed by the real clip library on disk.
//!
//! It exists to be measured against the current WebView2 window: exe size,
//! memory, time to first content, idle CPU, and how the text and thumbnails
//! look. The status capsule is static here; nothing talks to the daemon.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod library;
mod thumbs;

use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, Div, FontWeight, ListAlignment, ListScrollEvent, ListState,
    ObjectFit, RenderImage, SharedString, Stateful, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, div, img, list, prelude::*, px, relative, rgb, rgba, size,
    svg,
};
use gpui_platform::application;

use library::{Library, Row};
use thumbs::{Kind, Lookup, ThumbCache};

// Palette, direction A.
const BG: u32 = 0x0D0E11;
const SURFACE: u32 = 0x14161A;
const RAISED: u32 = 0x1B1E24;
const RAISED_HOVER: u32 = 0x232730;
const TEXT: u32 = 0xF2F4F7;
const DIM: u32 = 0xA0A7B4;
const FAINT: u32 = 0x8A93A3;
const ACCENT: u32 = 0x3D8BFF;
const ACCENT_HOVER: u32 = 0x5C9DFF;
const ON_ACCENT: u32 = 0x06122B;
const LIVE: u32 = 0x0AE7FB;
const LIVE_TEXT: u32 = 0x9FF6FF;
const FAV: u32 = 0xF5C451;
const CLOSE_HOVER: u32 = 0xC42B1C;
// Translucent whites, as 0xRRGGBBAA.
const LINE: u32 = 0xFFFFFF0F;
const EDGE: u32 = 0xFFFFFF17;
const WASH: u32 = 0xFFFFFF14;

// Spacing: every gap and padding in the window is one of these.
const S0: f32 = 2.0;
const S1: f32 = 4.0;
const S2: f32 = 8.0;
const S3: f32 = 12.0;
const S4: f32 = 16.0;
const S6: f32 = 24.0;
const S8: f32 = 32.0;

// Type: five sizes.
const T_META: f32 = 12.0;
const T_BODY: f32 = 13.0;
const T_LABEL: f32 = 14.0;
const T_HEAD: f32 = 18.0;
const T_HERO: f32 = 28.0;

const TEXT_FONT: &str = "Segoe UI Variable Text";
const DISPLAY_FONT: &str = "Segoe UI Variable Display";

const TITLEBAR_H: f32 = 48.0;
const CAPTION_W: f32 = 46.0;
const MIN_CARD_W: f32 = 220.0;
const HERO_W: f32 = 448.0;
/// The recordings are 16:10, and so are their thumbnails.
const THUMB_RATIO: f32 = 1.6;
/// Enough for every card on screen plus the overdraw above and below it.
const RESIDENT_THUMBS: usize = 72;

struct LibraryView {
    lib: Library,
    rows: Vec<Row>,
    columns: usize,
    card_w: f32,
    list: ListState,
    thumbs: ThumbCache,
}

impl LibraryView {
    fn new(cx: &mut Context<Self>) -> Self {
        let lib = Library::load(&library::default_dir());
        let columns = 4;
        let rows = lib.rows(columns);
        let list = ListState::new(rows.len(), ListAlignment::Top, px(480.0));
        // Re-render on scroll so the scrollbar thumb follows.
        list.set_scroll_handler(cx.listener(|_, _: &ListScrollEvent, _, cx| cx.notify()));
        Self { lib, rows, columns, card_w: MIN_CARD_W, list, thumbs: ThumbCache::new(RESIDENT_THUMBS) }
    }

    /// Picks the column count for the window width, and rebuilds the rows
    /// when it changes.
    fn fit_columns(&mut self, window: &Window) {
        let content = (window.viewport_size().width.as_f32() - 2.0 * S8).max(MIN_CARD_W);
        let columns = (((content + S4) / (MIN_CARD_W + S4)).floor() as usize).clamp(2, 6);
        self.card_w = (content - S4 * (columns - 1) as f32) / columns as f32;
        if columns != self.columns {
            self.columns = columns;
            self.rows = self.lib.rows(columns);
            self.list.reset(self.rows.len());
        }
    }

    /// The thumbnail for a clip if it is decoded; otherwise starts decoding
    /// it in the background and returns `None` for this frame.
    fn thumb(&mut self, ix: usize, kind: Kind, width: f32, window: &Window, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let key = (ix, kind);
        match self.thumbs.lookup(key) {
            Lookup::Ready(image) => return Some(image),
            Lookup::Wait => return None,
            Lookup::Missing => {}
        }
        self.thumbs.start(key);
        let path = self.lib.clips[ix].thumb.clone();
        let device_w = (width * window.scale_factor()).round() as u32;
        cx.spawn(async move |this, cx| {
            let image = cx.background_executor().spawn(async move { thumbs::decode(&path, device_w) }).await;
            this.update(cx, |this, cx| {
                this.thumbs.finish(key, image);
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.rows[ix] {
            Row::Hero => self.hero(window, cx),
            Row::Day { label, detail, first } => day_heading(label.clone(), detail.clone(), *first),
            &Row::Cards { start, len } => {
                let (columns, card_w) = (self.columns, self.card_w);
                let cards: Vec<AnyElement> = (start..start + len).map(|clip| self.card(clip, window, cx)).collect();
                div()
                    .px(px(S8))
                    .pb(px(S6))
                    .flex()
                    .gap(px(S4))
                    .children(cards)
                    // Keep a short last row's cards the same width as the rest.
                    .children((len..columns).map(|_| div().w(px(card_w)).flex_none()))
                    .into_any_element()
            }
            Row::End => div().h(px(S8)).into_any_element(),
        }
    }

    fn hero(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let thumb = self.thumb(0, Kind::Hero, HERO_W, window, cx);
        let clip = &self.lib.clips[0];
        let eyebrow = format!("LATEST CLIP · {}", library::ago(self.lib.now, clip.stamp).to_uppercase());
        let meta = format!(
            "{} · {}×{} · {} fps · {}",
            library::duration(clip.duration_ms),
            clip.width,
            clip.height,
            clip.fps,
            library::size(clip.bytes)
        );
        let encoder = format!("Encoded on your GPU · {}", clip.encoder);

        div()
            .px(px(S8))
            .pt(px(S8))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S8))
                    .pb(px(S8))
                    .border_b_1()
                    .border_color(rgba(LINE))
                    .child(
                        div()
                            .id("hero-thumb")
                            .group("hero")
                            .relative()
                            .flex_none()
                            .w(px(HERO_W))
                            .h(px(HERO_W / THUMB_RATIO))
                            .rounded(px(12.0))
                            .bg(rgb(SURFACE))
                            .cursor_pointer()
                            .children(thumb.map(|image| picture(image, 12.0)))
                            .child(
                                div().absolute().inset_0().flex().items_center().justify_center().child(
                                    div()
                                        .size(px(56.0))
                                        .rounded_full()
                                        .bg(rgba(0xFFFFFFF0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("icons/play.svg", 24.0, rgb(BG))),
                                ),
                            )
                            .child(hover_ring("hero", 12.0))
                            .child(duration_badge(library::duration(clip.duration_ms), S3)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(S2))
                            .child(
                                div()
                                    .text_size(px(T_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(FAINT))
                                    .child(eyebrow),
                            )
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(T_HERO))
                                    .line_height(relative(1.15))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(clip.title.clone()),
                            )
                            .child(div().text_size(px(T_LABEL)).text_color(rgb(DIM)).child(meta))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(S2))
                                    .text_size(px(T_BODY))
                                    .text_color(rgb(FAINT))
                                    .child(icon("icons/chip.svg", 16.0, rgb(FAINT)))
                                    .child(encoder),
                            )
                            .child(
                                div()
                                    .pt(px(S2))
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(S2))
                                    .child(button("play", "Play", Some("icons/play.svg"), true))
                                    .child(button("trim", "Trim", Some("icons/trim.svg"), false))
                                    .child(button("folder", "Show in folder", Some("icons/folder.svg"), false))
                                    .child(
                                        div()
                                            .id("more")
                                            .size(px(36.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(rgba(EDGE))
                                            .bg(rgb(RAISED))
                                            .hover(|s| s.bg(rgb(RAISED_HOVER)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon("icons/more.svg", 16.0, rgb(TEXT))),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn card(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let thumb = self.thumb(ix, Kind::Card, self.card_w, window, cx);
        let clip = &self.lib.clips[ix];
        let meta = format!("{} · {}", clip.stamp.clock(), library::size(clip.bytes));

        div()
            .id(("card", ix))
            .group("card")
            .w(px(self.card_w))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(S2))
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(self.card_w / THUMB_RATIO))
                    .rounded(px(10.0))
                    .bg(rgb(SURFACE))
                    .children(thumb.map(|image| picture(image, 10.0)))
                    .child(hover_ring("card", 10.0))
                    .child(duration_badge(library::duration(clip.duration_ms), S2)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S1))
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(clip.favorite, |row| row.child(icon("icons/star.svg", 13.0, rgb(FAV))))
                            .child(div().min_w_0().truncate().child(clip.title.clone())),
                    )
                    .child(div().text_size(px(T_META)).text_color(rgb(FAINT)).child(meta)),
            )
            .into_any_element()
    }

    fn titlebar(&self, window: &Window) -> impl IntoElement {
        let maximized = window.is_maximized();
        div()
            .h(px(TITLEBAR_H))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgba(LINE))
            // The drag areas are siblings of the controls, never their parents:
            // a control inside a drag area would be swallowed by the caption.
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .pl(px(S4))
                    .pr(px(S4))
                    .window_control_area(WindowControlArea::Drag)
                    .child(logo(20.0))
                    .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("Trix")),
            )
            .child(
                div()
                    .flex()
                    .gap(px(S0))
                    .child(tab("tab-clips", "Clips", true))
                    .child(tab("tab-shots", "Shots", false))
                    .child(tab("tab-settings", "Settings", false)),
            )
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .child(status_capsule())
            .child(div().w(px(S3)).h_full().window_control_area(WindowControlArea::Drag))
            .child(caption_button("cap-min", "window/minimize.svg", WindowControlArea::Min, false))
            .child(caption_button(
                "cap-max",
                if maximized { "window/restore.svg" } else { "window/maximize.svg" },
                WindowControlArea::Max,
                false,
            ))
            .child(caption_button("cap-close", "window/close.svg", WindowControlArea::Close, true))
    }

    fn scrollbar(&self) -> Option<impl IntoElement> {
        let max = self.list.max_offset_for_scrollbar().y.as_f32();
        let view = self.list.viewport_bounds().size.height.as_f32();
        if max <= 0.0 || view <= 0.0 {
            return None;
        }
        let at = (-self.list.scroll_px_offset_for_scrollbar().y.as_f32() / max).clamp(0.0, 1.0);
        let thumb = (view * view / (view + max)).max(S8);
        Some(
            div()
                .absolute()
                .top(px((view - thumb) * at))
                .right(px(S0))
                .w(px(6.0))
                .h(px(thumb))
                .rounded_full()
                .bg(rgba(0xFFFFFF26)),
        )
    }
}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.thumbs.take_evicted() {
            window.drop_image(image).ok();
        }
        self.fit_columns(window);

        let body = if self.lib.clips.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(S2))
                .child(div().text_size(px(T_HEAD)).font_weight(FontWeight::SEMIBOLD).child("No clips yet"))
                .child(div().text_color(rgb(DIM)).child("Press Alt+F10 in a game to save the last 15 seconds."))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .relative()
                .child(
                    list(self.list.clone(), cx.processor(|this, ix: usize, window, cx| this.render_row(ix, window, cx)))
                        .size_full(),
                )
                .children(self.scrollbar())
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(TEXT_FONT)
            .text_size(px(T_BODY))
            .line_height(relative(1.4))
            .child(self.titlebar(window))
            .child(body)
    }
}

/// A decoded thumbnail filling its (relative) parent.
fn picture(image: Arc<RenderImage>, radius: f32) -> impl IntoElement {
    img(image).absolute().inset_0().size_full().rounded(px(radius)).object_fit(ObjectFit::Cover)
}

/// The accent outline a thumbnail gets while its card is hovered.
fn hover_ring(group: &'static str, radius: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .border_2()
        .border_color(gpui::transparent_black())
        .group_hover(group, |s| s.border_color(rgba(0x3D8BFFB3)))
}

fn duration_badge(text: String, inset: f32) -> impl IntoElement {
    div()
        .absolute()
        .right(px(inset))
        .bottom(px(inset))
        .px(px(S2))
        .py(px(S0))
        .rounded(px(6.0))
        .bg(rgba(0x0000009E))
        .text_color(rgb(0xFFFFFF))
        .text_size(px(T_META))
        .child(text)
}

fn icon(path: &'static str, size_px: f32, color: impl Into<gpui::Hsla>) -> impl IntoElement {
    svg().path(path).flex_none().size(px(size_px)).text_color(color)
}

/// The three-colour mark: one tinted layer per colour.
fn logo(height: f32) -> impl IntoElement {
    let width = height * 562.0 / 494.0;
    let layer = |path: &'static str, color: u32| svg().path(path).absolute().inset_0().size_full().text_color(rgb(color));
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .child(layer("logo/frame.svg", 0xE8ECF2))
        .child(layer("logo/blue.svg", 0x095DED))
        .child(layer("logo/cyan.svg", LIVE))
}

fn tab(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(S3))
        .py(px(6.0))
        .rounded(px(8.0))
        .text_size(px(T_BODY))
        .cursor_pointer()
        .map(|tab| {
            if active {
                tab.bg(rgba(WASH)).text_color(rgb(TEXT)).font_weight(FontWeight::SEMIBOLD)
            } else {
                tab.text_color(rgb(DIM)).hover(|s| s.text_color(rgb(TEXT)).bg(rgba(0xFFFFFF0A)))
            }
        })
        .child(label)
}

fn button(id: &'static str, label: &'static str, icon_path: Option<&'static str>, primary: bool) -> Stateful<Div> {
    let fg = if primary { ON_ACCENT } else { TEXT };
    div()
        .id(id)
        .h(px(36.0))
        .pl(px(S3))
        .pr(px(S4))
        .rounded(px(8.0))
        .flex()
        .items_center()
        .gap(px(S2))
        .cursor_pointer()
        .text_color(rgb(fg))
        .map(|b| {
            if primary {
                b.bg(rgb(ACCENT)).font_weight(FontWeight::SEMIBOLD).hover(|s| s.bg(rgb(ACCENT_HOVER)))
            } else {
                b.bg(rgb(RAISED)).border_1().border_color(rgba(EDGE)).hover(|s| s.bg(rgb(RAISED_HOVER)))
            }
        })
        .children(icon_path.map(|path| icon(path, 16.0, rgb(fg))))
        .child(label)
}

fn day_heading(label: SharedString, detail: SharedString, first: bool) -> AnyElement {
    let ghost = |id: &'static str| {
        div()
            .id(id)
            .h(px(28.0))
            .px(px(S2))
            .rounded(px(8.0))
            .flex()
            .items_center()
            .gap(px(S1))
            .text_size(px(T_BODY))
            .text_color(rgb(DIM))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xFFFFFF0A)).text_color(rgb(TEXT)))
    };
    // A list row is only as wide as its content unless told otherwise, and
    // then the spacer below has no room to push the controls to the edge.
    div()
        .w_full()
        .px(px(S8))
        .pt(px(S6))
        .pb(px(S3))
        .flex()
        .items_center()
        .gap(px(S3))
        .child(div().text_size(px(T_HEAD)).font_weight(FontWeight::SEMIBOLD).child(label))
        .child(div().text_size(px(T_META)).text_color(rgb(FAINT)).child(detail))
        .child(div().flex_1())
        .when(first, |row| {
            row.child(ghost("select").child(icon("icons/select.svg", 16.0, rgb(DIM))).child("Select"))
                .child(ghost("sort").child("Newest first").child(icon("icons/chevron-down.svg", 14.0, rgb(DIM))))
        })
        .into_any_element()
}

/// Replay-buffer state. Static in the spike: the real one follows the
/// daemon's `stats` events.
fn status_capsule() -> impl IntoElement {
    div()
        .id("capsule")
        .h(px(28.0))
        .pl(px(S3))
        .pr(px(S3))
        .flex()
        .items_center()
        .gap(px(S2))
        .rounded_full()
        .border_1()
        .border_color(rgba(0x0AE7FB52))
        .bg(rgba(0x0AE7FB14))
        .text_size(px(T_META))
        .text_color(rgb(LIVE_TEXT))
        .cursor_pointer()
        .child(div().size(px(8.0)).rounded_full().bg(rgb(LIVE)))
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Armed"))
        .child(
            div()
                .w(px(48.0))
                .h(px(S1))
                .rounded_full()
                .bg(rgba(0x0AE7FB33))
                .child(div().h_full().w(relative(0.68)).rounded_full().bg(rgb(LIVE))),
        )
        .child("10.2 / 15 s")
}

/// A caption button. The OS handles the click and, on the maximise button,
/// shows Windows 11's snap layouts.
fn caption_button(id: &'static str, path: &'static str, area: WindowControlArea, close: bool) -> impl IntoElement {
    div()
        .id(id)
        .group(id)
        .w(px(CAPTION_W))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .hover(move |s| s.bg(if close { rgb(CLOSE_HOVER).into() } else { gpui::Hsla::from(rgba(WASH)) }))
        .child(
            svg()
                .path(path)
                .flex_none()
                .size(px(10.0))
                .text_color(rgb(DIM))
                .group_hover(id, |s| s.text_color(rgb(0xFFFFFF))),
        )
}

fn main() {
    application().with_assets(assets::Icons).run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Trix".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(880.0), px(560.0))),
                app_id: Some("Trix".into()),
                ..Default::default()
            },
            |_, cx| cx.new(LibraryView::new),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
