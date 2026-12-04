//! A device's serial number, from the system info its agent sent (`getsysinfo`,
//! `docs/research/meshcentral.md`, section 3), in an order that depends on its OS, with the
//! placeholders firmware leaves there discarded, so that they produce no false link proposals; and
//! its hardware UUID, from the same system info, as read, which the core filters itself.
//! And the wait for that system info: the first supply of a device's asset is the only one that
//! can propose a link, so a device with an agent is left out of the rounds until its system info
//! arrives, with its serial number and hardware UUID, for up to [`WAIT_FOR_SYSTEM_INFO`] from its
//! first connection.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::kinds::Os;
use crate::meshcentral::{Device, group_type};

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

/// The values ignored as no serial number: those of the configuration's `ignored_serials`, and
/// always [`PLACEHOLDERS`] and values made only of one repeated character, such as zeros, all
/// compared ignoring case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnoredSerials {
    /// The configuration's, trimmed and in lowercase.
    ignored: Vec<String>,
}

impl IgnoredSerials {
    /// The values of `ignored_serials`, besides those always ignored.
    pub fn new<S: AsRef<str>>(ignored_serials: &[S]) -> IgnoredSerials {
        IgnoredSerials {
            ignored: ignored_serials
                .iter()
                .map(|s| s.as_ref().trim().to_lowercase())
                .collect(),
        }
    }

    /// Whether `value`, trimmed, is no serial number: blank, a placeholder, one repeated
    /// character, or one of `ignored_serials`.
    pub fn ignores(&self, value: &str) -> bool {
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
pub fn serial_number(os: Os, system_info: &Value, ignored: &IgnoredSerials) -> Option<String> {
    fields(os)
        .iter()
        .filter_map(|path| {
            path.iter()
                .try_fold(system_info, |value, key| value.get(key))?
                .as_str()
        })
        .map(str::trim)
        .find(|value| !ignored.ignores(value))
        .map(str::to_owned)
}

/// The serial number to supply for a device of `os`: the one of its `system_info` when
/// MeshCentral gives it, else the one it was supplied with before (`supplied_before`), if any.
/// MeshCentral removes a device's system info only with the device, and answers `noinfo` both
/// when it has none and when the add-on's account lacks Device Details on the device's group: a
/// serial number supplied before came from system info that is still there, so the loss of the
/// right never takes it away.
pub fn serial_to_supply(
    os: Os,
    system_info: Option<&Value>,
    supplied_before: Option<&str>,
    ignored: &IgnoredSerials,
) -> Option<String> {
    match system_info {
        Some(info) => serial_number(os, info, ignored),
        None => supplied_before.map(str::to_owned),
    }
}

/// The hardware UUID of a device in its `system_info`, MeshCentral's answer to `getsysinfo`: the
/// `product_uuid` its agent reports among the identifiers on every OS, the SMBIOS system UUID, as
/// read. The core keeps it in its own form and stores a placeholder or a value that is no UUID as
/// none, so the add-on does not filter it.
pub fn hardware_uuid(system_info: &Value) -> Option<String> {
    system_info["hardware"]["identifiers"]["product_uuid"]
        .as_str()
        .map(str::to_owned)
}

/// The hardware UUID to supply for a device: the one of its `system_info` when MeshCentral gives
/// it, else the one it was supplied with before (`supplied_before`), if any, for the reason
/// [`serial_to_supply`] gives.
pub fn hardware_uuid_to_supply(
    system_info: Option<&Value>,
    supplied_before: Option<&str>,
) -> Option<String> {
    match system_info {
        Some(info) => hardware_uuid(info),
        None => supplied_before.map(str::to_owned),
    }
}

/// Whether the system info of `device` may hold its serial number, and its hardware UUID: that of
/// a Windows, Linux or macOS agent, so not a local device, which has the agent type of its OS but
/// never system info, nor an IP-KVM port or a device of Intel AMT only, which have no agent
/// (MeshCentral 1.3.2's `amtmanager.js` writes the latter system info from Intel AMT, with no
/// serial or UUID the add-on reads), nor an agent of another OS, whose identifiers MeshCentral's
/// agent does not read. A device whose record does not say its group type may.
pub fn may_have_serial_number(device: &Device) -> bool {
    !matches!(
        device.mtype,
        Some(group_type::AMT_ONLY | group_type::LOCAL | group_type::IP_KVM)
    ) && !fields(Os::of_agent(device.agent_type())).is_empty()
}

/// Whether `device`, whose system info MeshCentral has (`has_system_info`) or not, is left out of
/// the round at `now`: a device with an agent (of a group of [`group_type::AGENTS`]) whose system
/// info has not come yet, until [`WAIT_FOR_SYSTEM_INFO`] has passed from its first connection.
/// Devices that never have system info, local ones, of Intel AMT only or IP-KVM ports, never
/// wait, nor does a device of an OS whose system info has no identifiers, nor one whose first
/// connection MeshCentral does not give, or gives so far in the future that no time can count
/// from it.
pub fn waits_for_system_info(device: &Device, has_system_info: bool, now: SystemTime) -> bool {
    if has_system_info
        || device.mtype != Some(group_type::AGENTS)
        || !may_have_serial_number(device)
    {
        return false;
    }
    // In milliseconds since the epoch, as MeshCentral counts, so that a first connection too far
    // in the future overflows the same on every platform, whatever range its clock has.
    let wait = u64::try_from(WAIT_FOR_SYSTEM_INFO.as_millis()).unwrap_or(u64::MAX);
    let until = device
        .firstconnect
        .and_then(|first| first.checked_add(wait));
    let now = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    until.is_some_and(|until| now < u128::from(until))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The first connection of the tests' devices, 2026-01-01T00:00:00Z, in milliseconds, as
    /// `dev/meshcentral/seed.jq` gives new-05's.
    const FIRST_CONNECT: u64 = 1_767_225_600_000;

    fn none() -> IgnoredSerials {
        IgnoredSerials::default()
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
            assert!(none().ignores(placeholder), "{placeholder:?}");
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
            assert!(none().ignores(value), "{value:?}");
        }
        for value in ["10000000", "00000001", "AB", "1234567890", "SN-0042"] {
            assert!(!none().ignores(value), "{value:?}");
        }
    }

    #[test]
    fn the_configured_ignored_serials_are_no_serial_whatever_their_case() {
        let ignored = IgnoredSerials::new(&[" Chassis Serial Number ", "INVALID"]);
        assert!(ignored.ignores("chassis serial number"));
        assert!(ignored.ignores("Invalid"));
        assert!(!ignored.ignores("SN-0042"));
        assert!(!none().ignores("Chassis Serial Number"));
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
            "firstconnect": if connected { json!(FIRST_CONNECT) } else { Value::Null },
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
    fn system_info_is_read_of_the_devices_whose_serial_number_it_may_hold() {
        assert!(may_have_serial_number(&device(2, true)));
        // Intel AMT only, local, IP-KVM, though a local device has the agent type of its OS.
        for mtype in [1, 3, 4] {
            assert!(!may_have_serial_number(&device(mtype, true)));
        }
        // FreeBSD.
        assert!(!may_have_serial_number(&of_agent(2, true, 30)));
        // A record without its group type, with an agent.
        let untyped: Device = serde_json::from_value(json!({
            "_id": "node//old", "name": "old-01", "agent": {"ver": 0, "id": 4, "caps": 15}}))
        .unwrap();
        assert!(may_have_serial_number(&untyped));
    }

    fn after(minutes: u64, seconds: u64) -> SystemTime {
        UNIX_EPOCH
            + Duration::from_millis(FIRST_CONNECT)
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
        // A first connection later than the add-on's clock says, by ten minutes: it waits until
        // 30 minutes after it.
        let earlier = UNIX_EPOCH + Duration::from_millis(FIRST_CONNECT) - Duration::from_secs(600);
        assert!(waits_for_system_info(&agent, false, earlier));
    }

    #[test]
    fn a_first_connection_too_far_in_the_future_to_count_from_is_as_none() {
        let far: Device = serde_json::from_value(json!({
            "_id": "node//far", "name": "far-01", "mtype": 2,
            "agent": {"ver": 0, "id": 6, "caps": 15}, "firstconnect": u64::MAX}))
        .unwrap();
        assert!(!waits_for_system_info(&far, false, after(1, 0)));
        let huge: Device = serde_json::from_value(json!({
            "_id": "node//huge", "name": "huge-01", "mtype": 2,
            "agent": {"ver": 0, "id": 6, "caps": 15}, "firstconnect": 1e300}))
        .unwrap();
        assert!(!waits_for_system_info(&huge, false, after(1, 0)));
    }

    #[test]
    fn without_system_info_a_device_keeps_the_serial_number_it_was_supplied_with() {
        let info = json!({"hardware": {"identifiers": {"bios_serial": "BIOS-0005"}}});
        let ignored = IgnoredSerials::default();
        // MeshCentral gives its system info: that decides, even to none.
        assert_eq!(
            serial_to_supply(Os::Linux, Some(&info), Some("BIOS-0004"), &ignored),
            Some("BIOS-0005".into())
        );
        let zeros = json!({"hardware": {"identifiers": {"bios_serial": "0000"}}});
        assert_eq!(
            serial_to_supply(Os::Linux, Some(&zeros), Some("BIOS-0004"), &ignored),
            None
        );
        // It no longer does, as when the add-on's account lost Device Details: the serial number
        // stays.
        assert_eq!(
            serial_to_supply(Os::Linux, None, Some("BIOS-0004"), &ignored),
            Some("BIOS-0004".into())
        );
        assert_eq!(serial_to_supply(Os::Linux, None, None, &ignored), None);
    }

    /// System info as MeshCentral answers `getsysinfo` for a device of `os`, its agent having
    /// sent `identifiers`.
    fn answered(os: &str, identifiers: Value) -> Value {
        json!({"action": "getsysinfo", "nodeid": "node//uuid", "hash": "seeded-uuid",
               "time": FIRST_CONNECT,
               "hardware": {"identifiers": identifiers, os: {"cpu_name": "x86-64"}}})
    }

    #[test]
    fn the_hardware_uuid_is_the_product_uuid_of_the_system_info_as_read_whatever_the_os() {
        let windows = answered(
            "windows",
            json!({"bios_serial": "BIOS-0006",
                   "product_uuid": "8F3A61C2-4D7E-4B19-A05C-E2D94B7F1036"}),
        );
        assert_eq!(
            hardware_uuid(&windows),
            Some("8F3A61C2-4D7E-4B19-A05C-E2D94B7F1036".into())
        );
        let linux = answered(
            "linux",
            json!({"product_uuid": "2b9e4d70-6a1c-4f85-93d2-7c40e18b5fa9"}),
        );
        assert_eq!(
            hardware_uuid(&linux),
            Some("2b9e4d70-6a1c-4f85-93d2-7c40e18b5fa9".into())
        );
        // Whatever its spelling: the core keeps it in its own form.
        let mac = answered(
            "darwin",
            json!({"board_serial": "BOARD-0006",
                   "product_uuid": " {D51C07A8-93E2-4F6B-8A14-60B3C9E2F7D5} "}),
        );
        assert_eq!(
            hardware_uuid(&mac),
            Some(" {D51C07A8-93E2-4F6B-8A14-60B3C9E2F7D5} ".into())
        );
    }

    #[test]
    fn a_placeholder_hardware_uuid_is_supplied_as_read_for_the_core_to_discard() {
        for placeholder in [
            "03000200-0400-0500-0006-000700080009",
            "00000000-0000-0000-0000-000000000000",
            "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
            "Not Settable",
        ] {
            let info = answered("windows", json!({"product_uuid": placeholder}));
            assert_eq!(
                hardware_uuid(&info),
                Some(placeholder.into()),
                "{placeholder:?}"
            );
        }
    }

    #[test]
    fn system_info_without_a_product_uuid_has_no_hardware_uuid() {
        let without = answered("linux", json!({"bios_serial": "BIOS-0007"}));
        assert_eq!(hardware_uuid(&without), None);
        let number = answered("linux", json!({"product_uuid": 7}));
        assert_eq!(hardware_uuid(&number), None);
        // Only identifiers count, not the DMI files of hardware.linux.
        let dmi = json!({"hardware": {"identifiers": {},
            "linux": {"product_uuid": "2b9e4d70-6a1c-4f85-93d2-7c40e18b5fa9"}}});
        assert_eq!(hardware_uuid(&dmi), None);
        assert_eq!(hardware_uuid(&json!({"hardware": null})), None);
        assert_eq!(hardware_uuid(&json!({})), None);
    }

    #[test]
    fn without_system_info_a_device_keeps_the_hardware_uuid_it_was_supplied_with() {
        let before = "2b9e4d70-6a1c-4f85-93d2-7c40e18b5fa9";
        let info = answered(
            "linux",
            json!({"product_uuid": "6E0D3B95-C472-4A18-9F6E-1B85D2A40C37"}),
        );
        // MeshCentral gives its system info: that decides, even to none.
        assert_eq!(
            hardware_uuid_to_supply(Some(&info), Some(before)),
            Some("6E0D3B95-C472-4A18-9F6E-1B85D2A40C37".into())
        );
        let without = answered("linux", json!({"bios_serial": "BIOS-0007"}));
        assert_eq!(hardware_uuid_to_supply(Some(&without), Some(before)), None);
        // It no longer does, as when the add-on's account lost Device Details: it stays.
        assert_eq!(
            hardware_uuid_to_supply(None, Some(before)),
            Some(before.into())
        );
        assert_eq!(hardware_uuid_to_supply(None, None), None);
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
