//! The conflicts the add-on reports: hosts in host groups that different customers cover, which
//! it neither imports nor updates, each with a sentence in English and Italian that those who
//! manage add-ons can act on, as the SDK writes it within the limits of the add-on contract.

use hd_addon_sdk::Conflict;
use hd_addon_sdk::api::Customer;
use hd_addon_sdk::conflicts::{self, ConflictBetweenCustomers, English, Gender, Italian, Terms};

/// What the add-on's sentences call Zabbix's hosts and host groups.
pub const TERMS: Terms = Terms {
    english: English {
        thing: "host",
        things: "hosts",
        names: "host groups",
        names_again: "groups",
    },
    italian: Italian {
        the_thing: "L'host",
        things: "host",
        gender: Gender::Masculine,
        names: "gruppi di host",
        in_the_names_again: "nei gruppi",
    },
};

/// The list of conflicts as the core takes it, in the order given, naming the customers among
/// `customers`: at most [`conflicts::MAX_CONFLICTS`], the last one counting the hosts left out of
/// the list when there are more.
pub fn report(found: &[ConflictBetweenCustomers], customers: &[Customer]) -> Vec<Conflict> {
    conflicts::between_customers(found, &TERMS, customers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_addon_sdk::conflicts::{MAX_CONFLICTS, MAX_SENTENCE};
    use hd_addon_sdk::coverage::{Cover, CoveredName};
    use uuid::Uuid;

    const BRIGHTFIELD: Uuid = Uuid::from_u128(1);
    const HARBOR: Uuid = Uuid::from_u128(2);

    fn customers() -> Vec<Customer> {
        [(BRIGHTFIELD, "Brightfield"), (HARBOR, "Harbor Lane")]
            .into_iter()
            .map(|(id, name)| Customer {
                id,
                name: name.to_owned(),
                is_help_desk: false,
                domains: vec![],
                external_references: vec![],
            })
            .collect()
    }

    fn sentence(conflict: &ConflictBetweenCustomers) -> std::collections::BTreeMap<String, String> {
        report(std::slice::from_ref(conflict), &customers())
            .remove(0)
            .sentence
    }

    #[test]
    fn a_conflict_names_the_host_and_its_groups_with_their_customers_in_english_and_italian() {
        let conflict = ConflictBetweenCustomers {
            thing: "db-03".into(),
            names: vec![
                CoveredName::new("Brightfield/Servers", Cover::Customer(BRIGHTFIELD)),
                CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
                CoveredName::new("Old Quay", Cover::Offboarded),
            ],
        };
        let sentence = sentence(&conflict);
        assert_eq!(
            sentence["en"],
            "The host db-03 is in host groups of different customers: Brightfield/Servers \
             (Brightfield), Harbor Lane (Harbor Lane), Old Quay (an offboarded customer). It is \
             neither imported nor updated: leave it in the groups of one customer."
        );
        assert_eq!(
            sentence["it"],
            "L'host db-03 è in gruppi di host di clienti diversi: Brightfield/Servers \
             (Brightfield), Harbor Lane (Harbor Lane), Old Quay (un cliente dismesso). Non viene \
             né importato né aggiornato: lasciarlo nei gruppi di un solo cliente."
        );
    }

    #[test]
    fn a_sentence_keeps_within_the_limit_counting_the_groups_left_out() {
        let conflict = ConflictBetweenCustomers {
            thing: "h".repeat(128),
            names: (0..20)
                .map(|i| {
                    let cover = if i % 2 == 0 {
                        Cover::Customer(BRIGHTFIELD)
                    } else {
                        Cover::Customer(HARBOR)
                    };
                    CoveredName::new(format!("{i:02}/{}", "g".repeat(250)), cover)
                })
                .collect(),
        };
        let sentence = sentence(&conflict);
        for language in ["en", "it"] {
            let text = &sentence[language];
            assert!(text.chars().count() <= MAX_SENTENCE, "{text}");
            assert!(text.contains(&format!("{}…", "h".repeat(99))), "{text}");
        }
        assert!(
            sentence["en"].contains(" and 18 more. "),
            "{}",
            sentence["en"]
        );
        assert!(
            sentence["it"].contains(" e altri 18. "),
            "{}",
            sentence["it"]
        );
    }

    #[test]
    fn a_list_keeps_within_the_limit_counting_the_hosts_left_out() {
        let found: Vec<ConflictBetweenCustomers> = (0..1200)
            .map(|i| ConflictBetweenCustomers {
                thing: format!("host-{i}"),
                names: vec![
                    CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
                    CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
                ],
            })
            .collect();
        let report = report(&found, &customers());
        assert_eq!(report.len(), MAX_CONFLICTS);
        assert!(report[998].sentence["en"].starts_with("The host host-998 "));
        assert_eq!(
            report[999].sentence["en"],
            "201 more hosts are in host groups of different customers and are neither imported \
             nor updated; the list shows the first 999."
        );
        assert!(report[999].sentence["it"].starts_with("Altri 201 host "));
    }
}
