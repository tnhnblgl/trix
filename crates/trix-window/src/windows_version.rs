//! Which Windows this is.

use std::sync::OnceLock;

use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::{HSTRING, PCWSTR};

const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// The first build that calls itself Windows 11.
const WINDOWS_11: u32 = 22_000;

/// Whether this is Windows 11, which brings the newer Segoe UI.
pub fn is_windows_11() -> bool {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(build) >= WINDOWS_11
}

/// For a bug report, for example "Windows 11 25H2, build 26200.7019".
///
/// Put together here, because the name Windows keeps in the registry still says
/// Windows 10 on every Windows 11.
pub fn describe() -> String {
    let build = build();
    let name = if build >= WINDOWS_11 { "Windows 11" } else { "Windows 10" };
    let release = text("DisplayVersion").map(|release| format!(" {release}")).unwrap_or_default();
    let update = number("UBR").map(|update| format!(".{update}")).unwrap_or_default();
    format!("{name}{release}, build {build}{update}")
}

fn build() -> u32 {
    text("CurrentBuildNumber").and_then(|build| build.parse().ok()).unwrap_or(0)
}

fn text(name: &str) -> Option<String> {
    // These values are a handful of characters long.
    let mut value = [0u16; 64];
    let mut bytes = size_of_val(&value) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(KEY),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None::<*mut REG_VALUE_TYPE>,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    found.ok().ok()?;
    let text = unsafe { PCWSTR(value.as_ptr()).to_string() }.ok()?;
    (!text.is_empty()).then_some(text)
}

fn number(name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = size_of_val(&value) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(KEY),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None::<*mut REG_VALUE_TYPE>,
            Some((&raw mut value).cast()),
            Some(&mut bytes),
        )
    };
    found.ok().ok()?;
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every Windows that Trix runs on has a build number above 10,000, and one
    /// that could not be read would be 0.
    #[test]
    fn this_windows_is_described_with_its_build() {
        assert!(build() > 10_000, "{}", describe());
        let described = describe();
        assert!(described.starts_with("Windows 1"), "{described}");
        assert!(described.contains(&format!("build {}", build())), "{described}");
        assert_eq!(text("no such value"), None);
        assert_eq!(number("no such value"), None);
    }
}
