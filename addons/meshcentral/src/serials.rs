//! A device's serial number, from the system info its agent sent (`getsysinfo`,
//! `docs/research/meshcentral.md`, section 3), in an order that depends on its OS, with the
//! placeholders firmware leaves there discarded, so that they produce no false link proposals.
//! And the wait for that system info: the first supply of a device's asset is the only one that
//! can propose a link, so a device with an agent is left out of the rounds until its system info
//! arrives, for up to [`WAIT_FOR_SYSTEM_INFO`] from its first connection.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::kinds::Os;
use crate::meshcentral::Device;

/// Values that are no serial number, whatever the firmware: compared ignoring case.
pub const PLACEHOLDERS: [&str; 8] = [
    "To be filled by O.E.M.",
    "Default string",
    "System Serial Number",
    "Not Specified",
    "None",
    "0",
    "123456789",
    "0123456789",
];

/// How long a device with an agent but no system info yet is left out of the rounds, from its
/// first connection.
pub const WAIT_FOR_SYSTEM_INFO: Duration = Duration::from_secs(30 * 60);

/// What is no serial number: [`PLACEHOLDERS`], values made only of one repeated character, such
/// as zeros, and those of the configuration's `ignored_serials`, all compared ignoring case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placeholders {
    /// The configuration's, trimmed and in lowercase.
    ignored: Vec<String>,
}

impl Placeholders {
    /// The placeholders, with the values of `ignored_serials` besides the fixed ones.
    pub fn new<S: AsRef<str>>(ignored_serials: &[S]) -> Placeholders {
        Placeholders {
            ignored: ignored_serials
                .iter()
                .map(|s| s.as_ref().trim().to_lowercase())
                .collect(),
        }
    }

    /// Whether `value`, trimmed, is no serial number: blank, a placeholder, or one repeated
    /// character.
    pub fn is_placeholder(&self, value: &str) -> bool {
        let value = value.trim().to_lowercase();
        let mut chars = value.chars();
        let Some(first) = chars.next() else {
            return true;
        };
        chars.all(|c| c == first)
            || PLACEHOLDERS.iter().any(|p| p.to_lowercase() == value)
            || self.ignored.contains(&value)
    }
}

/// Where a device's serial number is in its system info, first to last, for its OS: on Windows
/// the chassis's, else the BIOS's; on Linux the BIOS's (DMI `product_serial`), else the DMI
/// chassis's, which only `hardware.linux` has; on macOS the board's, which on a Mac is the
/// machine's serial. The board serial of Windows and Linux machines is not used, and no other OS
/// has one.
fn fields(os: Os) -> &'static [&'static [&'static str]] {
    match os {
        Os::Windows => &[
            &["hardware", "identifiers", "chassis_serial"],
            &["hardware", "identifiers", "bios_serial"],
        ],
        Os::Linux => &[
            &["hardware", "identifiers", "bios_serial"],
            &["hardware", "linux", "chassis_serial"],
        ],
        Os::Macos => &[&["hardware", "identifiers", "board_serial"]],
        Os::Other => &[],
    }
}

/// The serial number of a device of `os` in its `system_info`, MeshCentral's answer to
/// `getsysinfo`: the first of its OS's fields that holds one, trimmed, a placeholder counting as
/// none.
pub fn serial_number(os: Os, system_info: &Value, placeholders: &Placeholders) -> Option<String> {
    fields(os)
        .iter()
        .filter_map(|path| {
            path.iter()
                .try_fold(system_info, |value, key| value.get(key))?
                .as_str()
        })
        .map(str::trim)
        .find(|value| !placeholders.is_placeholder(value))
        .map(str::to_owned)
}

/// Whether MeshCentral may have system info of `device`: unless it is a local device, one of
/// Intel AMT only or an IP-KVM port (`mtype` 3, 1 or 4), which never have any. A device whose
/// record does not say its type may.
pub fn may_have_system_info(device: &Device) -> bool {
    !matches!(device.mtype, Some(1 | 3 | 4))
}

/// Whether `device`, whose system info MeshCentral has (`has_system_info`) or not, is left out of
/// the round at `now`: a device with an agent (of a group of agents, `mtype` 2) whose system info
/// has not come yet, until [`WAIT_FOR_SYSTEM_INFO`] has passed from its first connection.
/// Devices that never have system info, local ones, of Intel AMT only or IP-KVM ports, never
/// wait, nor does a device whose first connection MeshCentral does not give, nor one of an OS
/// whose system info has no serial number.
pub fn waits_for_system_info(device: &Device, has_system_info: bool, now: SystemTime) -> bool {
    if has_system_info
        || device.mtype != Some(2)
        || fields(Os::of_agent(device.agent_type())).is_empty()
    {
        return false;
    }
    let Some(first) = device.firstconnect else {
        return false;
    };
    let until = UNIX_EPOCH + Duration::from_millis(first) + WAIT_FOR_SYSTEM_INFO;
    now < until
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn none() -> Placeholders {
        Placeholders::default()
    }

    #[test]
    fn a_windows_serial_is_the_chassis_s_else_the_bios_s_never_the_board_s() {
        let info = |identifiers: Value| json!({"hardware": {"identifiers": identifiers}});
        let windows = |i| serial_number(Os::Windows, &info(i), &none());
        assert_eq!(
            windows(
                json!({"chassis_serial": "CH-0001", "bios_serial": "BIOS-0001",
                           "board_serial": "BRD-0001"})
            ),
            Some("CH-0001".into())
        );
        assert_eq!(
            windows(json!({"bios_serial": "BIOS-0001", "board_serial": "BRD-0001"})),
            Some("BIOS-0001".into())
        );
        // A placeholder in the chassis falls through to the BIOS.
        assert_eq!(
            windows(json!({"chassis_serial": "Default string", "bios_serial": "BIOS-0001"})),
            Some("BIOS-0001".into())
        );
        assert_eq!(windows(json!({"board_serial": "BRD-0001"})), None);
    }

    #[test]
    fn a_linux_serial_is_the_bios_s_else_the_dmi_chassis_s_never_the_board_s() {
        let linux = |info: Value| serial_number(Os::Linux, &info, &none());
        assert_eq!(
            linux(json!({"hardware": {
                "identifiers": {"bios_serial": "BIOS-0002", "board_serial": "BRD-0002"},
                "linux": {"chassis_serial": "CH-0002", "product_serial": "BIOS-0002"}}})),
            Some("BIOS-0002".into())
        );
        assert_eq!(
            linux(json!({"hardware": {
                "identifiers": {"bios_serial": "To be filled by O.E.M.",
                                "board_serial": "BRD-0002"},
                "linux": {"chassis_serial": "CH-0002"}}})),
            Some("CH-0002".into())
        );
        // The chassis serial is only in hardware.linux on Linux.
        assert_eq!(
            linux(
                json!({"hardware": {"identifiers": {"chassis_serial": "CH-0002",
                                                      "board_serial": "BRD-0002"}}})
            ),
            None
        );
    }

    #[test]
    fn a_mac_serial_is_the_board_s_and_another_os_has_none() {
        let info = json!({"hardware": {"identifiers": {"board_serial": "BOARD-0003",
                                                       "bios_serial": "BIOS-3",
                                                       "chassis_serial": "CH-3"}}});
        assert_eq!(
            serial_number(Os::Macos, &info, &none()),
            Some("BOARD-0003".into())
        );
        assert_eq!(serial_number(Os::Other, &info, &none()), None);
    }

    #[test]
    fn a_serial_is_trimmed_and_only_a_string_counts() {
        let info = json!({"hardware": {"identifiers": {"chassis_serial": 12345,
                                                       "bios_serial": "  BIOS-0001 \t"}}});
        assert_eq!(
            serial_number(Os::Windows, &info, &none()),
            Some("BIOS-0001".into())
        );
        assert_eq!(serial_number(Os::Windows, &json!({}), &none()), None);
        assert_eq!(
            serial_number(Os::Windows, &json!({"hardware": null}), &none()),
            None
        );
    }

    #[test]
    fn the_fixed_placeholders_are_no_serial_whatever_their_case() {
        for placeholder in [
            "To be filled by O.E.M.",
            "to be filled by o.e.m.",
            "DEFAULT STRING",
            "System Serial Number",
            "not specified",
            "None",
            "0",
            "123456789",
            "0123456789",
            " Default string ",
        ] {
            assert!(none().is_placeholder(placeholder), "{placeholder:?}");
            let info = json!({"hardware": {"identifiers": {"board_serial": placeholder}}});
            assert_eq!(
                serial_number(Os::Macos, &info, &none()),
                None,
                "{placeholder:?}"
            );
        }
    }

    #[test]
    fn values_of_one_repeated_character_or_blank_are_no_serial() {
        for value in [
            "00000000", "0000", "XXXXXXXX", "xxxXXX", "-", "  ", "", "........",
        ] {
            assert!(none().is_placeholder(value), "{value:?}");
        }
        for value in ["10000000", "00000001", "AB", "1234567890", "SN-0042"] {
            assert!(!none().is_placeholder(value), "{value:?}");
        }
    }

    #[test]
    fn the_configured_ignored_serials_are_no_serial_whatever_their_case() {
        let ignored = Placeholders::new(&[" Chassis Serial Number ", "INVALID"]);
        assert!(ignored.is_placeholder("chassis serial number"));
        assert!(ignored.is_placeholder("Invalid"));
        assert!(!ignored.is_placeholder("SN-0042"));
        assert!(!none().is_placeholder("Chassis Serial Number"));
        let info = json!({"hardware": {"identifiers": {"chassis_serial": "invalid",
                                                       "bios_serial": "BIOS-0001"}}});
        assert_eq!(
            serial_number(Os::Windows, &info, &ignored),
            Some("BIOS-0001".into())
        );
    }

    /// A Linux device of a group of `mtype`, first connected at 2026-01-01T00:00:00Z when
    /// `connected`.
    fn device(mtype: u64, connected: bool) -> Device {
        of_agent(mtype, connected, 6)
    }

    /// A device of a group of `mtype` whose agent has the type `agent`.
    fn of_agent(mtype: u64, connected: bool, agent: u64) -> Device {
        serde_json::from_value(json!({
            "_id": "node//waiting", "name": "new-01", "mtype": mtype,
            "agent": {"ver": 0, "id": agent, "caps": 15},
            "firstconnect": if connected { json!(1_767_225_600_000_u64) } else { Value::Null },
        }))
        .unwrap()
    }

    #[test]
    fn a_device_of_an_os_without_serial_numbers_does_not_wait() {
        // FreeBSD x86-64 and Android ARM: no serial would come with their system info.
        for agent in [30, 14] {
            assert!(!waits_for_system_info(
                &of_agent(2, true, agent),
                false,
                after(1, 0)
            ));
        }
        // Windows and macOS do.
        for agent in [4, 16] {
            assert!(waits_for_system_info(
                &of_agent(2, true, agent),
                false,
                after(1, 0)
            ));
        }
    }

    #[test]
    fn system_info_is_asked_for_every_device_but_those_that_never_have_any() {
        assert!(may_have_system_info(&device(2, true)));
        for mtype in [1, 3, 4] {
            assert!(!may_have_system_info(&device(mtype, true)));
        }
        let untyped: Device =
            serde_json::from_value(json!({"_id": "node//old", "name": "old-01"})).unwrap();
        assert!(may_have_system_info(&untyped));
    }

    fn after(minutes: u64, seconds: u64) -> SystemTime {
        UNIX_EPOCH
            + Duration::from_millis(1_767_225_600_000)
            + Duration::from_secs(minutes * 60 + seconds)
    }

    #[test]
    fn a_device_with_an_agent_waits_for_its_system_info_for_30_minutes_from_its_first_connection() {
        let agent = device(2, true);
        assert!(waits_for_system_info(&agent, false, after(0, 0)));
        assert!(waits_for_system_info(&agent, false, after(10, 0)));
        assert!(waits_for_system_info(&agent, false, after(29, 59)));
        assert!(!waits_for_system_info(&agent, false, after(30, 0)));
        assert!(!waits_for_system_info(&agent, false, after(31, 0)));
        // Its system info came: it waits no more.
        assert!(!waits_for_system_info(&agent, true, after(1, 0)));
        // A first connection later than the add-on's clock says: it waits until 30 minutes
        // after it.
        assert!(waits_for_system_info(
            &agent,
            false,
            UNIX_EPOCH + Duration::from_millis(1_767_225_000_000)
        ));
    }

    #[test]
    fn a_device_that_never_has_system_info_or_no_first_connection_does_not_wait() {
        // Intel AMT only, local, IP-KVM.
        for mtype in [1, 3, 4] {
            assert!(!waits_for_system_info(
                &device(mtype, true),
                false,
                after(1, 0)
            ));
        }
        assert!(!waits_for_system_info(
            &device(2, false),
            false,
            after(1, 0)
        ));
        let read: Device = serde_json::from_value(json!({
            "_id": "node//odd", "name": "odd-01", "mtype": 2, "firstconnect": "yesterday"}))
        .unwrap();
        assert_eq!(read.firstconnect, None);
    }
}
