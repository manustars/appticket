//! The sentences of the conflicts of names the add-on no longer sees, in English and Italian, and
//! the list they share with the conflicts between customers, within the limits of the add-on
//! contract (ADR 0011).

use hd_addon_sdk::api::Customer;
use hd_addon_sdk::conflicts::{
    self, ConflictBetweenCustomers, English, Gender, Italian, MAX_CONFLICTS, MAX_SENTENCE, Terms,
};
use hd_addon_sdk::coverage::{Cover, CoveredName, UnseenName};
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
        the_thing: "L'host",
        things: "host",
        gender: Gender::Masculine,
        the_name: "Il gruppo di host",
        name_gender: Gender::Masculine,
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
        the_thing: "La macchina virtuale",
        things: "macchine virtuali",
        gender: Gender::Feminine,
        the_name: "La cartella",
        name_gender: Gender::Feminine,
        names: "cartelle",
        in_the_names_again: "nelle cartelle",
    },
};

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

#[test]
fn a_name_no_longer_seen_is_a_conflict_saying_to_remove_its_reference_if_it_was_deleted() {
    let unseen = UnseenName::new("Brightfield/Offices", BRIGHTFIELD);
    let sentence = unseen.to_conflict(&HOSTS, &customers()).sentence;
    assert_eq!(
        sentence["en"],
        "The host group Brightfield/Offices, which Brightfield has as an external reference, is \
         no longer visible: it was deleted, or the add-on lost access to it. Meanwhile no asset \
         of Brightfield is retired; if it was deleted, remove its external reference."
    );
    assert_eq!(
        sentence["it"],
        "Il gruppo di host Brightfield/Offices, che Brightfield ha come riferimento esterno, non \
         è più visibile: è stato eliminato, oppure l'add-on non vi ha più accesso. Nel frattempo \
         nessun asset di Brightfield viene dismesso; se è stato eliminato, rimuoverne il \
         riferimento esterno."
    );
    assert_eq!(sentence.len(), 2);

    // A customer the core no longer lists, by id.
    let unseen = UnseenName::new("Archive", Uuid::from_u128(3));
    let sentence = unseen.to_conflict(&MACHINES, &customers()).sentence;
    assert_eq!(
        sentence["it"],
        "La cartella Archive, che 00000000-0000-0000-0000-000000000003 ha come riferimento \
         esterno, non è più visibile: è stata eliminata, oppure l'add-on non vi ha più accesso. \
         Nel frattempo nessun asset di 00000000-0000-0000-0000-000000000003 viene dismesso; se è \
         stata eliminata, rimuoverne il riferimento esterno."
    );
}

#[test]
fn a_name_no_longer_seen_keeps_within_the_limit_without_control_characters() {
    let unseen = UnseenName::new(format!("Bright\tfield/{}", "g".repeat(250)), BRIGHTFIELD);
    let customers = [Customer {
        name: format!("Bright\nfield {}", "c".repeat(250)),
        ..customers().remove(0)
    }];
    let sentence = unseen.to_conflict(&HOSTS, &customers).sentence;
    for text in sentence.values() {
        assert!(text.chars().count() <= MAX_SENTENCE, "{text}");
        assert!(text.ends_with('.'), "whole: {text}");
        assert!(!text.chars().any(char::is_control), "{text:?}");
        // The name cut to 80 characters, the customer's to 60.
        assert!(
            text.contains(&format!(" Bright field/{}…, ", "g".repeat(66))),
            "{text}"
        );
        assert!(
            text.contains(&format!(" Bright field {}… ", "c".repeat(46))),
            "{text}"
        );
    }
}

fn between(i: usize) -> ConflictBetweenCustomers {
    ConflictBetweenCustomers {
        thing: format!("host-{i}"),
        names: vec![
            CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
        ],
    }
}

#[test]
fn the_names_no_longer_seen_come_first_and_the_list_keeps_within_the_limit() {
    let unseen = [
        UnseenName::new("Brightfield/Offices", BRIGHTFIELD),
        UnseenName::new("Harbor Lane", HARBOR),
    ];
    let found: Vec<ConflictBetweenCustomers> = (0..1200).map(between).collect();

    let report = conflicts::report(&unseen, &found[..3], &HOSTS, &customers());
    let english: Vec<&str> = report.iter().map(|c| c.sentence["en"].as_str()).collect();
    assert_eq!(english.len(), 5);
    assert!(english[0].starts_with("The host group Brightfield/Offices, "));
    assert!(english[1].starts_with("The host group Harbor Lane, "));
    assert!(english[2].starts_with("The host host-0 "));

    // Past the limit, the hosts left out are counted as before.
    let report = conflicts::report(&unseen, &found, &HOSTS, &customers());
    assert_eq!(report.len(), MAX_CONFLICTS);
    assert!(report[998].sentence["en"].starts_with("The host host-996 "));
    assert_eq!(
        report[999].sentence["en"],
        "203 more hosts are in host groups of different customers and are neither imported \
         nor updated; the list shows the first 999."
    );

    // Names no longer seen left out too are counted with them, as conflicts.
    let many: Vec<UnseenName> = (0..1000)
        .map(|i| UnseenName::new(format!("Group {i:04}"), BRIGHTFIELD))
        .collect();
    let report = conflicts::report(&many, &found[..5], &HOSTS, &customers());
    assert_eq!(report.len(), MAX_CONFLICTS);
    assert!(report[998].sentence["en"].starts_with("The host group Group 0998, "));
    assert_eq!(
        report[999].sentence["en"],
        "6 more conflicts are left out; the list shows the first 999."
    );
    assert_eq!(
        report[999].sentence["it"],
        "Altri 6 conflitti sono esclusi; l'elenco mostra i primi 999."
    );

    // Without names no longer seen, the list is the one between customers.
    assert_eq!(
        conflicts::report(&[], &found, &HOSTS, &customers()),
        conflicts::between_customers(&found, &HOSTS, &customers())
    );
}
