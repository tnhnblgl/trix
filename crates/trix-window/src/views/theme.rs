//! Colours, distances and type of the Studio design.
//!
//! Every screen takes them from here, so that the window looks like one thing
//! and a colour can be changed in one place.

use gpui::{BoxShadow, Fill, FontWeight, Hsla, point, px, rgba};

use crate::windows_version::is_windows_11;

/// A colour as the design names it, usable wherever gpui wants one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(u32);

impl Color {
    /// `0xRRGGBB`.
    const fn solid(rgb: u32) -> Self {
        Self(rgb << 8 | 0xFF)
    }

    /// The same colour, see-through. `alpha` goes from 0 to 255.
    pub const fn at(self, alpha: u8) -> Self {
        Self(self.0 & 0xFFFF_FF00 | alpha as u32)
    }
}

impl From<Color> for Hsla {
    fn from(color: Color) -> Self {
        rgba(color.0).into()
    }
}

impl From<Color> for Fill {
    fn from(color: Color) -> Self {
        Hsla::from(color).into()
    }
}

pub const BACKGROUND: Color = Color::solid(0x0D0E11);
/// Where a picture will be.
pub const SURFACE: Color = Color::solid(0x14161A);
pub const RAISED: Color = Color::solid(0x1B1E24);
pub const RAISED_HOVER: Color = Color::solid(0x232730);
/// The chosen one of a few that lie side by side on a raised area.
pub const CHOSEN: Color = Color::solid(0x2B303A);
pub const TEXT: Color = Color::solid(0xF2F4F7);
pub const DIM: Color = Color::solid(0xA0A7B4);
pub const FAINT: Color = Color::solid(0x8A93A3);
pub const WHITE: Color = Color::solid(0xFFFFFF);
pub const BLACK: Color = Color::solid(0x000000);

/// What a click goes to.
pub const ACCENT: Color = Color::solid(0x3D8BFF);
pub const ACCENT_HOVER: Color = Color::solid(0x5C9DFF);
pub const ON_ACCENT: Color = Color::solid(0x06122B);

/// In place of the accent where something only follows what is set elsewhere.
pub const FOLLOWS: Color = Color::solid(0x4A5262);

/// Trix is recording. Nothing else has this colour.
pub const LIVE: Color = Color::solid(0x0AE7FB);
pub const LIVE_TEXT: Color = Color::solid(0x9FF6FF);

/// Trix should be recording and is not.
pub const WARNING: Color = Color::solid(0xFF8A3D);
pub const WARNING_TEXT: Color = Color::solid(0xFFB585);

pub const FAVOURITE: Color = Color::solid(0xF5C451);

/// It fits, or it is connected.
pub const GOOD: Color = Color::solid(0x9FE3B4);

/// What cannot be undone.
pub const DANGER: Color = Color::solid(0xFF6B6B);
pub const DANGER_TEXT: Color = Color::solid(0xFF7B7B);

/// Windows' own red for the close button.
pub const CLOSE_HOVER: Color = Color::solid(0xC42B1C);

/// Lines between areas, and the edges of controls.
pub const LINE: Color = WHITE.at(0x0F);
pub const EDGE: Color = WHITE.at(0x17);
/// Laid over whatever is below it: the open tab, and what the pointer is on.
pub const WASH: Color = WHITE.at(0x14);
pub const WASH_HOVER: Color = WHITE.at(0x0A);
/// Behind letters and buttons that lie on a picture.
pub const ON_PICTURE: Color = BLACK.at(0x9E);
/// Over everything while a dialog wants an answer.
pub const SCRIM: Color = Color::solid(0x060709).at(0xB8);

// Every gap and padding is one of these.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S6: f32 = 24.0;

pub const T_META: f32 = 12.0;
pub const T_BODY: f32 = 13.0;
pub const T_HEAD: f32 = 18.0;
/// For titles that stand on their own.
pub const HEAVY: FontWeight = FontWeight(650.0);
/// Of the height of the letters.
pub const LINE_HEIGHT: f32 = 1.4;

pub const RADIUS_CONTROL: f32 = 8.0;
/// Pictures, menus, and the buttons of the latest clip.
pub const RADIUS_PICTURE: f32 = 10.0;
pub const RADIUS_LARGE: f32 = 14.0;

pub const TITLE_BAR: f32 = 48.0;
/// The width of Windows' own minimise, maximise and close buttons.
pub const CAPTION_BUTTON: f32 = 46.0;

/// Segoe UI Variable comes with Windows 11. Windows 10 has the older one.
pub fn font() -> &'static str {
    if is_windows_11() { "Segoe UI Variable Text" } else { "Segoe UI" }
}

/// The cut for headings.
pub fn display_font() -> &'static str {
    if is_windows_11() { "Segoe UI Variable Display" } else { "Segoe UI" }
}

/// A line around something, outside of its edge.
pub fn ring(color: Color, width: f32) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(width),
        inset: false,
    }
}

/// The ring around a control that was reached with the keyboard, with a gap in
/// the colour of the window so that it also stands out on an accent button.
pub fn focus_ring() -> Vec<BoxShadow> {
    vec![ring(ACCENT, 4.0), ring(BACKGROUND, 2.0)]
}
