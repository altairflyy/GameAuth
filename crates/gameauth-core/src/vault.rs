use crate::{vault_dir, GameAuthError, Result};
use std::fs;
use std::path::PathBuf;
use std::ptr;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const ENTROPY: &[u8] = b"GameAuth-DPAPI-Vault-v1";

/// Windows DPAPI-backed credential vault stored under `%LOCALAPPDATA%\GameAuth\vault\`.
/// Data is encrypted with the current Windows user's DPAPI master key and cannot be
/// read by other user accounts or copied raw to another machine.
pub struct CredentialVault {
    dir: PathBuf,
}

impl CredentialVault {
    pub fn open_default() -> Self {
        Self::open(vault_dir())
    }

    pub fn open(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn exists(&self, key: &str) -> Result<bool> {
        Ok(self.key_path(key)?.exists())
    }

    pub fn set(&self, key: &str, secret: &[u8]) -> Result<()> {
        let path = self.key_path(key)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encrypted = dpapi_protect(secret)?;
        fs::write(path, encrypted)?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Result<Vec<u8>> {
        let path = self.key_path(key)?;
        if !path.exists() {
            return Err(GameAuthError::NotFound(format!("vault key '{key}'")));
        }
        let encrypted = fs::read(path)?;
        dpapi_unprotect(&encrypted)
    }

    pub fn delete(&self, key: &str) -> Result<bool> {
        let path = self.key_path(key)?;
        if path.exists() {
            fs::remove_file(path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn list_keys(&self) -> Result<Vec<String>> {
        if !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut keys = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("dpapi") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    keys.push(stem.to_string());
                }
            }
        }
        keys.sort();
        Ok(keys)
    }

    fn key_path(&self, key: &str) -> Result<PathBuf> {
        validate_key(key)?;
        Ok(self.dir.join(format!("{key}.dpapi")))
    }
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 64 {
        return Err(GameAuthError::InvalidInput(
            "vault key length must be between 1 and 64".to_string(),
        ));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        || key.contains("..")
    {
        return Err(GameAuthError::InvalidInput(
            "vault key may only contain [A-Za-z0-9_.-] and no '..'".to_string(),
        ));
    }
    Ok(())
}

fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    // SAFETY: input and entropy slices live for the entire synchronous call.
    // On success, pbData is allocated by LocalAlloc and freed via LocalFree below.
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            &entropy,
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(GameAuthError::Win32 {
            op: "CryptProtectData",
            code,
        });
    }
    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let data = slice.to_vec();
    unsafe { LocalFree(output.pbData as _) };
    Ok(data)
}

fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            &entropy,
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(GameAuthError::Win32 {
            op: "CryptUnprotectData",
            code,
        });
    }
    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let data = slice.to_vec();
    unsafe { LocalFree(output.pbData as _) };
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_and_isolation() {
        let tmp = std::env::temp_dir().join(format!("gameauth_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let vault = CredentialVault::open(tmp.clone());

        let secret = b"sample-test-token-do-not-use";
        vault.set("epic_test", secret).expect("protect");
        let raw = fs::read(tmp.join("epic_test.dpapi")).expect("read raw");
        assert!(!raw.windows(secret.len()).any(|w| w == secret));

        let dec = vault.get("epic_test").expect("unprotect");
        assert_eq!(dec.as_slice(), secret);
        assert!(vault.delete("epic_test").expect("delete"));
        assert!(!vault.exists("epic_test").expect("exists"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_path_traversal_keys() {
        assert!(validate_key("../secret").is_err());
        assert!(validate_key("a/b").is_err());
        assert!(validate_key("").is_err());
        assert!(validate_key("epic_oauth.session-1").is_ok());
    }
}
