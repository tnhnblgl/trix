//! The pictures of the tray icon.
//!
//! They are drawn here, at the size and for the colour of the taskbar, instead
//! of shipped as `.ico` files: Windows scales those to what it needs, and
//! between 16 and 24 pixels a scaled edge is a blurred one.

use std::f32::consts::PI;

use anyhow::{Context as _, Result};
use trix_proto::RecorderState;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, FindWindowW, HICON, SM_CXSMICON,
};
use windows::core::w;

/// What the icon says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// The logo: recording.
    Recording,
    /// Two bars: not recording, and nobody wants it to.
    Paused,
    /// A warning sign: it should be recording and is not.
    Warning,
}

impl Look {
    pub fn of(state: RecorderState) -> Self {
        match state {
            RecorderState::Ready => Self::Recording,
            RecorderState::Idle | RecorderState::Paused => Self::Paused,
            RecorderState::NotRecording => Self::Warning,
        }
    }
}

/// What the taskbar asks of an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taskbar {
    /// Pixels along each side.
    side: usize,
    /// A light taskbar takes dark icons.
    light: bool,
}

impl Taskbar {
    pub fn now() -> Self {
        let side = unsafe {
            let dpi = match FindWindowW(w!("Shell_TrayWnd"), None) {
                Ok(taskbar) => GetDpiForWindow(taskbar),
                // Not there yet, which happens at login. It says when it is.
                Err(_) => GetDpiForSystem(),
            };
            GetSystemMetricsForDpi(SM_CXSMICON, dpi)
        };
        Self { side: side.clamp(16, 64) as usize, light: is_light() }
    }
}

/// Windows has one switch for the taskbar and another one for apps.
fn is_light() -> bool {
    let (mut light, mut size) = (0u32, size_of::<u32>() as u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && light != 0
}

/// A picture in the form that Windows takes.
pub struct Icon(HICON);

impl Icon {
    pub fn draw(look: Look, taskbar: Taskbar) -> Result<Self> {
        let side = taskbar.side;
        let colours: Vec<u8> =
            pixels(look, taskbar).into_iter().flat_map(u32::to_le_bytes).collect();
        // It cuts nothing off, because the colours bring their own alpha. Each
        // of its rows is a whole number of 16-bit words.
        let mask = vec![0u8; side.div_ceil(16) * 2 * side];
        let side = side as i32;
        unsafe { CreateIcon(None, side, side, 1, 32, mask.as_ptr(), colours.as_ptr()) }
            .map(Self)
            .context("CreateIcon")
    }

    pub fn handle(&self) -> HICON {
        self.0
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

/// The drawings are laid out on a square of this many units, which makes six
/// units one pixel of the smallest icon.
const GRID: f32 = 96.0;

/// Where a corner is, and the radius that rounds it. All corners of an outline
/// go clockwise.
type Corner = (f32, f32, f32);

/// What one colour fills. An outline inside another one is a hole.
struct Shape {
    ink: Ink,
    outlines: &'static [&'static [Corner]],
}

struct Drawing {
    shapes: &'static [Shape],
    /// The upright edges that have to lie between two pixels, and the level
    /// ones. Anywhere else they are blurred.
    columns: &'static [f32],
    rows: &'static [f32],
    /// The line these edges are moved away from when they lie halfway: the
    /// middle of a drawing that has to stay symmetrical.
    middle: f32,
}

/// The logo in the colours of the taskbar. The slice at the end is the moment
/// that a press of the hotkey saves.
const RECORDING: Drawing = Drawing {
    shapes: &[
        Shape {
            ink: Ink::Plain,
            outlines: &[&[
                (12.0, 5.0, 8.0),
                (36.0, 18.1, 2.5),
                (36.0, 77.9, 2.5),
                (12.0, 91.0, 8.0),
            ]],
        },
        Shape {
            ink: Ink::Plain,
            outlines: &[&[
                (42.0, 21.3, 2.5),
                (60.0, 31.1, 2.5),
                (60.0, 64.9, 2.5),
                (42.0, 74.7, 2.5),
            ]],
        },
        Shape {
            ink: Ink::Live,
            outlines: &[&[(66.0, 34.4, 2.5), (92.0, 48.0, 5.0), (66.0, 61.6, 2.5)]],
        },
    ],
    columns: &[12.0, 36.0, 42.0, 60.0, 66.0],
    rows: &[],
    middle: 0.0,
};

const PAUSED: Drawing = Drawing {
    shapes: &[Shape {
        ink: Ink::Plain,
        outlines: &[
            &[(18.0, 12.0, 5.0), (39.0, 12.0, 5.0), (39.0, 84.0, 5.0), (18.0, 84.0, 5.0)],
            &[(57.0, 12.0, 5.0), (78.0, 12.0, 5.0), (78.0, 84.0, 5.0), (57.0, 84.0, 5.0)],
        ],
    }],
    columns: &[18.0, 39.0, 57.0, 78.0],
    rows: &[12.0, 84.0],
    middle: 48.0,
};

const WARNING: Drawing = Drawing {
    shapes: &[Shape {
        ink: Ink::Warning,
        outlines: &[
            &[(48.0, 5.0, 9.0), (93.0, 88.0, 9.0), (3.0, 88.0, 9.0)],
            // The "!".
            &[(42.0, 33.0, 4.0), (54.0, 33.0, 4.0), (54.0, 60.0, 4.0), (42.0, 60.0, 4.0)],
            &[(41.5, 65.5, 6.5), (54.5, 65.5, 6.5), (54.5, 78.5, 6.5), (41.5, 78.5, 6.5)],
        ],
    }],
    columns: &[42.0, 54.0],
    rows: &[88.0],
    middle: 48.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ink {
    Plain,
    /// The cyan of the logo, which the window shows while Trix records.
    Live,
    /// The orange of "Not recording" in the window.
    Warning,
}

impl Ink {
    /// Blue, green and red. The window's colours are made for a dark ground; on
    /// a light taskbar they would be as hard to see as white is.
    fn bgr(self, light_taskbar: bool) -> [f32; 3] {
        match (self, light_taskbar) {
            (Self::Plain, false) => [255.0, 255.0, 255.0],
            (Self::Plain, true) => [36.0, 30.0, 27.0],
            (Self::Live, false) => [251.0, 231.0, 10.0],
            (Self::Live, true) => [145.0, 124.0, 0.0],
            (Self::Warning, false) => [61.0, 138.0, 255.0],
            (Self::Warning, true) => [10.0, 80.0, 194.0],
        }
    }
}

/// The picture as BGRA, row by row. The colours are multiplied by the alpha
/// already, or the edges would turn dark on the taskbar.
fn pixels(look: Look, Taskbar { side, light }: Taskbar) -> Vec<u32> {
    let drawing = match look {
        Look::Recording => RECORDING,
        Look::Paused => PAUSED,
        Look::Warning => WARNING,
    };
    let mut picture = vec![[0.0f32; 4]; side * side];
    for shape in drawing.shapes {
        let outlines: Vec<_> =
            shape.outlines.iter().map(|corners| drawing.outline(corners, side)).collect();
        let [blue, green, red] = shape.ink.bgr(light);
        for (pixel, cover) in picture.iter_mut().zip(coverage(&outlines, side)) {
            for (below, above) in pixel.iter_mut().zip([blue, green, red, 255.0]) {
                *below = above * cover + *below * (1.0 - cover);
            }
        }
    }
    picture.iter().map(|pixel| u32::from_le_bytes(pixel.map(|part| part.round() as u8))).collect()
}

impl Drawing {
    /// An outline in pixels, its curves as short straight lines.
    fn outline(&self, corners: &[Corner], side: usize) -> Vec<(f32, f32)> {
        const LINES_PER_CORNER: usize = 8;
        let scale = side as f32 / GRID;
        let before = corners.iter().cycle().skip(corners.len() - 1);
        let after = corners.iter().cycle().skip(1);
        let mut points = Vec::with_capacity(corners.len() * (LINES_PER_CORNER + 1));
        for ((&(x, y, radius), before), after) in corners.iter().zip(before).zip(after) {
            let toward = |&(to_x, to_y, _): &Corner| {
                let length = (to_x - x).hypot(to_y - y);
                ((to_x - x) / length, (to_y - y) / length)
            };
            let (back, on) = (toward(before), toward(after));
            let half = (back.0 * on.0 + back.1 * on.1).clamp(-1.0, 1.0).acos() / 2.0;
            // The curve is part of a circle that touches both sides. It starts
            // where the one coming in is touched.
            let (start_x, start_y) =
                (x + back.0 * radius / half.tan(), y + back.1 * radius / half.tan());
            let (center_x, center_y) = (start_x + back.1 * radius, start_y - back.0 * radius);
            let start = (start_y - center_y).atan2(start_x - center_x);
            points.extend((0..=LINES_PER_CORNER).map(|step| {
                let angle = start + (PI - 2.0 * half) * step as f32 / LINES_PER_CORNER as f32;
                (
                    self.fit(center_x + radius * angle.cos(), self.columns, scale),
                    self.fit(center_y + radius * angle.sin(), self.rows, scale),
                )
            }));
        }
        points
    }

    /// Where a point lands, in pixels, if each of the `edges` has to land on a
    /// whole one. What lies between two of them is stretched along.
    fn fit(&self, at: f32, edges: &[f32], scale: f32) -> f32 {
        let whole = |edge: f32| ((edge - self.middle) * scale).round() + self.middle * scale;
        let below = edges.iter().copied().rfind(|&edge| edge <= at);
        let above = edges.iter().copied().find(|&edge| edge > at);
        match (below, above) {
            (Some(a), Some(b)) => whole(a) + (whole(b) - whole(a)) * (at - a) / (b - a),
            (Some(edge), None) | (None, Some(edge)) => whole(edge) + (at - edge) * scale,
            (None, None) => at * scale,
        }
    }
}

/// How much of every pixel lies inside the outlines, from 0 to 1.
fn coverage(outlines: &[Vec<(f32, f32)>], side: usize) -> Vec<f32> {
    /// How many lines across a row of pixels are looked at. Along a line the
    /// answer is exact.
    const LINES: usize = 16;
    let mut covered = vec![0.0; side * side];
    for (row, pixels) in covered.chunks_exact_mut(side).enumerate() {
        for line in 0..LINES {
            let y = row as f32 + (line as f32 + 0.5) / LINES as f32;
            let mut edges: Vec<f32> = outlines.iter().flat_map(|one| crossings(one, y)).collect();
            edges.sort_by(f32::total_cmp);
            for &[start, end] in edges.as_chunks::<2>().0 {
                for (x, pixel) in pixels.iter_mut().enumerate() {
                    let (from, to) = (start.max(x as f32), end.min(x as f32 + 1.0));
                    *pixel += (to - from).max(0.0) / LINES as f32;
                }
            }
        }
    }
    covered
}

/// Where an outline crosses the level line at `y`.
fn crossings(outline: &[(f32, f32)], y: f32) -> impl Iterator<Item = f32> {
    let ends = outline.iter().cycle().skip(1);
    outline
        .iter()
        .zip(ends)
        .filter(move |(a, b)| (a.1 <= y) != (b.1 <= y))
        .map(move |(a, b)| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOKS: [Look; 3] = [Look::Recording, Look::Paused, Look::Warning];
    /// The small icon at 100 to 300 %, in steps of 25.
    const SIDES: [usize; 9] = [16, 20, 24, 28, 32, 36, 40, 44, 48];

    fn draw(look: Look, side: usize) -> Vec<u32> {
        pixels(look, Taskbar { side, light: false })
    }

    fn alphas(pixels: &[u32]) -> Vec<u32> {
        pixels.iter().map(|pixel| pixel >> 24).collect()
    }

    /// The widths of what is solid and what is empty along the middle of the
    /// picture, from left to right. A blurred pixel starts a stretch of its own.
    fn stretches(look: Look, side: usize) -> Vec<(u32, usize)> {
        let alphas = alphas(&draw(look, side));
        let middle = &alphas[side * (side / 2)..][..side];
        middle.chunk_by(|a, b| a == b).map(|same| (same[0], same.len())).collect()
    }

    #[test]
    fn every_picture_is_clean_at_every_size() {
        for (look, side) in LOOKS.into_iter().flat_map(|look| SIDES.map(|side| (look, side))) {
            for light in [false, true] {
                let picture = pixels(look, Taskbar { side, light });
                assert_eq!(picture.len(), side * side);
                for pixel in &picture {
                    let [blue, green, red, alpha] = pixel.to_le_bytes();
                    assert!(red.max(green).max(blue) <= alpha, "{look:?} {side}: {pixel:08x}");
                }
                for corner in [0, side - 1, side * (side - 1), side * side - 1] {
                    assert_eq!(picture[corner], 0, "{look:?} {side}: nothing in the corners");
                }
                let filled = alphas(&picture).iter().filter(|alpha| **alpha > 127).count();
                let share = filled as f32 / (side * side) as f32;
                assert!((0.25..0.6).contains(&share), "{look:?} {side}: {share} is filled");
            }
        }
    }

    #[test]
    fn upright_edges_are_sharp_at_every_size() {
        for side in SIDES {
            let bars = stretches(Look::Paused, side);
            assert_eq!(
                bars.iter().map(|(alpha, _)| *alpha).collect::<Vec<_>>(),
                [0, 255, 0, 255, 0],
                "{side}: two bars"
            );
            assert_eq!((bars[1].1, bars[0].1), (bars[3].1, bars[4].1), "{side}: symmetrical");

            // The slices get their width from the same rule. Only the tip of
            // the last one is round.
            let slices = stretches(Look::Recording, side);
            let solid: Vec<_> = slices.iter().take(6).map(|(alpha, _)| *alpha).collect();
            assert_eq!(solid, [0, 255, 0, 255, 0, 255], "{side}: three slices");
            assert_eq!(slices[2].1, slices[4].1, "{side}: both cuts are as wide");
            assert!(slices[1].1 > slices[3].1, "{side}: and the first slice is the widest");
        }
    }

    #[test]
    fn the_warning_has_its_sign_cut_out() {
        for side in SIDES {
            let alphas = alphas(&draw(Look::Warning, side));
            let at = |x: f32, y: f32| {
                let pixel = |unit: f32| (unit / GRID * side as f32) as usize;
                alphas[pixel(y) * side + pixel(x)]
            };
            assert!(at(47.0, 45.0) < 0x20, "{side}: the bar");
            assert!(at(47.0, 72.0) < 0x90, "{side}: the dot");
            assert_eq!(at(30.0, 78.0), 255, "{side}: left of it");
            assert_eq!(at(66.0, 78.0), 255, "{side}: right of it");
        }
    }

    /// A recording that looks like a pause would be the icon failing at its only
    /// job.
    #[test]
    fn no_two_pictures_are_alike() {
        for side in SIDES {
            let [recording, paused, warning] = LOOKS.map(|look| alphas(&draw(look, side)));
            for (a, b) in [(&recording, &paused), (&recording, &warning), (&paused, &warning)] {
                let differ = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 127).count();
                assert!(differ * 5 > side * side, "{side}: only {differ} pixels differ");
            }
        }
    }

    #[test]
    fn each_taskbar_gets_colours_that_can_be_seen_on_it() {
        let solid = |look, light| {
            let picture = pixels(look, Taskbar { side: 32, light });
            move |x: usize, y: usize| picture[y * 32 + x]
        };
        let (dark, light) = (solid(Look::Recording, false), solid(Look::Recording, true));
        assert_eq!((dark(8, 16), dark(24, 16)), (0xFFFF_FFFF, 0xFF0A_E7FB));
        assert_eq!((light(8, 16), light(24, 16)), (0xFF1B_1E24, 0xFF00_7C91));
        assert_eq!(solid(Look::Paused, true)(8, 16), 0xFF1B_1E24);
        assert_eq!(solid(Look::Warning, false)(8, 26), 0xFFFF_8A3D);
        assert_eq!(solid(Look::Warning, true)(8, 26), 0xFFC2_500A);
    }

    #[test]
    fn every_state_has_its_picture() {
        let states = [
            (RecorderState::Ready, Look::Recording),
            (RecorderState::Paused, Look::Paused),
            (RecorderState::Idle, Look::Paused),
            (RecorderState::NotRecording, Look::Warning),
        ];
        for (state, look) in states {
            assert_eq!(Look::of(state), look);
        }
    }

    #[test]
    fn windows_takes_every_picture() {
        let taskbar = Taskbar::now();
        assert!((16..=64).contains(&taskbar.side), "{taskbar:?}");
        for look in LOOKS {
            for side in SIDES {
                assert!(Icon::draw(look, Taskbar { side, ..taskbar }).is_ok(), "{look:?} {side}");
            }
        }
    }
}
