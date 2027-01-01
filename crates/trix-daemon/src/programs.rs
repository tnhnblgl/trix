//! What belongs to the recorder beside itself: the window that "Open Trix" opens,
//! what "Start with Windows" has Windows start, and what takes a clip to Discord.
//! All of them are `Trix.exe`, which records when it is started with [`RECORDER_ARG`].

use std::path::{Path, PathBuf};

/// Starts `Trix.exe` as the recorder instead of as the window.
pub const RECORDER_ARG: &str = "--background";

/// Starts it as what speaks to the internet for the recorder: it sends a clip to Discord, or
/// asks Steam about a game.
pub const SHARE_ARG: &str = "--share";

/// Nothing is there only if Windows does not say where this program is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Programs {
    window: Option<PathBuf>,
    at_login: Option<String>,
    sender: Option<PathBuf>,
}

impl Programs {
    pub fn of(trix: &Path) -> Self {
        Self {
            window: Some(trix.to_path_buf()),
            // Quoted, because a path with spaces (`C:\Program Files\...`) in an unquoted
            // command line is read as a program and its arguments.
            at_login: Some(format!("\"{}\" {RECORDER_ARG}", trix.display())),
            sender: Some(trix.to_path_buf()),
        }
    }

    /// The program that opens the window. Whether it is still there is for the caller to
    /// see.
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

    /// The program that sends clips, if it is started with [`SHARE_ARG`].
    pub fn sender(&self) -> Option<&Path> {
        self.sender.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opening the window must not carry the recorder's argument along, and the
    /// entry at login must.
    #[test]
    fn one_program_is_its_own_window_and_records_at_login() {
        let trix = Path::new(r"D:\My Games\Trix\Trix.exe");
        let programs = Programs::of(trix);
        assert_eq!(programs.window(), Some(trix));
        assert_eq!(programs.at_login(), Some(r#""D:\My Games\Trix\Trix.exe" --background"#));
        assert_eq!(programs.sender(), Some(trix));
    }
}
