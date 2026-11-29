//! The rights of the add-on's account beyond what it needs (`docs/research/meshcentral.md`,
//! section 2): no site rights, and on each device group it reads the right Device Details alone.
//! A login token signs in with every right of its account, so whatever more the account has, the
//! add-on holds too; it warns about it at each round.

use crate::meshcentral::{Account, Group};

/// The right Device Details (`0x100000`), the one a link of the add-on's account needs.
pub const DEVICE_DETAILS: u64 = 0x0010_0000;

/// A right of the account it does not need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Excess {
    /// Site rights (`siteadmin`), any of them.
    Site { rights: u64 },
    /// Rights besides Device Details on a device group, by its name (or its id when the
    /// account's session does not list it).
    Group { group: String, rights: u64 },
    /// Rights besides Device Details on a device, by its id.
    Device { device: String, rights: u64 },
}

impl std::fmt::Display for Excess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Excess::Site { rights } => write!(
                f,
                "the add-on's account has site rights ({rights:#x}), and needs none: take them \
                 off the account"
            ),
            Excess::Group { group, rights } => write!(
                f,
                "the add-on's account has rights {rights:#x} on the device group {group:?}, more \
                 than Device Details ({DEVICE_DETAILS:#x}): give it Device Details alone"
            ),
            Excess::Device { device, rights } => write!(
                f,
                "the add-on's account has rights {rights:#x} on the device {device}, more than \
                 Device Details ({DEVICE_DETAILS:#x}): take its link to the device off, since its \
                 links to device groups are enough"
            ),
        }
    }
}

/// The rights `account` has beyond what the add-on needs, on its own links: site rights first,
/// then device groups by name, then devices. `groups` are those the session lists, which name
/// the groups.
pub fn excess(account: &Account, groups: &[Group]) -> Vec<Excess> {
    let mut on_groups = Vec::new();
    let mut on_devices = Vec::new();
    // Links are in id order, so devices are too.
    for (id, &rights) in &account.links {
        if rights & !DEVICE_DETAILS == 0 {
            continue;
        }
        if id.starts_with("mesh/") {
            let group = groups
                .iter()
                .find(|g| &g.id == id)
                .map_or_else(|| id.clone(), |g| g.name.clone());
            on_groups.push((group, rights));
        } else {
            on_devices.push(Excess::Device {
                device: id.clone(),
                rights,
            });
        }
    }
    on_groups.sort();
    let site = (account.site_rights != 0).then_some(Excess::Site {
        rights: account.site_rights,
    });
    site.into_iter()
        .chain(
            on_groups
                .into_iter()
                .map(|(group, rights)| Excess::Group { group, rights }),
        )
        .chain(on_devices)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, name: &str) -> Group {
        Group {
            id: id.into(),
            name: name.into(),
        }
    }

    fn account(site_rights: u64, links: &[(&str, u64)]) -> Account {
        Account {
            id: "user//hd-addon".into(),
            name: "hd-addon".into(),
            site_rights,
            links: links.iter().map(|(id, r)| ((*id).to_owned(), *r)).collect(),
        }
    }

    #[test]
    fn device_details_alone_on_each_group_and_no_site_rights_is_not_too_much() {
        let groups = [group("mesh//a", "Offices"), group("mesh//b", "Lab")];
        let set_up = account(0, &[("mesh//a", DEVICE_DETAILS), ("mesh//b", 0)]);
        assert_eq!(excess(&set_up, &groups), []);
    }

    #[test]
    fn site_rights_and_rights_beyond_device_details_are_too_much() {
        let groups = [group("mesh//a", "Offices"), group("mesh//b", "Lab")];
        let too_much = account(
            0x800,
            &[
                ("mesh//a", 0xFFFF_FFFF),
                ("mesh//b", DEVICE_DETAILS | 0x8),
                ("mesh//gone", 0x1),
                ("node//n1", 0x8),
            ],
        );
        let found = excess(&too_much, &groups);
        assert_eq!(
            found,
            [
                Excess::Site { rights: 0x800 },
                Excess::Group {
                    group: "Lab".into(),
                    rights: 0x0010_0008
                },
                Excess::Group {
                    group: "Offices".into(),
                    rights: 0xFFFF_FFFF
                },
                Excess::Group {
                    group: "mesh//gone".into(),
                    rights: 0x1
                },
                Excess::Device {
                    device: "node//n1".into(),
                    rights: 0x8
                },
            ]
        );
        let said: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            said[..2],
            [
                "the add-on's account has site rights (0x800), and needs none: take them off the \
                 account",
                "the add-on's account has rights 0x100008 on the device group \"Lab\", more than \
                 Device Details (0x100000): give it Device Details alone",
            ]
        );
        assert_eq!(
            said[4],
            "the add-on's account has rights 0x8 on the device node//n1, more than Device \
             Details (0x100000): take its link to the device off, since its links to device \
             groups are enough"
        );
    }
}
