//! Windows' own dialogs for picking a folder, a sound or a program.
//!
//! gpui has one as well, but it can neither say what is being picked nor begin
//! where the last choice was.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;

use futures::channel::oneshot;
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_INVALID_NAME, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
    IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{Error, HSTRING, Result, w};

/// What is picked, and the folder the dialog begins in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    ClipsFolder(PathBuf),
    ClipSound(PathBuf),
    Program(PathBuf),
}

/// A path, or `None` if the user changed their mind.
pub type Picked = oneshot::Receiver<std::result::Result<Option<String>, String>>;

/// Shows a dialog that belongs to this window. The tests have one that is
/// answered before anybody could see it.
pub type Dialogs = Rc<dyn Fn(Pick, Option<HWND>) -> Picked>;

pub fn of_windows() -> Dialogs {
    Rc::new(|pick, owner| {
        let (tell, picked) = oneshot::channel();
        // It is a number, and as good on any other thread.
        let owner = owner.map(|owner| owner.0 as isize);
        // It stays open for as long as somebody looks around. And it wants a
        // thread that nobody has prepared for another kind of COM.
        let _ = thread::Builder::new().name("trix-dialog".to_string()).spawn(move || {
            let owner = owner.map(|owner| HWND(owner as *mut _));
            let answer = ask(&pick, owner);
            let _ = tell.send(answer.map_err(|error| {
                format!("Windows could not show its dialog. {}", error.message())
            }));
        });
        picked
    })
}

/// COM on this thread, until it is dropped.
pub struct Apartment;

impl Apartment {
    pub fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().map(|()| Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn ask(pick: &Pick, owner: Option<HWND>) -> Result<Option<String>> {
    let _apartment = Apartment::enter()?;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
    prepare(&dialog, pick)?;
    match unsafe { dialog.Show(owner) } {
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
        shown => shown?,
    }
    let path = unsafe { dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH) }?;
    let text = unsafe { path.to_string() };
    unsafe { CoTaskMemFree(Some(path.0 as *const _)) };
    // Windows lets a name be no text at all. `config.toml` could not hold it.
    text.map(Some).map_err(|_| Error::from(ERROR_INVALID_NAME))
}

fn prepare(dialog: &IFileOpenDialog, pick: &Pick) -> Result<()> {
    let (title, start, options) = match pick {
        Pick::ClipsFolder(start) => {
            (w!("Choose where Trix saves clips"), start, FOS_PICKFOLDERS | FOS_PATHMUSTEXIST)
        }
        Pick::ClipSound(start) => {
            (w!("Choose the sound Trix plays for a clip"), start, FOS_FILEMUSTEXIST)
        }
        Pick::Program(start) => (w!("Choose the program of the game"), start, FOS_FILEMUSTEXIST),
    };
    unsafe {
        // Only what has a path. A phone, or "This PC", has none.
        dialog.SetOptions(dialog.GetOptions()? | options | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(title)?;
        match pick {
            Pick::ClipsFolder(_) => {}
            // Windows decides what it can play, not this list. So everything can
            // be chosen, and what is refused says why.
            Pick::ClipSound(_) => dialog.SetFileTypes(&[
                COMDLG_FILTERSPEC {
                    pszName: w!("Audio files"),
                    pszSpec: w!("*.mp3;*.wav;*.m4a;*.wma;*.flac"),
                },
                COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
            ])?,
            // A shortcut can be chosen as well. It leads to one.
            Pick::Program(_) => dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Programs"),
                pszSpec: w!("*.exe"),
            }])?,
        }
        if let Some(folder) = folder(start) {
            dialog.SetFolder(&folder)?;
        }
    }
    Ok(())
}

/// One that is gone is the best reason to pick another. Then the dialog begins
/// wherever Windows likes.
fn folder(path: &Path) -> Option<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }.ok()
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS;

    use super::*;

    /// As far as one can go without showing it.
    fn prepared(pick: &Pick) -> (IFileOpenDialog, FILEOPENDIALOGOPTIONS) {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.unwrap();
        prepare(&dialog, pick).unwrap();
        let options = unsafe { dialog.GetOptions() }.unwrap();
        (dialog, options)
    }

    #[test]
    fn a_dialog_begins_where_the_last_choice_was() {
        let _apartment = Apartment::enter().unwrap();
        let here = std::env::temp_dir();
        let (dialog, options) = prepared(&Pick::ClipsFolder(here.clone()));
        assert!(options.contains(FOS_PICKFOLDERS) && options.contains(FOS_FORCEFILESYSTEM));
        let folder = unsafe { dialog.GetFolder().unwrap().GetDisplayName(SIGDN_FILESYSPATH) };
        let folder = folder.unwrap();
        let path = PathBuf::from(unsafe { folder.to_string() }.unwrap());
        unsafe { CoTaskMemFree(Some(folder.0 as *const _)) };
        let real = |path: &Path| std::fs::canonicalize(path).unwrap();
        assert_eq!(real(&path), real(&here));
    }

    #[test]
    fn a_folder_that_is_gone_does_not_keep_it_closed() {
        let _apartment = Apartment::enter().unwrap();
        for gone in [r"Q:\nowhere\at all", ""] {
            for pick in [Pick::ClipSound(PathBuf::from(gone)), Pick::Program(PathBuf::from(gone))] {
                let (_, options) = prepared(&pick);
                assert!(!options.contains(FOS_PICKFOLDERS) && options.contains(FOS_FILEMUSTEXIST));
            }
        }
    }
}
