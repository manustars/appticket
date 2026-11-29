//! The conflicts an add-on reports, such as a host of a monitoring tool in two groups that two
//! customers have as external references, which the add-on therefore does not import: an add-on
//! with the scope `conflicts:write` sends the whole list with [`crate::Client::replace_conflicts`],
//! and those who manage add-ons read the latest one in the add-on's state.
//!
//! [`between_customers`] writes the conflicts between customers, in English and Italian, within
//! the limits of the add-on contract, and [`report`] the same after those of the names the add-on
//! no longer sees ([`UnseenName::to_conflict`], ADR 0011). For conflicts of its own, an add-on
//! keeps names within a sentence with [`shown`] and the list within [`MAX_CONFLICTS`] with
//! [`capped`].

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::Customer;
use crate::coverage::{Cover, CoveredName, UnseenName};

/// The longest sentence the core takes, in characters, once trimmed.
pub const MAX_SENTENCE: usize = 500;
/// The most conflicts the core takes in one list.
pub const MAX_CONFLICTS: usize = 1000;
/// At most this many characters of a thing's name in a sentence: room for its names.
const THING_SHOWN: usize = 100;
/// At most this many characters of a name in a sentence.
const NAME_SHOWN: usize = 80;
/// At most this many characters of a customer's name in a sentence.
const CUSTOMER_SHOWN: usize = 60;

/// A conflict, with a sentence those who manage add-ons can act on: what is not imported and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// One sentence per language of the agents' UI, keyed by language tag
    /// (`{"en": …, "it": …}`), within the limits of the add-on contract (`sdk/README.md`);
    /// readers whose language is missing read the English one.
    pub sentence: BTreeMap<String, String>,
}

impl Conflict {
    /// A conflict with a sentence in each of the languages given, as `(tag, sentence)`.
    pub fn new<L: Into<String>, S: Into<String>>(
        sentences: impl IntoIterator<Item = (L, S)>,
    ) -> Self {
        Conflict {
            sentence: sentences
                .into_iter()
                .map(|(language, sentence)| (language.into(), sentence.into()))
                .collect(),
        }
    }

    /// A conflict with only an English sentence.
    pub fn in_english(sentence: impl Into<String>) -> Self {
        Conflict::new([("en", sentence)])
    }
}

/// What the add-on's things and names are called in the sentences of [`between_customers`], such
/// as hosts in host groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    pub english: English,
    pub italian: Italian,
}

/// The English terms: "The {thing} db-03 is in {names} of different customers: … leave it in the
/// {names_again} of one customer.", "201 more {things} are in {names} of different customers …".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct English {
    /// One thing, such as `host`.
    pub thing: &'static str,
    /// Several, such as `hosts`.
    pub things: &'static str,
    /// One of the names things are in, such as `host group`.
    pub name: &'static str,
    /// The names things are in, such as `host groups`.
    pub names: &'static str,
    /// The same, said again, such as `groups`.
    pub names_again: &'static str,
}

/// The Italian terms: "{the_thing} db-03 è in {names} di clienti diversi: … Non viene né
/// importato né aggiornato: lasciarlo {in_the_names_again} di un solo cliente.", "Altri 201
/// {things} sono in {names} di clienti diversi …", the words around them agreeing with `gender`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Italian {
    /// One thing with its article, capitalized, such as `L'host`.
    pub the_thing: &'static str,
    /// Several, such as `host`.
    pub things: &'static str,
    /// The things' gender.
    pub gender: Gender,
    /// One of the names things are in with its article, capitalized, such as `Il gruppo di host`.
    pub the_name: &'static str,
    /// That name's gender.
    pub name_gender: Gender,
    /// The names things are in, such as `gruppi di host`.
    pub names: &'static str,
    /// The same, said again after "in" and its article, such as `nei gruppi`.
    pub in_the_names_again: &'static str,
}

/// The grammatical gender of the things in Italian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gender {
    Masculine,
    Feminine,
}

/// A thing of the add-on's system, such as a host, that it neither imports nor updates because
/// the names it is in are covered by different customers, or by a customer and an offboarded
/// one: what [`crate::coverage::Placement::Conflict`] gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictBetweenCustomers {
    /// The thing's name, as those who manage add-ons know it.
    pub thing: String,
    /// The names it is in that are covered, with who covers each.
    pub names: Vec<CoveredName>,
}

/// `text` without control characters, each a space, cut to at most `max` characters (one or
/// more), ending in `…` when cut: a name as a sentence of a conflict shows it.
pub fn shown(text: &str, max: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if text.chars().count() <= max {
        return text;
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// The sentences of one language.
struct Language {
    tag: &'static str,
    offboarded: &'static str,
    /// The names left out of a sentence, counted.
    more: fn(usize) -> String,
    /// A thing, and its names with their customers.
    sentence: fn(&Terms, &str, &str) -> String,
    /// The things left out of the list, counted, and how many it shows.
    overflow: fn(&Terms, usize, usize) -> String,
    /// A name the add-on no longer sees, and its customer.
    unseen: fn(&Terms, &str, &str) -> String,
    /// The conflicts left out of the list, of whatever kind, counted, and how many it shows.
    overflow_any: fn(usize, usize) -> String,
}

const LANGUAGES: [Language; 2] = [
    Language {
        tag: "en",
        offboarded: "an offboarded customer",
        more: |n| format!(" and {n} more"),
        sentence: |terms, thing, names| {
            let English {
                thing: noun,
                names: in_names,
                names_again,
                ..
            } = terms.english;
            format!(
                "The {noun} {thing} is in {in_names} of different customers: {names}. It is \
                 neither imported nor updated: leave it in the {names_again} of one customer."
            )
        },
        overflow: |terms, more, listed| {
            let English { things, names, .. } = terms.english;
            format!(
                "{more} more {things} are in {names} of different customers and are neither \
                 imported nor updated; the list shows the first {listed}."
            )
        },
        unseen: |terms, name, customer| {
            let noun = terms.english.name;
            format!(
                "The {noun} {name}, which {customer} has as an external reference, is no longer \
                 visible: it was deleted, or the add-on lost access to it. Meanwhile no asset of \
                 {customer} is retired; if it was deleted, remove its external reference."
            )
        },
        overflow_any: |more, listed| {
            format!("{more} more conflicts are left out; the list shows the first {listed}.")
        },
    },
    Language {
        tag: "it",
        offboarded: "un cliente dismesso",
        more: |n| format!(" e altri {n}"),
        sentence: |terms, thing, names| {
            let Italian {
                the_thing,
                names: in_names,
                in_the_names_again,
                gender,
                ..
            } = terms.italian;
            let (o, lo) = match gender {
                Gender::Masculine => ("o", "lo"),
                Gender::Feminine => ("a", "la"),
            };
            format!(
                "{the_thing} {thing} è in {in_names} di clienti diversi: {names}. Non viene né \
                 importat{o} né aggiornat{o}: lasciar{lo} {in_the_names_again} di un solo \
                 cliente."
            )
        },
        overflow: |terms, more, listed| {
            let Italian {
                things,
                names,
                gender,
                ..
            } = terms.italian;
            let (i, first) = match gender {
                Gender::Masculine => ("i", "i primi"),
                Gender::Feminine => ("e", "le prime"),
            };
            format!(
                "Altr{i} {more} {things} sono in {names} di clienti diversi e non vengono né \
                 importat{i} né aggiornat{i}; l'elenco mostra {first} {listed}."
            )
        },
        unseen: |terms, name, customer| {
            let Italian {
                the_name,
                name_gender,
                ..
            } = terms.italian;
            let o = match name_gender {
                Gender::Masculine => "o",
                Gender::Feminine => "a",
            };
            format!(
                "{the_name} {name}, che {customer} ha come riferimento esterno, non è più \
                 visibile: è stat{o} eliminat{o}, oppure l'add-on non vi ha più accesso. Nel \
                 frattempo nessun asset di {customer} viene dismesso; se è stat{o} eliminat{o}, \
                 rimuoverne il riferimento esterno."
            )
        },
        overflow_any: |more, listed| {
            format!("Altri {more} conflitti sono esclusi; l'elenco mostra i primi {listed}.")
        },
    },
];

impl ConflictBetweenCustomers {
    /// The conflict as the core takes it, in the words of `terms`, naming the customers among
    /// `customers` by name and any other by id.
    pub fn to_conflict(&self, terms: &Terms, customers: &[Customer]) -> Conflict {
        self.sentences(terms, &by_id(customers))
    }

    fn sentences(&self, terms: &Terms, customers: &HashMap<Uuid, &str>) -> Conflict {
        let thing = shown(&self.thing, THING_SHOWN);
        Conflict::new(LANGUAGES.iter().map(|language| {
            let items: Vec<String> = self
                .names
                .iter()
                .map(|covered| {
                    let who = match &covered.cover {
                        Cover::Customer(id) => customers
                            .get(id)
                            .map_or_else(|| id.to_string(), |n| shown(n, CUSTOMER_SHOWN)),
                        Cover::Offboarded => language.offboarded.to_owned(),
                    };
                    format!("{} ({who})", shown(&covered.name, NAME_SHOWN))
                })
                .collect();
            // As many names as fit, the others counted.
            let mut listed = items.len();
            let sentence = loop {
                let mut names = items[..listed].join(", ");
                if listed < items.len() {
                    names.push_str(&(language.more)(items.len() - listed));
                }
                let sentence = (language.sentence)(terms, &thing, &names);
                if sentence.chars().count() <= MAX_SENTENCE || listed <= 1 {
                    break sentence;
                }
                listed -= 1;
            };
            (language.tag, shown(&sentence, MAX_SENTENCE))
        }))
    }
}

impl UnseenName {
    /// The conflict of a name the add-on no longer sees, as the core takes it, in the words of
    /// `terms`, naming its customer by name when it is among `customers` and by id otherwise: the
    /// name is no longer visible, deleted or out of the add-on's reach, none of the customer's
    /// assets is retired meanwhile, and its external reference goes if it was deleted.
    pub fn to_conflict(&self, terms: &Terms, customers: &[Customer]) -> Conflict {
        self.sentences(terms, &by_id(customers))
    }

    fn sentences(&self, terms: &Terms, customers: &HashMap<Uuid, &str>) -> Conflict {
        let name = shown(&self.name, NAME_SHOWN);
        let customer = customers
            .get(&self.customer)
            .map_or_else(|| self.customer.to_string(), |n| shown(n, CUSTOMER_SHOWN));
        Conflict::new(LANGUAGES.iter().map(|language| {
            let sentence = (language.unseen)(terms, &name, &customer);
            (language.tag, shown(&sentence, MAX_SENTENCE))
        }))
    }
}

/// The customers' names, by id.
fn by_id(customers: &[Customer]) -> HashMap<Uuid, &str> {
    customers.iter().map(|c| (c.id, c.name.as_str())).collect()
}

/// The list of conflicts between customers as the core takes it, in the order given and in the
/// words of `terms`, naming the customers among `customers` by name and any other by id: at most
/// [`MAX_CONFLICTS`], the last one counting the things left out of the list when there are more.
pub fn between_customers(
    conflicts: &[ConflictBetweenCustomers],
    terms: &Terms,
    customers: &[Customer],
) -> Vec<Conflict> {
    report(&[], conflicts, terms, customers)
}

/// The list of conflicts as the core takes it, in the words of `terms`, naming the customers
/// among `customers` by name and any other by id: first the names the add-on no longer sees,
/// `unseen`, then the things between customers, `between`, each in the order given. At most
/// [`MAX_CONFLICTS`]: when there are more, the last one counts the things left out of the list,
/// or, when names it no longer sees are left out too, every conflict left out.
pub fn report(
    unseen: &[UnseenName],
    between: &[ConflictBetweenCustomers],
    terms: &Terms,
    customers: &[Customer],
) -> Vec<Conflict> {
    enum Item<'a> {
        Unseen(&'a UnseenName),
        Between(&'a ConflictBetweenCustomers),
    }
    let names = by_id(customers);
    let items: Vec<Item> = unseen
        .iter()
        .map(Item::Unseen)
        .chain(between.iter().map(Item::Between))
        .collect();
    capped(
        &items,
        |item| match item {
            Item::Unseen(name) => name.sentences(terms, &names),
            Item::Between(thing) => thing.sentences(terms, &names),
        },
        |more, listed| {
            Conflict::new(LANGUAGES.iter().map(|language| {
                let sentence = if listed >= unseen.len() {
                    (language.overflow)(terms, more, listed)
                } else {
                    (language.overflow_any)(more, listed)
                };
                (language.tag, sentence)
            }))
        },
    )
}

/// The conflicts of `things`, each written by `conflict`, in the order given, as a list the core
/// takes: at most [`MAX_CONFLICTS`]. When there are more, the last one is the one `more` writes
/// from how many things it leaves out and how many the list shows, such as "201 more hosts …; the
/// list shows the first 999.", in each language the others are written in.
pub fn capped<T>(
    things: &[T],
    conflict: impl Fn(&T) -> Conflict,
    more: impl FnOnce(usize, usize) -> Conflict,
) -> Vec<Conflict> {
    if things.len() <= MAX_CONFLICTS {
        return things.iter().map(conflict).collect();
    }
    let listed = MAX_CONFLICTS - 1;
    let mut list: Vec<Conflict> = things[..listed].iter().map(conflict).collect();
    list.push(more(things.len() - listed, listed));
    list
}
