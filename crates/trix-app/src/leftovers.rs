//! What 1.x and the last update have left behind.
//!
//! It goes once the new window is on the screen, and not before. Until then it is the way
//! back: 2.0 draws its window in another way than 1.x did, and somewhere that may not
//! work. Whatever cannot be cleared away now is tried again on the next start.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use trix_client::update::{self, OLD_SUFFIX};
use trix_daemon::autostart;
use trix_daemon::programs::Programs;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::core::{HSTRING, w};

const PROGRAM: &str = "Trix.exe";
const OLD_RECORDER: &str = "trix-daemon.exe";
const OLD_WINDOW: &str = "trix-ui.exe";

/// By then the window has shown what there is to show, a recorder of 1.x has made room
/// for ours, and the browser the old window was made of has closed as well.
const SETTLED: Duration = Duration::from_secs(5);

/// Waits a little and clears up beside `exe`. Not for the thread that draws.
pub fn clear_away(exe: &Path) {
    std::thread::sleep(SETTLED);
    let Some(folder) = exe.parent() else { return };
    if is_passing(folder, &std::env::temp_dir()) {
        return;
    }
    // Cargo puts its programs side by side, and those of 1.x are among them. Beside a Trix
    // that is only being tried out, `build-app.ps1` puts the same file.
    if folder.join(".cargo-lock").exists() {
        return;
    }
    // Asked the way the settings are found, which makes it possible to try this out.
    let browser = std::env::var_os("LOCALAPPDATA").map(|data| {
        // What the old window called itself, and what it was made of.
        Path::new(&data).join("dev.trix.desktop").join("EBWebView")
    });
    clear(exe, folder, browser.as_deref(), &autostart::take_over);
}

/// Whether Windows will throw this folder away. That is where Trix runs if somebody opens it
/// inside the zip, without unpacking that. Nothing may be made to start from there.
fn is_passing(folder: &Path, thrown_away: &Path) -> bool {
    match (fs::canonicalize(folder), fs::canonicalize(thrown_away)) {
        (Ok(folder), Ok(thrown_away)) => folder.starts_with(thrown_away),
        _ => false,
    }
}

fn clear(
    exe: &Path,
    folder: &Path,
    browser: Option<&Path>,
    take_over: &dyn Fn(&str) -> anyhow::Result<bool>,
) {
    let did = |what: &str, result: io::Result<bool>| match result {
        Ok(true) => tracing::info!("{what}"),
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "not yet: {what}"),
    };
    let moved = Programs::single(exe).at_login().map_or(Ok(false), take_over);
    match &moved {
        Ok(true) => tracing::info!("Windows starts this recorder at login now"),
        Ok(false) => {}
        Err(error) => tracing::warn!(error = %format!("{error:#}"), "Start with Windows stays"),
    }
    // It is what Windows starts at login if that could not be changed.
    if moved.is_ok() {
        did("the recorder of 1.x is gone", remove(&folder.join(OLD_RECORDER)));
    }
    did("the window of 1.x opens this one now", stand_in_for(exe, &folder.join(OLD_WINDOW)));
    for name in [OLD_RECORDER, OLD_WINDOW] {
        let old = folder.join(format!("{name}{OLD_SUFFIX}"));
        did("a program of 1.x is gone", remove(&old));
    }
    update::clean_up_after(folder);
    if let Some(browser) = browser {
        did("the browser data of 1.x is gone", remove_browser(browser));
    }
}

/// Whether there was one to remove.
fn remove(file: &Path) -> io::Result<bool> {
    match fs::remove_file(file) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Puts a copy of Trix in the place of the window of 1.x, if that is still there. It
/// starts the real one: see [`crate::role`]. Shortcuts and pins on the taskbar go on
/// working that way.
fn stand_in_for(exe: &Path, old: &Path) -> io::Result<bool> {
    if !old.exists() || is_trix(old) {
        return Ok(false);
    }
    let with = |suffix: &str| PathBuf::from(format!("{}{suffix}", old.display()));
    let (new, aside) = (with(".new"), with(OLD_SUFFIX));
    // Under another name first. The window may be closed at any moment, and that ends this
    // as well. Half a program under the name a shortcut points to would open nothing.
    fs::copy(exe, &new)?;
    // The old one may be open. Then it cannot be deleted or written over, but renamed.
    let moved = update::rename(old, &aside).and_then(|()| {
        update::rename(&new, old).inspect_err(|_| {
            let _ = update::rename(&aside, old);
        })
    });
    if moved.is_err() {
        let _ = fs::remove_file(&new);
    }
    moved.map(|()| true)
}

/// The folder of the old window's browser, about a hundred megabytes. Nothing in it is
/// the user's but the volume of the player.
fn remove_browser(folder: &Path) -> io::Result<bool> {
    let aside = folder.with_extension("old");
    // Trix was closed before it was through with it the last time.
    let is_left = aside.exists();
    if is_left {
        fs::remove_dir_all(&aside)?;
    }
    if folder.exists() {
        // Windows refuses that while anything in it is in use, so it is all or nothing.
        fs::rename(folder, &aside)?;
        fs::remove_dir_all(&aside)?;
    } else if !is_left {
        return Ok(false);
    }
    if let Some(parent) = folder.parent() {
        // Only if it is empty now.
        let _ = fs::remove_dir(parent);
    }
    Ok(true)
}

/// Whether this program is Trix since 2.0, whatever it is called. None of 1.x says that of
/// itself, and one of those, the command line tool, even has the same name.
pub fn is_trix(program: &Path) -> bool {
    original_name(program).as_deref() == Some(PROGRAM)
}

/// The name `build.rs` has written into the program.
fn original_name(program: &Path) -> Option<String> {
    let program = HSTRING::from(program);
    unsafe {
        let size = GetFileVersionInfoSizeW(&program, None);
        if size == 0 {
            return None;
        }
        // Of `u32`, because there are texts in it, and those begin at even addresses.
        let mut info = vec![0u32; size as usize / 4 + 1];
        GetFileVersionInfoW(&program, None, size, info.as_mut_ptr().cast()).ok()?;
        let (mut text, mut length) = (std::ptr::null_mut(), 0);
        let place = w!(r"\StringFileInfo\040904B0\OriginalFilename");
        let found = VerQueryValueW(info.as_ptr().cast(), place, &mut text, &mut length);
        if !found.as_bool() || text.is_null() {
            return None;
        }
        let text = std::slice::from_raw_parts(text.cast::<u16>(), length as usize);
        let end = text.iter().position(|letter| *letter == 0).unwrap_or(text.len());
        Some(String::from_utf16_lossy(&text[..end]))
    }
}

#[cfg(test)]
pub mod tests {
    use std::cell::RefCell;
    use std::ops::Deref;

    use super::*;

    /// A folder of its own, never the one somebody has Trix in.
    pub struct Folder(PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("trix-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        pub fn put(&self, name: &str, what: impl AsRef<[u8]>) -> PathBuf {
            let file = self.0.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, what).unwrap();
            file
        }

        /// The names of everything in it.
        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<_> =
                entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    impl Deref for Folder {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A program that says of itself that it is Trix: `build.rs` writes that into this
    /// one as well.
    pub fn trix() -> Vec<u8> {
        fs::read(std::env::current_exe().unwrap()).unwrap()
    }

    /// A folder as the updater of 1.x leaves it, and Trix in it.
    fn updated(name: &str) -> (Folder, PathBuf) {
        let folder = Folder::new(name);
        for old in ["trix.exe.old", "trix-daemon.exe.old", "trix-ui.exe.old"] {
            folder.put(old, b"1.6.1");
        }
        folder.put(r".trix-update\staged\README.txt", b"2.0");
        folder.put("README.txt", b"2.0");
        folder.put("trix-daemon.exe", trix());
        folder.put("trix-ui.exe", trix());
        let exe = folder.put("Trix.exe", trix());
        (folder, exe)
    }

    fn not_at_login(_: &str) -> anyhow::Result<bool> {
        Ok(false)
    }

    #[test]
    fn it_knows_its_own_kind() {
        let folder = Folder::new("kind");
        assert!(is_trix(&folder.put("trix-ui.exe", trix())));
        assert!(!is_trix(&folder.put("trix.exe", b"MZ")));
        assert!(!is_trix(&folder.join("nothing.exe")));
        // Every program of Windows says something else.
        let system = std::env::var("SystemRoot").unwrap();
        assert!(!is_trix(&Path::new(&system).join(r"System32\cmd.exe")));
    }

    #[test]
    fn after_an_update_from_1x_only_what_is_needed_stays() {
        let (folder, exe) = updated("updated");
        let mine = folder.put("my notes.txt", b"mine");
        let asked = RefCell::new(Vec::new());
        clear(&exe, &folder, None, &|command| {
            asked.borrow_mut().push(command.to_string());
            Ok(true)
        });
        assert_eq!(folder.names(), ["README.txt", "Trix.exe", "my notes.txt", "trix-ui.exe"]);
        assert_eq!(fs::read(mine).unwrap(), b"mine");
        assert_eq!(*asked.borrow(), [format!("\"{}\" --background", exe.display())]);
        // Nothing is left to do.
        clear(&exe, &folder, None, &not_at_login);
        assert_eq!(folder.names().len(), 4);
    }

    /// Somebody has unzipped 2.0 over 1.6. `trix.exe` is gone by that, the others are not.
    #[test]
    fn the_old_window_opens_the_new_one_from_now_on() {
        let folder = Folder::new("by-hand");
        let exe = folder.put("Trix.exe", trix());
        folder.put("trix-daemon.exe", b"1.6.1");
        let old = folder.put("trix-ui.exe", b"1.6.1");
        clear(&exe, &folder, None, &not_at_login);
        assert_eq!(folder.names(), ["Trix.exe", "trix-ui.exe"]);
        assert!(is_trix(&old));
        // Who never had 1.x gets none.
        fs::remove_file(old).unwrap();
        clear(&exe, &folder, None, &not_at_login);
        assert_eq!(folder.names(), ["Trix.exe"]);
    }

    /// Windows would start nothing at the next login.
    #[test]
    fn the_old_recorder_stays_while_windows_may_still_start_it() {
        let (folder, exe) = updated("login");
        clear(&exe, &folder, None, &|_| anyhow::bail!("the registry is locked"));
        assert_eq!(folder.names(), ["README.txt", "Trix.exe", "trix-daemon.exe", "trix-ui.exe"]);
    }

    #[test]
    fn what_is_in_use_is_left_for_the_next_time() {
        let (folder, exe) = updated("in-use");
        let old = folder.join("trix-ui.exe.old");
        // Windows does not share a program that runs for writing or deleting. This file
        // is not shared at all.
        let held = {
            use std::os::windows::fs::OpenOptionsExt as _;
            fs::OpenOptions::new().read(true).share_mode(0).open(&old).unwrap()
        };
        clear(&exe, &folder, None, &not_at_login);
        assert!(old.exists() && !folder.join("trix-daemon.exe").exists());
        drop(held);
        clear(&exe, &folder, None, &not_at_login);
        assert_eq!(folder.names(), ["README.txt", "Trix.exe", "trix-ui.exe"]);
    }

    #[test]
    fn the_browser_of_the_old_window_goes_as_a_whole_or_not_at_all() {
        let folder = Folder::new("browser");
        let browser = folder.join(r"dev.trix.desktop\EBWebView");
        let file = folder.put(r"dev.trix.desktop\EBWebView\Default\Cookies", b"none");
        let exe = folder.put(r"trix\Trix.exe", trix());
        let trix = exe.parent().unwrap().to_path_buf();

        let held = fs::File::open(&file).unwrap();
        clear(&exe, &trix, Some(&browser), &not_at_login);
        assert!(file.exists(), "the old window is still open");
        drop(held);
        clear(&exe, &trix, Some(&browser), &not_at_login);
        assert_eq!(folder.names(), ["trix"]);

        // Something in there that is not the browser's, and the rest of a clearing that was
        // cut off, after which somebody has opened 1.x once more.
        let theirs = folder.put(r"dev.trix.desktop\notes.txt", b"mine");
        let rest = folder.put(r"dev.trix.desktop\EBWebView.old\Default\Cookies", b"none");
        folder.put(r"dev.trix.desktop\EBWebView\Default\Cookies", b"none");
        clear(&exe, &trix, Some(&browser), &not_at_login);
        assert!(theirs.exists() && !browser.exists() && !rest.exists());
    }

    /// Explorer opens a program inside a zip without a word, and it even works. Until the
    /// folder is thrown away.
    #[test]
    fn a_trix_that_was_never_unzipped_takes_nothing_over() {
        let temp = std::env::temp_dir();
        let inside = Folder::new("Temp1_Trix-2.0.0-Windows.zip");
        inside.put(r"Trix\Trix.exe", b"");
        assert!(is_passing(&inside.join("Trix"), &temp));
        assert!(!is_passing(temp.parent().unwrap(), &temp));
        assert!(!is_passing(Path::new(r"C:\Windows"), &temp));
    }

    /// Its window was closed while it was at it.
    #[test]
    fn half_a_stand_in_is_never_under_the_name_of_one() {
        let folder = Folder::new("half");
        let exe = folder.put("Trix.exe", trix());
        let old = folder.put("trix-ui.exe", b"1.6.1");
        folder.put("trix-ui.exe.new", b"half");
        clear(&exe, &folder, None, &not_at_login);
        assert!(is_trix(&old));
        assert_eq!(folder.names(), ["Trix.exe", "trix-ui.exe"]);

        // And if it cannot take its place, the old one keeps it.
        fs::write(&old, b"1.6.1").unwrap();
        folder.put(r"trix-ui.exe.old\in the way", b"");
        clear(&exe, &folder, None, &not_at_login);
        assert_eq!(fs::read(&old).unwrap(), b"1.6.1");
        assert_eq!(folder.names(), ["Trix.exe", "trix-ui.exe", "trix-ui.exe.old"]);
    }
}
