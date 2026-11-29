//! The catalog round: how an add-on that supplies assets brings the help desk's catalog in line
//! with its system, round after round (`sdk/README.md`, "Supplying assets" and "Linked add-ons").
//! The add-on reads its whole system first and says which assets it wants, which of its
//! references are in conflict, the names it no longer sees and the conflicts it reports;
//! [`Round::run`] does the rest with the core, and stops only on the core's reads: an asset
//! missing from `assets` is retired, unless it is in conflict or its customer has a name the
//! add-on no longer sees (ADR 0011).

use std::collections::{HashMap, HashSet};
use std::fmt;

use uuid::Uuid;

use crate::api::{Customer, Supplied, SuppliedAsset};
use crate::client::{Client, Error};
use crate::conflicts::{self, Conflict, Terms};
use crate::coverage::UnseenName;

/// One round of an add-on with the catalog: what it wants now. [`Summary`] is what it did.
pub struct Round<'a> {
    /// The add-on's name, as [`Client::whoami`] gives it: the assets it is the source of are told
    /// from those it is linked to by it.
    pub addon: &'a str,
    /// The active customers whose assets the add-on reads, those of `assets` among them.
    pub customers: &'a [Customer],
    /// Every asset the add-on wants now, each known by its reference, from a read of its whole
    /// system: the assets it is the source of that are missing are retired.
    pub assets: Vec<SuppliedAsset>,
    /// Whether the asset the add-on knows by this reference is in conflict, such as that of a
    /// host in groups of two customers, whatever the asset's customer: an asset in conflict that
    /// the add-on no longer wants is left as it is, neither retired nor unlinked.
    pub in_conflict: &'a (dyn Fn(&str) -> bool + Sync),
    /// The names that external references of active customers have and that the add-on no longer
    /// sees, as [`crate::coverage::Coverage::unseen`] gives them (ADR 0011): since the add-on does
    /// not know which name each asset came from, none of those customers' assets that it no
    /// longer wants is retired or unlinked, while the others are supplied as usual. The round
    /// reports each as a conflict, first in the list, in the words of `terms`.
    pub unseen: &'a [UnseenName],
    /// What the add-on's things and names are called, for the conflicts of `unseen`.
    pub terms: &'a Terms,
    /// The add-on's own conflicts, such as those [`crate::conflicts::between_customers`] writes,
    /// in the order given, after those of `unseen`: the list keeps within
    /// [`crate::conflicts::MAX_CONFLICTS`], the last one counting the conflicts left out.
    pub conflicts: Vec<Conflict>,
}

impl fmt::Debug for Round<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Round")
            .field("addon", &self.addon)
            .field("customers", &self.customers)
            .field("assets", &self.assets)
            .field("unseen", &self.unseen)
            .field("conflicts", &self.conflicts)
            .finish_non_exhaustive()
    }
}

/// What a round did.
#[derive(Debug, Default)]
pub struct Summary {
    /// Assets the core created.
    pub created: usize,
    /// Assets of the add-on's that the core updated, or brought back.
    pub updated: usize,
    /// Assets that wait as a link proposal for the agents.
    pub proposed: usize,
    /// Assets the add-on was the source of and no longer wants, retired.
    pub retired: usize,
    /// Assets the add-on was linked to and no longer wants, or whose source retired them,
    /// unlinked.
    pub unlinked: usize,
    /// The calls the core refused, or that did not reach it, in the order made; the round went on.
    pub refused: Vec<Refusal>,
}

/// A call of the round that the core refused, or that did not reach it, with the core's
/// sentence in its error.
#[derive(Debug)]
pub enum Refusal {
    /// Supplying the asset with this reference.
    Supply { reference: String, error: Error },
    /// Retiring the asset the add-on knows by this reference.
    Retire { reference: String, error: Error },
    /// Unlinking the add-on from the asset it knows by this reference.
    Unlink { reference: String, error: Error },
    /// Replacing the list of conflicts.
    Conflicts { error: Error },
}

/// A read of the round that failed: the round stopped before changing anything.
#[derive(Debug)]
pub struct ReadFailed {
    /// The customer whose assets could not be read.
    pub customer_id: Uuid,
    pub customer_name: String,
    pub error: Error,
}

impl fmt::Display for ReadFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "reading the assets of {}", self.customer_name)
    }
}

impl std::error::Error for ReadFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

impl Round<'_> {
    /// Runs the round with the core: reads the assets of each customer first, and stops with
    /// [`ReadFailed`] before changing anything when a read fails; then supplies, retires and
    /// unlinks, counting each call the core refuses and going on, and replaces the conflicts
    /// last. Scopes `directory:read`, `catalog:write` and `conflicts:write`.
    pub async fn run(&self, core: &Client) -> Result<Summary, ReadFailed> {
        let mut summary = Summary::default();
        // What the add-on supplied, or is linked to, of each customer it reads.
        let mut known: HashMap<String, Known> = HashMap::new();
        for customer in self.customers {
            let assets = core
                .customer_assets(customer.id)
                .await
                .map_err(|error| ReadFailed {
                    customer_id: customer.id,
                    customer_name: customer.name.clone(),
                    error,
                })?;
            for asset in assets {
                if let Some(reference) = asset.reference {
                    let linked = asset.source_addon.as_deref() != Some(self.addon);
                    known.insert(
                        reference,
                        Known {
                            id: asset.id,
                            customer: customer.id,
                            linked,
                        },
                    );
                }
            }
        }

        for asset in &self.assets {
            let reference = &asset.reference;
            // The agents linked it to an asset the customer had, whose details are theirs or
            // another add-on's: it is left as it is.
            if known.get(reference).is_some_and(|k| k.linked) {
                continue;
            }
            match core.supply_asset(asset).await {
                Ok(Supplied::Asset { created: true, .. }) => summary.created += 1,
                // The reference reaches an asset the add-on is linked to that its source retired
                // (it is not among the active ones read above): the add-on unlinks itself, and
                // supplies the asset as one of its own from the next round.
                Ok(Supplied::Asset { asset, .. })
                    if asset.source_addon.as_deref() != Some(self.addon)
                        && asset.retired_at.is_some() =>
                {
                    unlink(core, asset.id, reference, &mut summary).await;
                }
                Ok(Supplied::Asset { .. }) => summary.updated += 1,
                Ok(Supplied::LinkProposed(_)) => summary.proposed += 1,
                Err(error) => summary.refused.push(Refusal::Supply {
                    reference: reference.clone(),
                    error,
                }),
            }
        }

        let present: HashSet<&str> = self.assets.iter().map(|a| a.reference.as_str()).collect();
        // The customers with a name the add-on no longer sees: their assets are left as they are.
        let left_alone: HashSet<Uuid> = self.unseen.iter().map(|u| u.customer).collect();
        for (reference, asset) in &known {
            if present.contains(reference.as_str())
                || (self.in_conflict)(reference)
                || left_alone.contains(&asset.customer)
            {
                continue;
            }
            if asset.linked {
                unlink(core, asset.id, reference, &mut summary).await;
                continue;
            }
            match core.retire_asset(asset.id).await {
                Ok(()) => summary.retired += 1,
                Err(error) => summary.refused.push(Refusal::Retire {
                    reference: reference.clone(),
                    error,
                }),
            }
        }

        let reported = conflicts::with_unseen(
            self.unseen,
            self.terms,
            self.customers,
            self.conflicts.clone(),
        );
        if let Err(error) = core.replace_conflicts(&reported).await {
            summary.refused.push(Refusal::Conflicts { error });
        }
        Ok(summary)
    }
}

/// An asset of a customer the add-on is the source of or linked to, by its reference.
struct Known {
    id: Uuid,
    customer: Uuid,
    /// Linked to it, rather than its source.
    linked: bool,
}

async fn unlink(core: &Client, asset: Uuid, reference: &str, summary: &mut Summary) {
    match core.unlink_asset(asset).await {
        Ok(()) => summary.unlinked += 1,
        Err(error) => summary.refused.push(Refusal::Unlink {
            reference: reference.to_owned(),
            error,
        }),
    }
}
