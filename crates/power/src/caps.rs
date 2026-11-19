//! [`capabilities`] and the decoding of `SYSTEM_POWER_CAPABILITIES`.

use std::mem::{MaybeUninit, offset_of};

use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};

use crate::PowerCapabilities;

/// `SYSTEM_POWER_CAPABILITIES::HiberFileType` of a reduced hiberfile (winnt.h `HIBERFILE_TYPE_REDUCED`).
/// A reduced hiberfile only supports fast startup; hibernation itself is unavailable with it
/// (`powercfg /h /type reduced`).
pub(crate) const HIBERFILE_TYPE_REDUCED: u8 = 0x01;

/// The fields of `SYSTEM_POWER_CAPABILITIES` that AFKit uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawCaps {
    pub(crate) s1: bool,
    pub(crate) s2: bool,
    pub(crate) s3: bool,
    pub(crate) s4: bool,
    pub(crate) hiber_file_present: bool,
    /// `HIBERFILE_TYPE_*`: 0 none / unknown, 1 reduced, 2 full.
    pub(crate) hiber_file_type: u8,
    /// Modern Standby (S0 low-power idle, "always on, always connected").
    pub(crate) aoac: bool,
}

/// How [`crate::PowerAction::Sleep`] is carried out on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SleepMethod {
    /// Classic S1–S3 sleep through `SetSuspendState(FALSE, …)`.
    Suspend,
    /// Modern Standby: turn the display off and let Windows enter standby.
    DisplayOff,
}

impl RawCaps {
    /// Queries `GetPwrCapabilities`; `None` (logged) if the call fails.
    pub(crate) fn query() -> Option<Self> {
        let mut buffer = MaybeUninit::<SYSTEM_POWER_CAPABILITIES>::zeroed();
        // SAFETY: the pointer is valid for writes of one SYSTEM_POWER_CAPABILITIES, which is all
        // GetPwrCapabilities writes.
        let ok = unsafe { GetPwrCapabilities(buffer.as_mut_ptr()) };
        if !ok {
            log::warn!(
                "GetPwrCapabilities failed: {}",
                windows::core::Error::from_thread()
            );
            return None;
        }
        // The BOOLEAN fields are read as bytes instead of through `assume_init()`: the struct models them as
        // Rust `bool`, for which any byte other than 0 or 1 would be undefined behaviour.
        let base = buffer.as_ptr().cast::<u8>();
        let byte = |offset: usize| -> u8 {
            debug_assert!(offset < size_of::<SYSTEM_POWER_CAPABILITIES>());
            // SAFETY: `offset` comes from `offset_of!` on this struct, so it is in bounds of `buffer`. Every byte
            // was zero-initialised and possibly overwritten by the OS, so it is initialised, and any value is a
            // valid `u8`.
            unsafe { base.add(offset).read() }
        };
        let flag = |offset: usize| byte(offset) != 0;
        Some(Self {
            s1: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, SystemS1)),
            s2: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, SystemS2)),
            s3: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, SystemS3)),
            s4: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, SystemS4)),
            hiber_file_present: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, HiberFilePresent)),
            hiber_file_type: byte(offset_of!(SYSTEM_POWER_CAPABILITIES, HiberFileType)),
            aoac: flag(offset_of!(SYSTEM_POWER_CAPABILITIES, AoAc)),
        })
    }

    /// Some sleep state exists: S1, S2, S3 or Modern Standby.
    pub(crate) fn sleep_supported(&self) -> bool {
        self.sleep_method().is_some()
    }

    /// Hibernation can be requested: S4 is supported and enabled with a hiberfile that is not the reduced
    /// (fast-startup-only) kind.
    pub(crate) fn hibernate_supported(&self) -> bool {
        self.s4 && self.hiber_file_present && self.hiber_file_type != HIBERFILE_TYPE_REDUCED
    }

    /// Fast startup is technically possible: S4 with any hiberfile (a reduced one is enough).
    pub(crate) fn hiberboot_possible(&self) -> bool {
        self.s4 && self.hiber_file_present
    }

    /// Which sleep mechanism to use, `None` when the PC has no sleep state at all.
    ///
    /// S1–S3 win over Modern Standby: the two are mutually exclusive on real firmware, and when S3 is reported
    /// `SetSuspendState` is the documented way to reach it.
    pub(crate) fn sleep_method(&self) -> Option<SleepMethod> {
        if self.s1 || self.s2 || self.s3 {
            Some(SleepMethod::Suspend)
        } else if self.aoac {
            Some(SleepMethod::DisplayOff)
        } else {
            None
        }
    }

    pub(crate) fn capabilities(&self) -> PowerCapabilities {
        PowerCapabilities {
            sleep: self.sleep_supported(),
            hibernate: self.hibernate_supported(),
        }
    }
}

/// Reports whether this PC can sleep and hibernate, from `GetPwrCapabilities`.
///
/// `sleep` is true when S1, S2 or S3 is supported or the PC uses Modern Standby (`AoAc`); `hibernate` is true
/// when S4 is supported and hibernation is enabled with a full hiberfile (`SystemS4 && HiberFilePresent`, and
/// not the reduced hiberfile that only serves fast startup). Cheap (one system call), so the UI can call it
/// whenever the power tab opens; the answer changes when the user runs `powercfg /h on|off`.
///
/// If the query itself fails (never observed), both are reported as available and logged: an honest error
/// from [`crate::execute`] is better than a wrong "disabled in Windows" hint.
#[must_use]
pub fn capabilities() -> PowerCapabilities {
    match RawCaps::query() {
        Some(raw) => {
            log::debug!("power capabilities: {raw:?}");
            raw.capabilities()
        }
        None => PowerCapabilities {
            sleep: true,
            hibernate: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIBERFILE_TYPE_FULL: u8 = 0x02;

    fn classic_desktop() -> RawCaps {
        RawCaps {
            s3: true,
            s4: true,
            hiber_file_present: true,
            hiber_file_type: HIBERFILE_TYPE_FULL,
            ..RawCaps::default()
        }
    }

    fn modern_standby_laptop() -> RawCaps {
        RawCaps {
            aoac: true,
            s4: true,
            hiber_file_present: true,
            hiber_file_type: HIBERFILE_TYPE_FULL,
            ..RawCaps::default()
        }
    }

    #[test]
    fn any_of_s1_s2_s3_means_suspend() {
        for (s1, s2, s3) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, true),
        ] {
            let caps = RawCaps {
                s1,
                s2,
                s3,
                ..RawCaps::default()
            };
            assert_eq!(caps.sleep_method(), Some(SleepMethod::Suspend), "{caps:?}");
            assert!(caps.sleep_supported());
        }
    }

    #[test]
    fn modern_standby_turns_the_display_off_instead_of_suspending() {
        let caps = modern_standby_laptop();
        assert_eq!(caps.sleep_method(), Some(SleepMethod::DisplayOff));
        assert!(caps.capabilities().sleep);
    }

    #[test]
    fn s3_wins_when_firmware_reports_both() {
        let caps = RawCaps {
            aoac: true,
            ..classic_desktop()
        };
        assert_eq!(caps.sleep_method(), Some(SleepMethod::Suspend));
    }

    #[test]
    fn no_sleep_state_means_unsupported() {
        // A typical VM: S4/S5 only.
        let caps = RawCaps {
            s4: true,
            hiber_file_present: true,
            hiber_file_type: HIBERFILE_TYPE_FULL,
            ..RawCaps::default()
        };
        assert_eq!(caps.sleep_method(), None);
        assert_eq!(
            caps.capabilities(),
            PowerCapabilities {
                sleep: false,
                hibernate: true
            }
        );
        assert_eq!(RawCaps::default().capabilities(), PowerCapabilities::default());
    }

    #[test]
    fn hibernate_needs_s4_and_a_full_hiberfile() {
        assert!(classic_desktop().hibernate_supported());
        assert!(modern_standby_laptop().hibernate_supported());

        let disabled = RawCaps {
            hiber_file_present: false,
            hiber_file_type: 0,
            ..classic_desktop()
        };
        assert!(!disabled.hibernate_supported(), "powercfg /h off");

        let no_s4 = RawCaps {
            s4: false,
            ..classic_desktop()
        };
        assert!(!no_s4.hibernate_supported());

        let reduced = RawCaps {
            hiber_file_type: HIBERFILE_TYPE_REDUCED,
            ..classic_desktop()
        };
        assert!(!reduced.hibernate_supported(), "reduced hiberfile is fast startup only");
        assert!(reduced.hiberboot_possible());

        let legacy = RawCaps {
            hiber_file_type: 0,
            ..classic_desktop()
        };
        assert!(legacy.hibernate_supported(), "unknown type with a hiberfile is not blocked");
    }

    #[test]
    fn hiberboot_needs_s4_and_any_hiberfile() {
        assert!(classic_desktop().hiberboot_possible());
        assert!(
            !RawCaps {
                hiber_file_present: false,
                ..classic_desktop()
            }
            .hiberboot_possible()
        );
        assert!(
            !RawCaps {
                s4: false,
                ..classic_desktop()
            }
            .hiberboot_possible()
        );
    }

    #[test]
    fn capabilities_match_the_raw_query_on_this_machine() {
        let raw = RawCaps::query().expect("GetPwrCapabilities works on every supported Windows");
        eprintln!("this machine: {raw:?}");
        assert_eq!(capabilities(), raw.capabilities());
        // Stable across calls.
        assert_eq!(capabilities(), capabilities());
        // Firmware never offers S3 and Modern Standby at the same time.
        assert!(!(raw.s3 && raw.aoac), "{raw:?}");
        assert!(raw.hiber_file_type <= 2, "{raw:?}");
    }
}
