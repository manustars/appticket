//! The sentences of the conflicts of names the add-on no longer sees, in English and Italian,
//! within the limits of the add-on contract (ADR 0011); the catalog round reports them
//! (tests/catalog_round.rs).

use hd_addon_sdk::api::Customer;
use hd_addon_sdk::conflicts::{English, Gender, Italian, MAX_SENTENCE, Noun, Terms};
use hd_addon_sdk::coverage::UnseenName;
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
