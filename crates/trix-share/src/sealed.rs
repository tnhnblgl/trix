//! Keeps a text so that only this account of Windows can read it again.
//!
//! It is of no use to anybody who gets hold of the file: another account, or
//! another computer, cannot open it. Programs of this account can.

use anyhow::{Context as _, Result};
use trix_proto::share::Secret;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

/// As digits and letters, for a settings file.
pub fn seal(text: &str) -> Result<Secret> {
    let sealed = through(text.as_bytes(), |from, to| unsafe {
        CryptProtectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
    .context("Windows did not encrypt it")?;
    Ok(Secret(sealed.iter().map(|byte| format!("{byte:02x}")).collect()))
}

/// What was sealed, or an error if this is not the account that did it.
pub fn open(sealed: &Secret) -> Result<String> {
    let digits = sealed.0.as_bytes();
    let bytes: Option<Vec<u8>> = digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    let bytes = bytes.context("it is not what was written down")?;
    let text = through(&bytes, |from, to| unsafe {
        CryptUnprotectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
    .context("Windows did not decrypt it")?;
    String::from_utf8(text).ok().context("it is no text")
}

fn through(
    bytes: &[u8],
    work: impl FnOnce(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>,
) -> Result<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len())?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut to = CRYPT_INTEGER_BLOB::default();
    work(&from, &mut to)?;
    unsafe {
        let made = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData.cast())));
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_sealed_can_be_opened() {
        let text = "https://discord.com/api/webhooks/1/token?thread_id=2 · çığ";
        let sealed = seal(text).unwrap();
        assert!(sealed.0.bytes().all(|byte| byte.is_ascii_hexdigit()));
        // Neither the text nor its bytes written out.
        assert!(
            !sealed.0.contains(&"token".bytes().map(|b| format!("{b:02x}")).collect::<String>())
        );
        assert_eq!(open(&sealed).unwrap(), text);
        // Not even the same text looks the same twice.
        assert_ne!(seal(text).unwrap(), sealed);
    }

    #[test]
    fn what_was_not_sealed_here_cannot() {
        let mut changed = seal("text").unwrap().0;
        let last = changed.pop().unwrap();
        changed.push(if last == '0' { '1' } else { '0' });
        for wrong in ["", "0", "zz", "çç", "00ff00ff", &changed] {
            assert!(open(&Secret(wrong.to_string())).is_err(), "{wrong:?}");
        }
    }
}
