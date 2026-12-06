//! External references and add-on names within the customer access (ADR 0012): an agent limited to
//! Brightfield sees and changes only Brightfield's external references, reads of an add-on's name
//! list only the names Brightfield has, and maps no name of an add-on's system; Oakmont's
//! references are not found, and a refusal caused by a name of Oakmont's names "another customer".

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::addons::NAMES_WRITE;
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield and Oakmont with their external references: in Watchtower, whose names the add-on
/// watchtower lists, Brightfield has Brightfield, Brightfield/Offices and Riverside/Kiosk, nested in
/// Oakmont's Riverside, while Brightfield/Lab and Spare are names no customer has; in Ledgerly,
/// which no add-on lists, Oakmont has OAK-0007, given first and spelled LEDGERLY, and Brightfield
/// BRF-0042; Tillbook only Oakmont uses.
struct References {
    admin: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    /// Brightfield's BRF-0042 in Ledgerly.
    brightfield_ledgerly: Uuid,
    /// Oakmont's OAK-0007 in Ledgerly.
    oakmont_ledgerly: Uuid,
    /// Brightfield's Brightfield/Offices in Watchtower.
    brightfield_offices: Uuid,
}

async fn references(db: &PgPool) -> References {
    let admin = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let watchtower = addon(db, &admin, "watchtower", &[NAMES_WRITE]).await;
    let (status, json) = watchtower
        .call(
            "PUT",
            "/api/addon/names",
            Some(json!({"system": "Watchtower", "names": [
                {"name": "Brightfield"},
                {"name": "Brightfield/Offices", "parent": "Brightfield"},
                {"name": "Brightfield/Lab", "parent": "Brightfield"},
                {"name": "Riverside"},
                {"name": "Riverside/Kiosk", "parent": "Riverside"},
                {"name": "Spare"}
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let mut added = Vec::new();
    for (customer, system, name) in [
        (oakmont, "LEDGERLY", "OAK-0007"),
        (brightfield, "Ledgerly", "BRF-0042"),
        (oakmont, "Tillbook", "OAK-1"),
        (oakmont, "Watchtower", "Riverside"),
        (brightfield, "Watchtower", "Brightfield"),
        (brightfield, "Watchtower", "Brightfield/Offices"),
        (brightfield, "Watchtower", "Riverside/Kiosk"),
    ] {
        let (status, json) = admin
            .call(
                "POST",
                &format!("/api/customers/{customer}/external-references"),
                Some(json!({"system": system, "name": name})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{name} in {system}: {json}");
        added.push(json["id"].as_str().unwrap().parse().unwrap());
    }
    References {
        admin,
        brightfield,
        oakmont,
        brightfield_ledgerly: added[1],
        oakmont_ledgerly: added[0],
        brightfield_offices: added[5],
    }
}

/// A customer's external references as its page lists them to `agent`: (system, name).
async fn listed(agent: &Client, customer: Uuid) -> Vec<(String, String)> {
    agent.get(&format!("/api/customers/{customer}")).await["external_references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["system"].as_str().unwrap().to_owned(),
                r["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn add_to(customer: Uuid) -> String {
    format!("/api/customers/{customer}/external-references")
}

fn remove(reference: Uuid) -> String {
    format!("/api/external-references/{reference}")
}

/// Oakmont's external references are not found for Lena, limited to Brightfield, whether her role
/// manages customers or not: its page, adding a reference to it and removing one of its references
/// get the very answer given for a customer and a reference that do not exist, a "not found" that
/// comes before her role's refusal, and nothing changes of Oakmont. Omar, with access to all
/// customers, adds a reference to Oakmont and removes it, as before.
#[sqlx::test]
async fn external_references_of_a_customer_outside_the_access_are_not_found(db: PgPool) {
    let r = references(&db).await;
    let before = listed(&r.admin, r.oakmont).await;
    let brightfield_only = CustomerAccess::Only(vec![r.brightfield]);
    let new = json!({"system": "Ledgerly", "name": "OAK-0008"});
    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCustomers][..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        for (method, oakmont_uri, missing_uri, body) in [
            (
                "GET",
                format!("/api/customers/{}", r.oakmont),
                format!("/api/customers/{}", Uuid::new_v4()),
                None,
            ),
            (
                "POST",
                add_to(r.oakmont),
                add_to(Uuid::new_v4()),
                Some(new.clone()),
            ),
            (
                "DELETE",
                remove(r.oakmont_ledgerly),
                remove(Uuid::new_v4()),
                None,
            ),
        ] {
            let refused = limited.call(method, &oakmont_uri, body.clone()).await;
            assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_uri}");
            assert_eq!(
                refused,
                limited.call(method, &missing_uri, body).await,
                "{method} {oakmont_uri} by {email}"
            );
            assert!(
                !refused.1.to_string().contains("Oakmont"),
                "{method} {oakmont_uri}: {refused:?}"
            );
        }
    }
    assert_eq!(
        listed(&r.admin, r.oakmont).await,
        before,
        "Oakmont unchanged"
    );

    let omar = agent_with(
        &db,
        "omar@northgate.test",
        &[Permission::ManageCustomers],
        &CustomerAccess::All,
    )
    .await;
    let (status, json) = omar.call("POST", &add_to(r.oakmont), Some(new)).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let added: Uuid = json["id"].as_str().unwrap().parse().unwrap();
    let (status, json) = omar.call("DELETE", &remove(added), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(listed(&r.admin, r.oakmont).await, before);
}

/// The name lists and the systems offered, as each agent reads them: Lena, limited to Brightfield,
/// whether her role manages customers or not, reads of Watchtower's list only the names Brightfield
/// has, Riverside/Kiosk at the top since the name it is nested in is not hers to read, and none of
/// Oakmont's or of those no customer has; she is offered the systems Brightfield's references are
/// in, spelled as Brightfield's first one, and not Tillbook, which only Oakmont uses. Nothing she
/// reads names Oakmont, its names or its spelling LEDGERLY. Nell, with no customer, reads the list without names and no system. Omar,
/// with access to all customers, reads every name and system, as before.
#[sqlx::test]
async fn a_limited_agent_reads_only_the_names_and_systems_of_their_customers(db: PgPool) {
    let r = references(&db).await;
    let brightfield = json!({"id": r.brightfield, "name": "Brightfield", "is_help_desk": false});
    let oakmont = json!({"id": r.oakmont, "name": "Oakmont", "is_help_desk": false});
    let brightfield_only = CustomerAccess::Only(vec![r.brightfield]);
    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCustomers][..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        let lists = limited.get("/api/external-references/names").await;
        assert_eq!(lists.as_array().unwrap().len(), 1, "{lists}");
        assert_eq!(
            (&lists[0]["addon"], &lists[0]["system"]),
            (&json!("watchtower"), &json!("Watchtower"))
        );
        assert_eq!(
            lists[0]["names"],
            json!([
                {"name": "Brightfield", "parent": null, "customer": brightfield},
                {"name": "Brightfield/Offices", "parent": "Brightfield", "customer": brightfield},
                {"name": "Riverside/Kiosk", "parent": null, "customer": brightfield}
            ]),
            "{email}"
        );
        let systems = limited.get("/api/external-references/systems").await;
        assert_eq!(systems, json!(["Ledgerly", "Watchtower"]), "{email}");
        for read in [lists, systems] {
            let read = read.to_string();
            for hidden in [
                "Oakmont",
                "\"Riverside\"",
                "Brightfield/Lab",
                "Spare",
                "Tillbook",
                "LEDGERLY",
            ] {
                assert!(!read.contains(hidden), "{hidden} in {read}");
            }
        }
    }
    // Without customers, Watchtower's list is still read, without names, so that a name of it is
    // not typed by hand.
    let nobody = agent_with(
        &db,
        "nell@northgate.test",
        &[],
        &CustomerAccess::Only(vec![]),
    )
    .await;
    let lists = nobody.get("/api/external-references/names").await;
    assert_eq!(lists.as_array().unwrap().len(), 1, "{lists}");
    assert_eq!(
        (&lists[0]["system"], &lists[0]["names"]),
        (&json!("Watchtower"), &json!([]))
    );
    assert_eq!(
        nobody.get("/api/external-references/systems").await,
        json!([])
    );

    let omar = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let lists = omar.get("/api/external-references/names").await;
    assert_eq!(
        lists[0]["names"],
        json!([
            {"name": "Brightfield", "parent": null, "customer": brightfield},
            {"name": "Brightfield/Lab", "parent": "Brightfield", "customer": null},
            {"name": "Brightfield/Offices", "parent": "Brightfield", "customer": brightfield},
            {"name": "Riverside", "parent": null, "customer": oakmont},
            {"name": "Riverside/Kiosk", "parent": "Riverside", "customer": brightfield},
            {"name": "Spare", "parent": null, "customer": null}
        ])
    );
    assert_eq!(
        omar.get("/api/external-references/systems").await,
        json!(["LEDGERLY", "Tillbook", "Watchtower"])
    );
}

/// Adds `name` in `system` to `customer` as `agent`: the status and the refusal, if any.
async fn add(agent: &Client, customer: Uuid, system: &str, name: &str) -> (StatusCode, Value) {
    let (status, json) = agent
        .call(
            "POST",
            &add_to(customer),
            Some(json!({"system": system, "name": name})),
        )
        .await;
    (status, json["error"].clone())
}

/// Lena, limited to Brightfield, maps on Brightfield no name of Watchtower, whose names an add-on
/// lists: whether no customer has the name yet, Oakmont has it, Brightfield has it or Watchtower
/// does not list it, she gets the very same refusal, so that what she is refused tells nothing of
/// the list; only an agent with access to all customers maps its names. In Tillbook, which no
/// add-on lists, Oakmont's reference is refused as naming "another customer", echoing what she
/// typed rather than Oakmont's spelling, and Brightfield's as naming Brightfield; nothing changes.
/// She types a reference in Ledgerly and removes Brightfield's, and once she removes
/// Brightfield/Offices she cannot give it back. Omar, with access to all customers, gets the
/// answers of before and maps Spare and Brightfield/Offices on Brightfield.
#[sqlx::test]
async fn a_name_of_an_addon_s_system_is_mapped_only_with_access_to_all_customers(db: PgPool) {
    let r = references(&db).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCustomers],
        &CustomerAccess::Only(vec![r.brightfield]),
    )
    .await;
    let (brightfields, oakmonts) = (
        listed(&r.admin, r.brightfield).await,
        listed(&r.admin, r.oakmont).await,
    );
    let listed_system = (
        StatusCode::FORBIDDEN,
        json!("Only an agent with access to all customers can map a name of an add-on's system."),
    );
    for (system, name) in [
        ("Watchtower", "Spare"),
        ("watchtower", "brightfield/lab"),
        ("Watchtower", "Riverside"),
        ("Watchtower", "Brightfield"),
        ("Watchtower", "Nowhere"),
    ] {
        assert_eq!(
            add(&lena, r.brightfield, system, name).await,
            listed_system,
            "{name} in {system}"
        );
    }
    for (system, name, refused) in [
        (
            "tillbook",
            "oak-1",
            "The name oak-1 in tillbook already belongs to another customer.",
        ),
        (
            "ledgerly",
            "brf-0042",
            "The name BRF-0042 in Ledgerly already belongs to Brightfield.",
        ),
    ] {
        assert_eq!(
            add(&lena, r.brightfield, system, name).await,
            (StatusCode::CONFLICT, json!(refused)),
            "{name} in {system}"
        );
    }
    assert_eq!(listed(&r.admin, r.brightfield).await, brightfields);
    assert_eq!(listed(&r.admin, r.oakmont).await, oakmonts);

    let (status, json) = add(&lena, r.brightfield, "Ledgerly", "BRF-0043").await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    for reference in [r.brightfield_ledgerly, r.brightfield_offices] {
        let (status, json) = lena.call("DELETE", &remove(reference), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    assert_eq!(
        add(&lena, r.brightfield, "Watchtower", "Brightfield/Offices").await,
        listed_system,
        "a listed name she removed is not given back by her"
    );
    assert_eq!(
        listed(&lena, r.brightfield).await,
        [
            ("Ledgerly", "BRF-0043"),
            ("Watchtower", "Brightfield"),
            ("Watchtower", "Riverside/Kiosk"),
        ]
        .map(|(system, name)| (system.to_owned(), name.to_owned()))
    );

    let omar = agent_with(
        &db,
        "omar@northgate.test",
        &[Permission::ManageCustomers],
        &CustomerAccess::All,
    )
    .await;
    for (system, name, refused) in [
        (
            "Watchtower",
            "Riverside",
            "The name Riverside in Watchtower already belongs to Oakmont.",
        ),
        (
            "tillbook",
            "oak-1",
            "The name OAK-1 in Tillbook already belongs to Oakmont.",
        ),
        (
            "Watchtower",
            "Nowhere",
            "The name \"Nowhere\" is not in the name list the add-on watchtower sends of \
             Watchtower.",
        ),
    ] {
        assert_eq!(
            add(&omar, r.brightfield, system, name).await,
            (StatusCode::CONFLICT, json!(refused)),
            "{name} in {system}"
        );
    }
    for name in ["Spare", "Brightfield/Offices"] {
        let (status, json) = add(&omar, r.brightfield, "Watchtower", name).await;
        assert_eq!(status, StatusCode::CREATED, "{name}: {json}");
    }
}
