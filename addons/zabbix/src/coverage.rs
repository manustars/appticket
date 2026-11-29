//! Which customer each host group and each host is of, from the external references customers
//! have in the add-on's system, as the SDK's coverage finds it (docs/domain-rules.md, "Add-ons"):
//! Zabbix nests host groups by name (`Parent/Child`), and a group may exist without its parent: it
//! is nested in the nearest one that exists. The add-on knows a host's groups by id.

use std::collections::HashMap;

use hd_addon_sdk::api::{Customer, ExternalReference};
use hd_addon_sdk::coverage::{self, Nesting};
use hd_addon_sdk::names::SystemNames;

pub use hd_addon_sdk::coverage::{Cover, CoveredName, Placement, UnseenName};

/// A host group of Zabbix, by id and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostGroup {
    pub id: String,
    pub name: String,
}

/// How Zabbix nests its host groups.
pub const NESTING: Nesting = Nesting::BySeparator('/');

/// Why a host placed so is not imported, as a sentence goes on after "not imported, since"; none
/// for a customer's.
pub fn why_not_imported(placement: &Placement) -> Option<&'static str> {
    match placement {
        Placement::Customer(_) => None,
        Placement::Uncovered => Some("no customer covers its groups"),
        Placement::Offboarded => Some("an offboarded customer covers its groups"),
        Placement::Conflict(_) => Some("two customers or more cover its groups"),
    }
}

/// The coverage of Zabbix's host groups with the active customers, as a round, `check` and an
/// alert read them: Zabbix's host groups, and the customers and the offboarded customers'
/// external references from the core.
#[derive(Debug)]
pub struct Covered {
    pub coverage: Coverage,
    pub customers: Vec<Customer>,
}

impl Covered {
    /// Reads them, with the external references in `system`.
    pub async fn read(
        zabbix: &crate::zabbix::Zabbix,
        core: &hd_addon_sdk::Client,
        system: &str,
    ) -> anyhow::Result<Covered> {
        use anyhow::Context;
        let groups = zabbix.host_groups().await?;
        let customers = core
            .customers()
            .await
            .context("reading the customers from the core")?;
        let offboarded = core
            .offboarded_references()
            .await
            .context("reading the offboarded customers' external references from the core")?;
        Ok(Covered {
            coverage: Coverage::new(system, &groups, &customers, &offboarded),
            customers,
        })
    }

    /// The active customer whose asset a host in the groups with these ids is; otherwise why
    /// it is not imported, as a sentence goes on after "not imported, since".
    pub fn customer_of<'a>(
        &self,
        group_ids: impl IntoIterator<Item = &'a str>,
    ) -> Result<&Customer, &'static str> {
        match self.coverage.place(group_ids) {
            Placement::Customer(id) => self
                .customers
                .iter()
                .find(|c| c.id == id)
                .ok_or("the customer covering its groups is not among those the core lists"),
            placement => Err(why_not_imported(&placement).unwrap_or_default()),
        }
    }
}

/// The host groups of Zabbix with the customer covering each.
#[derive(Debug)]
pub struct Coverage {
    /// Who covers each name.
    names: coverage::Coverage,
    /// Each group's name, by the group's id.
    groups: HashMap<String, String>,
}

impl Coverage {
    /// The coverage of `groups` by the external references in `system` (compared ignoring case)
    /// of the active `customers` and of the offboarded customers, `offboarded`.
    pub fn new(
        system: &str,
        groups: &[HostGroup],
        customers: &[Customer],
        offboarded: &[ExternalReference],
    ) -> Coverage {
        Coverage {
            names: coverage::Coverage::new(
                system,
                groups.iter().map(|g| g.name.as_str()),
                NESTING,
                customers,
                offboarded,
            ),
            groups: groups
                .iter()
                .map(|g| (g.id.clone(), g.name.clone()))
                .collect(),
        }
    }

    /// The name list of the add-on's system: every host group once ignoring case, nested in the
    /// nearest group its name is nested in by `/`, or at the top.
    pub fn name_list(&self) -> SystemNames {
        self.names.name_list()
    }

    /// The host groups that customers have as external references and that the add-on's Zabbix
    /// user no longer reads, because they were deleted or it lost access to them, with their
    /// customers, in name order: nothing of those customers is retired meanwhile (ADR 0011).
    pub fn unseen(&self) -> &[UnseenName] {
        self.names.unseen()
    }

    /// Who covers the group with this id; none when no external reference covers it or the group
    /// is unknown.
    pub fn of_group(&self, id: &str) -> Option<Cover> {
        self.names.of(self.groups.get(id)?)
    }

    /// The ids of the groups an active customer covers, whose hosts the add-on reads, in order.
    pub fn imported_groups(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .groups
            .keys()
            .filter(|id| matches!(self.of_group(id), Some(Cover::Customer(_))))
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// Where a host in the groups with these ids goes; groups the add-on did not read are left
    /// out.
    pub fn place<'a>(&self, group_ids: impl IntoIterator<Item = &'a str>) -> Placement {
        self.names
            .place(group_ids.into_iter().filter_map(|id| self.groups.get(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_addon_sdk::names::SystemName;
    use uuid::Uuid;

    const BRIGHTFIELD: Uuid = Uuid::from_u128(0x0e7b_6a52_5d0f_4d5e_8a8e_3f2b_1c0d_9e8f);
    const HARBOR: Uuid = Uuid::from_u128(0x1f8c_7b63_6e10_4e6f_9b9f_4a3c_2d1e_0f90);

    fn groups(names: &[&str]) -> Vec<HostGroup> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| HostGroup {
                id: (100 + i).to_string(),
                name: (*name).to_owned(),
            })
            .collect()
    }

    fn customer(id: Uuid, name: &str, references: &[(&str, &str)]) -> Customer {
        Customer {
            id,
            name: name.to_owned(),
            is_help_desk: false,
            domains: vec![],
            external_references: references
                .iter()
                .map(|(system, name)| ExternalReference {
                    system: (*system).to_owned(),
                    name: (*name).to_owned(),
                })
                .collect(),
        }
    }

    fn reference(system: &str, name: &str) -> ExternalReference {
        ExternalReference {
            system: system.to_owned(),
            name: name.to_owned(),
        }
    }

    /// The id of the group with this name.
    fn id(groups: &[HostGroup], name: &str) -> String {
        groups.iter().find(|g| g.name == name).unwrap().id.clone()
    }

    #[test]
    fn groups_are_listed_nested_in_the_nearest_group_that_exists() {
        let groups = groups(&[
            "Brightfield/Offices/Floor 2",
            "Brightfield",
            "Harbor Lane/Docks/Crane",
            "Harbor Lane",
            "Zabbix servers",
            // Zabbix keeps case: the core takes a name once ignoring it.
            "zabbix servers",
        ]);
        let coverage = Coverage::new("Zabbix", &groups, &[], &[]);
        assert_eq!(
            coverage.name_list(),
            SystemNames {
                system: "Zabbix".into(),
                names: vec![
                    SystemName::top("Brightfield"),
                    // Brightfield/Offices does not exist: Floor 2 is nested in Brightfield.
                    SystemName::nested_in("Brightfield/Offices/Floor 2", "Brightfield"),
                    SystemName::top("Harbor Lane"),
                    SystemName::nested_in("Harbor Lane/Docks/Crane", "Harbor Lane"),
                    SystemName::top("Zabbix servers"),
                ],
            }
        );
    }

    /// The cases of the core's own coverage of a name list (core/src/name_lists.rs), so that the
    /// add-on imports what the add-on's state shows as covered.
    #[test]
    fn a_group_is_covered_by_its_own_reference_or_the_nearest_one_above() {
        let groups = groups(&[
            "Brightfield",
            "Brightfield/Offices",
            "Brightfield/Offices/Floor 2",
            "Brightfield/Docks",
            "Brightfield/Docks/Crane",
            "Brightfield/Archive",
            "Brightfield/Archive/Rack",
            "Unclaimed",
            "Unclaimed/Lab",
            "Unclaimed/Annex",
            "Elsewhere",
        ]);
        let customers = [
            customer(
                BRIGHTFIELD,
                "Brightfield",
                &[
                    // Systems and names compared ignoring case.
                    ("zabbix", "brightfield"),
                    // A subgroup of Brightfield's the same customer has too.
                    ("Zabbix", "Brightfield/Offices"),
                    // A subgroup of a name no customer has.
                    ("Zabbix", "Unclaimed/Lab"),
                    // A name of another system.
                    ("Ledger", "Elsewhere"),
                ],
            ),
            // A subgroup of Brightfield's another customer has.
            customer(HARBOR, "Harbor Lane", &[("Zabbix", "Brightfield/Docks")]),
        ];
        // A subgroup of Brightfield's a customer since offboarded has.
        let offboarded = [reference("Zabbix", "Brightfield/Archive")];
        let coverage = Coverage::new("Zabbix", &groups, &customers, &offboarded);

        let covering: Vec<(&str, Option<Cover>)> = groups
            .iter()
            .map(|g| (g.name.as_str(), coverage.of_group(&g.id)))
            .collect();
        let brightfield = Some(Cover::Customer(BRIGHTFIELD));
        let harbor = Some(Cover::Customer(HARBOR));
        assert_eq!(
            covering,
            [
                ("Brightfield", brightfield.clone()),
                ("Brightfield/Offices", brightfield.clone()),
                ("Brightfield/Offices/Floor 2", brightfield.clone()),
                ("Brightfield/Docks", harbor.clone()),
                ("Brightfield/Docks/Crane", harbor),
                ("Brightfield/Archive", Some(Cover::Offboarded)),
                ("Brightfield/Archive/Rack", Some(Cover::Offboarded)),
                ("Unclaimed", None),
                ("Unclaimed/Lab", brightfield),
                ("Unclaimed/Annex", None),
                ("Elsewhere", None),
            ]
        );
        let mut imported = coverage.imported_groups();
        imported.sort();
        let mut expected: Vec<String> = [
            "Brightfield",
            "Brightfield/Offices",
            "Brightfield/Offices/Floor 2",
            "Brightfield/Docks",
            "Brightfield/Docks/Crane",
            "Unclaimed/Lab",
        ]
        .iter()
        .map(|name| id(&groups, name))
        .collect();
        expected.sort();
        assert_eq!(imported, expected);
    }

    #[test]
    fn a_host_goes_to_the_one_customer_its_groups_are_covered_by() {
        let groups = groups(&[
            "Brightfield",
            "Brightfield/Offices",
            "Brightfield/Archive",
            "Harbor Lane",
            "Linux servers",
        ]);
        let customers = [
            customer(BRIGHTFIELD, "Brightfield", &[("Zabbix", "Brightfield")]),
            customer(HARBOR, "Harbor Lane", &[("Zabbix", "Harbor Lane")]),
        ];
        let offboarded = [reference("Zabbix", "Brightfield/Archive")];
        let coverage = Coverage::new("Zabbix", &groups, &customers, &offboarded);
        let place = |names: &[&str]| {
            let ids: Vec<String> = names.iter().map(|n| id(&groups, n)).collect();
            coverage.place(ids.iter().map(String::as_str))
        };

        // Two groups of one customer, and a group no customer has beside one it has.
        assert_eq!(
            place(&["Brightfield", "Brightfield/Offices"]),
            Placement::Customer(BRIGHTFIELD)
        );
        assert_eq!(
            place(&["Linux servers", "Harbor Lane"]),
            Placement::Customer(HARBOR)
        );
        assert_eq!(place(&["Linux servers"]), Placement::Uncovered);
        assert_eq!(place(&[]), Placement::Uncovered);
        assert_eq!(place(&["Brightfield/Archive"]), Placement::Offboarded);
        // Two customers, or a customer and an offboarded one.
        assert_eq!(
            place(&["Linux servers", "Harbor Lane", "Brightfield/Offices"]),
            Placement::Conflict(vec![
                CoveredName::new("Brightfield/Offices", Cover::Customer(BRIGHTFIELD)),
                CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
            ])
        );
        assert_eq!(
            place(&["Brightfield/Archive", "Brightfield"]),
            Placement::Conflict(vec![
                CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
                CoveredName::new("Brightfield/Archive", Cover::Offboarded),
            ])
        );
        // A group the add-on did not read, such as one created meanwhile.
        assert_eq!(
            coverage.place(["999", &id(&groups, "Harbor Lane")]),
            Placement::Customer(HARBOR)
        );
    }

    #[test]
    fn a_group_a_customer_has_that_the_addon_does_not_read_is_unseen() {
        let groups = groups(&["Brightfield", "Harbor Lane"]);
        let customers = [
            customer(
                BRIGHTFIELD,
                "Brightfield",
                &[("Zabbix", "Brightfield"), ("Zabbix", "Brightfield/Offices")],
            ),
            customer(HARBOR, "Harbor Lane", &[("Zabbix", "harbor lane")]),
        ];
        let coverage = Coverage::new("Zabbix", &groups, &customers, &[]);
        assert_eq!(
            coverage.unseen(),
            [UnseenName::new("Brightfield/Offices", BRIGHTFIELD)]
        );
    }

    #[test]
    fn a_group_spelled_twice_ignoring_case_is_covered_as_the_one_listed() {
        let groups = groups(&["Brightfield", "BRIGHTFIELD/Offices", "brightfield"]);
        let customers = [customer(
            BRIGHTFIELD,
            "Brightfield",
            &[("Zabbix", "Brightfield")],
        )];
        let coverage = Coverage::new("Zabbix", &groups, &customers, &[]);
        for group in &groups {
            assert_eq!(
                coverage.of_group(&group.id),
                Some(Cover::Customer(BRIGHTFIELD)),
                "{}",
                group.name
            );
        }
        assert_eq!(
            coverage.name_list().names,
            [
                SystemName::top("Brightfield"),
                SystemName::nested_in("BRIGHTFIELD/Offices", "Brightfield"),
            ]
        );
    }
}
