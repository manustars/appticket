//! Who covers each name of an add-on's system, from the customers' external references and the
//! offboarded customers' (docs/domain-rules.md, "Add-ons"), and where a thing of the system goes
//! from the names it is in.

use hd_addon_sdk::api::{Customer, ExternalReference};
use hd_addon_sdk::coverage::{Cover, Coverage, CoveredName, Nesting, Placement, UnseenName};
use hd_addon_sdk::{SystemName, SystemNames};
use uuid::Uuid;

const BRIGHTFIELD: Uuid = Uuid::from_u128(0x0e7b_6a52_5d0f_4d5e_8a8e_3f2b_1c0d_9e8f);
const HARBOR: Uuid = Uuid::from_u128(0x1f8c_7b63_6e10_4e6f_9b9f_4a3c_2d1e_0f90);

fn customer(id: Uuid, name: &str, references: &[(&str, &str)]) -> Customer {
    Customer {
        id,
        name: name.to_owned(),
        is_help_desk: false,
        domains: vec![],
        external_references: references
            .iter()
            .map(|(system, name)| reference(system, name))
            .collect(),
    }
}

fn reference(system: &str, name: &str) -> ExternalReference {
    ExternalReference {
        system: system.to_owned(),
        name: name.to_owned(),
    }
}

/// Who covers each of `names`, by name.
fn covering<'a>(coverage: &Coverage, names: &[&'a str]) -> Vec<(&'a str, Option<Cover>)> {
    names
        .iter()
        .map(|name| (*name, coverage.of(name)))
        .collect()
}

#[test]
fn names_that_do_not_nest_are_each_covered_by_their_own_reference_alone() {
    let names = [
        "Brightfield",
        "Harbor Lane",
        // The core takes a name once ignoring case.
        "brightfield",
        // Without nesting, a `/` is part of the name.
        "Lab/Annex",
        "Lab",
        "Old Quay",
    ];
    let customers = [
        customer(
            BRIGHTFIELD,
            "Brightfield",
            &[("meshcentral", "BRIGHTFIELD"), ("MeshCentral", "Lab")],
        ),
        customer(HARBOR, "Harbor Lane", &[("Ledger", "Harbor Lane")]),
    ];
    let offboarded = [reference("MeshCentral", "old quay")];
    let coverage = Coverage::new("MeshCentral", names, Nesting::Flat, &customers, &offboarded);

    assert_eq!(
        coverage.name_list(),
        SystemNames {
            system: "MeshCentral".into(),
            names: vec![
                SystemName::top("Brightfield"),
                SystemName::top("Harbor Lane"),
                SystemName::top("Lab"),
                SystemName::top("Lab/Annex"),
                SystemName::top("Old Quay"),
            ],
        }
    );
    assert_eq!(
        covering(&coverage, &names),
        [
            ("Brightfield", Some(Cover::Customer(BRIGHTFIELD))),
            // A reference of another system covers nothing here.
            ("Harbor Lane", None),
            ("brightfield", Some(Cover::Customer(BRIGHTFIELD))),
            ("Lab/Annex", None),
            ("Lab", Some(Cover::Customer(BRIGHTFIELD))),
            ("Old Quay", Some(Cover::Offboarded)),
        ]
    );
    assert_eq!(coverage.offboarded_names(), ["Old Quay"]);
}

#[test]
fn names_nested_by_a_separator_are_listed_in_the_nearest_name_the_list_has() {
    let coverage = Coverage::new(
        "Watchtower",
        [
            "Brightfield/Offices/Floor 2",
            "Brightfield",
            "Harbor Lane/Docks/Crane",
            "Harbor Lane",
            "Linux servers",
            "linux servers",
        ],
        Nesting::BySeparator('/'),
        &[],
        &[],
    );
    assert_eq!(
        coverage.name_list(),
        SystemNames {
            system: "Watchtower".into(),
            names: vec![
                SystemName::top("Brightfield"),
                // Brightfield/Offices is not listed: Floor 2 is nested in Brightfield.
                SystemName::nested_in("Brightfield/Offices/Floor 2", "Brightfield"),
                SystemName::top("Harbor Lane"),
                SystemName::nested_in("Harbor Lane/Docks/Crane", "Harbor Lane"),
                SystemName::top("Linux servers"),
            ],
        }
    );
}

/// The cases of the core's own coverage of a name list (core/src/name_lists.rs), so that an add-on
/// imports what its state shows as covered.
#[test]
fn a_nested_name_is_covered_by_its_own_reference_or_the_nearest_one_above() {
    let names = [
        "Brightfield",
        "Brightfield/Offices",
        "Brightfield/Offices/Floor 2",
        "Brightfield/Docks",
        "Brightfield/Docks/Crane",
        "Brightfield/Archive",
        "Brightfield/Archive/Rack",
        "Unclaimed",
        "Unclaimed/Lab",
        "Unclaimed/Annex",
        "Elsewhere",
        // A reference to a name the list does not have covers nothing nested in it by spelling.
        "Gone/Shelf",
    ];
    let customers = [
        customer(
            BRIGHTFIELD,
            "Brightfield",
            &[
                // Systems and names compared ignoring case.
                ("watchtower", "brightfield"),
                // A name nested in Brightfield that the same customer has too.
                ("Watchtower", "Brightfield/Offices"),
                // A name nested in one no customer has.
                ("Watchtower", "Unclaimed/Lab"),
                // A name of another system.
                ("Ledger", "Elsewhere"),
                ("Watchtower", "Gone"),
            ],
        ),
        // A name nested in Brightfield another customer has.
        customer(
            HARBOR,
            "Harbor Lane",
            &[("Watchtower", "Brightfield/Docks")],
        ),
    ];
    // A name nested in Brightfield a customer since offboarded has.
    let offboarded = [reference("Watchtower", "Brightfield/Archive")];
    let brightfield = Some(Cover::Customer(BRIGHTFIELD));
    let harbor = Some(Cover::Customer(HARBOR));
    let expected = [
        ("Brightfield", brightfield.clone()),
        ("Brightfield/Offices", brightfield.clone()),
        ("Brightfield/Offices/Floor 2", brightfield.clone()),
        ("Brightfield/Docks", harbor.clone()),
        ("Brightfield/Docks/Crane", harbor),
        ("Brightfield/Archive", Some(Cover::Offboarded)),
        ("Brightfield/Archive/Rack", Some(Cover::Offboarded)),
        ("Unclaimed", None),
        ("Unclaimed/Lab", brightfield),
        ("Unclaimed/Annex", None),
        ("Elsewhere", None),
        ("Gone/Shelf", None),
    ];

    // The names may come in any order.
    let mut reversed = names;
    reversed.reverse();
    for given in [names, reversed] {
        let coverage = Coverage::new(
            "Watchtower",
            given,
            Nesting::BySeparator('/'),
            &customers,
            &offboarded,
        );
        assert_eq!(covering(&coverage, &names), expected);
        assert_eq!(
            coverage.offboarded_names(),
            ["Brightfield/Archive", "Brightfield/Archive/Rack"]
        );
        // A name the list does not have.
        assert_eq!(coverage.of("Brightfield/Lobby"), None);
    }
}

#[test]
fn a_name_given_twice_ignoring_case_is_covered_as_the_one_listed() {
    let customers = [customer(
        BRIGHTFIELD,
        "Brightfield",
        &[("Watchtower", "Brightfield")],
    )];
    let names = ["Brightfield", "BRIGHTFIELD/Offices", "brightfield"];
    let coverage = Coverage::new(
        "Watchtower",
        names,
        Nesting::BySeparator('/'),
        &customers,
        &[],
    );
    for name in names {
        assert_eq!(
            coverage.of(name),
            Some(Cover::Customer(BRIGHTFIELD)),
            "{name}"
        );
    }
    assert_eq!(
        coverage.name_list().names,
        [
            SystemName::top("Brightfield"),
            SystemName::nested_in("BRIGHTFIELD/Offices", "Brightfield"),
        ]
    );
}

#[test]
fn a_thing_goes_to_the_one_customer_its_names_are_covered_by() {
    let customers = [
        customer(BRIGHTFIELD, "Brightfield", &[("Watchtower", "Brightfield")]),
        customer(HARBOR, "Harbor Lane", &[("Watchtower", "Harbor Lane")]),
    ];
    let offboarded = [reference("Watchtower", "Brightfield/Archive")];
    let coverage = Coverage::new(
        "Watchtower",
        [
            "Brightfield",
            "Brightfield/Offices",
            "Brightfield/Archive",
            "Harbor Lane",
            "Linux servers",
        ],
        Nesting::BySeparator('/'),
        &customers,
        &offboarded,
    );

    // Two names of one customer, and a name no customer has beside one it has.
    assert_eq!(
        coverage.place(["Brightfield", "Brightfield/Offices"]),
        Placement::Customer(BRIGHTFIELD)
    );
    assert_eq!(
        coverage.place(["Linux servers", "Harbor Lane"]),
        Placement::Customer(HARBOR)
    );
    assert_eq!(coverage.place(["Linux servers"]), Placement::Uncovered);
    assert_eq!(coverage.place([] as [&str; 0]), Placement::Uncovered);
    assert_eq!(
        coverage.place(["Brightfield/Archive"]),
        Placement::Offboarded
    );
    // Two customers, or a customer and an offboarded one: the names covered, in name order.
    assert_eq!(
        coverage.place(["Linux servers", "Harbor Lane", "Brightfield/Offices"]),
        Placement::Conflict(vec![
            CoveredName::new("Brightfield/Offices", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Harbor Lane", Cover::Customer(HARBOR)),
        ])
    );
    assert_eq!(
        coverage.place(["Brightfield/Archive", "Brightfield"]),
        Placement::Conflict(vec![
            CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Brightfield/Archive", Cover::Offboarded),
        ])
    );
    // A name not among those given, such as one created meanwhile, is left out.
    assert_eq!(
        coverage.place(["Brightfield/Lobby", "Harbor Lane"]),
        Placement::Customer(HARBOR)
    );
}

#[test]
fn a_name_an_active_customer_has_that_the_addon_does_not_see_is_unseen() {
    let customers = [
        customer(
            BRIGHTFIELD,
            "Brightfield",
            &[
                ("Watchtower", "Brightfield"),
                // Deleted, or the add-on lost access to it.
                ("Watchtower", "Brightfield/Offices"),
                // Seen, spelled otherwise.
                ("watchtower", "brightfield/LAB"),
                // A name of another system.
                ("Ledger", "Brightfield/Archive"),
            ],
        ),
        customer(HARBOR, "Harbor Lane", &[("Watchtower", "Harbor Lane")]),
    ];
    // An offboarded customer's name that is gone is nobody's to leave alone.
    let offboarded = [reference("Watchtower", "Old Quay")];
    let coverage = Coverage::new(
        "Watchtower",
        ["Brightfield", "Brightfield/Lab", "Linux servers"],
        Nesting::BySeparator('/'),
        &customers,
        &offboarded,
    );
    assert_eq!(
        coverage.unseen(),
        [
            UnseenName::new("Brightfield/Offices", BRIGHTFIELD),
            UnseenName::new("Harbor Lane", HARBOR),
        ]
    );
    // What the add-on sees is covered as before; what it does not see is no name of its list.
    assert_eq!(
        coverage.of("Brightfield/Lab"),
        Some(Cover::Customer(BRIGHTFIELD))
    );
    assert_eq!(coverage.of("Harbor Lane"), None);

    let all_seen = Coverage::new(
        "Watchtower",
        [
            "Brightfield",
            "Brightfield/Offices",
            "Brightfield/Lab",
            "Harbor Lane",
        ],
        Nesting::BySeparator('/'),
        &customers,
        &offboarded,
    );
    assert_eq!(all_seen.unseen(), []);
}

#[test]
fn a_thing_in_names_that_do_not_nest_goes_by_each_name_s_own_reference() {
    let customers = [
        customer(
            BRIGHTFIELD,
            "Brightfield",
            &[("MeshCentral", "Brightfield")],
        ),
        customer(
            HARBOR,
            "Harbor Lane",
            &[("MeshCentral", "Brightfield/Docks")],
        ),
    ];
    let coverage = Coverage::new(
        "MeshCentral",
        ["Brightfield", "Brightfield/Docks", "Brightfield/Lab"],
        Nesting::Flat,
        &customers,
        &[],
    );
    assert_eq!(coverage.place(["Brightfield/Lab"]), Placement::Uncovered);
    assert_eq!(
        coverage.place(["Brightfield/Docks"]),
        Placement::Customer(HARBOR)
    );
    assert_eq!(
        coverage.place(["Brightfield", "Brightfield/Docks"]),
        Placement::Conflict(vec![
            CoveredName::new("Brightfield", Cover::Customer(BRIGHTFIELD)),
            CoveredName::new("Brightfield/Docks", Cover::Customer(HARBOR)),
        ])
    );
}
