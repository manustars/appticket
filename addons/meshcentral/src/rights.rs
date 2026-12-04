//! The rights of the add-on's account beyond what it needs (`docs/research/meshcentral.md`,
//! section 2): no MeshCentral server rights (`siteadmin`), and on each device group it reads the
//! right Device Details alone, and with remote access on Remote Control and Guest Sharing too. A
//! login token signs in with every right of its account, so whatever more the account has, the
//! add-on holds too; it warns about it at each round.
//!
//! Some bits only take something away, in MeshCentral 1.3.2's `meshuser.js`: on a link, those of
//! `MESHRIGHT_RESTRICTIONS`; in `siteadmin`, *Locked*, *No New Groups*, *No Tools*, *Lock
//! Settings* and *No New Devices*. They grant nothing, so the add-on does not warn about them.
//!
//! With remote access on, the rights of the account's own link to each group also say which
//! views a device share link may open there (`docs/research/meshcentral.md`, section 9.5).

use std::collections::HashMap;

use hd_addon_sdk::remote_access::View;

use crate::meshcentral::{Account, Group};

/// The right Device Details (`0x100000`), the one a link of the add-on's account needs.
pub const DEVICE_DETAILS: u64 = 0x0010_0000;

/// Remote Control (`0x8`, *Remote Control & Relay* in MeshCentral's page), which a device share
/// link needs.
pub const REMOTE_CONTROL: u64 = 0x0000_0008;

/// Guest Sharing (`0x80000`), which a device share link needs besides Remote Control.
pub const GUEST_SHARING: u64 = 0x0008_0000;

/// What a link of the add-on's account needs with remote access on: Device Details, Remote
/// Control and Guest Sharing (`0x180008`).
pub const REMOTE_ACCESS: u64 = DEVICE_DETAILS | REMOTE_CONTROL | GUEST_SHARING;

/// Remote View Only (`0x100`), which makes every share of the account view-only.
const REMOTE_VIEW_ONLY: u64 = 0x0000_0100;
/// No Terminal (`0x200`), No Files (`0x400`) and No Desktop (`0x10000`).
const NO_TERMINAL: u64 = 0x0000_0200;
const NO_FILES: u64 = 0x0000_0400;
const NO_DESKTOP: u64 = 0x0001_0000;
/// Limited Input (`0x1000`), with which MeshCentral makes no share.
const LIMITED_INPUT: u64 = 0x0000_1000;

/// What the add-on needs on each device group it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// Device Details alone: remote access is off.
    DeviceDetails,
    /// Device Details, Remote Control and Guest Sharing: remote access is on.
    RemoteAccess,
}

impl Needs {
    /// The rights it is.
    pub fn rights(self) -> u64 {
        match self {
            Needs::DeviceDetails => DEVICE_DETAILS,
            Needs::RemoteAccess => REMOTE_ACCESS,
        }
    }
}

impl std::fmt::Display for Needs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Needs::DeviceDetails => write!(f, "Device Details ({DEVICE_DETAILS:#x})"),
            Needs::RemoteAccess => write!(
                f,
                "Device Details, Remote Control and Guest Sharing ({REMOTE_ACCESS:#x}), which \
                 remote access needs"
            ),
        }
    }
}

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
    /// Rights that grant more than the add-on needs on a device group, by its name (or its id
    /// when the account's session does not list it).
    Group {
        group: String,
        rights: u64,
        needs: Needs,
    },
    /// Rights that grant more than the add-on needs on a device, by its id.
    Device {
        device: String,
        rights: u64,
        needs: Needs,
    },
}

impl std::fmt::Display for Excess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Excess::Server { rights } => write!(
                f,
                "the add-on's account has MeshCentral server rights (siteadmin {rights:#x}), and \
                 needs none: take them off the account"
            ),
            Excess::Group {
                group,
                rights,
                needs,
            } => {
                let alone = match needs {
                    Needs::DeviceDetails => "Device Details alone",
                    Needs::RemoteAccess => "those alone",
                };
                write!(
                    f,
                    "the add-on's account has rights {rights:#x} on the device group {group:?}, \
                     more than {needs}: give it {alone}"
                )
            }
            Excess::Device {
                device,
                rights,
                needs,
            } => write!(
                f,
                "the add-on's account has rights {rights:#x} on the device {device}, more than \
                 {needs}: take its link to the device off, since its links to device groups are \
                 enough"
            ),
        }
    }
}

/// The rights `account` has beyond what the add-on needs, on its own links: server rights
/// first, then device groups by name, then devices. `groups` are those the session lists, which
/// name the groups; `needs` is what the add-on needs on each.
pub fn excess(account: &Account, groups: &[Group], needs: Needs) -> Vec<Excess> {
    let mut on_groups = Vec::new();
    let mut on_devices = Vec::new();
    // Links are in id order, so devices are too.
    for (id, &rights) in &account.links {
        if rights & !(needs.rights() | LINK_RESTRICTIONS) == 0 {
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
                needs,
            });
        }
    }
    on_groups.sort();
    let rights = account.server_rights;
    let server = (rights == SERVER_ADMIN || rights & !SERVER_RESTRICTIONS != 0)
        .then_some(Excess::Server { rights });
    server
        .into_iter()
        .chain(on_groups.into_iter().map(|(group, rights)| Excess::Group {
            group,
            rights,
            needs,
        }))
        .chain(on_devices)
        .collect()
}

/// Why remote access is offered on no device of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacking {
    /// The account lacks Remote Control or Guest Sharing there, without which MeshCentral makes
    /// no share.
    RemoteControlOrGuestSharing,
    /// It has Limited Input there, with which MeshCentral makes no share.
    LimitedInput,
    /// It has Remote View Only there, with which every share would be view-only, which the help
    /// desk does not offer.
    ViewOnly,
    /// It has No Desktop, No Terminal and No Files there.
    EveryView,
}

impl std::fmt::Display for Lacking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the add-on's account ")?;
        match self {
            Lacking::RemoteControlOrGuestSharing => write!(
                f,
                "lacks Remote Control or Guest Sharing ({:#x}) on its own link to the group; \
                 rights through a user group are not read",
                REMOTE_CONTROL | GUEST_SHARING
            ),
            Lacking::LimitedInput => write!(
                f,
                "has Limited Input ({LIMITED_INPUT:#x}) on the group, with which MeshCentral \
                 makes no share"
            ),
            Lacking::ViewOnly => write!(
                f,
                "has Remote View Only ({REMOTE_VIEW_ONLY:#x}) on the group, with which every \
                 share would be view-only"
            ),
            Lacking::EveryView => write!(
                f,
                "has No Desktop, No Terminal and No Files ({:#x}) on the group, so a share would \
                 open nothing",
                NO_DESKTOP | NO_TERMINAL | NO_FILES
            ),
        }
    }
}

/// The views a device share link opens on the devices of a group where the add-on's account has
/// `rights`, as MeshCentral 1.3.2's `createDeviceShareLink` checks them (`meshuser.js`, from
/// `case 'createDeviceShareLink'`): Remote Control and Guest Sharing without Limited Input, or
/// full rights; No Desktop, No Terminal and No Files each take their view away. Device Details is
/// not among them.
pub fn remote_views(rights: u64) -> Result<Vec<View>, Lacking> {
    if rights == 0xFFFF_FFFF {
        return Ok(vec![View::Desktop, View::Terminal, View::Files]);
    }
    if rights & (REMOTE_CONTROL | GUEST_SHARING) != REMOTE_CONTROL | GUEST_SHARING {
        return Err(Lacking::RemoteControlOrGuestSharing);
    }
    if rights & LIMITED_INPUT != 0 {
        return Err(Lacking::LimitedInput);
    }
    if rights & REMOTE_VIEW_ONLY != 0 {
        return Err(Lacking::ViewOnly);
    }
    let views: Vec<View> = [
        (View::Desktop, NO_DESKTOP),
        (View::Terminal, NO_TERMINAL),
        (View::Files, NO_FILES),
    ]
    .into_iter()
    .filter(|(_, no)| rights & no == 0)
    .map(|(view, _)| view)
    .collect();
    if views.is_empty() {
        return Err(Lacking::EveryView);
    }
    Ok(views)
}

/// The views remote access opens on the devices of each device group, by the group's id.
pub type GroupViews = HashMap<String, Vec<View>>;

/// The views remote access opens on the devices of each group in `groups`, by the group's id,
/// from the rights of `account`'s own link to it ([`remote_views`]); and the names of the groups
/// where it opens none, in name order, each with why. A group the account sees through a user
/// group only has no link of its own, and so no remote access.
pub fn remote_access(account: &Account, groups: &[Group]) -> (GroupViews, Vec<(String, Lacking)>) {
    let mut views = HashMap::new();
    let mut lacking = Vec::new();
    for group in groups {
        let rights = account.links.get(&group.id).copied().unwrap_or_default();
        match remote_views(rights) {
            Ok(opened) => {
                views.insert(group.id.clone(), opened);
            }
            Err(why) => lacking.push((group.name.clone(), why)),
        }
    }
    lacking.sort_by(|a, b| a.0.cmp(&b.0));
    (views, lacking)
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
        assert_eq!(excess(&set_up, &groups, Needs::DeviceDetails), []);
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
        assert_eq!(excess(&restricted, &groups, Needs::DeviceDetails), []);
        // Restricting bits beside one that grants still warn, with the rights as they are.
        let granting = account(0x40 | 0x800, &[("mesh//a", DEVICE_DETAILS | 0x200 | 0x8)]);
        assert_eq!(
            excess(&granting, &groups, Needs::DeviceDetails),
            [
                Excess::Server { rights: 0x840 },
                Excess::Group {
                    group: "Offices".into(),
                    rights: 0x0010_0208,
                    needs: Needs::DeviceDetails,
                },
            ]
        );
    }

    #[test]
    fn with_remote_access_remote_control_and_guest_sharing_are_not_too_much() {
        let groups = [group("mesh//a", "Offices"), group("mesh//b", "Lab")];
        let account = account(
            0,
            &[
                ("mesh//a", REMOTE_ACCESS),
                ("mesh//b", REMOTE_ACCESS | 0x40),
            ],
        );
        let found = excess(&account, &groups, Needs::RemoteAccess);
        assert_eq!(
            found,
            [Excess::Group {
                group: "Lab".into(),
                rights: 0x0018_0048,
                needs: Needs::RemoteAccess,
            }]
        );
        assert_eq!(
            found[0].to_string(),
            "the add-on's account has rights 0x180048 on the device group \"Lab\", more than \
             Device Details, Remote Control and Guest Sharing (0x180008), which remote access \
             needs: give it those alone"
        );
        // Without remote access, the same rights are too much on both.
        assert_eq!(excess(&account, &groups, Needs::DeviceDetails).len(), 2);
    }

    #[test]
    fn remote_access_opens_the_views_a_group_s_rights_allow() {
        use hd_addon_sdk::remote_access::View::{Desktop, Files, Terminal};
        assert_eq!(
            remote_views(REMOTE_ACCESS),
            Ok(vec![Desktop, Terminal, Files])
        );
        assert_eq!(
            remote_views(0xFFFF_FFFF),
            Ok(vec![Desktop, Terminal, Files])
        );
        // No Desktop, No Terminal, No Files each take one away; other restrictions none.
        assert_eq!(
            remote_views(REMOTE_ACCESS | 0x1_0000),
            Ok(vec![Terminal, Files])
        );
        assert_eq!(
            remote_views(REMOTE_ACCESS | 0x200 | 0x2000),
            Ok(vec![Desktop, Files])
        );
        assert_eq!(
            remote_views(REMOTE_ACCESS | 0x400),
            Ok(vec![Desktop, Terminal])
        );
        // Device Details is not what a share needs.
        assert_eq!(
            remote_views(0x8 | 0x8_0000),
            Ok(vec![Desktop, Terminal, Files])
        );
        for (rights, lacking) in [
            (DEVICE_DETAILS, Lacking::RemoteControlOrGuestSharing),
            (DEVICE_DETAILS | 0x8, Lacking::RemoteControlOrGuestSharing),
            (
                DEVICE_DETAILS | 0x8_0000,
                Lacking::RemoteControlOrGuestSharing,
            ),
            (REMOTE_ACCESS | 0x1000, Lacking::LimitedInput),
            (REMOTE_ACCESS | 0x100, Lacking::ViewOnly),
            (REMOTE_ACCESS | 0x1_0000 | 0x200 | 0x400, Lacking::EveryView),
        ] {
            assert_eq!(remote_views(rights), Err(lacking), "{rights:#x}");
        }
    }

    #[test]
    fn remote_access_is_offered_on_the_groups_whose_own_link_allows_it() {
        use hd_addon_sdk::remote_access::View::{Desktop, Files, Terminal};
        let groups = [
            group("mesh//a", "Offices"),
            group("mesh//b", "Lab"),
            group("mesh//c", "Archive"),
            group("mesh//d", "Shared"),
        ];
        let account = account(
            0,
            &[
                ("mesh//a", REMOTE_ACCESS),
                ("mesh//b", DEVICE_DETAILS),
                ("mesh//c", REMOTE_ACCESS | 0x200),
                ("node//n1", REMOTE_ACCESS),
            ],
        );
        let (views, lacking) = remote_access(&account, &groups);
        assert_eq!(
            views,
            HashMap::from([
                ("mesh//a".to_owned(), vec![Desktop, Terminal, Files]),
                ("mesh//c".to_owned(), vec![Desktop, Files]),
            ])
        );
        // Shared's link comes through a user group, which the add-on does not see.
        assert_eq!(
            lacking,
            [
                ("Lab".to_owned(), Lacking::RemoteControlOrGuestSharing),
                ("Shared".to_owned(), Lacking::RemoteControlOrGuestSharing),
            ]
        );
        assert_eq!(
            Lacking::RemoteControlOrGuestSharing.to_string(),
            "the add-on's account lacks Remote Control or Guest Sharing (0x80008) on its own link \
             to the group; rights through a user group are not read"
        );
        for (lacking, rights) in [
            (Lacking::LimitedInput, "(0x1000)"),
            (Lacking::ViewOnly, "(0x100)"),
            (Lacking::EveryView, "(0x10600)"),
        ] {
            assert!(lacking.to_string().contains(rights), "{lacking}");
        }
    }

    #[test]
    fn a_full_administrator_is_too_much_though_its_bits_include_the_restricting_ones() {
        assert_eq!(
            excess(&account(0xFFFF_FFFF, &[]), &[], Needs::RemoteAccess),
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
        let found = excess(&too_much, &groups, Needs::DeviceDetails);
        let needs = Needs::DeviceDetails;
        assert_eq!(
            found,
            [
                Excess::Server { rights: 0x800 },
                Excess::Group {
                    group: "Lab".into(),
                    rights: 0x0010_0008,
                    needs,
                },
                Excess::Group {
                    group: "Offices".into(),
                    rights: 0xFFFF_FFFF,
                    needs,
                },
                Excess::Group {
                    group: "mesh//gone".into(),
                    rights: 0x1,
                    needs,
                },
                Excess::Device {
                    device: "node//n1".into(),
                    rights: 0x8,
                    needs,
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
