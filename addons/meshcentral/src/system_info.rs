//! A device's system and network information, as its agent sent them to MeshCentral, which
//! answers them to `getsysinfo` and `getnetworkinfo` (`docs/research/meshcentral.md`, sections 3
//! and 4). The add-on keeps only what its live details show, read from each answer as it comes:
//! the rest, hardware identifiers, serial numbers, MAC addresses and BitLocker data among them,
//! never leaves it.

use std::net::Ipv4Addr;

use serde_json::Value;

/// What the live details show of a device's system information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// When MeshCentral stored it, as its agent sent it (`time`), in milliseconds since the Unix
    /// epoch.
    pub time: Option<i64>,
    /// The model of its CPU.
    pub cpu: Option<String>,
    /// The memory installed, in bytes.
    pub memory: Option<u64>,
    /// Why Windows waits for a reboot, such as `File Rename`; none when it does not.
    pub pending_reboot: Vec<String>,
    /// Its local volumes.
    pub volumes: Vec<Volume>,
}

/// A local volume of a device: a Windows drive of a local disk, or a Linux file system on one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Its drive, as `C:`, or its mount point, as `/var`.
    pub name: String,
    /// Its size, in bytes, above 0.
    pub size: u64,
    /// The bytes used of it.
    pub used: u64,
}

impl SystemInfo {
    /// The system information in MeshCentral's `reply` to `getsysinfo`; none when MeshCentral has
    /// none (`noinfo`), as for a device whose agent has not sent it yet, or when the add-on's
    /// account lacks Device Details on the device's group, which MeshCentral answers the same way.
    /// What it holds that is not of the type or shape expected is left out, alone.
    pub fn of(reply: &Value) -> Option<SystemInfo> {
        if !reply.is_object() || reply["noinfo"].as_bool() == Some(true) {
            return None;
        }
        let hardware = &reply["hardware"];
        let pending_reboot = match &reply["pendingReboot"] {
            Value::Array(reasons) => crate::details::texts(reasons),
            reason => crate::details::text(reason).into_iter().collect(),
        };
        Some(SystemInfo {
            time: crate::details::millis(&reply["time"]),
            cpu: crate::details::text(&hardware["identifiers"]["cpu_name"])
                .or_else(|| crate::details::text(&hardware["windows"]["cpu"][0]["Name"])),
            memory: memory(hardware),
            pending_reboot,
            volumes: volumes(hardware),
        })
    }
}

/// The memory installed of `hardware`: on Windows the sum of the modules' capacities, in bytes;
/// on Linux the sum of the sizes DMI gives each slot, and on macOS of those `system_profiler`
/// does, as `16 GB` or `8192 MB`, those without a module left out
/// (`docs/research/meshcentral.md`, section 3). None when no module gives one.
fn memory(hardware: &Value) -> Option<u64> {
    let sizes: Vec<u64> = if let Some(modules) = hardware["windows"]["memory"].as_array() {
        modules
            .iter()
            .filter_map(|m| bytes(&m["Capacity"]))
            .collect()
    } else {
        let slots = hardware["linux"]["memory"]["Memory_Device"]
            .as_array()
            .or_else(|| hardware["darwin"]["memory"].as_array());
        slots
            .into_iter()
            .flatten()
            .filter_map(|slot| size_of_slot(&slot["Size"]))
            .collect()
    };
    let total = sizes
        .into_iter()
        .try_fold(0u64, |total, size| total.checked_add(size))?;
    (total > 0).then_some(total)
}

/// A whole number of bytes, as a number or as its digits in a string, as MeshAgent gives sizes.
fn bytes(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The size of a memory slot as DMI writes it, `16 GB`, `16384 MB` or, on a Raspberry Pi,
/// `948M`, in bytes, its units in base 1024; none for a slot without a module (`No Module
/// Installed`) or anything else.
fn size_of_slot(value: &Value) -> Option<u64> {
    let size = value.as_str()?.trim();
    let digits = size
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(size.len());
    let (number, unit) = size.split_at(digits);
    let number: u64 = number.parse().ok()?;
    let unit = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" | "bytes" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        "t" | "tb" | "tib" => 1 << 40,
        _ => return None,
    };
    number.checked_mul(unit)
}

/// The local volumes of `hardware`: on Windows its drives of a local disk (`dType` 3), by drive
/// letter, not a CD drive, a removable or a network drive; on Linux the file systems `df` lists
/// but those that are not a local disk's ([`local_file_system`]), by mount point, their sizes in
/// KiB. A volume of size 0, or more used than its size, is left out. None on macOS, whose agent
/// gives sizes rounded for people, as `500G`.
fn volumes(hardware: &Value) -> Vec<Volume> {
    if let Some(drives) = hardware["windows"]["volumes"].as_object() {
        return drives
            .iter()
            .filter(|(_, drive)| drive["dType"].as_u64() == Some(3))
            .filter_map(|(letter, drive)| {
                let size = bytes(&drive["size"])?;
                let used = size.checked_sub(bytes(&drive["sizeremaining"])?)?;
                volume(drive_name(letter), size, used)
            })
            .collect();
    }
    let listed = hardware["linux"]["volumes"]
        .as_array()
        .into_iter()
        .flatten();
    listed
        .filter(|fs| fs["type"].as_str().is_none_or(local_file_system))
        .filter_map(|fs| {
            let kib = |key: &str| bytes(&fs[key])?.checked_mul(1024);
            volume(
                crate::details::text(&fs["mount_point"])?,
                kib("size")?,
                kib("used")?,
            )
        })
        .collect()
}

/// A volume of `size` bytes with `used` of them, none of size 0 or with more used than its size.
fn volume(name: String, size: u64, used: u64) -> Option<Volume> {
    (size > 0 && used <= size).then_some(Volume { name, size, used })
}

/// The name of the Windows drive MeshAgent lists by its `letter`, `C` as `C:`.
fn drive_name(letter: &str) -> String {
    let letter = letter.trim();
    match letter.as_bytes() {
        [l] if l.is_ascii_alphabetic() => format!("{letter}:"),
        _ => letter.to_owned(),
    }
}

/// Whether a file system of the type `kind`, as `df -T` writes it, is a local disk's: not a
/// snap's image, which is always full, a container's layers, which repeat the disk they are on,
/// memory, a CD, or a share over the network.
fn local_file_system(kind: &str) -> bool {
    let kind = kind.trim().to_ascii_lowercase();
    let elsewhere = matches!(
        kind.as_str(),
        "squashfs"
            | "overlay"
            | "tmpfs"
            | "devtmpfs"
            | "ramfs"
            | "efivarfs"
            | "iso9660"
            | "udf"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "9p"
            | "ceph"
            | "glusterfs"
            | "afs"
            | "davfs"
    ) || kind.starts_with("nfs")
        || kind.starts_with("fuse.");
    !elsewhere
}

/// What the live details show of a device's network information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkInfo {
    /// Its local IPv4 addresses, of its interfaces that are up, without loopback and link-local
    /// ones, once each, in the order of the interfaces' names.
    pub addresses: Vec<Ipv4Addr>,
}

impl NetworkInfo {
    /// The network information in MeshCentral's `reply` to `getnetworkinfo`, whose `netif2` lists
    /// each interface's addresses by its name; none when MeshCentral has none (`netif2` null), or
    /// when the add-on's account lacks Device Details (`noinfo`). An address whose interface says
    /// it is not `up` is left out; one that says nothing of it is kept.
    pub fn of(reply: &Value) -> Option<NetworkInfo> {
        if reply["noinfo"].as_bool() == Some(true) {
            return None;
        }
        let interfaces = reply["netif2"].as_object()?;
        let mut names: Vec<&String> = interfaces.keys().collect();
        names.sort();
        let mut addresses = vec![];
        for entry in names
            .into_iter()
            .filter_map(|name| interfaces[name].as_array())
            .flatten()
        {
            let up = entry["status"].as_str().is_none_or(|status| status == "up");
            if entry["family"] != "IPv4" || !up || entry["type"] == "loopback" {
                continue;
            }
            let Some(address) = entry["address"]
                .as_str()
                .and_then(|a| a.trim().parse::<Ipv4Addr>().ok())
            else {
                continue;
            };
            let local =
                !(address.is_loopback() || address.is_link_local() || address.is_unspecified());
            if local && !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        Some(NetworkInfo { addresses })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // MeshCentral's answers for a Windows and a Linux device, invented in the shape of MeshCentral
    // 1.3.2's, with serial numbers, hardware identifiers, MAC addresses and BitLocker data in them.
    const WINDOWS: &str = include_str!("../tests/fixtures/getsysinfo-windows.json");
    const LINUX: &str = include_str!("../tests/fixtures/getsysinfo-linux.json");
    const WINDOWS_NETWORK: &str = include_str!("../tests/fixtures/getnetworkinfo-windows.json");
    const LINUX_NETWORK: &str = include_str!("../tests/fixtures/getnetworkinfo-linux.json");

    /// 2026-11-27 17:45:16 UTC, when the agents of the fixtures connected and sent it.
    const SENT: i64 = 1_795_801_516_000;
    const GIB: u64 = 1 << 30;

    fn read(fixture: &str) -> Value {
        serde_json::from_str(fixture).unwrap()
    }

    fn named(name: &str, size: u64, used: u64) -> Volume {
        Volume {
            name: name.into(),
            size,
            used,
        }
    }

    #[test]
    fn a_windows_device_has_its_cpu_memory_pending_reboot_and_local_disks_not_its_cd_drive() {
        assert_eq!(
            SystemInfo::of(&read(WINDOWS)),
            Some(SystemInfo {
                time: Some(SENT),
                cpu: Some("Kestrel K5-1145 @ 2.60GHz".into()),
                // Two modules of 8 GiB.
                memory: Some(16 * GIB),
                pending_reboot: vec!["File Rename".into()],
                // E: is a CD drive, of size 0.
                volumes: vec![
                    named("C:", 509_722_226_688, 509_722_226_688 - 187_654_209_536),
                    named("D:", 1_000_202_039_296, 1_000_202_039_296 - 812_345_678_848),
                ],
            })
        );
    }

    #[test]
    fn a_linux_device_has_its_local_file_systems_by_mount_point_in_bytes() {
        let kib = |n: u64| n * 1024;
        assert_eq!(
            SystemInfo::of(&read(LINUX)),
            Some(SystemInfo {
                time: Some(SENT),
                cpu: Some("Kestrel K9-7300 16-Core Processor".into()),
                // 16 GB and 16384 MB in two slots, two slots empty.
                memory: Some(32 * GIB),
                pending_reboot: vec![],
                // Not the snap's image, the container's layers or the share over NFS.
                volumes: vec![
                    named("/", kib(102_626_232), kib(41_205_688)),
                    named("/boot/efi", kib(1_046_512), kib(6_220)),
                    named("/srv/data", kib(491_134_208), kib(301_234_176)),
                ],
            })
        );
    }

    #[test]
    fn without_system_information_there_is_none() {
        for reply in [
            json!({"action": "getsysinfo", "nodeid": "node//a", "noinfo": true,
                   "result": "Invalid device id"}),
            json!(null),
        ] {
            assert_eq!(SystemInfo::of(&reply), None, "{reply}");
        }
        // An older agent's, without any of it.
        assert_eq!(
            SystemInfo::of(&json!({"action": "getsysinfo", "nodeid": "node//a",
                                   "hardware": {"identifiers": {"bios_serial": "X-1"}}})),
            Some(SystemInfo::default())
        );
    }

    #[test]
    fn what_is_not_of_the_shape_expected_is_left_out_alone() {
        let reply = json!({"time": "yesterday", "pendingReboot": false,
            "hardware": {"identifiers": {"cpu_name": "  "},
                         "windows": {"cpu": [{"Name": "Kestrel K3-2100"}],
                                     "memory": [{"Capacity": "lots"}, {"Capacity": 4294967296_u64}],
                                     "volumes": {
                                         "C": {"size": "107374182400", "sizeremaining": 53687091200_u64, "dType": 3},
                                         "D": {"size": 100, "sizeremaining": 200, "dType": 3},
                                         "F": {"size": "many", "sizeremaining": 0, "dType": 3},
                                         "N": {"size": 100, "sizeremaining": 50, "dType": 4},
                                         "R": {"size": 100, "sizeremaining": 50}}}}});
        assert_eq!(
            SystemInfo::of(&reply),
            Some(SystemInfo {
                time: None,
                cpu: Some("Kestrel K3-2100".into()),
                memory: Some(4 * GIB),
                pending_reboot: vec![],
                volumes: vec![named("C:", 100 * GIB, 50 * GIB)],
            })
        );
    }

    #[test]
    fn a_memory_slot_reads_in_the_units_dmi_writes() {
        for (size, bytes) in [
            ("16 GB", Some(16 * GIB)),
            ("8192 MB", Some(8 * GIB)),
            ("948M", Some(948 << 20)),
            ("1 TB", Some(1 << 40)),
            ("No Module Installed", None),
            ("Unknown", None),
            ("", None),
            ("12 parsecs", None),
        ] {
            assert_eq!(size_of_slot(&json!(size)), bytes, "{size}");
        }
        assert_eq!(size_of_slot(&json!(17_179_869_184_u64)), None);
    }

    #[test]
    fn only_local_file_systems_are_volumes() {
        for kind in ["ext4", "xfs", "btrfs", "vfat", "zfs", "fuseblk", "EXT4"] {
            assert!(local_file_system(kind), "{kind}");
        }
        for kind in [
            "squashfs",
            "overlay",
            "nfs",
            "nfs4",
            "cifs",
            "smb3",
            "fuse.sshfs",
            "iso9660",
            "tmpfs",
        ] {
            assert!(!local_file_system(kind), "{kind}");
        }
    }

    fn addresses(reply: &Value) -> Option<Vec<String>> {
        NetworkInfo::of(reply).map(|info| info.addresses.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn the_local_ipv4_addresses_are_those_of_the_interfaces_up_without_loopback() {
        // Not those of Ethernet 2 and Wi-Fi, which are down, nor the loopback's nor IPv6.
        assert_eq!(
            addresses(&read(WINDOWS_NETWORK)),
            Some(vec!["192.0.2.114".into(), "192.0.2.129".into()])
        );
        // eth1 has IPv6 alone; docker0 is down.
        assert_eq!(
            addresses(&read(LINUX_NETWORK)),
            Some(vec!["203.0.113.40".into()])
        );
    }

    #[test]
    fn a_link_local_address_or_one_said_twice_is_not_listed_again() {
        // 169.254.0.0 is link-local, and the only such address the repository's scan allows.
        let reply = json!({"netif2": {
            "a": [{"address": "169.254.0.0", "family": "IPv4", "status": "up"},
                  {"address": "192.0.2.7", "family": "IPv4"},
                  {"address": "0.0.0.0", "family": "IPv4", "status": "up"},
                  {"address": "not an address", "family": "IPv4", "status": "up"}],
            "b": [{"address": "192.0.2.7", "family": "IPv4", "status": "up"},
                  {"address": "127.0.0.2", "family": "IPv4", "status": "up"}]}});
        // An interface that does not say whether it is up is taken as up.
        assert_eq!(addresses(&reply), Some(vec!["192.0.2.7".into()]));
    }

    #[test]
    fn without_network_information_there_is_none() {
        for reply in [
            // MeshCentral has none.
            json!({"action": "getnetworkinfo", "nodeid": "node//a", "netif": null,
                   "netif2": null}),
            json!({"action": "getnetworkinfo", "nodeid": "node//a", "noinfo": true,
                   "result": "Invalid device id"}),
        ] {
            assert_eq!(addresses(&reply), None, "{reply}");
        }
        // IPv6 alone.
        let reply = json!({"netif2": {"eth0": [{"address": "2001:db8::1", "family": "IPv6",
                                                "status": "up"}]}});
        assert_eq!(addresses(&reply), Some(vec![]));
    }
}
