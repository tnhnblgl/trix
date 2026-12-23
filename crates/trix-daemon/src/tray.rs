//! The tray icon: its menu, and the one notification it shows. The pictures are
//! in `tray_icon.rs`.
//!
//! Everything here runs on the window's pump thread. Tray icons belong to the
//! thread that owns the window they post to, and `TrackPopupMenu` runs its own
//! modal loop that only works on a thread with a message queue — so the `Tray`
//! is created, updated, and destroyed by `window.rs`'s pump and never touched
//! from the worker. The worker asks for a state change by posting a message.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use trix_proto::{RecorderState, StateReport};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_SEPARATOR, MF_STRING, PostMessageW,
    SetForegroundWindow, SetMenuDefaultItem, TPM_RETURNCMD, TPM_RIGHTALIGN, TrackPopupMenu, WM_APP,
    WM_NULL,
};
use windows::core::{HSTRING, PCWSTR};

use crate::tray_icon::{Icon, Look, Taskbar};

/// The tray callback message. Anything from `WM_APP` up is ours.
pub const WM_TRIX_TRAY: u32 = WM_APP + 1;

/// Menu command ids, returned by `TrackPopupMenu`.
pub const ID_TOGGLE: usize = 1;
pub const ID_OPEN_UI: usize = 2;
pub const ID_OPEN_FOLDER: usize = 3;
pub const ID_QUIT: usize = 4;
pub const ID_CHANGE_FOLDER: usize = 5;

/// Whether a clip is on its way to Discord. The menu is made by a thread that
/// knows nothing about the recorder, so it finds this here.
static SENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_sending(sending: bool) {
    SENDING.store(sending, Ordering::Release);
}

/// The last item of the menu says what else ends with Trix.
fn quit_item(sending: bool) -> &'static str {
    if sending { "Quit and stop sending" } else { "Quit" }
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
        Some(problem) => format!("Trix — {state}. {}", problem.reason.sentence()),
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
    taskbar: Taskbar,
    icon: Icon,
    report: StateReport,
}

impl Tray {
    /// # Safety
    /// Must be called on the thread that owns `hwnd`, and the `Tray` must be
    /// dropped on that same thread.
    pub unsafe fn add(hwnd: HWND, report: StateReport) -> Result<Self> {
        let taskbar = Taskbar::now();
        let icon = Icon::draw(Look::of(report.state), taskbar)?;
        let tray = Self { hwnd, taskbar, icon, report };
        // A failed `NIM_ADD` is kept rather than propagated, because its most
        // likely cause is benign and self-correcting: the daemon autostarts at
        // login (§7.3) and can beat `explorer.exe` to the desktop, so there is
        // no taskbar to add an icon to yet. `readd` runs when the shell
        // announces itself. Only a failure to draw the icon is fatal.
        if let Err(e) = send(NIM_ADD, &tray.data()) {
            tracing::warn!(
                error = %format!("{e:#}"),
                "the tray icon did not take; retrying when the shell announces itself"
            );
        }
        Ok(tray)
    }

    /// Puts the icon back after the shell restarts.
    ///
    /// Windows broadcasts `TaskbarCreated` when `explorer.exe` starts, and
    /// every tray icon that existed before is gone. Without this the daemon
    /// keeps running with no icon — invisible, and looking crashed. It covers
    /// two real cases: explorer restarting (common on the low-end machines
    /// this project targets) and the autostart race above.
    ///
    /// The same broadcast comes when the scale of the main screen changes, with
    /// the icon still there and in need of another size.
    pub fn readd(&mut self) {
        self.taskbar = Taskbar::now();
        self.redraw();
        match send(NIM_ADD, &self.data()).or_else(|_| send(NIM_MODIFY, &self.data())) {
            Ok(()) => tracing::debug!(taskbar = ?self.taskbar, "re-added the tray icon"),
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "could not re-add the tray icon"),
        }
    }

    /// Looks at the taskbar again, whose colour and scale are Windows settings,
    /// and changes the icon if they did.
    pub fn suit_taskbar(&mut self) {
        let taskbar = Taskbar::now();
        if self.taskbar == taskbar {
            return;
        }
        self.taskbar = taskbar;
        self.redraw();
        self.show();
    }

    /// Swaps the icon and the tooltip. Cheap enough to call on every state
    /// change; one that changes nothing is skipped outright.
    pub fn set_report(&mut self, report: StateReport) {
        if self.report == report {
            return;
        }
        let look = Look::of(self.report.state);
        self.report = report;
        if look != Look::of(self.report.state) {
            self.redraw();
        }
        self.show();
    }

    /// The old picture stays if there is no new one: a wrong icon is better than
    /// none.
    fn redraw(&mut self) {
        match Icon::draw(Look::of(self.report.state), self.taskbar) {
            Ok(icon) => self.icon = icon,
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "could not draw the tray icon"),
        }
    }

    fn show(&self) {
        match send(NIM_MODIFY, &self.data()) {
            // The tray icon is the daemon's only output on a machine with no
            // console, so its state changes are logged: "the icon is wrong" is
            // otherwise an unfalsifiable bug report.
            Ok(()) => tracing::debug!(
                state = self.report.state.as_str(), taskbar = ?self.taskbar, "tray icon updated"
            ),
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
        write_wide(&mut data.szInfo, &format!("{} Click to open Trix.", problem.reason.sentence()));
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
            hIcon: self.icon.handle(),
            ..Default::default()
        };
        write_wide(&mut data.szTip, &tooltip(&self.report));
        data
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = send(NIM_DELETE, &self.data());
    }
}

fn send(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> Result<()> {
    unsafe { Shell_NotifyIconW(message, data) }
        .ok()
        .map_err(|e| anyhow!("Shell_NotifyIconW failed: {e}"))
}

/// Shows the tray menu at the cursor and returns the chosen command id.
/// `toggle` is the label of the item that starts and stops recording.
///
/// "Open Trix" comes first and is bold, because it is what a click on the icon
/// does: that is what Windows' bold menu items mean.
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
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_UI, &HSTRING::from("Open Trix"));
        let _ = SetMenuDefaultItem(menu, ID_OPEN_UI as u32, 0);
        let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, &HSTRING::from(toggle));
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_FOLDER, &HSTRING::from("Open clips folder"));
        // Directly under "Open clips folder": the two are the same subject, and
        // a user who just looked at where clips land is the one who wants to
        // move them. The ellipsis is the Windows convention for "this opens a
        // dialog rather than doing something now".
        let _ =
            AppendMenuW(menu, MF_STRING, ID_CHANGE_FOLDER, &HSTRING::from("Change clips folder…"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let quit = quit_item(SENDING.load(Ordering::Acquire));
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, &HSTRING::from(quit));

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
    use trix_proto::Reason;

    const STATES: [RecorderState; 4] = [
        RecorderState::Idle,
        RecorderState::Ready,
        RecorderState::Paused,
        RecorderState::NotRecording,
    ];
    const REASONS: [Reason; 5] =
        [Reason::ClipDir, Reason::Monitor, Reason::Encoder, Reason::Busy, Reason::Capture];

    #[test]
    fn quit_says_what_else_it_ends() {
        assert_eq!(quit_item(false), "Quit");
        assert_eq!(quit_item(true), "Quit and stop sending");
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
                problem: Some(trix_proto::Problem { reason, message: "x".repeat(4000) }),
                ..StateReport::of(RecorderState::NotRecording)
            };
            let tip = tooltip(&report);
            assert!(units(&tip) < data.szTip.len(), "{tip}");
            assert!(tip.contains("not recording"), "{tip}");
            assert!(units(reason.sentence()) + units(" Click to open Trix.") < data.szInfo.len());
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
