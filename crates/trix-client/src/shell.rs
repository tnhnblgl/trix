//! Opening something the way a double click in Explorer would.

use windows::Win32::UI::Shell::{
    ASSOCF_IS_PROTOCOL, ASSOCSTR_COMMAND, AssocQueryStringW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

/// Has Windows open an address, in whatever program the user has for it. The answer says
/// whether there was one.
///
/// Windows would just as well start a program with this. So whoever calls it knows what it
/// opens, and does not take that from anybody.
pub(crate) fn open(address: &str) -> bool {
    let address = HSTRING::from(address);
    let result = unsafe { ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL) };
    // It is an instance only by name. Up to 32 it is an error.
    result.0 as isize > 32
}

/// Whether some program here opens addresses that begin like this. Without one, Windows
/// would offer to look for one in its store.
pub(crate) fn opens(scheme: &str) -> bool {
    let scheme = HSTRING::from(scheme);
    let mut length = 0;
    let asked = unsafe {
        AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_COMMAND, &scheme, None, None, &mut length)
    };
    asked.is_ok() && length > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_what_can_be_opened_here() {
        assert!(opens("https"), "there is no Windows without a browser");
        assert!(!opens("trix-has-never-heard-of-this"));
        assert!(!opens(""));
    }
}
