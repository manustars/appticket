//! Who covers each name of the add-on's system, from the external references the customers have in
//! it, and where a thing of the system goes from the names it is in (`sdk/README.md`, "Names of
//! the add-on's system"): an external reference covers the names nested in it too, unless one of
//! them is an external reference of another customer, which then covers it and the names nested
//! in it; a name an offboarded customer has is covered, with the names nested in it, and nothing
//! of them is imported. The add-on says how its names nest: by a separator, as a monitoring
//! tool's host groups `Parent/Child`, or not at all.

use std::collections::{BTreeSet, HashMap};

use uuid::Uuid;

use crate::api::{Customer, ExternalReference};
use crate::names::{SystemName, SystemNames};

/// How the names of the add-on's system nest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nesting {
    /// They do not: every name is at the top.
    Flat,
    /// By their spelling, as `Parent/Child` with `/`: a name is nested in the nearest name the
    /// list has that it extends by this separator and more, so `A/B/C` is nested in `A` when the
    /// list has no `A/B`.
    BySeparator(char),
}

/// Who covers a name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cover {
    /// An active customer, by id.
    Customer(Uuid),
    /// An offboarded customer, which add-ons do not read: nothing of it is imported.
    Offboarded,
}

/// A name that an external reference covers, with who covers it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoveredName {
    pub name: String,
    pub cover: Cover,
}

impl CoveredName {
    pub fn new(name: impl Into<String>, cover: Cover) -> Self {
        CoveredName {
            name: name.into(),
            cover,
        }
    }
}

/// A name that an external reference of an active customer has and that the add-on does not see
/// in its system, because it was deleted or the add-on lost access to it: the add-on reports it
/// as a conflict and retires none of the customer's assets until no external reference has it
/// (ADR 0011).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnseenName {
    /// The name, as the external reference spells it.
    pub name: String,
    /// The active customer whose external reference it is.
    pub customer: Uuid,
}

impl UnseenName {
    pub fn new(name: impl Into<String>, customer: Uuid) -> Self {
        UnseenName {
            name: name.into(),
            customer,
        }
    }
}

/// Where a thing of the add-on's system goes, from the names it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// It becomes an asset of this customer: the names it is in that are covered are all this
    /// customer's.
    Customer(Uuid),
    /// No external reference covers any of its names: it is not imported, and its names show
    /// among those no customer covers in the add-on's state.
    Uncovered,
    /// Only offboarded customers cover its names: nothing of it is imported, and it is no
    /// conflict.
    Offboarded,
    /// Its names are covered by two customers or more, or by a customer and an offboarded one: it
    /// is not imported, and it is reported as a conflict, with each of its names that is covered,
    /// in name order.
    Conflict(Vec<CoveredName>),
}

/// The names of the add-on's system, with who covers each.
#[derive(Debug, Clone)]
pub struct Coverage {
    /// The system's name as external references name it.
    system: String,
    /// The names, each once ignoring case, with the one each is nested in, in name order.
    names: Vec<SystemName>,
    /// Who covers each name, by the name in lowercase.
    cover: HashMap<String, Option<Cover>>,
    /// The active customers' external references to names not among those given, in name order.
    unseen: Vec<UnseenName>,
}

impl Coverage {
    /// The coverage of `names`, nesting as `nesting` says, by the external references in `system`
    /// (systems and names compared ignoring case) of the active `customers` and of the offboarded
    /// customers, `offboarded`. A name given twice ignoring case is kept once, with the first of
    /// its spellings in name order.
    pub fn new<S: AsRef<str>>(
        system: &str,
        names: impl IntoIterator<Item = S>,
        nesting: Nesting,
        customers: &[Customer],
        offboarded: &[ExternalReference],
    ) -> Coverage {
        let lower_system = system.to_lowercase();
        let in_system = |r: &&ExternalReference| r.system.to_lowercase() == lower_system;
        let mut held: HashMap<String, Cover> = HashMap::new();
        for customer in customers {
            for reference in customer.external_references.iter().filter(in_system) {
                held.insert(reference.name.to_lowercase(), Cover::Customer(customer.id));
            }
        }
        for reference in offboarded.iter().filter(in_system) {
            held.insert(reference.name.to_lowercase(), Cover::Offboarded);
        }

        // Each name once ignoring case, the first of its spellings in name order kept.
        let mut sorted: Vec<String> = names.into_iter().map(|n| n.as_ref().to_owned()).collect();
        sorted.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
        let mut spelled: HashMap<String, String> = HashMap::new();
        let mut kept: Vec<String> = Vec::new();
        for name in sorted {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                spelled.entry(name.to_lowercase())
            {
                entry.insert(name.clone());
                kept.push(name);
            }
        }
        let parent_of = |name: &str| -> Option<String> {
            let Nesting::BySeparator(separator) = nesting else {
                return None;
            };
            let mut above = name;
            while let Some((head, _)) = above.rsplit_once(separator) {
                if let Some(parent) = spelled.get(&head.to_lowercase()) {
                    return Some(parent.clone());
                }
                above = head;
            }
            None
        };
        let names: Vec<SystemName> = kept
            .into_iter()
            .map(|name| SystemName {
                parent: parent_of(&name),
                name,
            })
            .collect();

        // Up from each name to the first one an external reference has, or the top.
        let parents: HashMap<String, Option<String>> = names
            .iter()
            .map(|n| {
                (
                    n.name.to_lowercase(),
                    n.parent.as_ref().map(|p| p.to_lowercase()),
                )
            })
            .collect();
        let mut cover: HashMap<String, Option<Cover>> = HashMap::new();
        for name in &names {
            let mut chain: Vec<String> = Vec::new();
            let mut at = Some(name.name.to_lowercase());
            let found = loop {
                let Some(lower) = at else { break None };
                if let Some(known) = cover.get(&lower) {
                    break known.clone();
                }
                if let Some(holder) = held.get(&lower) {
                    chain.push(lower);
                    break Some(holder.clone());
                }
                at = parents.get(&lower).cloned().flatten();
                chain.push(lower);
            };
            for lower in chain {
                cover.insert(lower, found.clone());
            }
        }
        // Each name once ignoring case for each customer, the first of its spellings in name order
        // kept.
        let mut unseen: Vec<UnseenName> = customers
            .iter()
            .flat_map(|customer| {
                customer
                    .external_references
                    .iter()
                    .filter(in_system)
                    .filter(|r| !spelled.contains_key(&r.name.to_lowercase()))
                    .map(|r| UnseenName::new(r.name.clone(), customer.id))
            })
            .collect();
        unseen.sort_by_cached_key(|u| (u.name.to_lowercase(), u.clone()));
        let mut once = std::collections::HashSet::new();
        unseen.retain(|u| once.insert((u.name.to_lowercase(), u.customer)));
        Coverage {
            system: system.to_owned(),
            names,
            cover,
            unseen,
        }
    }

    /// The name list of the add-on's system, for [`crate::Client::replace_names`]: every name once
    /// ignoring case, nested in the one its nesting says, or at the top.
    pub fn name_list(&self) -> SystemNames {
        SystemNames {
            system: self.system.clone(),
            names: self.names.clone(),
        }
    }

    /// Who covers this name, compared ignoring case; none when no external reference covers it or
    /// the name is not among those given.
    pub fn of(&self, name: &str) -> Option<Cover> {
        self.cover.get(&name.to_lowercase()).cloned().flatten()
    }

    /// The names an offboarded customer covers, as the name list spells them, in name order:
    /// nothing in them is imported.
    pub fn offboarded_names(&self) -> Vec<&str> {
        self.names
            .iter()
            .filter(|n| self.of(&n.name) == Some(Cover::Offboarded))
            .map(|n| n.name.as_str())
            .collect()
    }

    /// The names that external references of active customers have and that are not among those
    /// given, each with its customer, in name order: the add-on no longer sees them, because they
    /// were deleted or it lost access to them, so it reports each as a conflict and retires none
    /// of those customers' assets (ADR 0011).
    pub fn unseen(&self) -> &[UnseenName] {
        &self.unseen
    }

    /// Where a thing in these names goes; names not among those given are left out.
    pub fn place<S: AsRef<str>>(&self, names: impl IntoIterator<Item = S>) -> Placement {
        let covered: BTreeSet<CoveredName> = names
            .into_iter()
            .filter_map(|name| {
                let name = name.as_ref();
                Some(CoveredName::new(name, self.of(name)?))
            })
            .collect();
        let covers: BTreeSet<&Cover> = covered.iter().map(|n| &n.cover).collect();
        match covers.into_iter().collect::<Vec<_>>().as_slice() {
            [] => Placement::Uncovered,
            [Cover::Customer(customer)] => Placement::Customer(*customer),
            [Cover::Offboarded] => Placement::Offboarded,
            _ => Placement::Conflict(covered.into_iter().collect()),
        }
    }
}
