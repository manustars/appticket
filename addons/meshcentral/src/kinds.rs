//! The asset kind of a device: the first rule of the configuration whose conditions all hold for
//! the device, else the default kind. A rule tests the device's OS, as its agent's type tells it,
//! a part of its OS description, and the name of its device group.

use serde::Deserialize;

use crate::meshcentral::Device;

/// A device's operating system, as its agent's type tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Linux,
    Macos,
    Other,
}

impl Os {
    /// The OS of a device whose agent has the type `agent`, MeshCentral's `agent.id`, or none for
    /// a device without an agent, such as one of Intel AMT only or an IP-KVM port: the OS each
    /// type of MeshCentral 1.3.2's `agenttypes.js` describes (`docs/research/meshcentral.md`,
    /// section 3). The OS a local device is added with is one of these types too. `other` is any
    /// other OS, FreeBSD, OpenBSD, Android or ChromeOS among them, a type the list does not know,
    /// and a device without an agent.
    pub fn of_agent(agent: Option<u64>) -> Os {
        match agent {
            // Windows consoles, services, MinCore, ARM-64, unsigned services, the MeshCentral
            // Assistant and MeshCmd.
            Some(
                1..=4 | 21 | 22 | 34 | 42 | 43 | 10003 | 10004 | 10006 | 10043 | 11000..=11002,
            ) => Os::Windows,
            // Apple macOS x86-32, x86-64, ARM-64 and Universal; agenttypes.js gives the first the
            // platform linux, though it describes it as macOS.
            Some(11 | 16 | 29 | 10005) => Os::Macos,
            // Linux on x86, MIPS, XEN, ARM, PogoPlug, Poky, NoKVM, Linaro, OpenWRT, Armada and
            // RISC-V.
            Some(5..=10 | 13 | 15 | 18..=20 | 24..=28 | 32 | 33 | 35 | 36 | 40 | 41 | 45) => {
                Os::Linux
            }
            _ => Os::Other,
        }
    }
}

/// A rule of the configuration: a device for which each of its conditions holds gets the kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawRule")]
pub struct KindRule {
    /// The device's OS is this one.
    os: Option<Os>,
    /// The device's OS description contains this, ignoring case: kept in lowercase.
    os_description: Option<String>,
    /// The device's group has this name, ignoring case: kept in lowercase.
    group: Option<String>,
    /// The asset kind, by its name in the help desk's list.
    kind: String,
}

/// A rule as the configuration file writes it: `os`, `os_description` and `group`, one or more of
/// them, and `kind`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    #[serde(default)]
    os: Option<Os>,
    #[serde(default)]
    os_description: Option<String>,
    #[serde(default)]
    group: Option<String>,
    kind: String,
}

impl TryFrom<RawRule> for KindRule {
    type Error = String;

    fn try_from(raw: RawRule) -> Result<Self, String> {
        KindRule::new(
            raw.os,
            raw.os_description.as_deref(),
            raw.group.as_deref(),
            &raw.kind,
        )
    }
}

impl KindRule {
    /// A rule with these conditions, one or more, giving `kind`: each text trimmed, and refused
    /// with a sentence when blank.
    pub fn new(
        os: Option<Os>,
        os_description: Option<&str>,
        group: Option<&str>,
        kind: &str,
    ) -> Result<KindRule, String> {
        let filled = |s: Option<&str>, what: &str| match s.map(str::trim) {
            Some("") => Err(format!("a rule's {what} is blank")),
            other => Ok(other.map(str::to_owned)),
        };
        let kind = filled(Some(kind), "kind")?.unwrap_or_default();
        let os_description = filled(os_description, "os_description")?;
        let group = filled(group, "group")?;
        if os.is_none() && os_description.is_none() && group.is_none() {
            return Err(format!(
                "the rule for {kind} has no condition: give os, os_description or group, or \
                 leave the kind to assets.default_kind"
            ));
        }
        Ok(KindRule {
            os,
            os_description: os_description.map(|s| s.to_lowercase()),
            group: group.map(|s| s.to_lowercase()),
            kind,
        })
    }
}

/// What of a device decides its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceTraits {
    pub os: Os,
    /// What MeshCentral says of the device's OS, such as `Debian GNU/Linux 12 (bookworm)`: its
    /// agent reports it, so a local device has none.
    pub os_description: Option<String>,
    /// The name of the device's group, as the name list spells it.
    pub group: String,
}

impl DeviceTraits {
    /// What of `device`, in the group named `group`, decides its kind: its OS from its agent's
    /// type, and its OS description.
    pub fn of(device: &Device, group: &str) -> DeviceTraits {
        DeviceTraits {
            os: Os::of_agent(device.agent_type()),
            os_description: device.osdesc.clone(),
            group: group.to_owned(),
        }
    }
}

/// The rules in their order, with the kind of a device none of them matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kinds {
    pub rules: Vec<KindRule>,
    pub default: String,
}

impl KindRule {
    fn matches(&self, device: &DeviceTraits) -> bool {
        self.os.is_none_or(|os| os == device.os)
            && self.os_description.as_deref().is_none_or(|part| {
                device
                    .os_description
                    .as_deref()
                    .is_some_and(|description| description.to_lowercase().contains(part))
            })
            && self
                .group
                .as_deref()
                .is_none_or(|group| group == device.group.to_lowercase())
    }
}

impl Kinds {
    /// The kind of the first rule that matches the device, else the default.
    pub fn kind_of(&self, device: &DeviceTraits) -> &str {
        self.rules
            .iter()
            .find(|r| r.matches(device))
            .map_or(&self.default, |r| &r.kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshcentral::devices_of;

    /// The kinds of the devices of a `nodes` answer shaped as MeshCentral 1.3.2 gives it for
    /// devices with an agent (`docs/research/meshcentral.md`, section 3), by the rules.
    #[test]
    fn the_kind_of_a_device_as_meshcentral_lists_it_comes_from_its_agent_type_and_os_description() {
        let group = "mesh//BrightfieldOffices";
        let answer = serde_json::json!({
            "action": "nodes",
            "responseid": "hd",
            "nodes": {group: [
                {"_id": "node//srv@01$a", "name": "srv-01", "rname": "SRV-01",
                 "osdesc": "Microsoft Windows Server 2022 Standard - 21H2/20348",
                 "agent": {"ver": 0, "id": 4, "caps": 15, "core": "x", "root": true},
                 "mtype": 2, "icon": 1, "ip": "192.0.2.11", "conn": 1, "pwr": 1},
                {"_id": "node//pc@02$b", "name": "pc-02", "rname": "PC-02",
                 "osdesc": "Microsoft Windows 11 Pro - 23H2/22631",
                 "agent": {"ver": 0, "id": 3, "caps": 15}, "mtype": 2, "icon": 1},
                {"_id": "node//mac@03$c", "name": "mac-03", "rname": "mac-03",
                 "osdesc": "macOS 10.13 High Sierra", "agent": {"ver": 0, "id": 11, "caps": 15},
                 "mtype": 2, "icon": 1},
                {"_id": "node//tab@04$d", "name": "tablet-04", "rname": "tablet-04",
                 "osdesc": "Android 9", "agent": {"ver": 0, "id": 12, "caps": 15},
                 "mtype": 2, "icon": 1},
                {"_id": "node//nas@05$e", "name": "nas-05", "rname": "nas-05",
                 "host": "192.0.2.20", "agent": {"id": 6, "caps": 0}, "mtype": 3, "icon": 1},
                {"_id": "node//amt@06$f", "name": "amt-06", "host": "192.0.2.21",
                 "intelamt": {"user": "", "tls": 0}, "mtype": 1, "icon": 1},
            ]},
        });
        let kinds = Kinds {
            rules: vec![
                KindRule::new(Some(Os::Windows), Some("SERVER"), None, "Server").unwrap(),
                KindRule::new(Some(Os::Windows), None, None, "Desktop").unwrap(),
                KindRule::new(Some(Os::Macos), None, None, "Laptop").unwrap(),
                KindRule::new(None, Some("android"), None, "Tablet").unwrap(),
            ],
            default: "Network device".into(),
        };
        let seen: Vec<(String, Os, Option<String>, String)> = devices_of(group, &answer)
            .unwrap()
            .iter()
            .map(|device| {
                let traits = DeviceTraits::of(device, "Brightfield offices");
                (
                    device.name.clone(),
                    traits.os,
                    traits.os_description.clone(),
                    kinds.kind_of(&traits).to_owned(),
                )
            })
            .collect();
        let expected = [
            (
                "srv-01",
                Os::Windows,
                Some("Microsoft Windows Server 2022 Standard - 21H2/20348"),
                "Server",
            ),
            (
                "pc-02",
                Os::Windows,
                Some("Microsoft Windows 11 Pro - 23H2/22631"),
                "Desktop",
            ),
            (
                "mac-03",
                Os::Macos,
                Some("macOS 10.13 High Sierra"),
                "Laptop",
            ),
            // Android x86: other, which the OS description tells apart.
            ("tablet-04", Os::Other, Some("Android 9"), "Tablet"),
            // A local device: the agent type it was added with, no OS description.
            ("nas-05", Os::Linux, None, "Network device"),
            // Intel AMT only: no agent.
            ("amt-06", Os::Other, None, "Network device"),
        ]
        .map(|(name, os, description, kind)| {
            (
                name.to_owned(),
                os,
                description.map(str::to_owned),
                kind.to_owned(),
            )
        });
        assert_eq!(seen, expected);
    }

    fn rule(
        os: Option<Os>,
        os_description: Option<&str>,
        group: Option<&str>,
        kind: &str,
    ) -> KindRule {
        KindRule::new(os, os_description, group, kind).unwrap()
    }

    fn device(os: Os, os_description: Option<&str>, group: &str) -> DeviceTraits {
        DeviceTraits {
            os,
            os_description: os_description.map(Into::into),
            group: group.into(),
        }
    }

    #[test]
    fn the_first_rule_whose_conditions_all_hold_decides_else_the_default() {
        let kinds = Kinds {
            rules: vec![
                // Several conditions: all must hold.
                rule(Some(Os::Windows), Some("server"), None, "Server"),
                rule(None, None, Some("Brightfield printers"), "Printer"),
                rule(Some(Os::Windows), None, None, "Workstation"),
                rule(None, Some("debian"), None, "Server"),
                rule(Some(Os::Macos), None, Some("Lab"), "Laptop"),
                rule(Some(Os::Other), None, None, "Network device"),
            ],
            default: "Computer".into(),
        };
        let cases = [
            (
                device(
                    Os::Windows,
                    Some("Microsoft Windows Server 2022 Standard"),
                    "Offices",
                ),
                "Server",
            ),
            // Windows without "server" in its description: the next rule that holds.
            (
                device(Os::Windows, Some("Microsoft Windows 11 Pro"), "Offices"),
                "Workstation",
            ),
            (device(Os::Windows, None, "Offices"), "Workstation"),
            // The group's rule comes before the Windows one, and names compare ignoring case.
            (device(Os::Windows, None, "BRIGHTFIELD PRINTERS"), "Printer"),
            // A group whose name only contains the rule's is another group.
            (
                device(Os::Linux, None, "Brightfield printers annex"),
                "Computer",
            ),
            (
                device(Os::Linux, Some("Debian GNU/Linux 12 (bookworm)"), "Lab"),
                "Server",
            ),
            (
                device(Os::Linux, Some("Ubuntu 24.04 LTS"), "Lab"),
                "Computer",
            ),
            // A device without an OS description matches no rule that tests it.
            (device(Os::Linux, None, "Lab"), "Computer"),
            (device(Os::Macos, None, "lab"), "Laptop"),
            (device(Os::Macos, None, "Offices"), "Computer"),
            (device(Os::Other, None, "Offices"), "Network device"),
        ];
        for (traits, kind) in cases {
            assert_eq!(kinds.kind_of(&traits), kind, "{traits:?}");
        }
        let none = Kinds {
            rules: vec![],
            default: "Computer".into(),
        };
        assert_eq!(none.kind_of(&device(Os::Windows, None, "Lab")), "Computer");
    }

    #[test]
    fn a_rule_has_one_condition_or_more_and_a_kind() {
        let read = |toml: &str| -> Result<KindRule, String> {
            toml::from_str(toml).map_err(|e| e.message().to_owned())
        };
        assert_eq!(
            read("os = \"windows\"\nkind = \" Workstation \""),
            Ok(rule(Some(Os::Windows), None, None, "Workstation"))
        );
        assert_eq!(
            read(
                "os = \"linux\"\nos_description = \" Debian \"\ngroup = \" Lab \"\n\
                 kind = \"Server\""
            ),
            Ok(rule(Some(Os::Linux), Some("Debian"), Some("Lab"), "Server"))
        );
        for os in ["macos", "other"] {
            assert!(read(&format!("os = \"{os}\"\nkind = \"Server\"")).is_ok());
        }
        for (toml, problem) in [
            (
                "kind = \"Server\"",
                "the rule for Server has no condition: give os, os_description or group, or \
                 leave the kind to assets.default_kind",
            ),
            ("os = \"windows\"\nkind = \" \"", "a rule's kind is blank"),
            (
                "os_description = \" \"\nkind = \"Server\"",
                "a rule's os_description is blank",
            ),
            ("group = \"\"\nkind = \"Server\"", "a rule's group is blank"),
        ] {
            assert_eq!(read(toml), Err(problem.to_owned()), "{toml}");
        }
        let unknown_os = read("os = \"Windows 11\"\nkind = \"Server\"").unwrap_err();
        assert!(
            unknown_os.contains("Windows 11")
                && ["windows", "linux", "macos", "other"]
                    .iter()
                    .all(|os| unknown_os.contains(os)),
            "{unknown_os}"
        );
        assert!(
            read("os = \"linux\"\nkind = \"Server\"\ntemplate = \"x\"")
                .unwrap_err()
                .contains("template")
        );
    }

    #[test]
    fn the_os_comes_from_the_agent_s_type() {
        // The types addlocaldevice takes, and others of agenttypes.js.
        for (agent, os) in [
            (Some(4), Os::Windows),
            (Some(3), Os::Windows),
            (Some(43), Os::Windows),
            (Some(10004), Os::Windows),
            (Some(6), Os::Linux),
            (Some(5), Os::Linux),
            (Some(25), Os::Linux),
            (Some(32), Os::Linux),
            (Some(29), Os::Macos),
            (Some(16), Os::Macos),
            (Some(10005), Os::Macos),
            // Apple macOS x86-32, which agenttypes.js gives the platform linux.
            (Some(11), Os::Macos),
            // FreeBSD, OpenBSD, Android, ChromeOS, an unknown agent, a type it does not list.
            (Some(30), Os::Other),
            (Some(37), Os::Other),
            (Some(14), Os::Other),
            (Some(17), Os::Other),
            (Some(0), Os::Other),
            (Some(9999), Os::Other),
            // Intel AMT only, IP-KVM: no agent.
            (None, Os::Other),
        ] {
            assert_eq!(Os::of_agent(agent), os, "{agent:?}");
        }
    }
}
