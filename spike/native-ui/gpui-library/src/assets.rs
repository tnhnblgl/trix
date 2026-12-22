//! Icons, compiled into the exe. gpui draws an `svg()` as a mask filled with
//! the element's text colour, so every shape here only needs to be opaque.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Icons;

const ICONS: &[(&str, &str)] = &[
    // The Trix mark, one file per colour so each part can be tinted.
    (
        "logo/frame.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="264 252 562 494"><path d="M397.5 343.5L397.5 297.2A40.7 40.7 0 0 1 458.4 261.9L798.4 456.2A45 45 0 0 1 799.9 533.4L476.1 735A36.4 36.4 0 0 1 420.5 704.1L420.5 699.9L738.9 495.3L482.3 343.5z"/></svg>"#,
    ),
    (
        "logo/blue.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="264 252 562 494"><path d="M495 404.5L585.4 404.5L738.9 495.3L495 652.1z"/></svg>"#,
    ),
    (
        "logo/cyan.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="264 252 562 494"><path d="M269 343.5L482.3 343.5L585.4 404.5L495 404.5L495 652.1L420.5 699.9L420.5 404.5L328 404.5z"/></svg>"#,
    ),
    (
        "icons/play.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M8 5.5v13l10.5-6.5z"/></svg>"#,
    ),
    (
        "icons/trim.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4L8.12 15.88M14.47 14.48L20 20M8.12 8.12L12 12"/></svg>"##,
    ),
    (
        "icons/folder.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>"##,
    ),
    (
        "icons/more.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="5" cy="12" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="19" cy="12" r="1.8"/></svg>"#,
    ),
    (
        "icons/star.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 2.8l2.8 5.9 6.4.8-4.7 4.4 1.2 6.4L12 17.2l-5.7 3.1 1.2-6.4L2.8 9.5l6.4-.8z"/></svg>"#,
    ),
    (
        "icons/chip.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round"><rect x="7" y="7" width="10" height="10" rx="1.5"/><path d="M9 3v2M15 3v2M9 19v2M15 19v2M3 9h2M3 15h2M19 9h2M19 15h2"/></svg>"##,
    ),
    (
        "icons/select.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="3.5" width="17" height="17" rx="4"/><path d="M8 12.5l2.8 2.8 5.7-5.8"/></svg>"##,
    ),
    (
        "icons/chevron-down.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"##,
    ),
    (
        "window/minimize.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0 5.5h10" stroke="#000"/></svg>"##,
    ),
    (
        "window/maximize.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0.5" y="0.5" width="9" height="9" rx="1.5" fill="none" stroke="#000"/></svg>"##,
    ),
    (
        "window/restore.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" fill="none" stroke="#000"><rect x="0.5" y="2.5" width="7" height="7" rx="1.2"/><path d="M2.5 2.5V1.8A1.3 1.3 0 0 1 3.8 0.5H8.2A1.3 1.3 0 0 1 9.5 1.8V6.2A1.3 1.3 0 0 1 8.2 7.5H7.5"/></svg>"##,
    ),
    (
        "window/close.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="#000"/></svg>"##,
    ),
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS.iter().filter(|(name, _)| name.starts_with(path)).map(|(name, _)| SharedString::from(*name)).collect())
    }
}
