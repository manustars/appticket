//! One round of the add-on's work: Zabbix's host groups go to the core as the name list of its
//! system, and the hosts of the groups customers cover become their assets through the SDK's
//! catalog round; what left them is retired, and the hosts of groups two customers cover are
//! reported as conflicts and left as they are. A group a customer has that the add-on's Zabbix
//! user no longer reads is reported as a conflict too, and none of that customer's assets is
//! retired until no external reference has it (ADR 0011).

use std::collections::HashSet;

use anyhow::Context;
use hd_addon_sdk::Client;
use hd_addon_sdk::api::{SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::catalog::{self, Refusal};
use hd_addon_sdk::conflicts::ConflictBetweenCustomers;
use uuid::Uuid;

use crate::conflicts;
use crate::coverage::{Covered, Placement};
use crate::kinds::Kinds;
use crate::zabbix::{Host, WMI_HARDWARE_UUID_ITEM, Zabbix};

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
    /// The add-on's work, reading the hardware UUID from the item of
    /// [`WMI_HARDWARE_UUID_ITEM`], as the configuration does by default.
    pub fn new(core: Client, zabbix: Zabbix, system: impl Into<String>, kinds: Kinds) -> Self {
        Syncer {
            core,
            zabbix,
            system: system.into(),
            kinds,
            hardware_uuid_items: vec![WMI_HARDWARE_UUID_ITEM.to_owned()],
        }
    }

    /// Reads the hardware UUID from the items with these keys, tried in order; none reads none.
    pub fn with_hardware_uuid_items(mut self, keys: Vec<String>) -> Self {
        self.hardware_uuid_items = keys;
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

        let hosts = self.zabbix.hosts(&coverage.imported_groups()).await?;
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

        // Read before anything is supplied: an asset supplied without its hardware UUID loses
        // the one it had.
        let host_ids: Vec<String> = wanted.iter().map(|(_, host)| host.id.clone()).collect();
        let mut hardware_uuids = self
            .zabbix
            .hardware_uuids(&host_ids, &self.hardware_uuid_items)
            .await
            .context(
                "reading the hosts' hardware UUIDs with item.get, which the role of the add-on's \
                 Zabbix user must allow; assets.hardware_uuid_items = [] reads none",
            )?;
        let assets: Vec<SuppliedAsset> = wanted
            .iter()
            .map(|(customer, host)| SuppliedAsset {
                reference: reference(&host.id, *customer),
                customer_id: *customer,
                details: SuppliedDetails {
                    kind: self.kinds.kind_of(&host.traits).to_owned(),
                    name: host.name.clone(),
                    serial_number: host.serial_number.clone(),
                    // As Zabbix has it: the core keeps it canonical, and stores a placeholder or
                    // a value that is no UUID as none.
                    hardware_uuid: hardware_uuids.remove(&host.id),
                    site: None,
                },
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
