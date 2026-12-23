//! Icons, compiled into the program.
//!
//! gpui fills the shape of an `svg()` with the element's text colour, so the
//! shapes here only have to be opaque. The ones that are not the logo or a
//! window button are from Lucide (ISC licence).

use std::borrow::Cow;

use gpui::{AssetSource, Div, SharedString, Svg, div, prelude::*, px, svg};

use super::theme::{Color, LIVE};

pub const ALERT: &str = "icons/alert.svg";
pub const CHECK: &str = "icons/check.svg";
pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub const CHEVRON_LEFT: &str = "icons/chevron-left.svg";
pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
pub const CHIP: &str = "icons/chip.svg";
pub const CLIPS: &str = "icons/clips.svg";
pub const COPY: &str = "icons/copy.svg";
pub const DOWNLOAD: &str = "icons/download.svg";
pub const FOLDER: &str = "icons/folder.svg";
pub const FULLSCREEN: &str = "icons/fullscreen.svg";
pub const FULLSCREEN_EXIT: &str = "icons/fullscreen-exit.svg";
pub const MINUS: &str = "icons/minus.svg";
pub const MONITOR: &str = "icons/monitor.svg";
pub const MORE: &str = "icons/more.svg";
pub const PAUSE: &str = "icons/pause.svg";
pub const PENCIL: &str = "icons/pencil.svg";
pub const PLAY: &str = "icons/play.svg";
/// The same for the middle of a circle.
pub const PLAY_ROUND: &str = "icons/play-round.svg";
pub const PLUS: &str = "icons/plus.svg";
pub const POWER: &str = "icons/power.svg";
pub const REFRESH: &str = "icons/refresh.svg";
pub const SELECT: &str = "icons/select.svg";
pub const SEND: &str = "icons/send.svg";
pub const SETTINGS: &str = "icons/settings.svg";
pub const SHOTS: &str = "icons/shots.svg";
pub const SHRINK: &str = "icons/shrink.svg";
pub const SPEAKER: &str = "icons/speaker.svg";
pub const SPEAKER_LOW: &str = "icons/speaker-low.svg";
pub const SPEAKER_OFF: &str = "icons/speaker-off.svg";
pub const STAR: &str = "icons/star.svg";
pub const STAR_FILLED: &str = "icons/star-filled.svg";
pub const TRASH: &str = "icons/trash.svg";
pub const TRIM: &str = "icons/trim.svg";
pub const MINIMIZE: &str = "window/minimize.svg";
pub const MAXIMIZE: &str = "window/maximize.svg";
pub const RESTORE: &str = "window/restore.svg";
pub const CLOSE: &str = "window/close.svg";

/// As Lucide draws them: lines of one width.
macro_rules! lucide {
    ($shapes:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $shapes,
            "</svg>"
        )
    };
}

/// Shapes that are filled.
macro_rules! filled {
    ($shapes:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#,
            $shapes,
            "</svg>"
        )
    };
}

const FILES: &[(&str, &str)] = &[
    // The logo, one file per colour. The whole of it is `assets/logo.svg`.
    (
        "logo/deep.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="12 10 74 76"><path d="M12 18.39A7.96 7.96 0 0 1 23.76 11.4L34.7 17.35A2.5 2.5 0 0 1 36 19.55L36 76.45A2.5 2.5 0 0 1 34.7 78.65L23.76 84.6A7.96 7.96 0 0 1 12 77.61z"/></svg>"#,
    ),
    (
        "logo/blue.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="12 10 74 76"><path d="M42 25.54A2.5 2.5 0 0 1 45.7 23.34L58.7 30.42A2.5 2.5 0 0 1 60 32.61L60 63.39A2.5 2.5 0 0 1 58.7 65.58L45.7 72.66A2.5 2.5 0 0 1 42 70.46z"/></svg>"#,
    ),
    (
        "logo/cyan.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="12 10 74 76"><path d="M66 38.52A2.5 2.5 0 0 1 69.66 36.31L83.54 43.57A5 5 0 0 1 83.54 52.43L69.66 59.69A2.5 2.5 0 0 1 66 57.48z"/></svg>"#,
    ),
    (
        ALERT,
        lucide!(
            r#"<path d="M21.73 18l-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3zM12 9v4M12 17h.01"/>"#
        ),
    ),
    (CHECK, lucide!(r#"<path d="M20 6 9 17l-5-5"/>"#)),
    (CHEVRON_DOWN, lucide!(r#"<path d="M6 9l6 6 6-6"/>"#)),
    (CHEVRON_LEFT, lucide!(r#"<path d="M15 18l-6-6 6-6"/>"#)),
    (CHEVRON_RIGHT, lucide!(r#"<path d="M9 18l6-6-6-6"/>"#)),
    (
        CHIP,
        lucide!(
            r#"<rect x="7" y="7" width="10" height="10" rx="1.5"/><path d="M9 3v2M15 3v2M9 19v2M15 19v2M3 9h2M3 15h2M19 9h2M19 15h2"/>"#
        ),
    ),
    (
        CLIPS,
        lucide!(
            r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M7 3v18M17 3v18M3 7.5h4M3 12h18M3 16.5h4M17 7.5h4M17 16.5h4"/>"#
        ),
    ),
    (
        COPY,
        lucide!(
            r#"<rect x="8" y="8" width="14" height="14" rx="2"/><path d="M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2"/>"#
        ),
    ),
    (DOWNLOAD, lucide!(r#"<path d="M12 3v12M7 10l5 5 5-5M4 20h16"/>"#)),
    (
        FOLDER,
        lucide!(
            r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#
        ),
    ),
    (FULLSCREEN, lucide!(r#"<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>"#)),
    (FULLSCREEN_EXIT, lucide!(r#"<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>"#)),
    (MINUS, lucide!(r#"<path d="M5 12h14"/>"#)),
    (
        MONITOR,
        lucide!(r#"<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8M12 17v4"/>"#),
    ),
    (
        MORE,
        filled!(
            r#"<circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/>"#
        ),
    ),
    (
        PAUSE,
        filled!(
            r#"<rect x="6.5" y="5" width="4" height="14" rx="1"/><rect x="13.5" y="5" width="4" height="14" rx="1"/>"#
        ),
    ),
    (
        PENCIL,
        lucide!(
            r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4"/>"#
        ),
    ),
    (PLAY, filled!(r#"<path d="M8 5.5v13l10.5-6.5z"/>"#)),
    (PLAY_ROUND, filled!(r#"<path d="M9 6.2v11.6l9.2-5.8z"/>"#)),
    (PLUS, lucide!(r#"<path d="M5 12h14M12 5v14"/>"#)),
    (POWER, lucide!(r#"<path d="M12 2v10M18.4 6.6a9 9 0 1 1-12.77.04"/>"#)),
    (
        REFRESH,
        lucide!(
            r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5"/>"#
        ),
    ),
    (
        SELECT,
        lucide!(
            r#"<rect x="3.5" y="3.5" width="17" height="17" rx="4"/><path d="M8 12.5l2.8 2.8 5.7-5.8"/>"#
        ),
    ),
    (
        SEND,
        lucide!(
            r#"<path d="M12 15V4M7.5 8.5L12 4l4.5 4.5M5 14v4a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4"/>"#
        ),
    ),
    (
        SETTINGS,
        lucide!(
            r#"<path d="M20 7h-9M14 17H5"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>"#
        ),
    ),
    (
        SHOTS,
        lucide!(
            r#"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="M21 15l-3.09-3.09a2 2 0 0 0-2.82 0L6 21"/>"#
        ),
    ),
    (SHRINK, lucide!(r#"<path d="M4 14h6v6M20 10h-6V4M14 10l6-6M10 14l-6 6"/>"#)),
    (
        SPEAKER,
        lucide!(
            r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="#000" stroke="none"/><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11"/>"##
        ),
    ),
    (
        SPEAKER_LOW,
        lucide!(
            r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="#000" stroke="none"/><path d="M15.5 9a4 4 0 0 1 0 6"/>"##
        ),
    ),
    (
        SPEAKER_OFF,
        lucide!(
            r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="#000" stroke="none"/><path d="M16 9.5l5 5M21 9.5l-5 5"/>"##
        ),
    ),
    (
        STAR,
        lucide!(
            r#"<path d="M12 2.8l2.8 5.9 6.4.8-4.7 4.4 1.2 6.4L12 17.2l-5.7 3.1 1.2-6.4L2.8 9.5l6.4-.8z"/>"#
        ),
    ),
    (
        STAR_FILLED,
        filled!(
            r#"<path d="M12 2.8l2.8 5.9 6.4.8-4.7 4.4 1.2 6.4L12 17.2l-5.7 3.1 1.2-6.4L2.8 9.5l6.4-.8z"/>"#
        ),
    ),
    (
        TRASH,
        lucide!(
            r#"<path d="M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#
        ),
    ),
    (
        TRIM,
        lucide!(
            r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4L8.12 15.88M14.47 14.48L20 20M8.12 8.12L12 12"/>"#
        ),
    ),
    (
        MINIMIZE,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0 5.5h10" stroke="#000"/></svg>"##,
    ),
    (
        MAXIMIZE,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0.5" y="0.5" width="9" height="9" rx="1.5" fill="none" stroke="#000"/></svg>"##,
    ),
    (
        RESTORE,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000"><rect x="0.5" y="2.5" width="7" height="7" rx="1.2"/><path d="M2.5 2.5V1.8A1.3 1.3 0 0 1 3.8 0.5H8.2A1.3 1.3 0 0 1 9.5 1.8V6.2A1.3 1.3 0 0 1 8.2 7.5H7.5"/></svg>"##,
    ),
    (
        CLOSE,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="#000"/></svg>"##,
    ),
];

/// Hands the files above to gpui.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let found = FILES.iter().find(|(name, _)| *name == path);
        Ok(found.map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let names = FILES.iter().map(|(name, _)| *name).filter(|name| name.starts_with(path));
        Ok(names.map(SharedString::from).collect())
    }
}

pub fn icon(path: &'static str, size: f32, color: Color) -> Svg {
    svg().path(path).flex_none().size(px(size)).text_color(color)
}

/// The logo: one layer per colour.
pub fn logo(height: f32) -> Div {
    let layer = |path: &'static str| svg().path(path).absolute().inset_0().size_full();
    div()
        .relative()
        .flex_none()
        .w(px(height * 74.0 / 76.0))
        .h(px(height))
        .child(layer("logo/deep.svg").text_color(gpui::rgb(0x095DED)))
        .child(layer("logo/blue.svg").text_color(gpui::rgb(0x3D8BFF)))
        .child(layer("logo/cyan.svg").text_color(LIVE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gpui only logs a missing icon, and an empty spot is easily overlooked.
    #[test]
    fn every_icon_has_a_file() {
        for path in [
            ALERT,
            CHECK,
            CHEVRON_DOWN,
            CHEVRON_LEFT,
            CHEVRON_RIGHT,
            CHIP,
            CLIPS,
            COPY,
            DOWNLOAD,
            FOLDER,
            FULLSCREEN,
            FULLSCREEN_EXIT,
            MINUS,
            MONITOR,
            MORE,
            PAUSE,
            PENCIL,
            PLAY,
            PLAY_ROUND,
            PLUS,
            POWER,
            REFRESH,
            SELECT,
            SEND,
            SETTINGS,
            SHOTS,
            SHRINK,
            SPEAKER,
            SPEAKER_LOW,
            SPEAKER_OFF,
            STAR,
            STAR_FILLED,
            TRASH,
            TRIM,
            MINIMIZE,
            MAXIMIZE,
            RESTORE,
            CLOSE,
        ] {
            assert!(Icons.load(path).is_ok_and(|file| file.is_some()), "{path}");
        }
        for (path, svg) in FILES {
            assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"), "{path}");
        }
    }
}
