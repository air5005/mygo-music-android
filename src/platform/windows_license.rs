use std::io;
use std::ptr::{null, null_mut};

use anyhow::{Context, Result, ensure};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

const MAX_SESSION_BYTES: usize = 64 * 1024;
const MAX_PROTECTED_BYTES: usize = 128 * 1024;
const APP_ENTROPY: &[u8] = b"MyGo Music Rust license session v1";

pub(super) fn protect(session: &[u8]) -> Result<Vec<u8>> {
    let input = input_blob(session, MAX_SESSION_BYTES)?;
    let entropy = input_blob(APP_ENTROPY, MAX_SESSION_BYTES)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: The input slices and both blobs live for this synchronous call. DPAPI only
    // reads the input buffers and writes an allocation pointer and length into `output`.
    let ok = unsafe {
        CryptProtectData(
            &input,
            null(),
            &entropy,
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("无法加密 Windows 授权会话");
    }
    OutputBlob(output).copy(MAX_PROTECTED_BYTES)
}

pub(super) fn unprotect(encrypted: &[u8]) -> Result<Vec<u8>> {
    let input = input_blob(encrypted, MAX_PROTECTED_BYTES)?;
    let entropy = input_blob(APP_ENTROPY, MAX_SESSION_BYTES)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: The input slices and both blobs live for this synchronous call. The optional
    // description is unused, and the output allocation is returned only through `output`.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            null_mut(),
            &entropy,
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("无法解密 Windows 授权会话");
    }
    OutputBlob(output).copy(MAX_SESSION_BYTES)
}

fn input_blob(bytes: &[u8], limit: usize) -> Result<CRYPT_INTEGER_BLOB> {
    ensure!(
        (1..=limit).contains(&bytes.len()),
        "Windows 授权会话或密文大小不合法"
    );
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len())?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

struct OutputBlob(CRYPT_INTEGER_BLOB);

impl OutputBlob {
    fn copy(&self, limit: usize) -> Result<Vec<u8>> {
        let length = self.0.cbData as usize;
        ensure!(
            !self.0.pbData.is_null() && (1..=limit).contains(&length),
            "Windows 返回了大小不合法的授权会话或密文"
        );
        // SAFETY: Successful DPAPI output is a live, initialized allocation of `length`
        // bytes. The blob owns it until Drop, after copying out the data.
        let bytes = unsafe { std::slice::from_raw_parts(self.0.pbData, length) };
        Ok(bytes.to_vec())
    }
}

impl Drop for OutputBlob {
    fn drop(&mut self) {
        if self.0.pbData.is_null() {
            return;
        }
        // SAFETY: The successful DPAPI call transferred ownership of this exact allocation.
        // Scrub it with volatile writes so the memory clear is retained before LocalFree.
        unsafe {
            for index in 0..self.0.cbData as usize {
                self.0.pbData.add(index).write_volatile(0);
            }
            LocalFree(self.0.pbData.cast());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_user_can_open_protected_session_bytes() {
        let session = b"synthetic-test-session\0v1";
        let encrypted = protect(session).unwrap();
        assert!(
            !encrypted
                .windows(session.len())
                .any(|window| window == session)
        );
        assert_eq!(unprotect(&encrypted).unwrap(), session);
    }

    #[test]
    fn altered_vault_ciphertext_cannot_open() {
        let mut encrypted = protect(b"a synthetic session").unwrap();
        let last = encrypted.last_mut().unwrap();
        *last ^= 0x80;
        assert!(unprotect(&encrypted).is_err());
    }

    #[test]
    fn empty_or_oversize_values_are_rejected() {
        assert!(protect(&[]).is_err());
        assert!(unprotect(&[]).is_err());
        assert!(protect(&vec![0; MAX_SESSION_BYTES + 1]).is_err());
        assert!(unprotect(&vec![0; MAX_PROTECTED_BYTES + 1]).is_err());
    }
}
