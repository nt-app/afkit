//! `FileDescription` from an executable's version resource, cached per path.
//!
//! Reading a version resource maps the file, which costs far more than the rest of a snapshot, so results are
//! cached for the life of the process (bounded; cleared when full).

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::Mutex;
use windows::Win32::Storage::FileSystem::{
    FILE_VER_GET_LOCALISED, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
};
use windows::core::PCWSTR;

use crate::sys::{to_wide, wide_to_string};

/// Most cached paths before the cache is cleared.
const CACHE_LIMIT: usize = 4096;
/// Language/code-page pairs tried after the ones the file declares: US English Unicode and ANSI, neutral.
const FALLBACK_TRANSLATIONS: [(u16, u16); 4] = [
    (0x0409, 0x04b0),
    (0x0409, 0x04e4),
    (0x0000, 0x04b0),
    (0x0409, 0x0000),
];

static CACHE: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Mutex::default);

/// The `FileDescription` of the file at `path` (localised when the file has MUI resources), e.g.
/// "Google Chrome"; `None` when the file has no version resource or no description.
pub(crate) fn file_description(path: &str) -> Option<String> {
    let key = path.to_lowercase();
    if let Some(cached) = CACHE.lock().get(&key) {
        return cached.clone();
    }
    // Read outside the lock: it touches the disk.
    let description = read_file_description(path);
    let mut cache = CACHE.lock();
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, description.clone());
    description
}

fn read_file_description(path: &str) -> Option<String> {
    let wide_path = to_wide(path);
    let mut ignored = 0u32;
    // SAFETY: `wide_path` is NUL-terminated and outlives the call; `ignored` is a valid out pointer.
    let size = unsafe {
        GetFileVersionInfoSizeExW(
            FILE_VER_GET_LOCALISED,
            PCWSTR(wide_path.as_ptr()),
            &mut ignored,
        )
    };
    if size == 0 {
        return None;
    }
    let mut block = vec![0u8; size as usize];
    // SAFETY: `block` is writable and exactly `size` bytes long, as passed.
    unsafe {
        GetFileVersionInfoExW(
            FILE_VER_GET_LOCALISED,
            PCWSTR(wide_path.as_ptr()),
            None,
            size,
            block.as_mut_ptr().cast(),
        )
    }
    .ok()?;
    let mut translations = declared_translations(&mut block);
    translations.extend(FALLBACK_TRANSLATIONS);
    translations.into_iter().find_map(|(language, code_page)| {
        string_value(
            &mut block,
            &format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription"),
        )
    })
}

/// Looks `sub_block` up in a version resource; returns the value's byte offset in `block` and its length as
/// reported by `VerQueryValueW` (bytes for binary values, UTF-16 units for strings).
fn query_value(block: &mut [u8], sub_block: &str) -> Option<(usize, usize)> {
    let wide_sub_block = to_wide(sub_block);
    let mut value: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `block` holds a version resource filled by GetFileVersionInfoExW (VerQueryValueW may convert
    // strings in its spare space, hence the exclusive borrow); `value` and `len` are valid out pointers.
    let found = unsafe {
        VerQueryValueW(
            block.as_mut_ptr().cast_const().cast(),
            PCWSTR(wide_sub_block.as_ptr()),
            &mut value,
            &mut len,
        )
    }
    .as_bool();
    if !found || value.is_null() {
        return None;
    }
    // The value points into `block`; refuse anything else.
    let offset = (value as usize).checked_sub(block.as_ptr() as usize)?;
    (offset < block.len()).then_some((offset, len as usize))
}

/// The `\VarFileInfo\Translation` language/code-page pairs, in the file's order.
fn declared_translations(block: &mut [u8]) -> Vec<(u16, u16)> {
    let Some((offset, len)) = query_value(block, "\\VarFileInfo\\Translation") else {
        return Vec::new();
    };
    let end = block.len().min(offset.saturating_add(len));
    parse_translations(&block[offset..end])
}

/// Splits raw `Translation` bytes into (language, code page) pairs.
fn parse_translations(bytes: &[u8]) -> Vec<(u16, u16)> {
    bytes
        .chunks_exact(4)
        .map(|pair| {
            (
                u16::from_le_bytes([pair[0], pair[1]]),
                u16::from_le_bytes([pair[2], pair[3]]),
            )
        })
        .collect()
}

/// A string value, trimmed; `None` when missing or blank.
fn string_value(block: &mut [u8], sub_block: &str) -> Option<String> {
    let (offset, units) = query_value(block, sub_block)?;
    let end = block
        .len()
        .min(offset.saturating_add(units.saturating_mul(2)));
    let wide: Vec<u16> = block[offset..end]
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
        .collect();
    let text = wide_to_string(&wide);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system32(file: &str) -> String {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        format!("{root}\\System32\\{file}")
    }

    #[test]
    fn parses_translation_pairs() {
        assert_eq!(
            parse_translations(&[0x09, 0x04, 0xb0, 0x04]),
            vec![(0x0409, 0x04b0)]
        );
        assert_eq!(
            parse_translations(&[0x19, 0x04, 0xb0, 0x04, 0x09, 0x04, 0xe4, 0x04, 0xff]),
            vec![(0x0419, 0x04b0), (0x0409, 0x04e4)]
        );
        assert!(parse_translations(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn reads_system_descriptions() {
        let notepad = file_description(&system32("notepad.exe"));
        assert!(
            notepad.as_deref().is_some_and(|d| !d.is_empty()),
            "{notepad:?}"
        );
        let ping = file_description(&system32("PING.EXE"));
        assert!(ping.as_deref().is_some_and(|d| !d.is_empty()), "{ping:?}");
    }

    #[test]
    fn missing_or_resourceless_files_have_no_description() {
        assert_eq!(
            file_description("C:\\definitely\\not\\here\\nothing.exe"),
            None
        );
        // A plain text file has no version resource.
        let text =
            std::env::temp_dir().join(format!("afkit-process-version-{}.txt", std::process::id()));
        std::fs::write(&text, "not an executable").unwrap();
        assert_eq!(file_description(&text.to_string_lossy()), None);
        let _ = std::fs::remove_file(&text);
    }

    #[test]
    fn cache_is_case_insensitive_and_stable() {
        let path = system32("notepad.exe");
        let first = file_description(&path);
        let upper = file_description(&path.to_uppercase());
        assert_eq!(first, upper);
        assert!(CACHE.lock().contains_key(&path.to_lowercase()));
    }
}
