//! Which button of the taskbar the window belongs to.
//!
//! Windows goes by an identity. A pin has the one that is written in it, or else the path of
//! the program it starts, and a window has the path of its own program unless that says
//! something else. 2.0.0 called itself `dev.trix.desktop`, so whoever had pinned the file saw
//! a second Trix beside the pin as soon as it was open. Now it says nothing, except to
//! belong to a pin that would not be its own otherwise:
//!
//! - One made from the window of 2.0.0 has that name written in it.
//! - One made from the window of 1.x starts `trix-ui.exe`. A copy of Trix has taken the
//!   place of that, and starts this one.

use std::path::Path;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, SetCurrentProcessExplicitAppUserModelID, ShellLink};
use windows::core::{GUID, HSTRING, Interface as _, Result};

use crate::dialogs::Apartment;

/// Where Windows keeps the pins, in `%APPDATA%`. They are shortcuts.
const PINS: &str = r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar";

/// What the window of 1.x was called.
const OLD_WINDOW: &str = "trix-ui.exe";

/// `System.AppUserModel.ID`, the identity in a shortcut.
const IDENTITY: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

/// The pin of this Trix, while it is being looked for.
pub struct Pin(Option<JoinHandle<Option<String>>>);

impl Pin {
    /// Begins to look. There is a file to read for every pin, and the window does not wait
    /// for that: it takes longer to open.
    pub fn look_for() -> Self {
        let look = || {
            let pins = Path::new(&std::env::var_os("APPDATA")?).join(PINS);
            identity(&pins, &std::env::current_exe().ok()?)
        };
        Self(thread::Builder::new().name("trix-pin".to_string()).spawn(look).ok())
    }

    /// Makes the window belong to it. Windows asks when the window is shown, so this comes
    /// before.
    pub fn take(self) {
        let found = self.0.and_then(|looking| looking.join().ok()).flatten();
        let Some(identity) = found.map(HSTRING::from) else { return };
        if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(&identity) } {
            tracing::debug!(%error, "the window does not belong to its pin");
        }
    }
}

/// What a window of `exe` has to say it is, to belong to the pin that starts it. `None` if it
/// need not say anything, or if there is no such pin.
fn identity(pins: &Path, exe: &Path) -> Option<String> {
    let _apartment = Apartment::enter().ok()?;
    // As Windows compares them.
    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    let (own, old) = (lower(exe), lower(&exe.with_file_name(OLD_WINDOW)));
    let mut found = None;
    for pin in pins.read_dir().ok()?.flatten() {
        let Ok((program, identity)) = read(&pin.path()) else { continue };
        let starts = program.to_lowercase();
        if starts == own && identity.is_empty() {
            return None;
        }
        if starts == own || starts == old {
            found = Some(if identity.is_empty() { program } else { identity });
        }
    }
    found
}

/// The program a shortcut starts, and the identity in it. Both can be empty.
fn read(shortcut: &Path) -> Result<(String, String)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(shortcut), STGM_READ)?;
        let mut program = [0; 1024];
        link.GetPath(&mut program, std::ptr::null_mut(), 0)?;
        let length = program.iter().position(|letter| *letter == 0).unwrap_or(program.len());
        let identity = link.cast::<IPropertyStore>()?.GetValue(&IDENTITY)?;
        Ok((String::from_utf16_lossy(&program[..length]), identity.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

    use super::*;

    fn pin(file: &Path, program: &Path, identity: &str) {
        let _apartment = Apartment::enter().unwrap();
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(program)).unwrap();
            if !identity.is_empty() {
                let store: IPropertyStore = link.cast().unwrap();
                store.SetValue(&IDENTITY, &PROPVARIANT::from(identity)).unwrap();
                store.Commit().unwrap();
            }
            link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(file), true).unwrap();
        }
    }

    #[test]
    fn the_window_belongs_to_the_pin_that_starts_it() {
        let folder = std::env::temp_dir().join(format!("trix pins ş {}", std::process::id()));
        let pins = folder.join("TaskBar");
        let (exe, old) = (folder.join("Trix.exe"), folder.join("trix-ui.exe"));
        let found = || identity(&pins, &exe);
        assert_eq!(found(), None, "there is no such folder");

        fs::create_dir_all(&pins).unwrap();
        fs::write(pins.join("desktop.ini"), "no shortcut").unwrap();
        pin(&pins.join("Other.lnk"), &folder.join("other.exe"), "other");
        pin(&pins.join("Elsewhere.lnk"), &folder.join(r"copy\Trix.exe"), "dev.trix.desktop");
        assert_eq!(found(), None, "none of these starts this Trix");

        // Made from the window of 1.x.
        pin(&pins.join("Old.lnk"), &old, "");
        assert_eq!(found(), Some(old.display().to_string()));
        fs::remove_file(pins.join("Old.lnk")).unwrap();

        // Made from the window of 2.0.0.
        pin(&pins.join("Trix.lnk"), &exe, "dev.trix.desktop");
        assert_eq!(found(), Some("dev.trix.desktop".to_string()));

        // Made from the file. Windows knows by itself that this is the same.
        pin(&pins.join("A.lnk"), &folder.join("TRIX.exe"), "");
        assert_eq!(found(), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
