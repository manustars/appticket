//! The rights of the add-on's account beyond what it needs (`docs/research/meshcentral.md`,
//! section 2): no MeshCentral server rights (`siteadmin`), and on each device group it reads the
//! right Device Details alone. A login token signs in with every right of its account, so
//! whatever more the account has, the add-on holds too; it warns about it at each round.
//!
//! Some bits only take something away, in MeshCentral 1.3.2's `meshuser.js`: on a link, those of
//! `MESHRIGHT_RESTRICTIONS`; in `siteadmin`, *Locked*, *No New Groups*, *No Tools*, *Lock
//! Settings* and *No New Devices*. They grant nothing, so the add-on does not warn about them.

use crate::meshcentral::{Account, Group};

/// The right Device Details (`0x100000`), the one a link of the add-on's account needs.
pub const DEVICE_DETAILS: u64 = 0x0010_0000;

/// `MESHRIGHT_RESTRICTIONS`: Remote View Only (`0x100`), No Terminal (`0x200`), No Files
/// (`0x400`), No Intel AMT (`0x800`), Limited Input (`0x1000`), Limit Events (`0x2000`), No
/// Desktop (`0x10000`), No Registry (`0x400000`) and No Software (`0x800000`).
pub const LINK_RESTRICTIONS: u64 = 0x0000_0100
    | 0x0000_0200
    | 0x0000_0400
    | 0x0000_0800
    | 0x0000_1000
    | 0x0000_2000
    | 0x0001_0000
    | 0x0040_0000
    | 0x0080_0000;

/// The `siteadmin` bits that restrict: Locked (`0x20`), No New Groups (`0x40`), No Tools
/// (`0x80`), Lock Settings (`0x400`) and No New Devices (`0x1000`).
pub const SERVER_RESTRICTIONS: u64 = 0x20 | 0x40 | 0x80 | 0x400 | 0x1000;

/// Full administrator: every server right, whatever the restricting bits say.
const SERVER_ADMIN: u64 = 0xFFFF_FFFF;

/// A right of the account it does not need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Excess {
    /// MeshCentral server rights (`siteadmin`) that grant something.
    Server { rights: u64 },
    /// Rights that grant more than Device Details on a device group, by its name (or its id when
    /// the account's session does not list it).
    Group { group: String, rights: u64 },
    /// Rights that grant more than Device Details on a device, by its id.
    Device { device: String, rights: u64 },
}

impl std::fmt::Display for Excess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Excess::Server { rights } => write!(
                f,
                "the add-on's account has MeshCentral server rights (siteadmin {rights:#x}), and \
                 needs none: take them off the account"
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

/// The rights `account` has beyond what the add-on needs, on its own links: server rights
/// first, then device groups by name, then devices. `groups` are those the session lists, which
/// name the groups.
pub fn excess(account: &Account, groups: &[Group]) -> Vec<Excess> {
    let mut on_groups = Vec::new();
    let mut on_devices = Vec::new();
    // Links are in id order, so devices are too.
    for (id, &rights) in &account.links {
        if rights & !(DEVICE_DETAILS | LINK_RESTRICTIONS) == 0 {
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
    let rights = account.server_rights;
    let server = (rights == SERVER_ADMIN || rights & !SERVER_RESTRICTIONS != 0)
        .then_some(Excess::Server { rights });
    server
        .into_iter()
        .chain(
            on_groups
                .into_iter()
                .map(|(group, rights)| Excess::Group { group, rights }),
        )
        .chain(on_devices)
        .collect()
}

/// The names of the device groups in `groups` that `account` has a link of its own to without
/// Device Details, in name order: MeshCentral answers the system info of their devices, and so
/// their serial numbers, as if they had none.
pub fn without_device_details(account: &Account, groups: &[Group]) -> Vec<String> {
    let mut names: Vec<String> = groups
        .iter()
        .filter(|g| {
            account
                .links
                .get(&g.id)
                .is_some_and(|rights| rights & DEVICE_DETAILS == 0)
        })
        .map(|g| g.name.clone())
        .collect();
    names.sort();
    names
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

    fn account(server_rights: u64, links: &[(&str, u64)]) -> Account {
        Account {
            id: "user//hd-addon".into(),
            name: "hd-addon".into(),
            server_rights,
            links: links.iter().map(|(id, r)| ((*id).to_owned(), *r)).collect(),
        }
    }

    #[test]
    fn device_details_alone_on_each_group_and_no_server_rights_is_not_too_much() {
        let groups = [group("mesh//a", "Offices"), group("mesh//b", "Lab")];
        let set_up = account(0, &[("mesh//a", DEVICE_DETAILS), ("mesh//b", 0)]);
        assert_eq!(excess(&set_up, &groups), []);
    }

    #[test]
    fn a_group_linked_without_device_details_is_named_since_its_serial_numbers_cannot_be_read() {
        let groups = [
            group("mesh//a", "Offices"),
            group("mesh//b", "Lab"),
            group("mesh//c", "Archive"),
            group("mesh//d", "Shared"),
        ];
        let account = account(
            0,
            &[
                ("mesh//a", DEVICE_DETAILS),
                ("mesh//b", 0),
                ("mesh//c", 0x8),
                ("mesh//gone", 0),
                ("node//n1", 0),
            ],
        );
        // Shared's link comes through a user group, which the add-on does not see.
        assert_eq!(
            without_device_details(&account, &groups),
            ["Archive", "Lab"]
        );
    }

    #[test]
    fn bits_that_only_restrict_are_not_too_much() {
        let groups = [group("mesh//a", "Offices")];
        // No New Groups, Lock Settings and No New Devices; No Terminal, No Files, Limit Events,
        // No Desktop and No Software beside Device Details.
        let restricted = account(
            0x40 | 0x400 | 0x1000,
            &[(
                "mesh//a",
                DEVICE_DETAILS | 0x200 | 0x400 | 0x2000 | 0x1_0000 | 0x80_0000,
            )],
        );
        assert_eq!(excess(&restricted, &groups), []);
        // Restricting bits beside one that grants still warn, with the rights as they are.
        let granting = account(0x40 | 0x800, &[("mesh//a", DEVICE_DETAILS | 0x200 | 0x8)]);
        assert_eq!(
            excess(&granting, &groups),
            [
                Excess::Server { rights: 0x840 },
                Excess::Group {
                    group: "Offices".into(),
                    rights: 0x0010_0208
                },
            ]
        );
    }

    #[test]
    fn a_full_administrator_is_too_much_though_its_bits_include_the_restricting_ones() {
        assert_eq!(
            excess(&account(0xFFFF_FFFF, &[]), &[]),
            [Excess::Server {
                rights: 0xFFFF_FFFF
            }]
        );
    }

    #[test]
    fn server_rights_and_rights_beyond_device_details_are_too_much() {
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
                Excess::Server { rights: 0x800 },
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
                "the add-on's account has MeshCentral server rights (siteadmin 0x800), and needs \
                 none: take them off the account",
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
