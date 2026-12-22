//! The tray icon: its drawings, its menu, and the one notification it shows.
//!
//! Everything here runs on the window's pump thread. Tray icons belong to the
//! thread that owns the window they post to, and `TrackPopupMenu` runs its own
//! modal loop that only works on a thread with a message queue — so the `Tray`
//! is created, updated, and destroyed by `window.rs`'s pump and never touched
//! from the worker. The worker asks for a state change by posting a message.

use anyhow::{Context as _, Result, anyhow};
use trix_proto::{Reason, RecorderState, StateReport};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, HICON,
    MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTALIGN,
    TrackPopupMenu, WM_APP, WM_NULL,
};
use windows::core::{HSTRING, PCWSTR};

/// The tray callback message. Anything from `WM_APP` up is ours.
pub const WM_TRIX_TRAY: u32 = WM_APP + 1;

/// Menu command ids, returned by `TrackPopupMenu`.
pub const ID_TOGGLE: usize = 1;
pub const ID_OPEN_UI: usize = 2;
pub const ID_OPEN_FOLDER: usize = 3;
pub const ID_QUIT: usize = 4;
pub const ID_CHANGE_FOLDER: usize = 5;

/// Icon edge in pixels. 32 is the large-DPI tray size; Windows downscales to
/// 16 cleanly and asking for a 16 would look soft at 150% scaling.
pub(crate) const ICON_SIDE: usize = 32;

/// What the icon looks like. One silhouette for all three, so it reads as
/// "Trix" whatever it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// A ring: not recording, and nobody wants it to.
    Ring,
    /// A filled disc: recording.
    Disc,
    /// An orange disc with a "!" cut out of it: it should be recording and is
    /// not.
    Warning,
}

impl Look {
    fn of(state: RecorderState) -> Self {
        match state {
            RecorderState::Idle | RecorderState::Paused => Self::Ring,
            RecorderState::Ready => Self::Disc,
            RecorderState::NotRecording => Self::Warning,
        }
    }
}

/// The icon as premultiplied BGRA.
///
/// Drawn rather than shipped as an `.ico`: a few circles and a bar need no
/// resource compiler, no asset files, and no build script, and stay correct if
/// the binary is moved.
pub(crate) fn icon_pixels(look: Look) -> Vec<u32> {
    let side = ICON_SIDE as f32;
    let center = (side - 1.0) / 2.0;
    let outer = side * 0.44;
    let inner = outer * 0.55;
    let [red, green, blue] = match look {
        Look::Ring | Look::Disc => [0xFF, 0xFF, 0xFF],
        // The orange of "Not recording" in the window.
        Look::Warning => [0xFF, 0x8A, 0x3D],
    };
    let mut pixels = vec![0u32; ICON_SIDE * ICON_SIDE];
    for y in 0..ICON_SIDE {
        for x in 0..ICON_SIDE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let d = dx.hypot(dy);
            // A ramp one pixel wide at each edge, from the distance to that
            // edge: an aliased circle at 16 px looks like a defect.
            let inside = |distance: f32| (0.5 - distance).clamp(0.0, 1.0);
            let disc = inside(d - outer);
            let coverage = match look {
                Look::Disc => disc,
                Look::Ring => disc * (1.0 - inside(d - inner)),
                Look::Warning => disc * (1.0 - inside(mark_distance(dx, dy))),
            };
            let alpha = (coverage * 255.0) as u32;
            // Premultiplied; the tray composites over unknown backgrounds and
            // a non-premultiplied icon fringes dark.
            let channel = |value: u32| value * alpha / 255;
            pixels[y * ICON_SIDE + x] =
                (alpha << 24) | (channel(red) << 16) | (channel(green) << 8) | channel(blue);
        }
    }
    pixels
}

/// How far (`dx`, `dy`) from the icon's middle is from the "!", negative inside
/// it. A bar over a dot, both four pixels wide and on even pixels, so that they
/// stay crisp when Windows halves the icon to 16 px.
fn mark_distance(dx: f32, dy: f32) -> f32 {
    let bar = (dx.abs() - 2.0).max((dy + 3.0).abs() - 5.0);
    let dot = dx.hypot(dy - 6.0) - 2.3;
    bar.min(dot)
}

/// What is wrong, in one sentence for somebody who sees only the tray. The
/// recorder's own full words are in the log and in the window's details.
fn sentence(reason: Reason) -> &'static str {
    match reason {
        Reason::ClipDir => "The clips folder can't be used.",
        Reason::Monitor => "The chosen monitor isn't connected.",
        Reason::Encoder => "This graphics card has no video encoder Trix can use.",
        Reason::Busy => "Another Trix recording is running.",
        Reason::Capture => "The screen can't be captured right now.",
    }
}

/// The only answer to "is it recording?" without opening anything, so it names
/// the state outright.
fn tooltip(report: &StateReport) -> String {
    let state = match report.state {
        RecorderState::Idle => "idle",
        RecorderState::Ready => "ready",
        RecorderState::Paused => "paused",
        RecorderState::NotRecording => "not recording",
    };
    match &report.problem {
        Some(problem) => format!("Trix — {state}. {}", sentence(problem.reason)),
        None => format!("Trix — {state}"),
    }
}

/// Copies `text` into one of the shell's fixed buffers, cut to fit and always
/// ending in a NUL.
fn write_wide(buffer: &mut [u16], text: &str) {
    let room = buffer.len().saturating_sub(1);
    let mut written = 0;
    for (slot, unit) in buffer[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
        written += 1;
    }
    buffer[written..].fill(0);
}

/// A live tray icon. Removing it is not optional: an icon whose process dies
/// without `NIM_DELETE` lingers in the tray until the user happens to hover
/// it, which looks exactly like a crashed app.
pub struct Tray {
    hwnd: HWND,
    ring: HICON,
    disc: HICON,
    warning: HICON,
    report: StateReport,
}

impl Tray {
    /// # Safety
    /// Must be called on the thread that owns `hwnd`, and the `Tray` must be
    /// dropped on that same thread.
    pub unsafe fn add(hwnd: HWND, report: StateReport) -> Result<Self> {
        let tray = Self {
            hwnd,
            ring: unsafe { make_icon(Look::Ring) }?,
            disc: unsafe { make_icon(Look::Disc) }?,
            warning: unsafe { make_icon(Look::Warning) }?,
            report,
        };
        // A failed `NIM_ADD` is kept rather than propagated, because its most
        // likely cause is benign and self-correcting: the daemon autostarts at
        // login (§7.3) and can beat `explorer.exe` to the desktop, so there is
        // no taskbar to add an icon to yet. `readd` runs when the shell
        // announces itself. Only a failure to build the icons is fatal.
        if let Err(e) = send(NIM_ADD, &tray.data()) {
            tracing::warn!(
                error = %format!("{e:#}"),
                "the tray icon did not take; retrying when the shell announces itself"
            );
        }
        Ok(tray)
    }

    /// Re-adds the icon after the shell restarts.
    ///
    /// Windows broadcasts `TaskbarCreated` when `explorer.exe` starts, and
    /// every tray icon that existed before is gone. Without this the daemon
    /// keeps running with no icon — invisible, and looking crashed. It covers
    /// two real cases: explorer restarting (common on the low-end machines
    /// this project targets) and the autostart race above.
    pub fn readd(&self) {
        if let Err(e) = send(NIM_ADD, &self.data()) {
            tracing::warn!(error = %format!("{e:#}"), "could not re-add the tray icon");
        } else {
            tracing::debug!("re-added the tray icon after the shell restarted");
        }
    }

    /// Swaps the icon and the tooltip. Cheap enough to call on every state
    /// change; a `NIM_MODIFY` that changes nothing is skipped outright.
    pub fn set_report(&mut self, report: StateReport) {
        if self.report == report {
            return;
        }
        self.report = report;
        match send(NIM_MODIFY, &self.data()) {
            // The tray icon is the daemon's only output on a machine with no
            // console, so its state changes are logged: "the icon is wrong" is
            // otherwise an unfalsifiable bug report.
            Ok(()) => tracing::debug!(state = self.report.state.as_str(), "tray icon updated"),
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "could not update the tray icon"),
        }
    }

    /// Shows a Windows notification with what is wrong. A click on it comes
    /// back as `NIN_BALLOONUSERCLICK` on the tray message.
    pub fn announce(&self) {
        let Some(problem) = &self.report.problem else { return };
        let mut data = self.data();
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        write_wide(&mut data.szInfoTitle, "Trix is not recording");
        write_wide(&mut data.szInfo, &format!("{} Click to open Trix.", sentence(problem.reason)));
        match send(NIM_MODIFY, &data) {
            Ok(()) => tracing::info!(reason = problem.reason.as_str(), "notification shown"),
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "could not show a notification"),
        }
    }

    /// What the shell needs to draw the current state.
    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRIX_TRAY,
            hIcon: match Look::of(self.report.state) {
                Look::Ring => self.ring,
                Look::Disc => self.disc,
                Look::Warning => self.warning,
            },
            ..Default::default()
        };
        write_wide(&mut data.szTip, &tooltip(&self.report));
        data
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = send(NIM_DELETE, &self.data());
        for icon in [self.ring, self.disc, self.warning] {
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}

fn send(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> Result<()> {
    unsafe { Shell_NotifyIconW(message, data) }
        .ok()
        .map_err(|e| anyhow!("Shell_NotifyIconW failed: {e}"))
}

unsafe fn make_icon(look: Look) -> Result<HICON> {
    let pixels = icon_pixels(look);
    // CreateIcon takes separate AND and XOR masks; with a full alpha channel
    // in the colour bits the AND mask is ignored, so it is all-zero.
    let and_mask = [0u8; ICON_SIDE * ICON_SIDE / 8];
    let xor: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    unsafe {
        CreateIcon(None, ICON_SIDE as i32, ICON_SIDE as i32, 1, 32, and_mask.as_ptr(), xor.as_ptr())
    }
    .context("CreateIcon")
}

/// Shows the tray menu at the cursor and returns the chosen command id.
/// `toggle` is the label of its first item.
///
/// `SetForegroundWindow` before `TrackPopupMenu` is required, not decorative:
/// without it the menu does not dismiss when the user clicks elsewhere and
/// stays stuck on screen. The `WM_NULL` afterwards is the documented other
/// half of the same workaround.
///
/// # Safety
/// Must be called on the thread that owns `hwnd`.
pub unsafe fn show_menu(hwnd: HWND, toggle: &str) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, &HSTRING::from(toggle));
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_UI, &HSTRING::from("Open Trix"));
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_FOLDER, &HSTRING::from("Open clips folder"));
        // Directly under "Open clips folder": the two are the same subject, and
        // a user who just looked at where clips land is the one who wants to
        // move them. The ellipsis is the Windows convention for "this opens a
        // dialog rather than doing something now".
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_CHANGE_FOLDER,
            &HSTRING::from("Change clips folder..."),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, &HSTRING::from("Quit"));

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RIGHTALIGN | TPM_RETURNCMD,
            cursor.x,
            cursor.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        match chosen.0 {
            0 => None,
            id => Some(id as usize),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [RecorderState; 4] = [
        RecorderState::Idle,
        RecorderState::Ready,
        RecorderState::Paused,
        RecorderState::NotRecording,
    ];
    const REASONS: [Reason; 5] =
        [Reason::ClipDir, Reason::Monitor, Reason::Encoder, Reason::Busy, Reason::Capture];

    fn alpha(pixels: &[u32], x: usize, y: usize) -> u32 {
        pixels[y * ICON_SIDE + x] >> 24
    }

    /// The states must be visually distinct — a recording that looks identical
    /// to a pause is the tray icon failing at its only job.
    #[test]
    fn the_three_drawings_differ_inside_the_same_outline() {
        let ring = icon_pixels(Look::Ring);
        let disc = icon_pixels(Look::Disc);
        let warning = icon_pixels(Look::Warning);

        let mid = ICON_SIDE / 2;
        assert!(alpha(&ring, mid, mid) < 0x20, "hollow in the middle");
        assert!(alpha(&disc, mid, mid) > 0xE0, "filled in the middle");
        assert!(alpha(&warning, mid, mid - 4) < 0x20, "the bar of the \"!\" is cut out");
        assert!(alpha(&warning, mid, mid + 5) < 0x20, "and its dot");
        assert!(alpha(&warning, mid, mid + 2) > 0xE0, "with the disc between them");

        let rim = mid + (ICON_SIDE as f32 * 0.44) as usize - 1;
        for pixels in [&ring, &disc, &warning] {
            assert_eq!(pixels.len(), ICON_SIDE * ICON_SIDE, "one BGRA pixel per cell");
            assert!(alpha(pixels, rim, mid) > 0x40, "each draws the same rim");
            // A fully opaque corner means the alpha channel was lost somewhere,
            // which shows up in the tray as a square.
            assert_eq!(alpha(pixels, 0, 0), 0, "corners must be transparent");
        }
    }

    /// Only the warning has a colour, and no colour may be brighter than its
    /// own alpha: that is what premultiplied means, and what the shell expects.
    #[test]
    fn only_the_warning_is_coloured() {
        for look in [Look::Ring, Look::Disc, Look::Warning] {
            for pixel in icon_pixels(look) {
                let [blue, green, red, alpha] = pixel.to_le_bytes();
                assert!(red <= alpha && green <= alpha && blue <= alpha, "{look:?}: {pixel:08x}");
                if look != Look::Warning {
                    assert!(red == alpha && green == alpha && blue == alpha, "{look:?} is white");
                }
            }
        }
        let side_of_the_disc = icon_pixels(Look::Warning)[16 * ICON_SIDE + 6];
        assert_eq!(side_of_the_disc, 0xFFFF_8A3D, "the orange the window uses");
    }

    #[test]
    fn every_text_fits_the_buffer_windows_gives_it() {
        let data = NOTIFYICONDATAW::default();
        let units = |text: &str| text.encode_utf16().count();
        for state in STATES {
            assert!(units(&tooltip(&StateReport::of(state))) < data.szTip.len());
        }
        for reason in REASONS {
            let report = StateReport {
                state: RecorderState::NotRecording,
                problem: Some(trix_proto::Problem { reason, message: "x".repeat(4000) }),
            };
            let tip = tooltip(&report);
            assert!(units(&tip) < data.szTip.len(), "{tip}");
            assert!(tip.contains("not recording"), "{tip}");
            assert!(units(sentence(reason)) + units(" Click to open Trix.") < data.szInfo.len());
        }
        assert!(units("Trix is not recording") < data.szInfoTitle.len());
    }

    #[test]
    fn a_text_that_is_too_long_is_cut_and_still_ends() {
        let mut buffer = [0xFFFF; 4];
        write_wide(&mut buffer, "Trix");
        assert_eq!(buffer, [u16::from(b'T'), u16::from(b'r'), u16::from(b'i'), 0]);
        write_wide(&mut buffer, "a");
        assert_eq!(buffer, [u16::from(b'a'), 0, 0, 0], "nothing is left of the longer text");
    }
}
