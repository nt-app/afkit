//! Protected processes (SPEC §7) and executable-name matching.

/// Critical processes that are never listed nor ended (SPEC §7), compared case-insensitively.
///
/// The SPEC list plus the names Windows uses for the same pseudo processes: toolhelp reports PID 0 as
/// `[System Process]`, Task Manager calls it `System Idle Process`, and `Secure System` is the
/// virtualization-based-security kernel (the host of `LsaIso.exe`) on machines with VBS.
const PROTECTED_NAMES: &[&str] = &[
    "System",
    "Idle",
    "Registry",
    "Memory Compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "[System Process]",
    "System Idle Process",
    "Secure System",
];

/// Executable of the Windows shell; ending it restarts the taskbar and desktop.
const SHELL_NAME: &str = "explorer.exe";

/// `true` for processes AFKit never lists nor ends: PID 0 (idle) and 4 (System), and every process whose
/// executable name is in the SPEC §7 list (`smss.exe`, `csrss.exe`, `svchost.exe`, `dwm.exe`, …),
/// compared case-insensitively. A full path is accepted too; only its file name is compared.
///
/// `explorer.exe` is not protected: it can be ended after a warning
/// ([`ProcessWarning::ShellRestarts`](crate::ProcessWarning::ShellRestarts)).
pub fn is_protected(name: &str, pid: u32) -> bool {
    if pid == 0 || pid == 4 {
        return true;
    }
    let name = file_name(name.trim());
    PROTECTED_NAMES
        .iter()
        .any(|protected| protected.eq_ignore_ascii_case(name))
}

/// `true` for the Windows shell (`explorer.exe`).
pub(crate) fn is_shell(name: &str) -> bool {
    file_name(name.trim()).eq_ignore_ascii_case(SHELL_NAME)
}

/// The last component of a Windows path (`C:\a\b.exe` → `b.exe`).
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Case-insensitive comparison that also folds non-ASCII letters.
pub(crate) fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// Does a process called `process_name` match the user's `wanted` name?
///
/// Case-insensitive, ignores surrounding whitespace, and `chrome` also matches `chrome.exe`.
pub(crate) fn name_matches(process_name: &str, wanted: &str) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return false;
    }
    if eq_ignore_case(process_name, wanted) {
        return true;
    }
    // "chrome" → "chrome.exe"
    let Some(stem) = strip_suffix_ignore_case(process_name, ".exe") else {
        return false;
    };
    !ends_with_ignore_case(wanted, ".exe") && eq_ignore_case(stem, wanted)
}

/// Grouping key: the executable name folded to lower case.
pub(crate) fn group_key(name: &str) -> String {
    name.to_lowercase()
}

fn ends_with_ignore_case(text: &str, suffix: &str) -> bool {
    strip_suffix_ignore_case(text, suffix).is_some()
}

/// `text` without an ASCII `suffix`, compared case-insensitively.
fn strip_suffix_ignore_case<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let split = text.len().checked_sub(suffix.len())?;
    if !text.is_char_boundary(split) {
        return None;
    }
    let (stem, tail) = text.split_at(split);
    tail.eq_ignore_ascii_case(suffix).then_some(stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_list_is_protected_in_any_case() {
        for name in [
            "System",
            "Idle",
            "Registry",
            "Memory Compression",
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "winlogon.exe",
            "services.exe",
            "lsass.exe",
            "lsaiso.exe",
            "svchost.exe",
            "dwm.exe",
            "fontdrvhost.exe",
        ] {
            assert!(is_protected(name, 1234), "{name}");
            assert!(is_protected(&name.to_uppercase(), 1234), "{name} upper");
            assert!(is_protected(&name.to_lowercase(), 1234), "{name} lower");
            assert!(is_protected(&format!("  {name} "), 1234), "{name} padded");
        }
    }

    #[test]
    fn os_aliases_are_protected() {
        assert!(is_protected("[System Process]", 1234));
        assert!(is_protected("System Idle Process", 1234));
        assert!(is_protected("Secure System", 1234));
        assert!(is_protected("LsaIso.exe", 1234));
    }

    #[test]
    fn pid_zero_and_four_are_protected_whatever_the_name() {
        assert!(is_protected("", 0));
        assert!(is_protected("notepad.exe", 0));
        assert!(is_protected("notepad.exe", 4));
        assert!(!is_protected("notepad.exe", 8));
    }

    #[test]
    fn full_paths_are_reduced_to_the_file_name() {
        assert!(is_protected(r"C:\Windows\System32\svchost.exe", 1234));
        assert!(is_protected("C:/Windows/System32/DWM.EXE", 1234));
        assert!(!is_protected(r"C:\Windows\System32\notepad.exe", 1234));
    }

    #[test]
    fn ordinary_processes_and_the_shell_are_not_protected() {
        for name in [
            "explorer.exe",
            "chrome.exe",
            "notepad.exe",
            "svchost",
            "svchost.exe.bak",
            "my svchost.exe",
            "conhost.exe",
            "taskmgr.exe",
            "",
        ] {
            assert!(!is_protected(name, 1234), "{name}");
        }
    }

    #[test]
    fn shell_detection() {
        assert!(is_shell("explorer.exe"));
        assert!(is_shell("EXPLORER.EXE"));
        assert!(is_shell(r"C:\Windows\explorer.exe"));
        assert!(!is_shell("iexplore.exe"));
        assert!(!is_shell("explorer"));
    }

    #[test]
    fn file_name_takes_last_component() {
        assert_eq!(file_name(r"C:\a\b.exe"), "b.exe");
        assert_eq!(file_name("C:/a/b.exe"), "b.exe");
        assert_eq!(file_name("b.exe"), "b.exe");
        assert_eq!(file_name(r"C:\a\"), "");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn name_matching_is_case_insensitive_and_trims() {
        assert!(name_matches("chrome.exe", "chrome.exe"));
        assert!(name_matches("chrome.exe", "CHROME.EXE"));
        assert!(name_matches("Chrome.exe", "  chrome.exe\t"));
        assert!(name_matches("PING.EXE", "ping.exe"));
        assert!(!name_matches("chrome.exe", "chrom.exe"));
        assert!(!name_matches("chrome.exe", ""));
        assert!(!name_matches("chrome.exe", "   "));
        assert!(!name_matches("", ""));
    }

    #[test]
    fn name_without_extension_matches_exe() {
        assert!(name_matches("chrome.exe", "chrome"));
        assert!(name_matches("CHROME.EXE", "Chrome"));
        assert!(name_matches("my.app.exe", "my.app"));
        assert!(!name_matches("chrome.exe", "chrome.ex"));
        assert!(!name_matches("chrome.com", "chrome"));
        assert!(!name_matches("chrome", "chrome.exe"));
        assert!(!name_matches(".exe", ".exe.exe"));
    }

    #[test]
    fn non_ascii_names_match_case_insensitively() {
        assert!(name_matches("Программа.exe", "программа.EXE"));
        assert!(name_matches("Программа.exe", "ПРОГРАММА"));
        assert!(eq_ignore_case("Ärger.exe", "ärger.EXE"));
        assert!(!eq_ignore_case("Ärger.exe", "arger.exe"));
        // Multi-byte characters right before the suffix must not break the split.
        assert!(!name_matches("é", "x"));
        assert!(!name_matches("ж.ex", "ж"));
    }

    #[test]
    fn group_key_folds_case() {
        assert_eq!(group_key("Chrome.EXE"), "chrome.exe");
        assert_eq!(group_key("Программа.exe"), "программа.exe");
    }
}
