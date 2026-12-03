//! The catalog round (`catalog::Round`) against a small fake of the core on a local port, which
//! answers each call as the test sets it up and records the calls that change something.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hd_addon_sdk::api::{Customer, SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::catalog::{Refusal, Round, Summary};
use hd_addon_sdk::conflicts::{English, Gender, Italian, MAX_CONFLICTS, Noun, Terms};
use hd_addon_sdk::coverage::UnseenName;
use hd_addon_sdk::{Client, Conflict};
use serde_json::{Value, json};
use uuid::Uuid;

/// The add-on the token belongs to.
const ME: &str = "watchtower";
const BRIGHTFIELD: Uuid = Uuid::from_u128(0xb1);
const HARBOR: Uuid = Uuid::from_u128(0xb2);

/// How the fake core answers, and what it was asked to change.
#[derive(Default)]
struct Fake {
    /// The active assets of each customer, as the core lists them.
    assets: HashMap<Uuid, Vec<Value>>,
    /// Customers whose assets the core fails to list.
    failing: HashSet<Uuid>,
    /// The answer to supplying the asset with this reference; otherwise 201, a new asset.
    supplied: HashMap<String, (StatusCode, Value)>,
    /// Assets whose retirement or unlinking the core refuses.
    refused: HashSet<Uuid>,
    /// Whether the core refuses the list of conflicts.
    refuse_conflicts: bool,
    /// The calls that change something, in order: `supply <reference>`, `retire <id>`,
    /// `unlink <id>`, `conflicts <body>`.
    calls: Vec<String>,
}

type Shared = Arc<Mutex<Fake>>;

fn refusal(sentence: &str) -> (StatusCode, Value) {
    (StatusCode::CONFLICT, json!({ "error": sentence }))
}

async fn assets(
    State(fake): State<Shared>,
    Path(customer): Path<Uuid>,
) -> (StatusCode, Json<Value>) {
    let fake = fake.lock().unwrap();
    if fake.failing.contains(&customer) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "The database does not answer."})),
        );
    }
    let list = fake.assets.get(&customer).cloned().unwrap_or_default();
    (StatusCode::OK, Json(Value::Array(list)))
}

async fn supply(State(fake): State<Shared>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    let mut fake = fake.lock().unwrap();
    let reference = body["reference"].as_str().unwrap().to_owned();
    fake.calls.push(format!("supply {reference}"));
    let (status, answer) = fake.supplied.get(&reference).cloned().unwrap_or_else(|| {
        let customer = body["customer_id"].as_str().unwrap().parse().unwrap();
        (
            StatusCode::CREATED,
            asset(Uuid::new_v4(), customer, &reference, Some(ME)),
        )
    });
    (status, Json(answer))
}

async fn change(fake: &Shared, call: &str, id: Uuid) -> (StatusCode, Json<Value>) {
    let mut fake = fake.lock().unwrap();
    fake.calls.push(format!("{call} {id}"));
    if fake.refused.contains(&id) {
        let (status, body) = refusal("The asset is not one the add-on can change.");
        return (status, Json(body));
    }
    (StatusCode::NO_CONTENT, Json(Value::Null))
}

async fn conflicts(
    State(fake): State<Shared>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut fake = fake.lock().unwrap();
    fake.calls.push(format!("conflicts {}", body["conflicts"]));
    if fake.refuse_conflicts {
        let (status, body) = refusal("A conflict has no sentence.");
        return (status, Json(body));
    }
    (StatusCode::NO_CONTENT, Json(Value::Null))
}

impl Fake {
    /// Serves the fake core: a client of it, and the fake to read the calls from afterwards.
    async fn start(self) -> (Client, Shared) {
        let shared: Shared = Arc::new(Mutex::new(self));
        let app = Router::new()
            .route("/api/addon/customers/{id}/assets", get(assets))
            .route("/api/addon/assets", post(supply))
            .route(
                "/api/addon/assets/{id}/retire",
                post(
                    |State(fake): State<Shared>, Path(id): Path<Uuid>| async move {
                        change(&fake, "retire", id).await
                    },
                ),
            )
            .route(
                "/api/addon/assets/{id}/unlink",
                post(
                    |State(fake): State<Shared>, Path(id): Path<Uuid>| async move {
                        change(&fake, "unlink", id).await
                    },
                ),
            )
            .route("/api/addon/conflicts", put(conflicts))
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        (
            Client::new(&url, "token-of-the-test-addon").unwrap(),
            shared,
        )
    }
}

/// An active asset as the core lists it, with the reading add-on's reference, coming from
/// `source`.
fn asset(id: Uuid, customer: Uuid, reference: &str, source: Option<&str>) -> Value {
    json!({"id": id, "customer_id": customer, "kind": "Server", "name": reference,
        "serial_number": null, "site": null, "source_addon": source, "reference": reference,
        "linked_addons": if source == Some(ME) { json!([]) } else { json!([ME]) },
        "retired_at": null})
}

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

fn wanted(reference: &str, customer: Uuid) -> SuppliedAsset {
    SuppliedAsset {
        reference: reference.to_owned(),
        customer_id: customer,
        details: SuppliedDetails {
            kind: "Server".into(),
            name: reference.to_owned(),
            serial_number: None,
            hardware_uuid: None,
            site: None,
        },
    }
}

/// The counts of a summary, refusals counted: created, updated, proposed, retired, unlinked,
/// refused.
fn counts(summary: &Summary) -> (usize, usize, usize, usize, usize, usize) {
    (
        summary.created,
        summary.updated,
        summary.proposed,
        summary.retired,
        summary.unlinked,
        summary.refused.len(),
    )
}

fn calls(fake: &Shared) -> Vec<String> {
    fake.lock().unwrap().calls.clone()
}

/// The sentences of the conflicts a `conflicts <body>` call replaced the list with.
fn reported(call: &str) -> Vec<Value> {
    let list: Value = serde_json::from_str(call.strip_prefix("conflicts ").unwrap()).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|c| c["sentence"].clone())
        .collect()
}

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

#[tokio::test]
async fn the_round_supplies_every_asset_the_addon_wants_and_counts_what_the_core_did() {
    let own = Uuid::from_u128(0xa1);
    let matched = Uuid::from_u128(0xa2);
    let mut fake = Fake::default();
    fake.assets
        .insert(BRIGHTFIELD, vec![asset(own, BRIGHTFIELD, "10@b", Some(ME))]);
    fake.supplied.insert(
        "10@b".into(),
        (StatusCode::OK, asset(own, BRIGHTFIELD, "10@b", Some(ME))),
    );
    fake.supplied.insert(
        "12@h".into(),
        (
            StatusCode::ACCEPTED,
            json!({"id": Uuid::from_u128(0xc1), "addon": ME, "reference": "12@h",
                "customer_id": HARBOR, "name": "12@h", "serial_number": null,
                "matched_by": "name", "asset_id": matched, "asset_name": "12@h",
                "created_at": "2026-11-27T09:00:00Z"}),
        ),
    );
    let (core, fake) = fake.start().await;
    let customers = customers();

    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![
            wanted("10@b", BRIGHTFIELD),
            wanted("11@b", BRIGHTFIELD),
            wanted("12@h", HARBOR),
        ],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap();

    assert_eq!(counts(&summary), (1, 1, 1, 0, 0, 0), "{summary:?}");
    assert_eq!(
        calls(&fake),
        ["supply 10@b", "supply 11@b", "supply 12@h", "conflicts []"]
    );
}

#[tokio::test]
async fn an_asset_the_addon_is_linked_to_is_left_as_it_is_until_its_source_retires_it() {
    let linked = Uuid::from_u128(0xa3);
    let retired_meanwhile = Uuid::from_u128(0xa4);
    let mut fake = Fake::default();
    // Agents linked the add-on's 20@b to an asset entered by hand.
    fake.assets
        .insert(BRIGHTFIELD, vec![asset(linked, BRIGHTFIELD, "20@b", None)]);
    // The source of the asset 21@b reaches retired it since: the customer no longer lists it.
    let mut retired = asset(retired_meanwhile, BRIGHTFIELD, "21@b", Some("netscope"));
    retired["retired_at"] = json!("2026-11-28T10:00:00Z");
    fake.supplied
        .insert("21@b".into(), (StatusCode::OK, retired));
    let (core, fake) = fake.start().await;
    let customers = customers();

    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("20@b", BRIGHTFIELD), wanted("21@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap();

    assert_eq!(counts(&summary), (0, 0, 0, 0, 1, 0), "{summary:?}");
    assert_eq!(
        calls(&fake),
        [
            "supply 21@b".to_owned(),
            format!("unlink {retired_meanwhile}"),
            "conflicts []".to_owned()
        ],
        "20@b is not supplied, nor retired"
    );
}

#[tokio::test]
async fn what_the_addon_no_longer_wants_is_retired_or_unlinked_and_what_is_in_conflict_is_left() {
    let gone = Uuid::from_u128(0xa5);
    let linked_gone = Uuid::from_u128(0xa6);
    let in_conflict = Uuid::from_u128(0xa7);
    let kept = Uuid::from_u128(0xa8);
    let mut fake = Fake::default();
    fake.assets.insert(
        BRIGHTFIELD,
        vec![
            asset(gone, BRIGHTFIELD, "30@b", Some(ME)),
            asset(linked_gone, BRIGHTFIELD, "31@b", Some("netscope")),
            asset(kept, BRIGHTFIELD, "33@b", Some(ME)),
        ],
    );
    // The things 32 and 34 are now in names of two customers, Harbor Lane's no more: their
    // assets stay as they are, the one the add-on is linked to included.
    fake.assets.insert(
        HARBOR,
        vec![
            asset(in_conflict, HARBOR, "32@h", Some(ME)),
            asset(Uuid::from_u128(0xad), HARBOR, "34", Some("netscope")),
        ],
    );
    fake.supplied.insert(
        "33@b".into(),
        (StatusCode::OK, asset(kept, BRIGHTFIELD, "33@b", Some(ME))),
    );
    let (core, fake) = fake.start().await;
    let customers = customers();

    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("33@b", BRIGHTFIELD)],
        // The add-on tells its references in conflict by the thing they are of, whatever their
        // customer.
        in_conflict: &|reference| {
            let thing = reference
                .split_once('@')
                .map_or(reference, |(thing, _)| thing);
            ["32", "34"].contains(&thing)
        },
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![Conflict::in_english(
            "The host 32 is in groups of two customers.",
        )],
    }
    .run(&core)
    .await
    .unwrap();

    assert_eq!(counts(&summary), (0, 1, 0, 1, 1, 0), "{summary:?}");
    let calls = calls(&fake);
    assert_eq!(calls[0], "supply 33@b");
    let mut changed = calls[1..3].to_vec();
    changed.sort();
    assert_eq!(
        changed,
        [format!("retire {gone}"), format!("unlink {linked_gone}")]
    );
    assert_eq!(
        calls[3..],
        [r#"conflicts [{"sentence":{"en":"The host 32 is in groups of two customers."}}]"#],
        "the conflicts last, and nothing else"
    );
}

#[tokio::test]
async fn a_failed_read_stops_the_round_before_anything_is_supplied_or_retired() {
    let mut fake = Fake::default();
    fake.assets.insert(
        BRIGHTFIELD,
        vec![asset(Uuid::from_u128(0xa9), BRIGHTFIELD, "40@b", Some(ME))],
    );
    fake.failing.insert(HARBOR);
    let (core, fake) = fake.start().await;
    let customers = customers();

    let failed = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("41@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap_err();

    assert_eq!(
        (failed.customer_id, failed.error.status()),
        (HARBOR, Some(503))
    );
    assert_eq!(failed.to_string(), "reading the assets of Harbor Lane");
    assert!(
        calls(&fake).is_empty(),
        "nothing supplied, retired, unlinked or replaced: {:?}",
        calls(&fake)
    );
}

#[tokio::test]
async fn the_calls_the_core_refuses_are_counted_and_the_round_goes_on() {
    let unretirable = Uuid::from_u128(0xaa);
    let unlinkable = Uuid::from_u128(0xab);
    let refused_asset = Uuid::from_u128(0xac);
    let mut fake = Fake::default();
    fake.assets.insert(
        BRIGHTFIELD,
        vec![
            asset(unretirable, BRIGHTFIELD, "50@b", Some(ME)),
            asset(refused_asset, BRIGHTFIELD, "51@b", Some(ME)),
            asset(unlinkable, BRIGHTFIELD, "53@b", Some("netscope")),
        ],
    );
    fake.supplied.insert(
        "51@b".into(),
        refusal("The kind Toaster is not in the list."),
    );
    fake.refused.extend([unretirable, unlinkable]);
    fake.refuse_conflicts = true;
    let (core, fake) = fake.start().await;
    let customers = customers();

    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("51@b", BRIGHTFIELD), wanted("52@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap();

    assert_eq!(counts(&summary), (1, 0, 0, 0, 0, 4), "{summary:?}");
    let mut refused: Vec<(&str, &str)> = summary
        .refused
        .iter()
        .map(|refusal| match refusal {
            Refusal::Supply { reference, .. } => ("supply", reference.as_str()),
            Refusal::Retire { reference, .. } => ("retire", reference.as_str()),
            Refusal::Unlink { reference, .. } => ("unlink", reference.as_str()),
            Refusal::Conflicts { .. } => ("conflicts", ""),
        })
        .collect();
    assert_eq!(refused[0], ("supply", "51@b"));
    assert_eq!(refused[3], ("conflicts", ""), "the conflicts last");
    // The assets no longer wanted come in no order.
    refused[1..3].sort();
    assert_eq!(refused[1..3], [("retire", "50@b"), ("unlink", "53@b")]);
    let Refusal::Supply { error, .. } = &summary.refused[0] else {
        unreachable!()
    };
    assert_eq!(
        error.to_string(),
        "the core answered 409: The kind Toaster is not in the list."
    );
    let mut calls = calls(&fake);
    calls[2..4].sort();
    assert_eq!(
        calls,
        [
            "supply 51@b".to_owned(),
            "supply 52@b".to_owned(),
            format!("retire {unretirable}"),
            format!("unlink {unlinkable}"),
            "conflicts []".to_owned()
        ],
        "an asset the core refused still counts as wanted: 51@b is not retired"
    );
}

#[tokio::test]
async fn an_asset_the_core_cannot_be_reached_for_counts_as_refused() {
    // Nothing listens on the discard port.
    let core = Client::new("http://127.0.0.1:9", "token-of-the-test-addon").unwrap();
    let summary = Round {
        addon: ME,
        customers: &[],
        assets: vec![wanted("60@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap();
    assert_eq!(counts(&summary), (0, 0, 0, 0, 0, 2), "{summary:?}");
    assert!(matches!(
        &summary.refused[..],
        [
            Refusal::Supply {
                error: hd_addon_sdk::Error::Http(_),
                ..
            },
            Refusal::Conflicts { .. }
        ]
    ));
}

#[tokio::test]
async fn while_a_name_of_a_customer_is_unseen_none_of_its_assets_is_retired_until_no_reference_has_it()
 {
    let gone = Uuid::from_u128(0xb3);
    let linked_gone = Uuid::from_u128(0xb4);
    let seen = Uuid::from_u128(0xb5);
    let other_gone = Uuid::from_u128(0xb6);
    let brightfield_assets = vec![
        // The host of 70 was in the group no longer seen; 72 is still seen.
        asset(gone, BRIGHTFIELD, "70@b", Some(ME)),
        asset(linked_gone, BRIGHTFIELD, "71@b", Some("netscope")),
        asset(seen, BRIGHTFIELD, "72@b", Some(ME)),
    ];
    let harbor_assets = vec![asset(other_gone, HARBOR, "73@h", Some(ME))];
    let fake = || {
        let mut fake = Fake::default();
        fake.assets.insert(BRIGHTFIELD, brightfield_assets.clone());
        fake.assets.insert(HARBOR, harbor_assets.clone());
        fake.supplied.insert(
            "72@b".into(),
            (StatusCode::OK, asset(seen, BRIGHTFIELD, "72@b", Some(ME))),
        );
        fake
    };
    let customers = customers();
    let unseen = [UnseenName::new("Brightfield/Offices", BRIGHTFIELD)];

    let (core, calls_made) = fake().start().await;
    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("72@b", BRIGHTFIELD), wanted("74@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &unseen,
        terms: &HOSTS,
        // A conflict of the add-on's own, such as a host in names of two customers.
        conflicts: vec![Conflict::in_english(
            "The host 75 is in groups of two customers.",
        )],
    }
    .run(&core)
    .await
    .unwrap();
    // Brightfield's assets are supplied and updated, none retired or unlinked; another
    // customer's are retired as before.
    assert_eq!(counts(&summary), (1, 1, 0, 1, 0, 0), "{summary:?}");
    let made = calls(&calls_made);
    assert_eq!(
        made[..3],
        [
            "supply 72@b".to_owned(),
            "supply 74@b".to_owned(),
            format!("retire {other_gone}"),
        ]
    );
    // The round reports the name it was told it no longer sees, in English and Italian, before
    // the add-on's own conflicts.
    assert_eq!(
        reported(&made[3]),
        [
            json!({
                "en": "The host group Brightfield/Offices, which Brightfield has as an external \
                       reference, is no longer visible: it was deleted, or the add-on lost access \
                       to it. Meanwhile no asset of Brightfield is retired; if it was deleted, \
                       remove its external reference.",
                "it": "Il gruppo di host Brightfield/Offices, che Brightfield ha come riferimento \
                       esterno, non è più visibile: è stato eliminato, oppure l'add-on non vi ha \
                       più accesso. Nel frattempo nessun asset di Brightfield viene dismesso; se è \
                       stato eliminato, rimuoverne il riferimento esterno."
            }),
            json!({"en": "The host 75 is in groups of two customers."}),
        ]
    );

    // Once no external reference has the name, what left the system is retired.
    let (core, calls_made) = fake().start().await;
    let summary = Round {
        addon: ME,
        customers: &customers,
        assets: vec![wanted("72@b", BRIGHTFIELD)],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&core)
    .await
    .unwrap();
    assert_eq!(counts(&summary), (0, 1, 0, 2, 1, 0), "{summary:?}");
    let calls = calls(&calls_made);
    let mut changed = calls[1..4].to_vec();
    changed.sort();
    assert_eq!(
        (calls.len(), changed),
        (
            5,
            vec![
                format!("retire {gone}"),
                format!("retire {other_gone}"),
                format!("unlink {linked_gone}"),
            ]
        )
    );
}

#[tokio::test]
async fn the_names_no_longer_seen_and_the_addon_s_conflicts_keep_within_the_limit() {
    let unseen = [
        UnseenName::new("Brightfield/Offices", BRIGHTFIELD),
        UnseenName::new("Harbor Lane", HARBOR),
    ];
    let own = |n: usize| -> Vec<Conflict> {
        (0..n)
            .map(|i| Conflict::in_english(format!("The host {i} is in groups of two customers.")))
            .collect()
    };
    let round = |conflicts: Vec<Conflict>| {
        let customers = customers();
        let unseen = &unseen;
        async move {
            let (core, fake) = Fake::default().start().await;
            Round {
                addon: ME,
                customers: &customers,
                assets: vec![],
                in_conflict: &|_| false,
                unseen,
                terms: &HOSTS,
                conflicts,
            }
            .run(&core)
            .await
            .unwrap();
            reported(&calls(&fake)[0])
        }
    };

    // Up to the limit, every conflict is listed.
    let listed = round(own(MAX_CONFLICTS - 2)).await;
    assert_eq!(listed.len(), MAX_CONFLICTS);
    assert_eq!(
        listed[999],
        json!({"en": "The host 997 is in groups of two customers."})
    );

    // Past it, the last one counts the conflicts left out.
    let listed = round(own(MAX_CONFLICTS)).await;
    assert_eq!(listed.len(), MAX_CONFLICTS);
    assert!(
        listed[1]["en"]
            .as_str()
            .unwrap()
            .starts_with("The host group Harbor Lane, ")
    );
    assert_eq!(
        listed[998],
        json!({"en": "The host 996 is in groups of two customers."})
    );
    assert_eq!(
        listed[999],
        json!({
            "en": "3 more conflicts are left out; the list shows the first 999.",
            "it": "Altri 3 conflitti sono esclusi; l'elenco mostra i primi 999."
        })
    );
}
