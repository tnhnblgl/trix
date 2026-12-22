//! Putting the window on the screen.
//!
//! gpui would do that itself, but before it has drawn anything and before a
//! screen reader can ask what is inside. One that asks in that moment hears
//! "nothing" and does not ask again. So gpui opens the window hidden, and once
//! it is complete it is shown from here.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, UpdateWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    ShowWindow, USER_DEFAULT_SCREEN_DPI,
};

/// What the window shows, without its frame, on a screen at 100 %.
const WIDTH: i32 = 1180;
const HEIGHT: i32 = 760;

/// Shows `window` in the middle of the screen Windows has created it on, which
/// is the one Trix was clicked on.
pub fn show(window: HWND) {
    unsafe {
        if let Some(place) = place(window) {
            let (width, height) = (place.right - place.left, place.bottom - place.top);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            if let Err(error) =
                SetWindowPos(window, None, place.left, place.top, width, height, flags)
            {
                tracing::debug!(%error, "the window stays where Windows has put it");
            }
        }
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        // Now, and not when Windows gets round to it: it would be empty until then.
        let _ = UpdateWindow(window);
    }
}

fn place(window: HWND) -> Option<RECT> {
    let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut outside, mut inside) = (RECT::default(), RECT::default());
    let dpi = unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut screen).ok().ok()?;
        GetWindowRect(window, &mut outside).ok()?;
        GetClientRect(window, &mut inside).ok()?;
        GetDpiForWindow(window)
    };
    let frame = (
        (outside.right - outside.left) - (inside.right - inside.left),
        (outside.bottom - outside.top) - (inside.bottom - inside.top),
    );
    Some(centred(screen.rcWork, dpi, frame))
}

/// `free` is the screen without the taskbar. What does not fit is cut to it.
/// The frame may stick out: it is invisible.
fn centred(free: RECT, dpi: u32, frame: (i32, i32)) -> RECT {
    let (free_width, free_height) = (free.right - free.left, free.bottom - free.top);
    let scaled = |length: i32| length * dpi as i32 / USER_DEFAULT_SCREEN_DPI as i32;
    let width = scaled(WIDTH).min(free_width) + frame.0;
    let height = scaled(HEIGHT).min(free_height) + frame.1;
    let left = free.left + (free_width - width) / 2;
    let top = free.top + (free_height - height) / 2;
    RECT { left, top, right: left + width, bottom: top + height }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn it_opens_in_the_middle_at_the_size_of_the_screen_it_is_on() {
        let free = rect(0, 0, 1920, 1040);
        assert_eq!(centred(free, 96, (0, 0)), rect(370, 140, 1550, 900));
        assert_eq!(centred(free, 96, (16, 8)), rect(362, 136, 1558, 904));

        // A second screen to the left of the first, at 150 %.
        let free = rect(-2560, 0, 0, 1392);
        assert_eq!(centred(free, 144, (0, 0)), rect(-2165, 126, -395, 1266));
    }

    /// A small notebook at 125 %, with the taskbar on top. The title bar must
    /// not end up under it.
    #[test]
    fn it_is_never_larger_than_the_screen() {
        let free = rect(0, 48, 1366, 768);
        assert_eq!(centred(free, 120, (0, 0)), rect(0, 48, 1366, 768));
    }
}
