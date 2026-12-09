//! One round of the add-on's work: MeshCentral's device groups go to the core as the name list of
//! its system, and the devices of the groups customers cover become their assets through the
//! SDK's catalog round, each of the kind the rules give and with the serial number and hardware
//! UUID of its system info; what left them is retired. A device with an agent whose system info
//! has not come yet is left out of the round, and its asset as it is, for up to 30 minutes from
//! its first connection (`crate::serials`). The devices of groups that share a name, ignoring
//! case, are reported as conflicts and left as they are. A group a customer has that the add-on's
//! account no longer sees is reported as a conflict too, and none of that customer's assets is
//! retired until no external reference has it (ADR 0011).
//! Nothing is sent unless MeshCentral answered every read, so that a failure retires nothing and
//! never empties the lists.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Context;
use hd_addon_sdk::Client;
use hd_addon_sdk::api::{Customer, SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::catalog::{self, Refusal};
use hd_addon_sdk::coverage::{Coverage, Placement};
use serde_json::Value;
use uuid::Uuid;

use crate::conflicts::{self, InSharedName};
use crate::details::Cache;
use crate::groups::DeviceGroups;
use crate::kinds::{DeviceTraits, Kinds};
use crate::meshcentral::{Device, MeshCentral, Session};
use crate::rights::{self, Excess, GroupViews, Lacking, Needs};
use crate::serials::{self, IgnoredSerials};

/// The add-on's own reference for the asset of a device of a customer, `<node id>@<customer id>`:
/// a reference names one asset of one customer for good, so a device that moves to another
/// customer's group becomes another asset.
pub fn reference(node: &str, customer: Uuid) -> String {
    format!("{node}@{customer}")
}

/// The device a reference of [`reference`] is of. A node id holds `@` itself, for the `+` of its
/// base64, and a customer's id none.
pub fn node_of(reference: &str) -> &str {
    reference
        .rsplit_once('@')
        .map_or(reference, |(node, _)| node)
}

/// The add-on's work, between a MeshCentral and the core, round after round.
#[derive(Debug)]
pub struct Syncer {
    core: Client,
    meshcentral: MeshCentral,
    /// The system's name as external references name it.
    system: String,
    kinds: Kinds,
    /// What is no serial number.
    ignored_serials: IgnoredSerials,
    /// The cache of the devices' live state, told what each round supplies.
    details: Option<Arc<Cache>>,
    /// What the add-on needs on each group: more with remote access on.
    needs: Needs,
}

/// What a round did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Round {
    /// Device groups the account sees.
    pub groups: usize,
    /// Names listed: each group's name once, ignoring case.
    pub names: usize,
    /// Devices that are assets of a customer, including those linked to an asset the customer
    /// had.
    pub devices: usize,
    pub created: usize,
    pub updated: usize,
    /// Devices whose asset waits as a link proposal for the agents.
    pub proposed: usize,
    /// Devices with an agent left out of the round, their assets as they are, since their
    /// system info has not come yet.
    pub waiting: usize,
    pub retired: usize,
    pub unlinked: usize,
    /// Devices of groups that share a name, reported as conflicts.
    pub conflicts: usize,
    /// Device groups customers have that the add-on's account no longer sees, each a conflict,
    /// under which nothing is retired.
    pub unseen: usize,
    /// Calls the core refused, each logged with its sentence.
    pub refused: usize,
}

/// What a round reads of MeshCentral's device groups.
#[derive(Debug)]
pub struct Read {
    pub groups: DeviceGroups,
    /// The rights the session's account has beyond what it needs, already logged as a warning.
    pub excess_rights: Vec<Excess>,
    /// With remote access on, the views it opens on the devices of each group, by the group's id;
    /// none when it is off.
    pub remote_views: Option<GroupViews>,
    /// With remote access on, the names of the groups where it opens none, with why, in name
    /// order, already logged as warnings.
    pub lacking_remote_access: Vec<(String, Lacking)>,
}

/// A device of a group a customer covers, with its group's name and, for a device with an
/// agent, the system info it sent, if any.
#[derive(Debug)]
struct Covered {
    customer: Uuid,
    device: Device,
    group: String,
    system_info: Option<Value>,
}

/// What the add-on supplied before for a device's asset, as the core keeps it.
#[derive(Debug)]
struct Before {
    serial_number: Option<String>,
    hardware_uuid: Option<String>,
}

/// What a round reads of the devices.
#[derive(Debug, Default)]
struct Devices {
    /// The devices of the groups an active customer covers, but those that share a name.
    covered: Vec<Covered>,
    /// The devices of groups that share a name, by device name, as conflicts.
    found: Vec<InSharedName>,
    /// Their ids: their assets, of whichever customer, are left as they are.
    in_conflict: HashSet<String>,
}

/// Everything a round reads of MeshCentral, before it writes anything.
#[derive(Debug)]
struct WholeRead {
    groups: DeviceGroups,
    /// Who covers each group's name.
    coverage: Coverage,
    devices: Devices,
    /// With remote access on, the views it opens on the devices of each group, by the group's id.
    remote_views: Option<GroupViews>,
}

impl Syncer {
    pub fn new(
        core: Client,
        meshcentral: MeshCentral,
        system: impl Into<String>,
        kinds: Kinds,
    ) -> Self {
        Syncer {
            core,
            meshcentral,
            system: system.into(),
            kinds,
            ignored_serials: IgnoredSerials::default(),
            details: None,
            needs: Needs::DeviceDetails,
        }
    }

    /// The syncer of an add-on that offers remote access: each round reads which views it opens on
    /// each group, from the rights of the account's link to it, tells the cache, and warns about
    /// the groups where it opens none; Remote Control and Guest Sharing are then rights the
    /// account needs, not more than it needs.
    pub fn with_remote_access(self) -> Self {
        Syncer {
            needs: Needs::RemoteAccess,
            ..self
        }
    }

    /// The syncer, with what is no serial number besides the fixed placeholders: the
    /// configuration's `assets.ignored_serials`.
    pub fn with_ignored_serials(self, ignored_serials: IgnoredSerials) -> Self {
        Syncer {
            ignored_serials,
            ..self
        }
    }

    /// Tells `cache` after each round that read MeshCentral which assets it supplies, and the
    /// devices whose assets it leaves as they are, whose live details the add-on gives.
    pub fn with_details(mut self, cache: Arc<Cache>) -> Self {
        self.details = Some(cache);
        self
    }

    /// One round: the name list, the assets of the devices customers cover, and the conflicts.
    /// Nothing is sent, and so nothing retired, unless both the core and MeshCentral answered
    /// every read.
    pub async fn run(&self) -> anyhow::Result<Round> {
        self.run_at(SystemTime::now()).await
    }

    /// The round [`Syncer::run`] runs, at `now`: the time a device's wait for its system info is
    /// counted to.
    pub async fn run_at(&self, now: SystemTime) -> anyhow::Result<Round> {
        let me = self
            .core
            .whoami()
            .await
            .context("asking the core who the add-on is")?;
        // At every round, so that the core has it however long it took to answer.
        if let Err(e) = self.core.give_display_name(crate::DISPLAY_NAME).await {
            tracing::warn!(error = %e, "the core did not take the add-on's display name");
        }
        let customers = self
            .core
            .customers()
            .await
            .context("reading the customers from the core")?;
        let offboarded = self
            .core
            .offboarded_references()
            .await
            .context("reading the offboarded customers' external references from the core")?;

        let mut session = self
            .meshcentral
            .connect()
            .await
            .context("reading MeshCentral's device groups")?;
        let read = read_all(
            &mut session,
            self.needs,
            &self.system,
            &customers,
            &offboarded,
        )
        .await;
        session.close().await;
        let WholeRead {
            groups,
            coverage,
            devices,
            remote_views,
        } = read.context("reading MeshCentral's device groups")?;
        if let Some(cache) = &self.details {
            if let Some(views) = remote_views {
                cache.remote_views(views);
            }
            cache.round(
                devices
                    .covered
                    .iter()
                    .map(|c| reference(&c.device.id, c.customer)),
                devices.in_conflict.iter().cloned(),
            );
        }

        let list = coverage.name_list();
        let mut round = Round {
            groups: groups.len(),
            names: list.names.len(),
            unseen: coverage.unseen().len(),
            conflicts: devices.found.len(),
            ..Round::default()
        };
        for unseen in coverage.unseen() {
            tracing::warn!(group = %unseen.name, customer = %unseen.customer,
                "a device group the customer has as an external reference is no longer visible \
                 to the add-on's account, deleted or no longer linked to it: none of the \
                 customer's assets is retired until the group is visible again or its external \
                 reference is removed");
        }
        if let Err(e) = self.core.replace_names(&list).await {
            // The references picked from the latest list the core took still count.
            tracing::error!(error = %e, "the core did not take the name list");
            round.refused += 1;
        }

        let (waiting, supplied): (Vec<&Covered>, Vec<&Covered>) =
            devices.covered.iter().partition(|covered| {
                serials::waits_for_system_info(&covered.device, covered.system_info.is_some(), now)
            });
        let wait_minutes = serials::WAIT_FOR_SYSTEM_INFO.as_secs() / 60;
        for covered in &waiting {
            tracing::debug!(device = %covered.device.name, node = %covered.device.id,
                "the device's agent has not sent its system info yet: it is left out of the \
                 round until it does, or {wait_minutes} minutes after its first connection");
        }
        round.waiting = waiting.len();
        let waiting: HashSet<String> = waiting
            .iter()
            .map(|covered| reference(&covered.device.id, covered.customer))
            .collect();
        let before = self.supplied_before(&me.name, &supplied).await?;
        let assets: Vec<SuppliedAsset> = supplied
            .into_iter()
            .map(|covered| {
                let reference = reference(&covered.device.id, covered.customer);
                self.asset(covered, before.get(&reference))
            })
            .collect();
        round.devices = assets.len();
        let in_conflict = &devices.in_conflict;
        let catalog = catalog::Round {
            addon: &me.name,
            customers: &customers,
            assets,
            // The asset of a device of a group that shares its name, of whichever customer, and
            // that of a device waiting for its system info, which the round leaves as it is too.
            in_conflict: &|reference| {
                in_conflict.contains(node_of(reference)) || waiting.contains(reference)
            },
            unseen: coverage.unseen(),
            terms: &conflicts::TERMS,
            conflicts: conflicts::report(&devices.found),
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

    /// The serial numbers and hardware UUIDs the add-on `addon` supplied before, by reference, of
    /// the devices of `supplied` whose system info MeshCentral does not give though it may hold
    /// them, which they keep ([`serials::serial_to_supply`], [`serials::hardware_uuid_to_supply`]):
    /// read from the assets of their customers alone, and only when there are such devices, as
    /// when the add-on's account lost Device Details.
    async fn supplied_before(
        &self,
        addon: &str,
        supplied: &[&Covered],
    ) -> anyhow::Result<HashMap<String, Before>> {
        let customers: HashSet<Uuid> = supplied
            .iter()
            .filter(|c| c.system_info.is_none() && serials::may_have_system_info(&c.device))
            .map(|c| c.customer)
            .collect();
        let mut before = HashMap::new();
        for customer in customers {
            let assets = self.core.customer_assets(customer).await.with_context(|| {
                format!(
                    "reading the serial numbers and hardware UUIDs the add-on supplied before of \
                     customer {customer}"
                )
            })?;
            before.extend(
                assets
                    .into_iter()
                    .filter(|a| a.source_addon.as_deref() == Some(addon))
                    .filter_map(|a| {
                        let before = Before {
                            serial_number: a.serial_number,
                            hardware_uuid: a.hardware_uuid,
                        };
                        Some((a.reference?, before))
                    }),
            );
        }
        Ok(before)
    }

    /// The asset of a device a customer covers: its name as MeshCentral shows it, the kind the
    /// rules give, and the serial number of its system info for its OS and its hardware UUID, if
    /// any, else those it was supplied with `before`, if any; no site.
    fn asset(&self, covered: &Covered, before: Option<&Before>) -> SuppliedAsset {
        let device = &covered.device;
        let traits = DeviceTraits::of(device, &covered.group);
        let system_info = covered.system_info.as_ref();
        let serial_number = serials::serial_to_supply(
            traits.os,
            system_info,
            before.and_then(|b| b.serial_number.as_deref()),
            &self.ignored_serials,
        );
        let hardware_uuid = serials::hardware_uuid_to_supply(
            system_info,
            before.and_then(|b| b.hardware_uuid.as_deref()),
        );
        SuppliedAsset {
            reference: reference(&device.id, covered.customer),
            customer_id: covered.customer,
            details: SuppliedDetails {
                kind: self.kinds.kind_of(&traits).to_owned(),
                name: device.name.clone(),
                serial_number,
                hardware_uuid,
                site: None,
            },
        }
    }
}

/// The device groups the session's account sees and the account's rights beyond what the add-on
/// `needs`, which it logs as a warning as soon as it knows them, whatever the rest of the round
/// does; with remote access, also the views it opens on each group, and a warning naming the
/// groups where it opens none.
pub async fn read(session: &mut Session, needs: Needs) -> anyhow::Result<Read> {
    let listed = session.groups().await?;
    let excess_rights = rights::excess(&session.account, &listed, needs);
    if !excess_rights.is_empty() {
        let excess: Vec<String> = excess_rights.iter().map(ToString::to_string).collect();
        tracing::warn!(
            ?excess,
            "the add-on's account has more rights than it needs; a login token holds every \
             right of its account"
        );
    }
    let without = rights::without_device_details(&session.account, &listed);
    if !without.is_empty() {
        tracing::warn!(
            groups = ?without,
            "the add-on's account lacks the right Device Details on these device groups, so \
             MeshCentral gives none of their devices' system info: their assets keep the serial \
             number and hardware UUID they have, and new ones get none. Give the account Device \
             Details on them"
        );
    }
    let (remote_views, lacking_remote_access) = match needs {
        Needs::DeviceDetails => (None, vec![]),
        Needs::RemoteAccess => {
            let (views, lacking) = rights::remote_access(&session.account, &listed);
            for (group, why) in &lacking {
                tracing::warn!(
                    %group,
                    why = %why,
                    "remote access is offered on none of the devices of this device group. Give \
                     the add-on's account Remote Control and Guest Sharing on it, without Limited \
                     Input or Remote View Only, on a link of its own"
                );
            }
            (Some(views), lacking)
        }
    };
    Ok(Read {
        groups: DeviceGroups::new(listed),
        excess_rights,
        remote_views,
        lacking_remote_access,
    })
}

/// Everything a round reads of MeshCentral: the device groups, who covers each name by the
/// external references in `system` of the active `customers` and of the offboarded customers,
/// `offboarded`, and the devices of the groups that matter: those an active customer covers,
/// and those that share a name, whoever covers it.
async fn read_all(
    session: &mut Session,
    needs: Needs,
    system: &str,
    customers: &[Customer],
    offboarded: &[hd_addon_sdk::api::ExternalReference],
) -> anyhow::Result<WholeRead> {
    let Read {
        groups,
        remote_views,
        ..
    } = read(session, needs).await?;
    let coverage = groups.coverage(system, customers, offboarded);
    let mut devices = Devices::default();
    let shared: HashSet<String> = groups
        .shared_names()
        .iter()
        .map(|s| s.groups[0].name.to_lowercase())
        .collect();
    for shared in groups.shared_names() {
        let others = shared.groups.len() - 1;
        for group in &shared.groups {
            for device in session.devices(&group.id).await? {
                devices.in_conflict.insert(device.id.clone());
                devices.found.push(InSharedName {
                    device: device.name,
                    group: group.name.clone(),
                    others,
                });
            }
        }
    }
    for group in groups.groups() {
        if shared.contains(&group.name.to_lowercase()) {
            continue;
        }
        let Placement::Customer(customer) = coverage.place([group.name.as_str()]) else {
            continue;
        };
        for device in session.devices(&group.id).await? {
            let system_info = if serials::may_have_system_info(&device) {
                session.system_info(&device.id).await?
            } else {
                None
            };
            devices.covered.push(Covered {
                customer,
                device,
                group: group.name.clone(),
                system_info,
            });
        }
    }
    devices
        .found
        .sort_by(|a, b| (&a.device, &a.group).cmp(&(&b.device, &b.group)));
    Ok(WholeRead {
        groups,
        coverage,
        devices,
        remote_views,
    })
}

/// Logs each call of the catalog round that the core refused, with its sentence.
fn log(refused: &[Refusal], assets: &[SuppliedAsset]) {
    for refusal in refused {
        match refusal {
            Refusal::Supply { reference, error } => {
                let device = assets
                    .iter()
                    .find(|a| &a.reference == reference)
                    .map_or("", |a| a.details.name.as_str());
                tracing::warn!(device = %device, reference, error = %error,
                    "the core did not take the device's asset");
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

    #[test]
    fn a_reference_names_the_device_and_the_customer() {
        let customer = Uuid::from_u128(7);
        // A node id holds @ and $ for the + and / of its base64.
        let node = "node//a@b$c@d";
        let reference = reference(node, customer);
        assert_eq!(
            reference,
            "node//a@b$c@d@00000000-0000-0000-0000-000000000007"
        );
        assert_eq!(node_of(&reference), node);
    }
}
