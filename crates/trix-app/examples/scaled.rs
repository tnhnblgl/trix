//! The real window as it looks on a screen with another display scale, to be
//! looked at without changing the settings of Windows:
//!
//! ```text
//! cargo run -p trix-app --example scaled -- 150
//! ```
//!
//! It tells its own window what Windows tells one that is moved to such a
//! screen. The recorder is started and used as in Trix itself, so give it an
//! `%APPDATA%` of its own.

use std::time::Duration;

use trix_client::daemon::RecorderProgram;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SendMessageW,
    WM_DPICHANGED,
};
use windows::core::w;

fn main() -> anyhow::Result<()> {
    let first = std::env::args().nth(1);
    let exe = std::env::current_exe()?;
    if first.as_deref() == Some("--background") {
        return trix_daemon::run::run(trix_daemon::programs::Programs::single(&exe));
    }
    let percent: u32 = first.as_deref().unwrap_or("150").parse()?;
    std::thread::spawn(move || {
        let window = loop {
            match own_window() {
                Some(window) => break window,
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        unsafe { move_to_scale(window, percent) };
    });
    let recorder = RecorderProgram { program: exe, args: vec!["--background".into()] };
    trix_window::run(recorder, || ()).map_err(anyhow::Error::msg)?;
    Ok(())
}

fn own_window() -> Option<HWND> {
    let mut window = None;
    loop {
        let next = unsafe { FindWindowExW(None, window, None, w!("Trix")) }.ok()?;
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(next, Some(&mut owner)) };
        if owner == unsafe { GetCurrentProcessId() } && unsafe { IsWindowVisible(next) }.as_bool() {
            return Some(next);
        }
        window = Some(next);
    }
}

unsafe fn move_to_scale(window: HWND, percent: u32) {
    let mut place = RECT::default();
    unsafe {
        let _ = GetWindowRect(window, &mut place);
        let (now, then) = (GetDpiForWindow(window) as i32, (96 * percent / 100) as i32);
        place.right = place.left + (place.right - place.left) * then / now;
        place.bottom = place.top + (place.bottom - place.top) * then / now;
        let both = (then | then << 16) as usize;
        SendMessageW(
            window,
            WM_DPICHANGED,
            Some(WPARAM(both)),
            Some(LPARAM(&raw const place as isize)),
        );
    }
}
