//! MeshCentral's device groups as the names of the add-on's system: all at the top, since
//! MeshCentral does not nest them, each name once ignoring case. MeshCentral lets two groups have
//! the same name; the add-on lists that name once and cannot tell which group a customer's
//! external reference means, so it imports the devices of neither and reports them as conflicts.

use std::collections::BTreeMap;

use hd_addon_sdk::api::{Customer, ExternalReference};
use hd_addon_sdk::coverage::{Coverage, Nesting};

use crate::meshcentral::Group;

/// How MeshCentral nests its device groups: it does not.
pub const NESTING: Nesting = Nesting::Flat;

/// The device groups the add-on's account sees.
#[derive(Debug, Clone)]
pub struct DeviceGroups {
    /// The groups whose name can be listed, their names trimmed, in name order.
    groups: Vec<Group>,
}

/// Device groups that share a name, ignoring case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedName {
    /// The groups, two or more, in name order.
    pub groups: Vec<Group>,
}

/// The longest name the core takes in a name list, in characters, once trimmed.
const MAX_NAME: usize = 255;

impl DeviceGroups {
    /// The groups, their names trimmed. A group whose name the core would refuse in the name
    /// list, blank, with a control character or too long, is left out with a warning, since it
    /// would refuse the whole list.
    pub fn new(groups: Vec<Group>) -> DeviceGroups {
        let mut kept: Vec<Group> = groups
            .into_iter()
            .filter_map(|group| {
                let name = group.name.trim();
                if name.is_empty()
                    || name.chars().any(char::is_control)
                    || name.chars().count() > MAX_NAME
                {
                    tracing::warn!(group = %group.id, name = ?group.name,
                        "the device group's name cannot be listed: blank, with a control \
                         character or longer than {MAX_NAME} characters; rename it");
                    return None;
                }
                Some(Group {
                    name: name.to_owned(),
                    id: group.id,
                })
            })
            .collect();
        kept.sort_by_cached_key(|g| (g.name.to_lowercase(), g.name.clone(), g.id.clone()));
        DeviceGroups { groups: kept }
    }

    /// How many groups there are whose name can be listed.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The groups, their names trimmed, in name order.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// The groups' names, as the name list spells them: trimmed, each as its group has it.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(|g| g.name.as_str())
    }

    /// The groups that share their name with another, ignoring case, by name.
    pub fn shared_names(&self) -> Vec<SharedName> {
        let mut by_name: BTreeMap<String, Vec<Group>> = BTreeMap::new();
        for group in &self.groups {
            by_name
                .entry(group.name.to_lowercase())
                .or_default()
                .push(group.clone());
        }
        by_name
            .into_values()
            .filter(|groups| groups.len() > 1)
            .map(|groups| SharedName { groups })
            .collect()
    }

    /// The groups' names with who covers each, by the external references in `system` of the
    /// active `customers` and of the offboarded customers, `offboarded`: its `name_list` lists
    /// every name once ignoring case, at the top.
    pub fn coverage(
        &self,
        system: &str,
        customers: &[Customer],
        offboarded: &[ExternalReference],
    ) -> Coverage {
        Coverage::new(system, self.names(), NESTING, customers, offboarded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_addon_sdk::names::SystemName;

    fn group(id: &str, name: &str) -> Group {
        Group {
            id: format!("mesh//{id}"),
            name: name.to_owned(),
        }
    }

    #[test]
    fn the_name_list_has_every_group_once_ignoring_case_at_the_top() {
        let groups = DeviceGroups::new(vec![
            group("c", "Harbor Lane"),
            group("a", "brightfield offices"),
            group("b", "Brightfield offices"),
            group("d", " Lab "),
        ]);
        assert_eq!(
            groups.coverage("MeshCentral", &[], &[]).name_list().names,
            [
                SystemName::top("Brightfield offices"),
                SystemName::top("Harbor Lane"),
                SystemName::top("Lab"),
            ]
        );
    }

    #[test]
    fn groups_whose_names_differ_only_in_case_or_spaces_share_their_name() {
        let groups = DeviceGroups::new(vec![
            group("1", "Lab"),
            group("2", "Brightfield offices"),
            group("3", "brightfield offices"),
            group("4", "Harbor Lane"),
            group("5", "BRIGHTFIELD OFFICES "),
            group("6", "Lab"),
        ]);
        assert_eq!(
            groups.shared_names(),
            [
                SharedName {
                    groups: vec![
                        group("5", "BRIGHTFIELD OFFICES"),
                        group("2", "Brightfield offices"),
                        group("3", "brightfield offices"),
                    ]
                },
                SharedName {
                    groups: vec![group("1", "Lab"), group("6", "Lab")]
                },
            ]
        );
        assert_eq!(
            DeviceGroups::new(vec![group("1", "Lab")]).shared_names(),
            []
        );
    }

    #[test]
    fn a_name_the_core_would_refuse_is_left_out_of_the_list() {
        let groups = DeviceGroups::new(vec![
            group("1", "   "),
            group("2", "Night\u{7}shift"),
            group("3", &"x".repeat(256)),
            group("4", "Lab"),
        ]);
        assert_eq!(groups.names().collect::<Vec<_>>(), ["Lab"]);
    }
}
