//! One round of the add-on's work: Zabbix's host groups go to the core as the name list of its
//! system, and the hosts of the groups customers cover become their assets through the SDK's
//! catalog round; what left them is retired, and the hosts of groups two customers cover are
//! reported as conflicts and left as they are. A group a customer has that the add-on's Zabbix
//! user no longer reads is reported as a conflict too, and none of that customer's assets is
//! retired until no external reference has it (ADR 0011).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Context;
use hd_addon_sdk::Client;
use hd_addon_sdk::api::{SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::catalog::{self, Refusal};
use hd_addon_sdk::conflicts::ConflictBetweenCustomers;
use uuid::Uuid;

use crate::conflicts;
use crate::coverage::{Covered, Placement};
use crate::details::Details;
use crate::kinds::Kinds;
use crate::zabbix::{Host, LatestValue, Refused, Zabbix, default_hardware_uuid_items};

/// The add-on's own reference for the asset of a host of a customer: a reference names one asset
/// of one customer for good, so a host that moves to another customer becomes another asset.
pub fn reference(host_id: &str, customer: Uuid) -> String {
    format!("{host_id}@{customer}")
}

/// The host a reference of [`reference`] is of.
pub fn host_of(reference: &str) -> &str {
    reference
        .split_once('@')
        .map_or(reference, |(host, _)| host)
}

/// The add-on's work, between a Zabbix and the core, round after round.
#[derive(Debug)]
pub struct Syncer {
    core: Client,
    zabbix: Zabbix,
    /// The system's name as external references name it.
    system: String,
    kinds: Kinds,
    /// The keys of the items whose latest value is a host's hardware UUID, in order.
    hardware_uuid_items: Vec<String>,
    /// The live details, told the assets of each round for the bulk read of their states.
    details: Option<Arc<Details>>,
}

/// What a round did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Round {
    /// Host groups listed.
    pub names: usize,
    /// Hosts that are assets of a customer, including those linked to an asset the customer had.
    pub hosts: usize,
    pub created: usize,
    pub updated: usize,
    /// Hosts whose asset waits as a link proposal for the agents.
    pub proposed: usize,
    pub retired: usize,
    pub unlinked: usize,
    /// Hosts in conflict.
    pub conflicts: usize,
    /// Host groups customers have that the add-on no longer reads, each a conflict, under which
    /// nothing is retired.
    pub unseen: usize,
    /// Calls the core refused, each logged with its sentence.
    pub refused: usize,
}

impl Syncer {
    /// The add-on's work, reading the hardware UUID from the items the configuration reads by
    /// default.
    pub fn new(core: Client, zabbix: Zabbix, system: impl Into<String>, kinds: Kinds) -> Self {
        Syncer {
            core,
            zabbix,
            system: system.into(),
            kinds,
            hardware_uuid_items: default_hardware_uuid_items(),
            details: None,
        }
    }

    /// Reads the hardware UUID from the items with these keys, tried in order; none reads none.
    pub fn with_hardware_uuid_items(mut self, keys: Vec<String>) -> Self {
        self.hardware_uuid_items = keys;
        self
    }

    /// Tells `details` the assets of each round once it has read Zabbix's hosts, so that the
    /// bulk read of their states asks Zabbix for those hosts ([`Details::set_references`]).
    pub fn with_details(mut self, details: Arc<Details>) -> Self {
        self.details = Some(details);
        self
    }

    /// One round: the name list, the assets of the hosts customers cover, and the conflicts.
    /// Nothing is retired unless both Zabbix and the core answered every read.
    pub async fn run(&self) -> anyhow::Result<Round> {
        let mut round = Round::default();
        let me = self
            .core
            .whoami()
            .await
            .context("asking the core who the add-on is")?;
        // At every round, so that the core has it however long it took to answer.
        if let Err(e) = self.core.give_display_name(crate::DISPLAY_NAME).await {
            tracing::warn!(error = %e, "the core did not take the add-on's display name");
        }
        let Covered {
            coverage,
            customers,
        } = Covered::read(&self.zabbix, &self.core, &self.system).await?;

        let list = coverage.name_list();
        round.names = list.names.len();
        round.unseen = coverage.unseen().len();
        for unseen in coverage.unseen() {
            tracing::warn!(group = %unseen.name, customer = %unseen.customer,
                "a host group the customer has as an external reference is no longer visible to \
                 the add-on's Zabbix user, deleted or out of its permissions: none of the \
                 customer's assets is retired until the group is visible again or its external \
                 reference is removed");
        }
        if let Err(e) = self.core.replace_names(&list).await {
            // The references picked from the latest list the core took still count.
            tracing::error!(error = %e, "the core did not take the name list");
            round.refused += 1;
        }

        let mut hosts = self.zabbix.hosts(&coverage.imported_groups()).await?;
        if templates_unread(&self.kinds, &hosts) {
            tracing::warn!(
                hosts = hosts.len(),
                "assets.kinds has mappings by template, but none of the hosts shows a template, so \
                 they match nothing: either the add-on's Zabbix user group cannot read the \
                 template groups, and needs Read on them (Template permissions, \"Templates\" \
                 with its subgroups), or the hosts have no template, and the mappings by template \
                 can go"
            );
        }
        if self.kinds.reads_os() {
            self.zabbix
                .read_operating_systems(&mut hosts)
                .await
                .map_err(operating_systems_unread)?;
        }
        let mut wanted: Vec<(Uuid, &Host)> = Vec::new();
        let mut found: Vec<ConflictBetweenCustomers> = Vec::new();
        // A host in conflict is still covered: its asset, if it has one, is left as it is,
        // holder and all, until the host is in the groups of one customer again.
        let mut in_conflict: HashSet<&str> = HashSet::new();
        for host in &hosts {
            match coverage.place(host.group_ids.iter().map(String::as_str)) {
                Placement::Customer(customer) => wanted.push((customer, host)),
                Placement::Conflict(groups) => {
                    in_conflict.insert(&host.id);
                    found.push(ConflictBetweenCustomers {
                        thing: host.name.clone(),
                        names: groups,
                    });
                }
                Placement::Uncovered | Placement::Offboarded => {}
            }
        }
        // The assets whose states the bulk read gives: those of hosts in conflict, of whichever
        // customer, are left out, since the add-on cannot tell their references.
        if let Some(details) = &self.details {
            details.set_references(
                wanted
                    .iter()
                    .map(|(customer, host)| reference(&host.id, *customer)),
            );
        }

        // Read before anything is supplied: an asset supplied without its hardware UUID loses
        // the one it had.
        let host_ids: Vec<String> = wanted.iter().map(|(_, host)| host.id.clone()).collect();
        let mut hardware_uuids = self
            .zabbix
            .hardware_uuids(&host_ids, &self.hardware_uuid_items)
            .await
            .map_err(hardware_uuids_unread)?;
        let mut before = self
            .supplied_before(&me.name, &wanted, |host| {
                hardware_uuids.get(&host.id) == Some(&LatestValue::NoValue)
                    || self.kinds.waits_for_os(&host.traits)
            })
            .await?;
        let assets: Vec<SuppliedAsset> = wanted
            .iter()
            .map(|(customer, host)| {
                let reference = reference(&host.id, *customer);
                let before = before.remove(&reference);
                // As Zabbix has it: the core keeps it canonical, and stores a placeholder or a
                // value that is no UUID as none.
                let hardware_uuid = hardware_uuid_to_supply(
                    hardware_uuids.remove(&host.id),
                    before.as_ref().and_then(|b| b.hardware_uuid.clone()),
                );
                let kind = self
                    .kinds
                    .kind_of(&host.traits, before.as_ref().map(|b| b.kind.as_str()));
                SuppliedAsset {
                    reference,
                    customer_id: *customer,
                    details: SuppliedDetails {
                        kind: kind.to_owned(),
                        name: host.name.clone(),
                        serial_number: host.serial_number.clone(),
                        hardware_uuid,
                        site: None,
                    },
                }
            })
            .collect();
        round.hosts = assets.len();
        found.sort_by(|a, b| a.thing.cmp(&b.thing));
        round.conflicts = found.len();
        let catalog = catalog::Round {
            addon: &me.name,
            customers: &customers,
            assets,
            // The asset of a host in conflict, of whichever customer.
            in_conflict: &|reference| in_conflict.contains(host_of(reference)),
            unseen: coverage.unseen(),
            terms: &conflicts::TERMS,
            conflicts: conflicts::report(&found, &customers),
        };
        let summary = catalog.run(&self.core).await?;
        log(&summary.refused, &catalog.assets);
        // The round's counts, flat beside the add-on's own, as its log and tests read them.
        let catalog::Summary {
            created,
            updated,
            proposed,
            retired,
            unlinked,
            refused,
        } = summary;
        Ok(Round {
            created,
            updated,
            proposed,
            retired,
            unlinked,
            refused: round.refused + refused.len(),
            ..round
        })
    }

    /// What the add-on `addon` supplied before, by reference, of the assets of the hosts of
    /// `wanted` that keep it, for whom `keeps` holds: those whose items of the hardware UUID have
    /// no value ([`hardware_uuid_to_supply`]), and those whose operating system has none
    /// ([`Kinds::kind_of`]). Read from the assets of their customers alone, and only when there
    /// are such hosts.
    async fn supplied_before(
        &self,
        addon: &str,
        wanted: &[(Uuid, &Host)],
        keeps: impl Fn(&Host) -> bool,
    ) -> anyhow::Result<HashMap<String, Before>> {
        let customers: HashSet<Uuid> = wanted
            .iter()
            .filter(|(_, host)| keeps(host))
            .map(|(customer, _)| *customer)
            .collect();
        let mut before = HashMap::new();
        for customer in customers {
            let assets = self.core.customer_assets(customer).await.with_context(|| {
                format!(
                    "reading what the add-on supplied before of the assets of customer {customer}"
                )
            })?;
            before.extend(
                assets
                    .into_iter()
                    .filter(|a| a.source_addon.as_deref() == Some(addon))
                    .filter_map(|a| {
                        Some((
                            a.reference?,
                            Before {
                                kind: a.kind,
                                hardware_uuid: a.hardware_uuid,
                            },
                        ))
                    }),
            );
        }
        Ok(before)
    }
}

/// What the add-on supplied before of an asset, which its host keeps while Zabbix holds no value
/// of it.
struct Before {
    kind: String,
    hardware_uuid: Option<String>,
}

/// Whether the mappings by template cannot match because the add-on's Zabbix user reads no
/// template: there are such mappings and hosts, and none of the hosts has a template. Zabbix
/// shows a host's templates only to a user whose groups may read their template groups, and
/// answers as if there were none otherwise.
fn templates_unread(kinds: &Kinds, hosts: &[Host]) -> bool {
    kinds.reads_templates()
        && !hosts.is_empty()
        && hosts.iter().all(|host| host.traits.templates.is_empty())
}

/// The error of a round whose read of the hosts' operating systems failed: when Zabbix refused
/// it, it says what to do, since a role that does not allow `item.get` refuses it at every round.
fn operating_systems_unread(error: anyhow::Error) -> anyhow::Error {
    if error.downcast_ref::<Refused>().is_some() {
        error.context(
            "reading the operating systems the hosts report with item.get, which the role of the \
             add-on's Zabbix user must allow for the mappings of assets.kinds by os_contains",
        )
    } else {
        error.context("reading the operating systems the hosts report")
    }
}

/// The hardware UUID to supply for a host whose items of the hardware UUID hold `items` (`None`
/// for a host with none of them): the value they hold; else, when they hold none, as when it is
/// older than Zabbix's *Max history display period* or the computer has been switched off for
/// longer, the one the host was supplied with before, if any, so that the asset does not lose it
/// meanwhile; else none.
fn hardware_uuid_to_supply(
    items: Option<LatestValue>,
    supplied_before: Option<String>,
) -> Option<String> {
    match items {
        Some(LatestValue::Value(value)) => Some(value),
        Some(LatestValue::NoValue) => supplied_before,
        None => None,
    }
}

/// The error of a round whose read of the hardware UUIDs failed: when Zabbix refused it, it says
/// what to do, since a role that does not allow `item.get` refuses it at every round.
fn hardware_uuids_unread(error: anyhow::Error) -> anyhow::Error {
    if error.downcast_ref::<Refused>().is_some() {
        error.context(
            "reading the hosts' hardware UUIDs with item.get, which the role of the add-on's \
             Zabbix user must allow; assets.hardware_uuid_items = [] reads none",
        )
    } else {
        error.context("reading the hosts' hardware UUIDs")
    }
}

/// Logs each call of the catalog round that the core refused, with its sentence.
fn log(refused: &[Refusal], assets: &[SuppliedAsset]) {
    for refusal in refused {
        match refusal {
            Refusal::Supply { reference, error } => {
                let host = assets
                    .iter()
                    .find(|a| &a.reference == reference)
                    .map_or("", |a| a.details.name.as_str());
                tracing::warn!(host = %host, reference, error = %error,
                    "the core did not take the host's asset");
            }
            Refusal::Retire { reference, error } => {
                tracing::warn!(reference, error = %error, "the core did not retire the asset");
            }
            Refusal::Unlink { reference, error } => {
                tracing::warn!(reference, error = %error, "the core did not unlink the add-on");
            }
            Refusal::Conflicts { error } => {
                tracing::error!(error = %error, "the core did not take the list of conflicts");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_host_whose_items_hold_no_value_keeps_the_hardware_uuid_supplied_before() {
        let before = || Some("9b2e4f71-3c8d-4a06-b5e2-7d1f0a6c4e93".to_owned());
        let read = LatestValue::Value("E7C41B09-8D26-4F3A-9B5E-0A2C6D8F1374".into());
        // A value: it, whatever was supplied before.
        assert_eq!(
            hardware_uuid_to_supply(Some(read.clone()), before()).as_deref(),
            Some("E7C41B09-8D26-4F3A-9B5E-0A2C6D8F1374")
        );
        assert_eq!(
            hardware_uuid_to_supply(Some(read), None).as_deref(),
            Some("E7C41B09-8D26-4F3A-9B5E-0A2C6D8F1374")
        );
        // The items, without a value: the one supplied before, if any.
        assert_eq!(
            hardware_uuid_to_supply(Some(LatestValue::NoValue), before()),
            before()
        );
        assert_eq!(
            hardware_uuid_to_supply(Some(LatestValue::NoValue), None),
            None
        );
        // None of the items, or none to read: none, as the host no longer says it has one.
        assert_eq!(hardware_uuid_to_supply(None, before()), None);
    }

    /// A user group without Read on the template groups reads every host as if it had no
    /// template.
    #[test]
    fn mappings_by_template_go_unread_when_no_host_has_a_template() {
        use crate::kinds::{KindMapping, Match};
        let mapping = |matches: Match| KindMapping {
            matches,
            kind: "Server".into(),
        };
        let by_template = Kinds {
            mappings: vec![
                mapping(Match::Os("Server".into())),
                mapping(Match::Template("Windows by Zabbix agent".into())),
            ],
            default: "Desktop".into(),
        };
        let by_os = Kinds {
            mappings: vec![mapping(Match::Os("Server".into()))],
            default: "Desktop".into(),
        };
        let host = |templates: &[&str]| Host {
            id: "10683".into(),
            name: "OAK-FS01".into(),
            group_ids: vec![],
            traits: crate::kinds::HostTraits {
                templates: templates.iter().map(|t| (*t).to_owned()).collect(),
                ..Default::default()
            },
            serial_number: None,
            inventory_os: None,
        };
        let bare = [host(&[]), host(&[])];
        assert!(templates_unread(&by_template, &bare));
        // One host with a template is enough to tell they are read; without mappings by
        // template, or without hosts, nothing is missing.
        assert!(!templates_unread(
            &by_template,
            &[host(&[]), host(&["Windows by Zabbix agent"])]
        ));
        assert!(!templates_unread(&by_os, &bare));
        assert!(!templates_unread(&by_template, &[]));
    }

    #[tokio::test]
    async fn a_refused_read_of_the_operating_systems_says_to_allow_item_get_for_os_contains() {
        let (refusing, _) = crate::zabbix::stub(|_, _| None).await;
        let host = Host {
            id: "10683".into(),
            name: "OAK-FS01".into(),
            group_ids: vec![],
            traits: crate::kinds::HostTraits::default(),
            serial_number: None,
            inventory_os: None,
        };
        let refused = refusing
            .read_operating_systems(&mut [host.clone()])
            .await
            .unwrap_err();
        assert_eq!(
            format!("{:#}", operating_systems_unread(refused)),
            "reading the operating systems the hosts report with item.get, which the role of the \
             add-on's Zabbix user must allow for the mappings of assets.kinds by os_contains: \
             Zabbix refused item.get: Application error. No permissions to call \"item.get\". \
             (-32500)"
        );
        let (unreadable, _) = crate::zabbix::stub(|_, _| Some(json!({"not": "items"}))).await;
        let failed = unreadable
            .read_operating_systems(&mut [host])
            .await
            .unwrap_err();
        let said = format!("{:#}", operating_systems_unread(failed));
        assert!(
            said.starts_with("reading the operating systems the hosts report: ")
                && !said.contains("role"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn a_refused_read_of_the_hardware_uuids_says_to_allow_item_get_and_another_failure_not() {
        let hosts = ["10683".to_owned()];
        let keys = ["system.hw.uuid".to_owned()];
        let (refusing, _) = crate::zabbix::stub(|_, _| None).await;
        let refused = refusing.hardware_uuids(&hosts, &keys).await.unwrap_err();
        assert_eq!(
            format!("{:#}", hardware_uuids_unread(refused)),
            "reading the hosts' hardware UUIDs with item.get, which the role of the add-on's \
             Zabbix user must allow; assets.hardware_uuid_items = [] reads none: Zabbix refused \
             item.get: Application error. No permissions to call \"item.get\". (-32500)"
        );

        // A Zabbix that does not answer, or answers what is no list of items.
        let unreachable = Zabbix::new(
            "http://127.0.0.1:9",
            "a-token",
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        let (unreadable, _) = crate::zabbix::stub(|_, _| Some(json!({"not": "items"}))).await;
        for zabbix in [unreachable, unreadable] {
            let failed = zabbix.hardware_uuids(&hosts, &keys).await.unwrap_err();
            let said = format!("{:#}", hardware_uuids_unread(failed));
            assert!(
                said.starts_with("reading the hosts' hardware UUIDs: ") && !said.contains("role"),
                "{said}"
            );
        }
    }
}
