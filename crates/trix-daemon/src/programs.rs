//! Which programs make up the Trix a recorder belongs to.
//!
//! Until 2.0 there are two, side by side: the recorder `trix-daemon.exe` and the
//! window `trix-ui.exe`. In 2.0 it is one `Trix.exe`, which records when it is
//! started with [`RECORDER_ARG`]. The recorder has to know which for two things:
//! what "Open Trix" starts, and what "Start with Windows" has Windows start.

use std::path::{Path, PathBuf};

/// Starts the one program of 2.0 as the recorder instead of as the window.
pub const RECORDER_ARG: &str = "--background";

/// Starts it as what sends a clip to Discord, for the recorder.
pub const SHARE_ARG: &str = "--share";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Programs {
    window: Option<PathBuf>,
    at_login: Option<String>,
    sender: Option<PathBuf>,
}

impl Programs {
    /// The recorder as a program of its own, with `trix-ui.exe` beside it.
    ///
    /// There is no window to open when `recorder` has no real parent directory,
    /// which is also what a bare `trix-daemon.exe` comes down to: its parent is
    /// `Some("")`. Joined to that, the name would be looked for in the current
    /// directory, and a recorder started from the Run key, a script or a shell
    /// has any directory there but its own.
    pub fn separate(recorder: &Path) -> Self {
        let folder = recorder.parent().filter(|folder| !folder.as_os_str().is_empty());
        Self {
            window: folder.map(|folder| folder.join("trix-ui.exe")),
            at_login: Some(quoted(recorder)),
            sender: None,
        }
    }

    /// One program for both.
    pub fn single(exe: &Path) -> Self {
        Self {
            window: Some(exe.to_path_buf()),
            at_login: Some(format!("{} {RECORDER_ARG}", quoted(exe))),
            sender: Some(exe.to_path_buf()),
        }
    }

    /// The program that opens the window. Whether it is there is for the caller
    /// to see: a recorder is allowed to run without one.
    pub fn window(&self) -> Option<&Path> {
        self.window.as_deref()
    }

    /// The command line Windows runs at login.
    pub fn at_login(&self) -> Option<&str> {
        self.at_login.as_deref()
    }

    /// With another program to send clips with. For tests, which have a Discord of
    /// their own: what ships only knows the real one.
    pub fn sending_with(self, program: &Path) -> Self {
        Self { sender: Some(program.to_path_buf()), ..self }
    }

    /// The program that sends clips, if it is started with [`SHARE_ARG`]. The two
    /// programs of 1.x know nothing of that.
    pub fn sender(&self) -> Option<&Path> {
        self.sender.as_deref()
    }
}

/// Quoted, because a path with spaces (`C:\Program Files\...`) in an unquoted
/// command line is read as a program and its arguments.
fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_programs_open_the_one_beside_the_recorder() {
        let programs = Programs::separate(Path::new(r"C:\Program Files\Trix\trix-daemon.exe"));
        assert_eq!(programs.window(), Some(Path::new(r"C:\Program Files\Trix\trix-ui.exe")));
        assert_eq!(programs.at_login(), Some(r#""C:\Program Files\Trix\trix-daemon.exe""#));
        assert_eq!(programs.sender(), None);
    }

    #[test]
    fn a_recorder_without_a_folder_guesses_no_window() {
        assert_eq!(Programs::separate(Path::new("trix-daemon.exe")).window(), None);
        assert_eq!(Programs::separate(Path::new("")).window(), None);
    }

    /// Opening the window must not carry the recorder's argument along, and the
    /// entry at login must.
    #[test]
    fn one_program_is_its_own_window_and_records_at_login() {
        let exe = Path::new(r"D:\My Games\Trix\Trix.exe");
        let programs = Programs::single(exe);
        assert_eq!(programs.window(), Some(exe));
        assert_eq!(programs.at_login(), Some(r#""D:\My Games\Trix\Trix.exe" --background"#));
        assert_eq!(programs.sender(), Some(exe));
    }
}
