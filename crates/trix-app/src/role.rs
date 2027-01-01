//! Which part of Trix this start is.
//!
//! There is one program. Its arguments say what it is wanted for, and its name may do so
//! as well: the updater of 1.x puts it in the place of each of the three programs it
//! knows, and a shortcut or a pin on the taskbar can still point to one of those.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use trix_client::update::RESTART;
use trix_daemon::programs::{RECORDER_ARG, SHARE_ARG};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

use crate::leftovers::is_trix;

#[derive(Debug, PartialEq, Eq)]
pub enum Role {
    /// Says which version this is.
    Version,
    Recorder,
    /// Sends one clip to Discord or asks Steam about a game, for the recorder.
    Share,
    /// The window, once the process with this number has ended.
    Window {
        after: Option<u32>,
    },
    /// A copy of Trix under a name of 1.x. It starts the real one, and goes.
    StandIn {
        program: PathBuf,
        args: Vec<&'static str>,
    },
}

impl Role {
    pub fn of(exe: &Path, args: &[OsString]) -> Self {
        let told = |wanted: &str| args.iter().any(|arg| arg == wanted);
        if told("--version") {
            return Self::Version;
        }
        // Whoever starts this is the recorder, and it means this very program.
        if told(SHARE_ARG) {
            return Self::Share;
        }
        if let Some(real) = stands_in(exe, told(RECORDER_ARG)) {
            return real;
        }
        if told(RECORDER_ARG) {
            return Self::Recorder;
        }
        let after = match args {
            [restart, wait, process] if *restart == RESTART[0] && *wait == RESTART[1] => {
                process.to_str().and_then(|process| process.parse().ok())
            }
            _ => None,
        };
        Self::Window { after }
    }
}

/// Without the real one beside it, this is Trix, whatever it is called. Then what it is
/// told counts, as always.
fn stands_in(exe: &Path, told_to_record: bool) -> Option<Role> {
    let name = exe.file_name()?.to_str()?.to_ascii_lowercase();
    let records = match name.as_str() {
        // It never had to be told.
        "trix-daemon.exe" => true,
        "trix-ui.exe" => told_to_record,
        _ => return None,
    };
    let args = if records { vec![RECORDER_ARG] } else { Vec::new() };
    let program = exe.with_file_name("Trix.exe");
    // To Windows, the command line tool of 1.x has the same name.
    is_trix(&program).then_some(Role::StandIn { program, args })
}

/// Starts the real Trix. Windows lets a program come to the front that was started by a
/// click, and not one that was started by that one, unless it is allowed to.
pub fn start(program: &Path, args: &[&str]) -> std::io::Result<()> {
    let started = Command::new(program).args(args).spawn()?;
    unsafe {
        let _ = AllowSetForegroundWindow(started.id());
    }
    Ok(())
}

/// How long the window before this one gets to close. It takes a moment. But its number
/// may have gone to another process by now, and that one could run until the next
/// restart of Windows.
const TO_CLOSE: Duration = Duration::from_secs(60);

/// How long to wait if Windows will not let that process be watched. That does not mean
/// that it is gone.
const TO_CLOSE_UNSEEN: Duration = Duration::from_secs(2);

/// Waits until the window before this one has closed. Two at a time would find each
/// other, and the new one would leave the old one to it.
pub fn wait_for(process: u32) {
    let watched = unsafe {
        OpenProcess(PROCESS_SYNCHRONIZE, false, process).map(|handle| {
            let ended = WaitForSingleObject(handle, TO_CLOSE.as_millis() as u32) == WAIT_OBJECT_0;
            let _ = CloseHandle(handle);
            ended
        })
    };
    match watched {
        Ok(true) => {}
        Ok(false) => tracing::warn!(process, "the window before this one is still open"),
        Err(error) => {
            tracing::debug!(process, %error, "the window before this one cannot be watched");
            std::thread::sleep(TO_CLOSE_UNSEEN);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::leftovers::tests::{Folder, trix};

    fn role(exe: &Path, args: &str) -> Role {
        let args: Vec<OsString> = args.split_whitespace().map(OsString::from).collect();
        Role::of(exe, &args)
    }

    #[test]
    fn what_it_is_told_decides() {
        let exe = Path::new(r"D:\My Games\Trix\Trix.exe");
        assert_eq!(role(exe, ""), Role::Window { after: None });
        assert_eq!(role(exe, "-v"), Role::Window { after: None });
        assert_eq!(role(exe, "--background"), Role::Recorder);
        assert_eq!(role(exe, "--background -v"), Role::Recorder);
        assert_eq!(role(exe, "--version"), Role::Version);
        assert_eq!(role(exe, "--share"), Role::Share);
    }

    /// The first half is the command line of every updater since 0.5.3. No program that
    /// is out there can learn another one.
    #[test]
    fn it_waits_for_the_window_that_has_updated_itself() {
        let exe = Path::new(r"C:\Trix\trix.exe");
        assert_eq!(role(exe, "restart-ui --wait-pid 4321"), Role::Window { after: Some(4321) });
        for odd in ["restart-ui", "restart-ui --wait-pid", "restart-ui --wait-pid soon"] {
            assert_eq!(role(exe, odd), Role::Window { after: None }, "{odd}");
        }
    }

    #[test]
    fn under_an_old_name_it_starts_the_real_one() {
        let folder = Folder::new("stand-in");
        let real = folder.put("Trix.exe", trix());
        let as_recorder = Role::StandIn { program: real.clone(), args: vec!["--background"] };
        let as_window = Role::StandIn { program: real, args: Vec::new() };
        for name in ["trix-daemon.exe", "TRIX-DAEMON.EXE"] {
            assert_eq!(role(&folder.join(name), ""), as_recorder, "{name}");
        }
        assert_eq!(role(&folder.join("trix-ui.exe"), ""), as_window);
        // It was the only one there when Windows was told to start it at login.
        assert_eq!(role(&folder.join("trix-ui.exe"), "--background"), as_recorder);
        // 1.x asks every program it has just unpacked, and has done so for years.
        assert_eq!(role(&folder.join("trix-ui.exe"), "--version"), Role::Version);
    }

    #[test]
    fn on_its_own_it_is_trix_under_any_name() {
        let folder = Folder::new("alone");
        for name in ["trix-ui.exe", "trix-daemon.exe"] {
            assert_eq!(role(&folder.join(name), ""), Role::Window { after: None }, "{name}");
            assert_eq!(role(&folder.join(name), "--background"), Role::Recorder, "{name}");
            assert_eq!(role(&folder.join(name), "--share"), Role::Share, "{name}");
        }
        // This is the command line tool of 1.x, and it knows no window.
        folder.put("trix.exe", b"something else");
        assert_eq!(role(&folder.join("trix-ui.exe"), ""), Role::Window { after: None });
    }

    #[test]
    fn it_does_not_wait_for_a_window_that_has_gone() {
        let gone = Command::new("cmd").args(["/c", "exit"]).spawn().and_then(|mut child| {
            child.wait()?;
            Ok(child.id())
        });
        let begun = Instant::now();
        wait_for(gone.unwrap());
        assert!(begun.elapsed() < TO_CLOSE_UNSEEN * 3);
    }
}
