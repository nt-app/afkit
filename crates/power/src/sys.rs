//! Small Win32 helpers shared by the modules: owned token handles and registry lookups.

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::Security::TOKEN_ACCESS_MASK;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{Owned, PCWSTR};

use crate::PowerError;

/// `s` as a NUL-terminated UTF-16 string.
pub(crate) fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Opens the current process token with `access`; the handle is closed on drop.
pub(crate) fn open_process_token(access: TOKEN_ACCESS_MASK) -> Result<Owned<HANDLE>, PowerError> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess returns a pseudo-handle that must not (and need not) be closed; `token` is a
    // valid out-pointer for the duration of the call.
    unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token) }
        .map_err(|e| PowerError::os("OpenProcessToken", &e))?;
    // SAFETY: OpenProcessToken succeeded, so `token` is an open handle owned by us and closed exactly once by
    // `Owned`.
    Ok(unsafe { Owned::new(token) })
}

/// Reads a `REG_DWORD` value under `HKEY_LOCAL_MACHINE`; `None` when the key or value is missing or has
/// another type.
pub(crate) fn read_hklm_dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `subkey` and `value` are NUL-terminated wide strings (from `w!`); `data` and `size` are valid
    // for writes and `size` holds the buffer length in bytes. RRF_RT_REG_DWORD restricts the data to 4 bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast::<c_void>()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::TOKEN_QUERY;
    use windows::core::w;

    #[test]
    fn wide_is_nul_terminated_utf16() {
        assert_eq!(wide("ab"), [u16::from(b'a'), u16::from(b'b'), 0]);
        assert_eq!(wide(""), [0]);
        assert_eq!(wide("Привет").len(), 7);
        assert_eq!(wide("😀").len(), 3, "surrogate pair plus NUL");
    }

    #[test]
    fn opens_own_token_for_query() {
        let token = open_process_token(TOKEN_QUERY).expect("own token");
        assert!(!token.is_invalid());
    }

    #[test]
    fn reads_existing_and_missing_dwords() {
        // CurrentMajorVersionNumber exists on every Windows 10/11 installation.
        let major = read_hklm_dword(
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentMajorVersionNumber"),
        );
        assert_eq!(major, Some(10));
        assert_eq!(
            read_hklm_dword(
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                w!("AFKitValueThatDoesNotExist")
            ),
            None
        );
        assert_eq!(
            read_hklm_dword(w!(r"SOFTWARE\AFKit\NoSuchKey"), w!("Value")),
            None
        );
        // ProductName is a REG_SZ: a type mismatch is reported as None, not as garbage.
        assert_eq!(
            read_hklm_dword(
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                w!("ProductName")
            ),
            None
        );
    }
}
