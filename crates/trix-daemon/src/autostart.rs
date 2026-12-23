//! Opt-in autostart through `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//!
//! The registry is the source of truth rather than `config.toml`: a user who
//! removes the Run entry with regedit or a startup manager has disabled
//! autostart, and a config file claiming otherwise would be lying to the
//! settings page. `config.get` therefore reports what this module reads, not
//! what the file holds (spec §7.3).
//!
//! `HKCU` needs no elevation, which is the whole reason autostart is per-user
//! and not a service.

use anyhow::{Context as _, Result};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::HSTRING;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The Run value name. Also what the user sees in Task Manager's Startup tab.
pub const VALUE_NAME: &str = "Trix";

/// True if Windows runs `command` at login. The command is the recorder's own
/// ([`Programs::at_login`](crate::programs::Programs::at_login)), and one function
/// writes it and compares it, so the two can never disagree about its shape.
pub fn is_enabled(command: &str) -> bool {
    is_enabled_at(RUN_KEY, VALUE_NAME, command)
}

/// Adds or removes the Run entry. Idempotent in both directions.
pub fn set_enabled(command: &str, enabled: bool) -> Result<()> {
    set_enabled_at(RUN_KEY, VALUE_NAME, command, enabled)
}

/// Has Windows start `command` at login if it starts a recorder of 1.x now, wherever that
/// is: whoever updates by hand has unzipped the new one into a folder of its own. Says
/// whether it did. What else Windows starts, or that it starts nothing, is the user's.
pub fn take_over(command: &str) -> Result<bool> {
    take_over_at(RUN_KEY, VALUE_NAME, command)
}

fn take_over_at(key_path: &str, name: &str, command: &str) -> Result<bool> {
    let stored = open_key(key_path, KEY_READ).ok().and_then(|key| read_sz(&key, name));
    if !stored.is_some_and(|stored| starts_a_recorder_of_1x(&stored)) {
        return Ok(false);
    }
    write_sz(key_path, name, command)?;
    Ok(true)
}

/// 1.x has written nothing but the path of `trix-daemon.exe`, in quotes.
fn starts_a_recorder_of_1x(command: &str) -> bool {
    let program = std::path::Path::new(command.trim().trim_matches('"'));
    program.file_name().is_some_and(|name| name.eq_ignore_ascii_case("trix-daemon.exe"))
}

/// An open handle that closes itself. `set_enabled_at` has several failure
/// paths after the key is open, and a `?` on any of them would otherwise leak
/// the handle — this daemon runs for a whole gaming session and the leak would
/// be per-toggle.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_key(path: &str, access: REG_SAM_FLAGS) -> Result<Key> {
    let mut key = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, access, &mut key) };
    if status != ERROR_SUCCESS {
        return Err(win32(status)).with_context(|| format!("opening HKCU\\{path}"));
    }
    Ok(Key(key))
}

/// Opens `path`, creating it if it is not there. Only the write path needs
/// this: an account that has never had an entry may have no Run key yet, and a
/// test's scratch key is not there either.
fn create_key(path: &str) -> Result<Key> {
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE | KEY_READ,
            None,
            &mut key,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(win32(status)).with_context(|| format!("creating HKCU\\{path}"));
    }
    Ok(Key(key))
}

fn win32(status: WIN32_ERROR) -> windows::core::Error {
    windows::core::Error::from(status.to_hresult())
}

/// Reads the value as a string, or `None` if it is missing or unreadable.
fn read_sz(key: &Key, name: &str) -> Option<String> {
    let name = HSTRING::from(name);
    // Size first: a Run value holds a path, and a path is not bounded by
    // MAX_PATH.
    let mut len: u32 = 0;
    let status = unsafe { RegQueryValueExW(key.0, &name, None, None, None, Some(&mut len)) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let mut bytes = vec![0u8; len as usize];
    let status = unsafe {
        RegQueryValueExW(key.0, &name, None, None, Some(bytes.as_mut_ptr()), Some(&mut len))
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    // REG_SZ is UTF-16, and the terminating NUL is part of the stored value.
    // `as_chunks` leaves a trailing odd byte out rather than panicking on a
    // value some other program wrote at an odd length.
    let wide: Vec<u16> = bytes[..len as usize]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

/// Reads as off when the key or the value is missing, when the read fails
/// outright, and when the entry names a different binary. There is no third
/// answer to give a settings page: a Run entry that cannot be read, or that
/// starts something else, is not going to start *this* daemon at login.
///
/// The path comparison is the part that took a bug report to arrive. The value
/// stores an absolute path, and the updater's `swap_in` keeps the folder, so
/// the entry survives a normal update — but a user who unzips a new Trix into
/// a new folder leaves the old path behind. Checking only that the value
/// *exists* reported autostart as on while the entry launched the old copy, or
/// nothing at all once that folder was deleted, and the settings toggle looked
/// correct, so there was nothing to act on. Reading as off instead makes the
/// toggle the repair: switching it on rewrites the entry with this exe's path.
fn is_enabled_at(key_path: &str, name: &str, command: &str) -> bool {
    let Ok(key) = open_key(key_path, KEY_READ) else { return false };
    let Some(stored) = read_sz(&key, name) else { return false };
    // Case-insensitive because Windows paths are, and trimmed because a value
    // edited by hand in regedit can pick up surrounding whitespace.
    stored.trim().eq_ignore_ascii_case(command.trim())
}

fn set_enabled_at(key_path: &str, name: &str, command: &str, enabled: bool) -> Result<()> {
    if !enabled {
        // Nothing to remove from a key that is not there. Opening for write
        // would create nothing and fail, and a user who cleaned out the entry
        // by hand must still be able to toggle the setting off.
        let key = match open_key(key_path, KEY_WRITE) {
            Ok(key) => key,
            Err(_) if !is_enabled_at(key_path, name, command) => return Ok(()),
            Err(e) => return Err(e),
        };
        let status = unsafe { RegDeleteValueW(key.0, &HSTRING::from(name)) };
        return match status {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            status => Err(win32(status)).context("could not remove the Run value"),
        };
    }

    write_sz(key_path, name, command)
}

/// Writes a REG_SZ value, creating the key if it is not there.
///
/// Split out from `set_enabled_at` so a test can install a value this daemon
/// would never write — a path belonging to some other install — through the
/// same code the daemon uses, rather than a second copy of the encoding that
/// could drift from it.
fn write_sz(key_path: &str, name: &str, value: &str) -> Result<()> {
    // REG_SZ is bytes on the wire, and the terminating NUL is part of the
    // value: without it, whatever read the value back would run off the end.
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };

    let key = create_key(key_path)?;
    let status = unsafe { RegSetValueExW(key.0, &HSTRING::from(name), None, REG_SZ, Some(bytes)) };
    match status {
        ERROR_SUCCESS => Ok(()),
        status => Err(win32(status)).context("could not write the Run value"),
    }
}

/// Test-only: removes a key outright. `RegDeleteKeyW` deletes only an empty
/// key, which is what makes it safe to point at the parent as well.
#[cfg(test)]
fn delete_key(path: &str) -> Result<()> {
    use windows::Win32::System::Registry::RegDeleteKeyW;

    let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(path)) };
    match status {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        status => Err(win32(status)).with_context(|| format!("deleting HKCU\\{path}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = r#""D:\My Games\Trix\Trix.exe" --background"#;

    /// Removes the scratch key on the way out **including when an assertion
    /// panics**. Without this, every failing run leaves an orphan key behind —
    /// which is exactly what happened while this test was being falsified.
    /// Tests unwind: `panic = "abort"` is set on the release profile only.
    struct Scratch(String);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = delete_key(&self.0);
            // Created as a side effect of the scratch key and not ours to
            // keep. `RegDeleteKeyW` only removes an empty key, so this is a
            // no-op the moment anything else lives under it.
            let _ = delete_key(r"Software\Trix");
        }
    }

    /// Round-trips through the real registry, but under a scratch key of this
    /// test's own — never `HKCU\...\Run`.
    ///
    /// Writing to the real Run key under a test-only *value* name would still
    /// put a startup entry pointing at the test binary into the developer's
    /// actual startup list, and a panic between the write and the cleanup
    /// would leave it there. That is the same class of defect commit 5b45e9a
    /// removed when it stopped ten unit tests running against real files. The
    /// key path is a parameter for exactly this reason; the production path
    /// differs only in which key it names, and
    /// [`the_key_the_daemon_writes_to_actually_exists`] covers that name.
    ///
    /// `HKCU` needs no elevation, so this runs anywhere.
    #[test]
    fn autostart_round_trips_and_removing_it_twice_is_not_an_error() {
        let key = format!(r"Software\Trix\autostart-test-{}", std::process::id());
        let scratch = Scratch(key.clone());
        let _ = delete_key(&key);

        assert!(
            !is_enabled_at(&key, VALUE_NAME, OURS),
            "a key that does not exist yet reads as off"
        );

        set_enabled_at(&key, VALUE_NAME, OURS, true).expect("writing the Run value");
        assert!(is_enabled_at(&key, VALUE_NAME, OURS), "must read back as on");

        set_enabled_at(&key, VALUE_NAME, OURS, false).expect("removing the value");
        assert!(!is_enabled_at(&key, VALUE_NAME, OURS), "must read as off once removed");

        // A user who deleted the entry by hand with regedit must still be able
        // to toggle the setting off without being shown a failure.
        set_enabled_at(&key, VALUE_NAME, OURS, false).expect("removing twice is not an error");

        drop(scratch);
        assert!(!is_enabled_at(&key, VALUE_NAME, OURS), "the scratch key is gone");
    }

    /// A Run entry naming a different binary reads as off, so the settings
    /// toggle repairs it.
    ///
    /// The zip-update case: `swap_in` keeps the folder, so a normal update
    /// leaves the entry valid, but unzipping a new Trix into a new folder does
    /// not. Checking only that the value exists reported autostart on while
    /// the entry pointed at the old copy.
    #[test]
    fn a_run_entry_naming_another_binary_reads_as_off() {
        let key = format!(r"Software\Trix\autostart-stale-{}", std::process::id());
        let scratch = Scratch(key.clone());
        let _ = delete_key(&key);

        set_enabled_at(&key, VALUE_NAME, OURS, true).expect("writing the Run value");
        assert!(is_enabled_at(&key, VALUE_NAME, OURS), "this recorder's own command reads as on");

        write_sz(&key, VALUE_NAME, r#""C:\Program Files\Trix\trix-daemon.exe""#)
            .expect("writing a foreign path");
        assert!(
            !is_enabled_at(&key, VALUE_NAME, OURS),
            "an entry starting someone else's binary must not report as this daemon's autostart"
        );

        // And the toggle is the repair: switching it on rewrites the entry.
        set_enabled_at(&key, VALUE_NAME, OURS, true).expect("rewriting the Run value");
        assert!(is_enabled_at(&key, VALUE_NAME, OURS), "turning it on must fix a stale entry");

        drop(scratch);
    }

    /// Case differences are not staleness: Windows paths are case-insensitive,
    /// and a value round-tripped through another tool can come back recased.
    #[test]
    fn a_recased_path_still_reads_as_on() {
        let key = format!(r"Software\Trix\autostart-case-{}", std::process::id());
        let scratch = Scratch(key.clone());
        let _ = delete_key(&key);

        write_sz(&key, VALUE_NAME, &OURS.to_uppercase()).expect("writing the recased path");
        assert!(is_enabled_at(&key, VALUE_NAME, OURS), "case alone must not read as stale");

        drop(scratch);
    }

    /// Somebody had 1.x start with Windows. What they get is the one they use now.
    #[test]
    fn only_a_recorder_of_1x_is_taken_over() {
        let key = format!(r"Software\Trix\autostart-from-1x-{}", std::process::id());
        let scratch = Scratch(key.clone());
        let _ = delete_key(&key);

        assert!(!take_over_at(&key, VALUE_NAME, OURS).unwrap(), "nothing starts, and that stays");
        assert!(!is_enabled_at(&key, VALUE_NAME, OURS));

        for old in
            [r#""C:\Users\me\trix-v1.6.1-win-x64\trix-daemon.exe""#, r"D:\Trix\TRIX-DAEMON.EXE"]
        {
            write_sz(&key, VALUE_NAME, old).unwrap();
            assert!(take_over_at(&key, VALUE_NAME, OURS).unwrap(), "{old}");
            assert!(is_enabled_at(&key, VALUE_NAME, OURS), "{old}");
        }

        // Another 2.x, or something the user has put there.
        for other in
            [r#""E:\Trix\Trix.exe" --background"#, r#"wscript "C:\my trix-daemon.exe.vbs""#]
        {
            write_sz(&key, VALUE_NAME, other).unwrap();
            assert!(!take_over_at(&key, VALUE_NAME, OURS).unwrap(), "{other}");
            assert!(is_enabled_at(&key, VALUE_NAME, other), "{other}");
        }
        drop(scratch);
    }

    /// The test above is safe *because* a missing key reads as off — which
    /// means a typo in [`RUN_KEY`] would make autostart silently report off
    /// forever and never fail a test. This is the check that catches that.
    ///
    /// The key itself may be missing, as on GitHub's computers: it comes with
    /// the first entry. What it lies in is always there.
    #[test]
    fn the_key_the_daemon_writes_to_is_the_one_windows_reads() {
        let (above, key) = RUN_KEY.rsplit_once('\\').unwrap();
        open_key(above, KEY_READ).expect("HKCU CurrentVersion did not open for reading");
        assert_eq!(key, "Run");
    }
}
