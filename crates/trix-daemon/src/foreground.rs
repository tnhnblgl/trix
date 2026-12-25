//! Which program the window in front belongs to.
//!
//! Asked once a second while there are games on the list or a card on Discord,
//! so it has to cost next to nothing. And it has to be harmless to games that
//! watch who touches them: Windows is asked for the window and the number of
//! its process, and only when that number is another one, for the name of the
//! process's file. That and whether it still runs take one right, the least
//! there is. Nothing is read from the program, and nothing is put into it.
//! Windows also says what stands on the window, but it is asked for that only
//! if the program is one that runs any game, like Java.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HANDLE, HWND, STILL_ACTIVE};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::games::Front;
use crate::known;

/// Answers who is in front. `None` if nobody is, as on the lock screen, or if
/// Windows will not say whose window it is.
pub(crate) fn finder() -> impl Fn() -> Option<Front> + Send + Sync + 'static {
    let last: Mutex<Option<(u32, Front)>> = Mutex::new(None);
    move || {
        let window = unsafe { GetForegroundWindow() };
        let pid = process_of(window)?;
        let mut last = last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // `last` holds its process open, and until that is let go of Windows
        // gives the number to nobody else.
        if last.as_ref().is_none_or(|(known, _)| *known != pid) {
            *last = program(pid).map(|front| (pid, front));
        }
        let (_, front) = last.as_ref()?;
        // Not kept with the rest: a program can write something else on it.
        let title = known::takes_the_title(&front.exe).then(|| title_of(window));
        Some(Front { title: title.unwrap_or_default(), ..front.clone() })
    }
}

/// What stands on it. Windows knows that, so the program is not disturbed.
fn title_of(window: HWND) -> String {
    let mut title = [0; 256];
    let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
    String::from_utf16_lossy(title.get(..length).unwrap_or_default())
}

/// The process a window belongs to.
///
/// The frame around a Store app belongs to Windows, and the app to whoever owns
/// the window inside it. `trix-window` has the same few lines for its list of
/// running programs, or a game picked there would never be found here.
fn process_of(window: HWND) -> Option<u32> {
    if window.is_invalid() {
        return None;
    }
    let mut pid = 0;
    unsafe {
        let class = w!("Windows.UI.Core.CoreWindow");
        let inner = FindWindowExW(Some(window), None, class, PCWSTR::null());
        GetWindowThreadProcessId(inner.unwrap_or(window), Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

fn program(pid: u32) -> Option<Front> {
    let process = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        OwnedHandle::from_raw_handle(process.0)
    };
    let handle = |process: &OwnedHandle| HANDLE(process.as_raw_handle());
    // The longest path Windows has.
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    let buffer = PWSTR(path.as_mut_ptr());
    unsafe {
        QueryFullProcessImageNameW(handle(&process), PROCESS_NAME_WIN32, buffer, &mut length)
    }
    .ok()?;
    let path = String::from_utf16_lossy(path.get(..length as usize)?);
    let exe = Path::new(&path).file_name()?.to_string_lossy().into_owned();
    // Windows answers with this number while it runs. A program that ended with the
    // same one would seem to run on, which is why Windows asks everybody not to.
    let runs = move || {
        let mut code = 0;
        let asked = unsafe { GetExitCodeProcess(handle(&process), &mut code) };
        asked.is_ok() && code == STILL_ACTIVE.0 as u32
    };
    Some(Front { exe, path, title: String::new(), runs: Arc::new(runs) })
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_program_is_known_by_the_name_of_its_file() {
        let front = program(std::process::id()).expect("Windows knows this one");
        let own = std::env::current_exe().unwrap();
        assert_eq!(Some(front.exe.as_str()), own.file_name().and_then(|name| name.to_str()));
        assert!(front.path.ends_with(&front.exe) && front.path.len() > front.exe.len());
        assert!((front.runs)());
        assert!(program(u32::MAX).is_none(), "there is no such process");
    }

    #[test]
    fn the_end_of_a_program_is_noticed() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // It waits for a line that never comes.
        let mut child = Command::new("findstr.exe")
            .arg("nothing")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("part of Windows");
        let front = program(child.id()).expect("Windows knows this one");
        assert_eq!(front.exe.to_lowercase(), "findstr.exe");
        assert!((front.runs)());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!(front.runs)());
        assert!(!(front.clone().runs)(), "whoever kept a copy sees it too");
    }

    /// Whatever is in front while the tests run, asking must work, and asking
    /// again must be cheap: this happens once a second for hours.
    #[test]
    fn asking_again_costs_next_to_nothing() {
        let finder = finder();
        let first = finder().map(|front| front.exe);
        let started = Instant::now();
        for _ in 0..1000 {
            let _ = finder();
        }
        let took = started.elapsed();
        assert!(took < Duration::from_secs(1), "{took:?} for a thousand looks at {first:?}");
    }

    #[test]
    fn no_window_belongs_to_nobody() {
        assert_eq!(process_of(HWND::default()), None);
    }
}
