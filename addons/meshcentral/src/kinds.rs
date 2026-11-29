//! The asset kind of a device: the first rule of the configuration whose conditions all hold for
//! the device, else the default kind. A rule tests the device's OS, as its agent's type tells it,
//! a part of its OS description, and the name of its device group.

use serde::Deserialize;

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
            // Windows consoles, services, MinCore, ARM-64, unsigned services, the Assistant and
            // MeshCmd.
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
    pub os: Option<Os>,
    /// The device's OS description contains this, ignoring case.
    pub os_description: Option<String>,
    /// The device's group has this name, ignoring case.
    pub group: Option<String>,
    /// The asset kind, by its name in the help desk's list.
    pub kind: String,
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
        let filled = |s: Option<String>, what: &str| match s {
            Some(s) if s.trim().is_empty() => Err(format!("a rule's {what} is blank")),
            other => Ok(other.map(|s| s.trim().to_owned())),
        };
        let kind = filled(Some(raw.kind), "kind")?.unwrap_or_default();
        let os_description = filled(raw.os_description, "os_description")?;
        let group = filled(raw.group, "group")?;
        if raw.os.is_none() && os_description.is_none() && group.is_none() {
            return Err(format!(
                "the rule for {kind} has no condition: give os, os_description or group, or \
                 leave the kind to assets.default_kind"
            ));
        }
        Ok(KindRule {
            os: raw.os,
            os_description,
            group,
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
                device.os_description.as_deref().is_some_and(|description| {
                    description.to_lowercase().contains(&part.to_lowercase())
                })
            })
            && self
                .group
                .as_deref()
                .is_none_or(|group| group.to_lowercase() == device.group.to_lowercase())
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

    fn rule(
        os: Option<Os>,
        os_description: Option<&str>,
        group: Option<&str>,
        kind: &str,
    ) -> KindRule {
        KindRule {
            os,
            os_description: os_description.map(Into::into),
            group: group.map(Into::into),
            kind: kind.into(),
        }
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
