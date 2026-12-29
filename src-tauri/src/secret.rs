//! Encrypts API keys for the settings file, so that only this Windows user on
//! this PC can read them.

const MARK: &str = "dpapi:";

/// True for a key that is saved but not encrypted.
pub fn is_plain(stored: &str) -> bool {
    cfg!(target_os = "windows") && !stored.is_empty() && !stored.starts_with(MARK)
}

/// The key as it goes into the file. If Windows cannot encrypt it, it stays as it is.
pub fn seal(key: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        use base64::Engine;
        if key.is_empty() {
            return String::new();
        }
        match crypt(key.as_bytes(), true) {
            Some(bytes) => format!("{MARK}{}", base64::engine::general_purpose::STANDARD.encode(bytes)),
            None => {
                crate::log::warn("Windows could not encrypt an API key; it is saved as plain text");
                key.to_string()
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    key.to_string()
}

/// The key from the file. Empty if another user or PC encrypted it.
pub fn open(stored: &str) -> String {
    let Some(_sealed) = stored.strip_prefix(MARK) else {
        return stored.to_string();
    };
    #[cfg(target_os = "windows")]
    {
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD
            .decode(_sealed)
            .ok()
            .and_then(|bytes| crypt(&bytes, false))
            .and_then(|bytes| String::from_utf8(bytes).ok());
        if let Some(key) = key {
            return key;
        }
    }
    crate::log::warn("a saved API key could not be read on this PC; enter it again in Settings");
    String::new()
}

#[cfg(target_os = "windows")]
fn crypt(input: &[u8], seal: bool) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let source = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut result = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let done = if seal {
            CryptProtectData(&source, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        } else {
            CryptUnprotectData(&source, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut result)
        };
        done.ok()?;
        let bytes = std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(result.pbData as *mut core::ffi::c_void)));
        Some(bytes)
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn a_key_comes_back_and_is_not_readable_in_between() {
        let sealed = seal("test-key-123");
        assert!(sealed.starts_with(MARK) && !sealed.contains("test-key"));
        assert!(!is_plain(&sealed) && is_plain("test-key-123") && !is_plain(""));
        assert_eq!(open(&sealed), "test-key-123");
        assert_eq!(open("test-key-123"), "test-key-123");
        assert_eq!(seal(""), "");
        assert_eq!(open("dpapi:bm90IG91cnM="), "");
    }
}