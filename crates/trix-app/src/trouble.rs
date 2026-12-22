//! What is said when there is no window to say it in.

use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Once;

use trix_client::update::OLD_SUFFIX;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::{HSTRING, w};

const REPORT: &str = "If this happens again, please report it with this text (Ctrl+C copies it): \
                      github.com/tnhnblgl/trix/issues";

/// A panic ends Trix at once. It has no console, and its window is gone, so all that is
/// left of it is what is said here.
pub fn never_go_without_a_word(folder: PathBuf) {
    std::panic::set_hook(Box::new(move |panic| {
        // One thread that panics may take others along.
        static SAID: Once = Once::new();
        SAID.call_once(|| say(&words("The Trix window had to close.", &what(panic), &folder)));
    }));
}

pub fn window_did_not_open(why: &str, folder: &Path) {
    say(&words("Trix could not open its window.", why, folder));
}

/// Returns once somebody has read it.
pub fn say(text: &str) {
    let text = HSTRING::from(text);
    let show = move || unsafe {
        MessageBoxW(None, &text, w!("Trix"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    };
    // On a thread of its own. While it is open it hands out the messages of its thread,
    // and a window that has just panicked must not get any.
    if let Ok(shown) = std::thread::Builder::new().spawn(show) {
        let _ = shown.join();
    }
}

fn what(panic: &PanicHookInfo<'_>) -> String {
    let payload = panic.payload();
    let what = payload.downcast_ref::<&str>().copied();
    let what = what.or_else(|| payload.downcast_ref::<String>().map(String::as_str));
    let place = panic.location().map(|at| format!(" ({}:{})", at.file(), at.line()));
    format!("{}{}", what.unwrap_or("It did not say why."), place.unwrap_or_default())
}

fn words(first: &str, why: &str, folder: &Path) -> String {
    let mut text = format!("{first}\n\n{why}\n\n{REPORT}");
    // They go once a window of this version has been seen. So until then there is a way
    // back.
    let before = ["Trix.exe", "trix-ui.exe"].map(|name| folder.join(format!("{name}{OLD_SUFFIX}")));
    if before.iter().any(|file| file.exists()) {
        text.push_str(&format!(
            "\n\nThe version you had before is still in {}. Its files end in {OLD_SUFFIX}: \
             without that ending they are what they were.",
            folder.display()
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leftovers::tests::Folder;

    #[test]
    fn it_names_the_way_back_as_long_as_there_is_one() {
        let folder = Folder::new("trouble");
        let said = words("Trix could not open its window.", "no graphics card", &folder);
        assert!(said.contains("no graphics card") && said.contains("issues"), "{said}");
        assert!(!said.contains(".old"), "{said}");
        folder.put("trix-ui.exe.old", b"1.x");
        let said = words("Trix could not open its window.", "no graphics card", &folder);
        assert!(said.contains(".old") && said.contains(&folder.display().to_string()), "{said}");
    }
}
