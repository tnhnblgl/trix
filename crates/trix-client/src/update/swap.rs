//! Replacing the running program with a newer one.
//!
//! Windows will not let a running program be deleted or written over, but it lets it be
//! *renamed*. That is the whole mechanism: `Trix.exe` becomes `Trix.exe.old` while it
//! runs, and the new one moves into the name it has left.
//!
//! Nothing in here may panic. The release profile is `panic = "abort"`, and between the
//! two renames there is no `Trix.exe`.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// All there is of Trix.
pub const PROGRAM: &str = "Trix.exe";

/// Comes along with it. Never in use, so it is simply written over.
const README: &str = "README.txt";

/// The download is kept inside the folder of Trix, not in `%TEMP%`.
///
/// A rename is only cheap and near-atomic *within a volume*. For a Trix on `D:\` with
/// `%TEMP%` on `C:\` it would be a copy, with much more time in which to fail halfway.
pub const STAGING: &str = ".trix-update";

/// What the program before this one is called, until this one has been seen to work.
pub const OLD_SUFFIX: &str = ".old";

/// A file that is in use is waited for: so many tries, with this in between.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_millis(200);

/// The folder Trix is installed in — where this executable lives.
pub fn install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not locate {PROGRAM}: {e}"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "could not work out which folder Trix is installed in".to_string())
}

/// Whether files can be created here, established by creating one.
///
/// Asked before anything is downloaded rather than discovered mid-swap. A
/// portable app dropped into `C:\Program Files` is not writable without
/// elevation, and finding that out after two of three binaries have moved is
/// how an install gets destroyed.
pub fn writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(".trix-write-probe");
    std::fs::write(&probe, b"trix").map_err(|_| {
        format!(
            "Trix cannot update itself in {}, because it does not have permission to write there. \
             Move the Trix folder somewhere like your Documents, or download the update by hand.",
            dir.display()
        )
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Extracts `zip` under `into` and returns the folder with the program.
pub fn unpack(zip: &Path, into: &Path) -> Result<PathBuf, String> {
    let file = std::fs::File::open(zip).map_err(|e| format!("could not open the update: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("the update is not a valid zip: {e}"))?;
    // `extract` validates each entry's CRC-32 as it writes, so a corrupt member
    // is caught here rather than by whatever tries to run it. It also refuses
    // entry names that escape `into` -- which is why this is the crate's own
    // `extract` on a current major rather than a hand-rolled write loop.
    archive.extract(into).map_err(|e| format!("could not unpack the update: {e}"))?;
    payload_root(into)
}

/// The zip holds one folder with everything in it. It is found by the program and not by
/// its name, so another name some day breaks nothing.
fn payload_root(extracted: &Path) -> Result<PathBuf, String> {
    let complete = |dir: &Path| dir.join(PROGRAM).is_file();
    if complete(extracted) {
        return Ok(extracted.to_path_buf());
    }
    let entries = std::fs::read_dir(extracted)
        .map_err(|e| format!("could not read the unpacked update: {e}"))?;
    let mut folders = entries.flatten().map(|entry| entry.path());
    folders
        .find(|path| path.is_dir() && complete(path))
        .ok_or_else(|| "the downloaded update does not contain Trix".to_string())
}

/// Injected, because everything worth testing here comes after a rename that failed: a
/// file somebody else holds, a full disk. None of that can be had from a real folder.
type Rename = dyn Fn(&Path, &Path) -> std::io::Result<()>;

/// Moves the new program into place, or puts the old one back.
///
/// It is moved and not copied, so after a failure the payload may be gone. Whoever tries
/// again has to unpack again.
pub fn swap_in(install: &Path, payload: &Path) -> Result<(), String> {
    swap_with(install, payload, &rename)
}

/// Renames a program, with some patience: a virus scanner reads every new one, and Windows
/// lets nobody rename a file that is being read. That is over after a moment.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 1..TRIES {
        match std::fs::rename(from, to) {
            Err(error) if is_in_use(&error) => std::thread::sleep(PAUSE),
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// Access denied, not shared, or locked: Windows says any of these.
fn is_in_use(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

fn swap_with(install: &Path, payload: &Path, rename: &Rename) -> Result<(), String> {
    const UNCHANGED: &str = "Trix was not updated; the version you were running is still there.";
    let (live, old, new) = (install.join(PROGRAM), old_program(install), payload.join(PROGRAM));

    // Before anything is moved: the best that can happen to a bad download is nothing.
    if !new.is_file() {
        return Err(format!("the downloaded update is missing {PROGRAM}. {UNCHANGED}"));
    }
    rename(&live, &old)
        .map_err(|e| format!("could not move the old {PROGRAM} aside: {e}. {UNCHANGED}"))?;
    if let Err(e) = rename(&new, &live) {
        let cause = format!("could not put the new {PROGRAM} in place: {e}");
        return Err(match rename(&old, &live) {
            Ok(()) => format!("{cause}. {UNCHANGED}"),
            // The one failure that costs the user Trix and not only an update, so it asks
            // something of them.
            Err(_) => format!(
                "{cause}, and the old one could not be put back either. To start Trix again, \
                 rename {PROGRAM}{OLD_SUFFIX} to {PROGRAM} in {}, or download Trix again.",
                install.display()
            ),
        });
    }

    // An old README beside a new program is no reason to call the update a failure.
    let readme = payload.join(README);
    if readme.is_file() {
        let _ = std::fs::copy(&readme, install.join(README));
    }
    Ok(())
}

fn old_program(install: &Path) -> PathBuf {
    install.join(format!("{PROGRAM}{OLD_SUFFIX}"))
}

/// Deletes the program before this one and the download.
///
/// What fails is not told: it is a file nobody knows about, and the next start tries again.
///
/// If something ended Trix right between the two renames, the old program is the only one
/// there is. Then it is put back. Whoever does that runs under another name, or Trix
/// could not have been started.
pub fn cleanup(install: &Path) {
    let (live, old) = (install.join(PROGRAM), old_program(install));
    if live.is_file() {
        let _ = std::fs::remove_file(&old);
    } else if old.is_file() {
        let _ = rename(&old, &live);
    }
    let _ = std::fs::remove_dir_all(install.join(STAGING));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory of this test's own. Never the real install: this
    /// module renames and deletes executables, and pointing it at a developer's
    /// own folder is the one mistake here that cannot be undone by rerunning.
    ///
    /// It removes itself even when an assertion above the cleanup line panics —
    /// the `TempFile` shape from `download.rs` and `verify.rs`, widened to a
    /// directory rather than reinvented. That matters more here than there: the
    /// name carries the process id, so a run that leaves one behind never
    /// reclaims it, and a module whose failing tests are the interesting ones
    /// would otherwise pile up a fake install per failure, forever.
    struct Scratch(PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for Scratch {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "trix-swap-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Scratch(dir)
    }

    fn fill(dir: &Path, version: &str) {
        std::fs::create_dir_all(dir).expect("dir");
        for name in [PROGRAM, README] {
            std::fs::write(dir.join(name), format!("{version} {name}")).expect("write");
        }
    }

    fn contents(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    /// An installed Trix, and a newer one that has been unpacked.
    fn install_and_payload(name: &str) -> (Scratch, PathBuf) {
        let install = scratch(name);
        fill(&install, "old");
        let payload = install.join(STAGING).join("staged").join("Trix");
        fill(&payload, "new");
        (install, payload)
    }

    /// A rename that works, except from these places.
    fn rename_refusing(deny: Vec<PathBuf>) -> impl Fn(&Path, &Path) -> std::io::Result<()> {
        move |from, to| {
            if deny.iter().any(|denied| denied == from) {
                Err(std::io::Error::other("injected rename failure"))
            } else {
                std::fs::rename(from, to)
            }
        }
    }

    fn assert_untouched(install: &Path) {
        assert_eq!(contents(install, PROGRAM), "old Trix.exe");
        assert_eq!(contents(install, README), "old README.txt");
        assert!(!old_program(install).exists());
    }

    #[test]
    fn the_new_program_takes_the_place_of_the_old_one_which_is_kept() {
        let (install, payload) = install_and_payload("clean");
        std::fs::write(install.join("my-notes.txt"), "mine").expect("write");
        swap_in(&install, &payload).expect("swap");
        assert_eq!(contents(&install, PROGRAM), "new Trix.exe");
        assert_eq!(contents(&install, README), "new README.txt");
        assert_eq!(contents(&install, "Trix.exe.old"), "old Trix.exe", "until it was seen to work");
        // Users unzip Trix into folders that hold their own things.
        assert_eq!(contents(&install, "my-notes.txt"), "mine");
    }

    #[test]
    fn a_program_that_is_being_read_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let (install, payload) = install_and_payload("read");
        // The way most programs read a file: others may read it too, and nothing more.
        let mut reading = std::fs::OpenOptions::new();
        let reading = reading.read(true).share_mode(1);
        let held = [install.join(PROGRAM), payload.join(PROGRAM)]
            .map(|program| reading.open(program).expect("open"));
        std::fs::rename(install.join(PROGRAM), old_program(&install)).expect_err("it is held");
        let reader = std::thread::spawn(move || {
            std::thread::sleep(PAUSE + PAUSE / 2);
            drop(held);
        });
        swap_in(&install, &payload).expect("swap");
        reader.join().expect("the reader");
        assert_eq!(contents(&install, PROGRAM), "new Trix.exe");
        // What is not there does not come by waiting.
        let started = std::time::Instant::now();
        rename(&install.join("nothing"), &install.join("something")).expect_err("not there");
        assert!(started.elapsed() < PAUSE);
    }

    #[test]
    fn a_download_without_the_program_changes_nothing() {
        let (install, payload) = install_and_payload("incomplete");
        std::fs::remove_file(payload.join(PROGRAM)).expect("remove");
        let error = swap_in(&install, &payload).expect_err("must fail");
        assert!(error.contains(PROGRAM) && error.contains("still there"), "{error}");
        assert_untouched(&install);
    }

    #[test]
    fn whichever_move_fails_the_old_program_is_there() {
        for step in ["the old one cannot be moved aside", "the new one cannot be moved in"] {
            let (install, payload) = install_and_payload("rollback");
            let refused = if step.starts_with("the old") { &*install } else { &*payload };
            let rename = rename_refusing(vec![refused.join(PROGRAM)]);
            let error = swap_with(&install, &payload, &rename).expect_err(step);
            assert!(error.contains("still there"), "{step}: {error}");
            assert_untouched(&install);
        }
    }

    /// Trix goes on running out of `Trix.exe.old`, but it could not be started again.
    #[test]
    fn a_rollback_that_fails_says_what_to_rename() {
        let (install, payload) = install_and_payload("stranded");
        let rename = rename_refusing(vec![payload.join(PROGRAM), old_program(&install)]);
        let error = swap_with(&install, &payload, &rename).expect_err("must fail");
        assert!(error.contains("rename Trix.exe.old to Trix.exe"), "{error}");
        assert!(error.contains(&install.display().to_string()), "{error}");
        assert!(!error.contains("still there"), "that would be read last, and it is wrong");
        assert_eq!(contents(&install, "Trix.exe.old"), "old Trix.exe");
    }

    #[test]
    fn afterwards_the_old_program_and_the_download_go() {
        let (install, payload) = install_and_payload("cleanup");
        swap_in(&install, &payload).expect("swap");
        cleanup(&install);
        assert_eq!(contents(&install, PROGRAM), "new Trix.exe", "the live one must survive");
        assert!(!old_program(&install).exists() && !install.join(STAGING).exists());
        // Nothing to do is no trouble.
        cleanup(&install);
        assert_eq!(contents(&install, README), "new README.txt");
    }

    /// The computer lost its power between the two renames.
    #[test]
    fn the_only_program_that_is_left_is_put_back() {
        let (install, _) = install_and_payload("interrupted");
        std::fs::rename(install.join(PROGRAM), old_program(&install)).expect("rename");
        cleanup(&install);
        assert_untouched(&install);
    }

    #[test]
    fn the_program_is_found_in_the_folder_the_zip_holds() {
        let extracted = scratch("payload");
        let inner = extracted.join("Trix");
        fill(&inner, "new");
        assert_eq!(payload_root(&extracted).expect("resolves"), inner);
        std::fs::remove_file(inner.join(PROGRAM)).expect("remove");
        assert!(payload_root(&extracted).is_err());
    }

    #[test]
    fn a_writable_directory_is_recognised_and_the_probe_leaves_nothing() {
        let dir = scratch("writable");
        writable(&dir).expect("a temp dir is writable");
        assert_eq!(std::fs::read_dir(&dir).expect("read").count(), 0, "the probe must clean up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs `icacls` and reports whether it succeeded, without surfacing its
    /// output -- the tests below only care whether the ACL change took.
    fn icacls(args: &[&str]) -> bool {
        std::process::Command::new("icacls")
            .args(args)
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    }

    /// The one assertion `writable` exists to make: that it can tell a denied
    /// directory apart from a merely absent one. A first version of this test
    /// probed a path under `C:\Windows\System32` that has never existed, so
    /// it failed with `NotFound` no matter who ran it -- the same result
    /// `writable` would give for any other typo, and no evidence it can
    /// detect a permission problem at all.
    ///
    /// `C:\Windows\System32` itself was considered and rejected as the fix:
    /// it *is* writable when the test happens to run elevated, so asserting
    /// against it would pass for the right reason on an ordinary dev machine
    /// and the wrong one under an admin shell. An explicit deny ACE on a
    /// directory this process owns has neither problem -- Windows evaluates
    /// an explicit deny before any allow, including the allow an elevated
    /// token gets from Administrators group membership, so a plain
    /// `std::fs::write` is refused either way. That is checked directly
    /// below rather than assumed, and the test skips with a clear reason
    /// instead of asserting something it did not actually verify.
    ///
    /// `RestoreAcl`'s `Drop` clears the deny ACE on every normal exit and on
    /// a panic, but not if the test binary is killed outright -- Ctrl-C, a
    /// CI timeout -- between the `/deny` call below and the `/reset` one.
    /// The scratch directory is then denied-all for the running user, so
    /// ordinary deletion, Disk Cleanup, and temp-folder sweeps all fail on
    /// it too. It is still recoverable: the owner keeps `WRITE_DAC` even
    /// under its own deny ACE, which is exactly what lets `/reset` work, so
    /// a directory stuck this way can be freed by hand by running
    /// `icacls <path> /reset`.
    #[test]
    fn writable_fails_when_write_access_is_denied() {
        let Ok(user) = std::env::var("USERNAME") else {
            eprintln!("skipping writable_fails_when_write_access_is_denied: no USERNAME set");
            return;
        };
        let dir = scratch("denied");
        let path = dir.to_str().expect("scratch path must be valid UTF-8").to_string();

        if !icacls(&[&path, "/deny", &format!("{user}:(F)")]) {
            eprintln!(
                "skipping writable_fails_when_write_access_is_denied: icacls could not set a \
                 deny ACE on {path}"
            );
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        // Restores the ACL before `dir`'s own `Drop` tries to remove it --
        // whether the assertions below pass, fail, or panic. A directory this
        // process has denied itself all access to cannot otherwise be
        // deleted. Declared after `dir`, so it drops first: Rust drops
        // locals in reverse declaration order.
        struct RestoreAcl(String);
        impl Drop for RestoreAcl {
            fn drop(&mut self) {
                let _ =
                    std::process::Command::new("icacls").args([self.0.as_str(), "/reset"]).output();
            }
        }
        let _restore = RestoreAcl(path);

        match std::fs::write(dir.join(".trix-deny-probe"), b"x") {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
            Ok(_) => {
                eprintln!(
                    "skipping writable_fails_when_write_access_is_denied: this process could \
                     still write under its own deny ACE (an unusual token, e.g. SYSTEM); not \
                     exercising a real permission denial here"
                );
                return;
            }
            Err(e) => {
                eprintln!(
                    "skipping writable_fails_when_write_access_is_denied: unexpected error \
                     probing the denied directory: {e}"
                );
                return;
            }
        }

        assert!(
            writable(&dir).is_err(),
            "a directory that denies this process write access must not read as writable"
        );
    }
}
