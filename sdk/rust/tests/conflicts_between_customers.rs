//! The sentences of the conflicts between customers, in English and Italian, within the limits of
//! the add-on contract: a thing of the add-on's system in names that different customers cover.

use hd_addon_sdk::api::Customer;
use hd_addon_sdk::conflicts::{
    self, ConflictBetweenCustomers, English, Gender, Italian, MAX_CONFLICTS, MAX_SENTENCE, Noun,
    Terms,
};
use hd_addon_sdk::coverage::{Cover, CoveredName};
use uuid::Uuid;

const BRIGHTFIELD: Uuid = Uuid::from_u128(1);
const HARBOR: Uuid = Uuid::from_u128(2);

/// A monitoring tool's hosts in host groups.
const HOSTS: Terms = Terms {
    english: English {
        thing: "host",
        things: "hosts",
        name: "host group",
        names: "host groups",
        names_again: "groups",
    },
    italian: Italian {
        the_thing: Noun {
            with_article: "L'host",
            gender: Gender::Masculine,
        },
        things: "host",
        the_name: Noun {
            with_article: "Il gruppo di host",
            gender: Gender::Masculine,
        },
        names: "gruppi di host",
        in_the_names_again: "nei gruppi",
    },
};

/// Virtual machines in folders.
const MACHINES: Terms = Terms {
    english: English {
        thing: "virtual machine",
        things: "virtual machines",
        name: "folder",
        names: "folders",
        names_again: "folders",
    },
    italian: Italian {
        the_thing: Noun {
            with_article: "La macchina virtuale",
            gender: Gender::Feminine,
        },
        things: "macchine virtuali",
        the_name: Noun {
            with_article: "La cartella",
            gender: Gender::Feminine,
        },
        names: "cartelle",
        in_the_names_again: "nelle cartelle",
    },
};

fn customer(id: Uuid, name: &str) -> Customer {
    Customer {
        id,
        name: name.to_owned(),
        is_help_desk: false,
        domains: vec![],
        external_references: vec![],
    }
}

fn customers() -> Vec<Customer> {
    vec![
        customer(BRIGHTFIELD, "Brightfield"),
        customer(HARBOR, "Harbor Lane"),
    ]
}

#[test]
fn a_conflict_names_the_thing_and_its_names_with_their_customers_in_english_and_italian() {
    let conflict = ConflictBetweenCustomers {
        thing: "db-03".into(),
        names: vec![
            CoveredName::new("Brightfield/Servers", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
            CoveredName::new("Old Quay", Cover::Offboarded),
        ],
    };
    let sentence = conflict.to_conflict(&HOSTS, &customers()).sentence;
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
    assert_eq!(sentence.len(), 2);

    let conflict = ConflictBetweenCustomers {
        thing: "vm-12".into(),
        names: vec![
            CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
            // A customer the core no longer lists, as one offboarded meanwhile, by id.
            CoveredName::new("Archive", Cover::Customer(Uuid::from_u128(3))),
        ],
    };
    let sentence = conflict.to_conflict(&MACHINES, &customers()).sentence;
    assert_eq!(
        sentence["en"],
        "The virtual machine vm-12 is in folders of different customers: Brightfield \
         (Brightfield), Archive (00000000-0000-0000-0000-000000000003). It is neither imported \
         nor updated: leave it in the folders of one customer."
    );
    assert_eq!(
        sentence["it"],
        "La macchina virtuale vm-12 è in cartelle di clienti diversi: Brightfield \
         (Brightfield), Archive (00000000-0000-0000-0000-000000000003). Non viene né importata \
         né aggiornata: lasciarla nelle cartelle di un solo cliente."
    );
}

#[test]
fn a_sentence_keeps_within_the_limit_counting_the_names_left_out() {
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
    let sentence = conflict.to_conflict(&HOSTS, &customers()).sentence;
    for language in ["en", "it"] {
        let text = &sentence[language];
        assert!(text.chars().count() <= MAX_SENTENCE, "{text}");
        // The thing's name cut to 100 characters, each name to 80.
        assert!(text.contains(&format!(" {}… ", "h".repeat(99))), "{text}");
        assert!(
            text.contains(&format!("00/{}… (", "g".repeat(76))),
            "{text}"
        );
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
fn a_sentence_carries_no_control_characters() {
    let conflict = ConflictBetweenCustomers {
        thing: "db\u{7}03\n".into(),
        names: vec![
            CoveredName::new("Bright\tfield", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
        ],
    };
    let customers = [
        customer(BRIGHTFIELD, "Brightfield\r\n"),
        customer(HARBOR, "Harbor Lane"),
    ];
    let sentence = conflict.to_conflict(&HOSTS, &customers).sentence;
    for text in sentence.values() {
        assert!(!text.chars().any(char::is_control), "{text:?}");
    }
    assert!(
        sentence["en"].starts_with(
            "The host db 03  is in host groups of different customers: Bright field \
             (Brightfield  ), Harbor Lane (Harbor Lane). "
        ),
        "{}",
        sentence["en"]
    );
}

#[test]
fn a_list_keeps_within_the_limit_counting_the_things_left_out() {
    let found: Vec<ConflictBetweenCustomers> = (0..1200)
        .map(|i| ConflictBetweenCustomers {
            thing: format!("host-{i}"),
            names: vec![
                CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
                CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
            ],
        })
        .collect();
    let report = conflicts::between_customers(&found, &HOSTS, &customers());
    assert_eq!(report.len(), MAX_CONFLICTS);
    assert!(report[998].sentence["en"].starts_with("The host host-998 "));
    assert_eq!(
        report[999].sentence["en"],
        "201 more hosts are in host groups of different customers and are neither imported \
         nor updated; the list shows the first 999."
    );
    assert_eq!(
        report[999].sentence["it"],
        "Altri 201 host sono in gruppi di host di clienti diversi e non vengono né importati \
         né aggiornati; l'elenco mostra i primi 999."
    );

    let report = conflicts::between_customers(&found, &MACHINES, &customers());
    assert_eq!(
        report[999].sentence["it"],
        "Altre 201 macchine virtuali sono in cartelle di clienti diversi e non vengono né \
         importate né aggiornate; l'elenco mostra le prime 999."
    );

    // Up to the limit, every conflict is listed.
    let report = conflicts::between_customers(&found[..MAX_CONFLICTS], &HOSTS, &customers());
    assert_eq!(report.len(), MAX_CONFLICTS);
    assert!(report[999].sentence["en"].starts_with("The host host-999 "));
    assert!(conflicts::between_customers(&[], &HOSTS, &customers()).is_empty());
}
