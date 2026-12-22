//! Who is at the other end of the control pipe.

use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

/// The program that answered.
///
/// `status` says which version a recorder is, but not whose: a second copy of
/// Trix in another folder has the same version. Windows knows the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// `0` if Windows would not say.
    pub pid: u32,
    /// Where its program is, spelled the way `std::fs::canonicalize` spells it.
    pub exe: Option<PathBuf>,
}

impl Peer {
    pub(crate) fn of(pipe: &impl AsRawHandle) -> Self {
        let mut pid = 0;
        let asked =
            unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle().cast()), &mut pid) };
        match asked {
            Ok(()) => Self { pid, exe: program_of(pid) },
            Err(_) => Self { pid: 0, exe: None },
        }
    }
}

/// The same program can be reached by more than one path (a junction, a mapped
/// drive, a short name), so what Windows answers is brought into one form.
fn program_of(pid: u32) -> Option<PathBuf> {
    // The longest path Windows has.
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    let told = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let told = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        told
    };
    told.ok()?;
    std::fs::canonicalize(String::from_utf16(path.get(..length as usize)?).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_found_by_its_id() {
        let me = std::env::current_exe().and_then(std::fs::canonicalize).expect("this test");
        assert_eq!(program_of(std::process::id()), Some(me));
    }

    /// Process ids are multiples of four, so this one belongs to nobody.
    #[test]
    fn a_process_that_is_gone_has_no_program() {
        assert_eq!(program_of(u32::MAX), None);
    }
}
