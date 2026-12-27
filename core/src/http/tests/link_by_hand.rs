//! Linking by hand, through the agents' API and the add-on API with the add-ons' tokens: for the
//! pair no link proposal matched, an agent who manages the catalog links the asset an add-on
//! supplied into the asset the customer already had; the add-on's reference then reaches the chosen
//! asset, as after an accepted link proposal, and the add-on's own asset is retired without it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with, crossed, ticket_id};
use crate::addons::{CATALOG_WRITE, DIRECTORY_READ};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;
use crate::tickets::TicketState;

/// The hardware UUID watchtower reads for Brightfield's front desk computer, as the core keeps it.
const FRONT_DESK_UUID: &str = "5e1c7a92-3d4b-4f86-a0e9-71b2c8d6f304";
/// The hardware UUID of another machine.
const OTHER_MACHINE_UUID: &str = "c94f2b17-8a6e-4d30-b5c1-2e7d9f0a6b48";

/// Supplies, as `addon`, the laptop of `customer` it knows by `reference` called `name`, with
/// `extra` fields; returns the status and the answer.
async fn supply(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> (StatusCode, Value) {
    let mut asset = json!({"reference": reference, "customer_id": customer, "kind": "Laptop",
        "name": name});
    asset
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    addon.call("POST", "/api/addon/assets", Some(asset)).await
}

/// Supplies, as `addon`, an asset that is created; returns its id.
async fn created(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> String {
    let (status, json) = supply(addon, customer, reference, name, extra).await;
    assert_eq!(status, StatusCode::CREATED, "{name}: {json}");
    json["id"].as_str().unwrap().to_owned()
}

/// An asset an agent enters by hand for `customer` called `name`; returns its id.
async fn by_hand(api: &Client, customer: Uuid, name: &str) -> String {
    let kind = testing::asset_kind(&api.state.db, "Laptop").await;
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{customer}/assets"),
            Some(json!({"kind_id": kind, "name": name})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Links, as `agent`, the asset `asset` into `into`; returns the status and the answer.
async fn link_into(agent: &Client, asset: &str, into: &str) -> (StatusCode, Value) {
    agent
        .call(
            "POST",
            &format!("/api/assets/{asset}/link-into"),
            Some(json!({"asset_id": into})),
        )
        .await
}

/// The asset as agents read it.
async fn read(api: &Client, asset: &str) -> Value {
    api.get(&format!("/api/assets/{asset}")).await
}

/// The names of the assets the ticket links.
async fn linked_by_ticket(api: &Client, number: i64) -> Vec<String> {
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    let mut names: Vec<String> = ticket["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

/// Links, as `api`, the asset to the ticket.
async fn link_ticket(api: &Client, number: i64, asset: &str) {
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/tickets/{number}/assets/{asset}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// Brightfield's front desk computer is WIN-3K2F8QJ1, entered by hand with no hardware UUID, and
/// PC-FRONTDESK in watchtower, with one: no key matched, and watchtower created an asset of its own.
/// An agent links watchtower's asset into the computer: watchtower's reference reaches the
/// computer from then on, as after an accepted link proposal, whatever name watchtower sends for
/// it, and its own asset is retired, saying which asset it was linked into, with no reference that
/// watchtower's next round could reach. Tickets that are not closed link the computer in its place;
/// a closed one keeps it.
#[sqlx::test]
async fn an_addon_s_asset_linked_into_another_by_hand_gives_its_reference_to_that_one(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE, DIRECTORY_READ]).await;
    let computer = by_hand(&api, brightfield, "WIN-3K2F8QJ1").await;
    let own = created(
        &watchtower,
        brightfield,
        "host-1042",
        "PC-FRONTDESK",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    // Ada holds watchtower's asset.
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/assets/{own}"),
            Some(
                json!({"kind_id": read(&api, &own).await["kind_id"], "name": "PC-FRONTDESK",
                        "holder_id": ada}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let open = testing::ticket(&db, brightfield, None, "<open@brightfield.test>").await;
    let both = testing::ticket(&db, brightfield, None, "<both@brightfield.test>").await;
    let closed = testing::ticket(&db, brightfield, None, "<closed@brightfield.test>").await;
    link_ticket(&api, open, &own).await;
    link_ticket(&api, both, &own).await;
    link_ticket(&api, both, &computer).await;
    link_ticket(&api, closed, &own).await;
    testing::set_state(&db, closed, TicketState::Closed)
        .await
        .unwrap();

    let (status, json) = link_into(&api, &own, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let chosen = read(&api, &computer).await;
    assert_eq!(
        (
            &chosen["source_addon"],
            &chosen["linked_addons"],
            &chosen["retired_at"],
            &chosen["linked_into"],
            &chosen["name"],
            &chosen["hardware_uuid"],
        ),
        (
            &Value::Null,
            &json!([{"addon": "watchtower", "addon_display_name": null, "reference": "host-1042"}]),
            &Value::Null,
            &Value::Null,
            &json!("WIN-3K2F8QJ1"),
            &Value::Null,
        ),
        "the computer is as it was, watchtower linked to it: {chosen}"
    );
    let retired = read(&api, &own).await;
    assert!(!retired["retired_at"].is_null(), "{retired}");
    assert_eq!(
        (
            &retired["source_addon"],
            &retired["reference"],
            &retired["linked_into"],
            &retired["holder"],
        ),
        (
            &json!("watchtower"),
            &Value::Null,
            &json!({"id": computer, "name": "WIN-3K2F8QJ1"}),
            &Value::Null,
        ),
        "{retired}"
    );

    // Tickets that are not closed link the computer in its place, once; the closed one keeps it.
    assert_eq!(linked_by_ticket(&api, open).await, ["WIN-3K2F8QJ1"]);
    assert_eq!(linked_by_ticket(&api, both).await, ["WIN-3K2F8QJ1"]);
    assert_eq!(linked_by_ticket(&api, closed).await, ["PC-FRONTDESK"]);

    // What watchtower's next round reads: only the computer, with its reference.
    let listed = watchtower
        .get(&format!("/api/addon/customers/{brightfield}/assets"))
        .await;
    assert_eq!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (&a["id"], &a["reference"], &a["source_addon"]))
            .collect::<Vec<_>>(),
        [(&json!(computer), &json!("host-1042"), &Value::Null)],
        "{listed}"
    );
    // Sending what the computer has reaches it and changes nothing; neither a second asset nor the
    // retired one comes back, and no proposal is recorded. What differs is refused, as for any
    // linked add-on, which leaves such assets out of what it sends.
    let (status, reached) = supply(
        &watchtower,
        brightfield,
        "host-1042",
        "win-3k2f8qj1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_eq!(
        (status, &reached["id"], &reached["retired_at"]),
        (StatusCode::OK, &json!(computer), &Value::Null),
        "{reached}"
    );
    let (status, refused) = supply(
        &watchtower,
        brightfield,
        "host-1042",
        "PC-FRONTDESK",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"],
        "The asset WIN-3K2F8QJ1 was entered by hand: watchtower is linked to it, and an add-on \
         changes only the assets it is the source of."
    );
    assert!(
        read(&api, &computer).await["hardware_uuid"].is_null(),
        "a linked add-on sets no hardware UUID"
    );
    // Its own asset, by its id, says where its reference went.
    let (status, json) = watchtower
        .call(
            "PUT",
            &format!("/api/addon/assets/{own}"),
            Some(json!({"kind": "Laptop", "name": "PC-FRONTDESK"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["error"],
        "Agents linked the asset PC-FRONTDESK into another asset, which your reference now \
         reaches: the asset is retired and has no reference."
    );
    assert!(
        api.get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await
        .as_array()
        .unwrap()
        .is_empty()
    );
    let all = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
    // The retired asset, with a source and no reference, still reads: no add-on is asked for its
    // live details, and its remote sessions list.
    assert_eq!(
        api.get(&format!("/api/assets/{own}/live-details")).await,
        json!([])
    );
    assert_eq!(
        api.get(&format!("/api/assets/{own}/remote-sessions")).await,
        json!({"remote_sessions": [], "next": null})
    );

    // Once the host leaves watchtower, it unlinks itself, again too; the computer stays.
    for _ in 0..2 {
        let (status, json) = watchtower
            .call(
                "POST",
                &format!("/api/addon/assets/{computer}/unlink"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    let chosen = read(&api, &computer).await;
    assert_eq!(
        (&chosen["linked_addons"], &chosen["retired_at"]),
        (&json!([]), &Value::Null),
        "{chosen}"
    );
    // Back in watchtower under another name, the reference is new: watchtower's own asset again,
    // not the one retired.
    let again = created(
        &watchtower,
        brightfield,
        "host-1042",
        "PC-FRONTDESK-2",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_ne!(again, own);
    assert!(!read(&api, &own).await["retired_at"].is_null());
}

/// Everything the issue refuses, with a sentence and nothing changed: an asset entered by hand,
/// the asset itself, two assets of the same add-on, an asset its add-on is already linked to,
/// assets of different customers, a retired asset on either side, two different hardware UUIDs,
/// and an offboarded customer's assets; an asset that does not exist, on either side, is not
/// found.
#[sqlx::test]
async fn linking_by_hand_refuses_what_is_not_the_same_asset_of_one_customer(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "WIN-3K2F8QJ1").await;
    let spare = by_hand(&api, brightfield, "PC-SPARE").await;
    let retired = by_hand(&api, brightfield, "PC-OLD").await;
    let (status, json) = api
        .call("POST", &format!("/api/assets/{retired}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let theirs = by_hand(&api, harbor, "PC-HARBOR").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let other_host = created(&watchtower, brightfield, "host-2", "PC-BACKDESK", json!({})).await;
    let retired_host = created(&watchtower, brightfield, "host-3", "PC-GONE", json!({})).await;
    let (status, json) = watchtower
        .call(
            "POST",
            &format!("/api/addon/assets/{retired_host}/retire"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let another_machine = created(
        &netscope,
        brightfield,
        "n-1",
        "WS-RECEPTION",
        json!({"hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
    // watchtower is linked to the spare already, by an accepted link proposal.
    let (status, proposal) =
        supply(&watchtower, brightfield, "host-9", "pc-spare", json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{proposal}");
    let (status, json) = api
        .call(
            "POST",
            &format!(
                "/api/asset-link-proposals/{}/accept",
                proposal["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let missing = Uuid::new_v4().to_string();

    let before = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    for (asset, into, refused) in [
        (
            &computer,
            &spare,
            "The asset WIN-3K2F8QJ1 was entered by hand: only an asset an add-on supplied is \
             linked into another.",
        ),
        (
            &host,
            &host,
            "An asset is linked into another asset, not into itself.",
        ),
        (
            &host,
            &other_host,
            "The assets PC-FRONTDESK and PC-BACKDESK both come from the add-on watchtower: two \
             assets of one add-on are two assets.",
        ),
        (
            &other_host,
            &spare,
            "The add-on watchtower is linked to PC-SPARE already, by the reference host-9: an \
             add-on knows an asset by one reference.",
        ),
        (
            &host,
            &theirs,
            "The assets PC-FRONTDESK and PC-HARBOR belong to different customers: an asset is \
             linked only into another asset of its customer.",
        ),
        (
            &retired_host,
            &computer,
            "The asset PC-GONE is retired: only an active asset is linked into another.",
        ),
        (
            &host,
            &retired,
            "The asset PC-OLD is retired: an asset is linked only into an active one.",
        ),
        (
            &host,
            &another_machine,
            "The asset PC-FRONTDESK has the hardware UUID 5e1c7a92-3d4b-4f86-a0e9-71b2c8d6f304 and \
             WS-RECEPTION has c94f2b17-8a6e-4d30-b5c1-2e7d9f0a6b48: they are two machines.",
        ),
    ] {
        let (status, json) = link_into(&api, asset, into).await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::CONFLICT, Some(refused)),
            "{json}"
        );
    }
    for (asset, into) in [(&missing, &computer), (&host, &missing)] {
        let (status, json) = link_into(&api, asset, into).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    }
    assert_eq!(
        api.get(&format!("/api/customers/{brightfield}/assets"))
            .await,
        before,
        "nothing changed"
    );

    // An asset whose hardware UUID the other lacks is linked: one missing blocks nothing.
    let (status, json) = link_into(&api, &other_host, &another_machine).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    // Agents change nothing of an offboarded customer's catalog.
    crate::customers::offboard(&db, brightfield).await.unwrap();
    let (status, json) = link_into(&api, &host, &computer).await;
    assert_eq!(
        (status, json["error"].as_str()),
        (StatusCode::CONFLICT, Some("The customer is offboarded.")),
        "{json}"
    );
}

/// Two agents linking, at the same moment, an asset of Brightfield into one of Harbor Lane and that
/// one into the first are both refused as one alone is, never failing: assets never change
/// customer, so two of different customers are refused before anything is locked, and the two
/// links never wait for each other. Both assets stay as they were.
#[sqlx::test]
async fn crossed_links_between_two_customers_assets_are_both_refused(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let ours = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let theirs = created(&watchtower, harbor, "host-2", "PC-HARBOR", json!({})).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::All,
    )
    .await;
    let omar = agent_with(
        &db,
        "omar@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::All,
    )
    .await;

    // Holding both assets makes each link wait at the asset it would lock first, if it locked any:
    // let go, each would hold one and wait for the other's.
    let mut holder = db.begin().await.unwrap();
    let both: Vec<Uuid> = [&ours, &theirs].map(|id| id.parse().unwrap()).into();
    sqlx::query("SELECT 1 FROM assets WHERE id = ANY($1) FOR UPDATE")
        .bind(&both)
        .execute(&mut *holder)
        .await
        .unwrap();
    let crossed = async {
        tokio::join!(
            link_into(&lena, &ours, &theirs),
            link_into(&omar, &theirs, &ours)
        )
    };
    tokio::pin!(crossed);
    let (one, other) = tokio::select! {
        answers = &mut crossed => answers,
        true = testing::statements_wait_for_locks(&db, 2) => {
            holder.commit().await.unwrap();
            crossed.await
        }
    };

    for ((status, json), (asset, into)) in [
        (one, ("PC-FRONTDESK", "PC-HARBOR")),
        (other, ("PC-HARBOR", "PC-FRONTDESK")),
    ] {
        let refused = format!(
            "The assets {asset} and {into} belong to different customers: an asset is linked \
             only into another asset of its customer."
        );
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::CONFLICT, Some(refused.as_str())),
            "{json}"
        );
    }
    for asset in [&ours, &theirs] {
        assert!(read(&api, asset).await["retired_at"].is_null());
    }
}

/// Linking by hand needs managing the catalog, and stays within the agent's customer access: an
/// agent limited to Brightfield finds neither an Oakmont asset to link nor one to link into, with
/// the very answer given for an asset that does not exist, whether their role allows it or not,
/// and links Brightfield's as anyone.
#[sqlx::test]
async fn linking_by_hand_needs_managing_the_catalog_within_the_customer_access(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "PC-BF-01").await;
    let host = created(&watchtower, brightfield, "host-BF", "PC-BF-HOST", json!({})).await;
    let their_computer = by_hand(&api, oakmont, "PC-OM-01").await;
    let their_host = created(&watchtower, oakmont, "host-OM", "PC-OM-HOST", json!({})).await;
    let missing = Uuid::new_v4().to_string();
    let brightfield_only = CustomerAccess::Only(vec![brightfield]);

    let reader = agent_with(&db, "rita@northgate.test", &[], &CustomerAccess::All).await;
    let (status, _) = link_into(&reader, &host, &computer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCatalog][..]),
        ("rita.b@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        for (outside, as_missing) in [
            ((&their_host, &their_computer), (&missing, &their_computer)),
            ((&their_host, &computer), (&missing, &computer)),
            ((&host, &their_computer), (&host, &missing)),
        ] {
            let refused = link_into(&limited, outside.0, outside.1).await;
            assert_eq!(refused.0, StatusCode::NOT_FOUND, "{email}: {refused:?}");
            assert_eq!(
                refused,
                link_into(&limited, as_missing.0, as_missing.1).await,
                "{email}"
            );
        }
    }
    let reader_within = agent_with(&db, "rita.c@northgate.test", &[], &brightfield_only).await;
    let (status, _) = link_into(&reader_within, &host, &computer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(read(&api, &their_host).await["retired_at"].is_null());

    let limited = agent_with(
        &db,
        "lena.b@northgate.test",
        &[Permission::ManageCatalog],
        &brightfield_only,
    )
    .await;
    let (status, json) = link_into(&limited, &host, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// While an agent links watchtower's asset into the computer, another links the computer to a
/// ticket that links watchtower's: linking to a ticket takes the asset before the ticket, as
/// linking by hand does, so the two never wait for each other and both are done.
#[sqlx::test]
async fn linking_by_hand_and_linking_the_chosen_asset_to_a_ticket_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "WIN-3K2F8QJ1").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let ticket = testing::ticket(&db, brightfield, None, "a1@brightfield.test").await;
    link_ticket(&api, ticket, &host).await;

    // Holding the computer makes both wait at it, the link by hand first, which has taken
    // watchtower's asset: let go, it takes the computer and then the ticket.
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR UPDATE")
        .bind(computer.parse::<Uuid>().unwrap())
        .execute(&mut *holder)
        .await
        .unwrap();
    let let_go = async {
        assert!(testing::statements_wait_for_locks(&db, 2).await);
        holder.commit().await.unwrap();
    };
    let second = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        let path = format!("/api/tickets/{ticket}/assets/{computer}");
        api.call("PUT", &path, None).await
    };
    let (by_hand, to_ticket, ()) = tokio::join!(link_into(&api, &host, &computer), second, let_go);

    assert_eq!(by_hand.0, StatusCode::NO_CONTENT, "{}", by_hand.1);
    assert_eq!(to_ticket.0, StatusCode::NO_CONTENT, "{}", to_ticket.1);
    assert_eq!(linked_by_ticket(&api, ticket).await, ["WIN-3K2F8QJ1"]);
}

/// Of the tickets that link watchtower's asset when an agent links it into the computer, one drops
/// it and one moves to another customer while the link by hand waits for them: neither gets the
/// computer, and the ticket that still links the asset does.
#[sqlx::test]
async fn a_ticket_that_drops_the_asset_meanwhile_does_not_get_the_chosen_one(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "WIN-3K2F8QJ1").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let mut tickets = Vec::new();
    for message in [
        "a1@brightfield.test",
        "a2@brightfield.test",
        "a3@brightfield.test",
    ] {
        let ticket = testing::ticket(&db, brightfield, None, message).await;
        link_ticket(&api, ticket, &host).await;
        tickets.push(ticket);
    }
    let [dropped, moved, kept] = tickets[..] else {
        unreachable!()
    };

    testing::let_tickets_change_past_the_core(&db).await;
    let mut meanwhile = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tickets WHERE number = ANY($1) FOR UPDATE")
        .bind(vec![dropped, moved])
        .execute(&mut *meanwhile)
        .await
        .unwrap();
    let change = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        sqlx::query(
            "DELETE FROM ticket_assets
             WHERE ticket_id IN (SELECT id FROM tickets WHERE number = ANY($1))",
        )
        .bind(vec![dropped, moved])
        .execute(&mut *meanwhile)
        .await
        .unwrap();
        sqlx::query("UPDATE tickets SET customer_id = $2 WHERE number = $1")
            .bind(moved)
            .bind(harbor)
            .execute(&mut *meanwhile)
            .await
            .unwrap();
        meanwhile.commit().await.unwrap();
    };
    let ((status, json), ()) = tokio::join!(link_into(&api, &host, &computer), change);

    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert!(linked_by_ticket(&api, dropped).await.is_empty());
    assert!(linked_by_ticket(&api, moved).await.is_empty());
    assert_eq!(linked_by_ticket(&api, kept).await, ["WIN-3K2F8QJ1"]);
}

/// Supplies, as `addon`, an asset that gets a link proposal instead; returns the proposal.
async fn proposed(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> Value {
    let (status, json) = supply(addon, customer, reference, name, extra).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{name}: {json}");
    json
}

/// Accepts or discards, as `api`, the proposal; returns the status and the answer.
async fn decide(api: &Client, proposal: &Value, decision: &str) -> (StatusCode, Value) {
    let id = proposal["id"].as_str().unwrap();
    api.call(
        "POST",
        &format!("/api/asset-link-proposals/{id}/{decision}"),
        None,
    )
    .await
}

/// Links `addon` with `reference` to the customer's asset called `name`, by the link proposal the
/// name gives, which an agent accepts.
async fn linked_by_proposal(
    api: &Client,
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
) {
    let proposal = proposed(addon, customer, reference, name, json!({})).await;
    let (status, json) = decide(api, &proposal, "accept").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// The add-ons linked to the asset, each with its reference, by name.
async fn linked_addons(api: &Client, asset: &str) -> Vec<(String, String)> {
    read(api, asset).await["linked_addons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let text = |field: &str| l[field].as_str().unwrap().to_owned();
            (text("addon"), text("reference"))
        })
        .collect()
}

/// `(add-on, reference)` pairs as [`linked_addons`] gives them.
fn links(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(addon, reference)| ((*addon).to_owned(), (*reference).to_owned()))
        .collect()
}

/// The customer's open link proposals: the add-on's reference and the name of the asset each is
/// about, oldest first.
async fn open_proposals(api: &Client, customer: Uuid) -> Vec<(String, String)> {
    api.get(&format!("/api/customers/{customer}/asset-link-proposals"))
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let text = |field: &str| p[field].as_str().unwrap().to_owned();
            (text("reference"), text("asset_name"))
        })
        .collect()
}

/// Unlinks, as `addon`, itself from the asset; returns the status and the answer.
async fn unlink(addon: &Client, asset: &str) -> (StatusCode, Value) {
    addon
        .call("POST", &format!("/api/addon/assets/{asset}/unlink"), None)
        .await
}

/// Gives the asset to `holder`, or to nobody, changing nothing else of it; returns the status and
/// the answer.
async fn give(api: &Client, asset: &str, holder: Option<Uuid>) -> (StatusCode, Value) {
    let now = read(api, asset).await;
    api.call(
        "PUT",
        &format!("/api/assets/{asset}"),
        Some(json!({"kind_id": now["kind_id"], "name": now["name"], "holder_id": holder})),
    )
    .await
}

/// The address of the asset's holder, null without one.
async fn holder(api: &Client, asset: &str) -> Value {
    read(api, asset).await["holder"]["address"].clone()
}

/// The add-ons linked to the asset linked into another by hand, whether by a link proposal or by
/// hand, become linked to the chosen one with their references, and pass again when that one is
/// linked into another in turn. Each reference then reaches the chosen asset, a switched-off
/// add-on's too, and each add-on unlinks itself from it, again too; one never linked is refused.
#[sqlx::test]
async fn the_other_addons_of_an_asset_linked_by_hand_pass_to_the_chosen_one(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let scopes = &[CATALOG_WRITE, DIRECTORY_READ];
    let watchtower = addon(&db, &api, "watchtower", scopes).await;
    let netscope = addon(&db, &api, "netscope", scopes).await;
    let rackmon = addon(&db, &api, "rackmon", scopes).await;
    let labscan = addon(&db, &api, "labscan", scopes).await;
    let stranger = addon(&db, &api, "stranger", scopes).await;
    // PC-FRONTDESK is watchtower's; netscope is linked to it by a proposal, rackmon by hand.
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    linked_by_proposal(&api, &netscope, brightfield, "n-1", "PC-FRONTDESK").await;
    let rack = created(&rackmon, brightfield, "r-1", "FD-01", json!({})).await;
    let (status, json) = link_into(&api, &rack, &host).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let seen = created(&labscan, brightfield, "l-1", "WIN-3K2F8QJ1", json!({})).await;
    let closed = testing::ticket(&db, brightfield, None, "<closed@brightfield.test>").await;
    link_ticket(&api, closed, &host).await;
    testing::set_state(&db, closed, TicketState::Closed)
        .await
        .unwrap();
    crate::addons::set_enabled(&db, "rackmon", false)
        .await
        .unwrap();

    let (status, json) = link_into(&api, &host, &seen).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        linked_addons(&api, &seen).await,
        links(&[
            ("netscope", "n-1"),
            ("rackmon", "r-1"),
            ("watchtower", "host-1")
        ])
    );
    assert!(linked_addons(&api, &host).await.is_empty());
    assert_eq!(linked_by_ticket(&api, closed).await, ["PC-FRONTDESK"]);

    // They pass once more with labscan's asset.
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let (status, json) = link_into(&api, &seen, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        linked_addons(&api, &computer).await,
        links(&[
            ("labscan", "l-1"),
            ("netscope", "n-1"),
            ("rackmon", "r-1"),
            ("watchtower", "host-1")
        ])
    );
    crate::addons::set_enabled(&db, "rackmon", true)
        .await
        .unwrap();
    for (addon, reference) in [
        (&labscan, "l-1"),
        (&netscope, "n-1"),
        (&rackmon, "r-1"),
        (&watchtower, "host-1"),
    ] {
        let listed = addon
            .get(&format!("/api/addon/customers/{brightfield}/assets"))
            .await;
        assert_eq!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .map(|a| (&a["id"], &a["reference"]))
                .collect::<Vec<_>>(),
            [(&json!(computer), &json!(reference))],
            "{listed}"
        );
        let (status, reached) =
            supply(addon, brightfield, reference, "computer-7", json!({})).await;
        assert_eq!(
            (status, &reached["id"]),
            (StatusCode::OK, &json!(computer)),
            "{reached}"
        );
        for _ in 0..2 {
            let (status, json) = unlink(addon, &computer).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{reference}: {json}");
        }
    }
    assert!(linked_addons(&api, &computer).await.is_empty());
    let (status, json) = unlink(&stranger, &computer).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
}

/// An add-on linked to the asset that knows the chosen one too, as its source or linked to it,
/// refuses the link with a sentence that names it and says what to do, and nothing changes, the
/// other add-ons, the proposals and the holder included. Once the add-on unlinked itself from the
/// first asset, the link is made.
#[sqlx::test]
async fn an_addon_that_knows_both_assets_refuses_linking_them_by_hand(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let labscan = addon(&db, &api, "labscan", &[CATALOG_WRITE]).await;
    let atlas = addon(&db, &api, "atlas", &[CATALOG_WRITE]).await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    linked_by_proposal(&api, &netscope, brightfield, "n-1", "PC-FRONTDESK").await;
    linked_by_proposal(&api, &atlas, brightfield, "a-1", "PC-FRONTDESK").await;
    proposed(&labscan, brightfield, "l-1", "PC-FRONTDESK", json!({})).await;
    let (status, json) = give(&api, &host, Some(ada)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let ticket = testing::ticket(&db, brightfield, None, "<open@brightfield.test>").await;
    link_ticket(&api, ticket, &host).await;
    let its_own = created(&netscope, brightfield, "n-2", "WIN-3K2F8QJ1", json!({})).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    linked_by_proposal(&api, &netscope, brightfield, "n-3", "COMPUTER-7").await;
    let (status, json) = netscope
        .call(
            "PUT",
            "/api/addon/display-name",
            Some(json!({"display_name": "NetScope"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let assets = format!("/api/customers/{brightfield}/assets");
    let before = api.get(&assets).await;
    for (into, name, reference) in [
        (&its_own, "WIN-3K2F8QJ1", "n-2"),
        (&computer, "COMPUTER-7", "n-3"),
    ] {
        let (status, json) = link_into(&api, &host, into).await;
        assert_eq!(
            (status, json["error"].as_str()),
            (
                StatusCode::CONFLICT,
                Some(
                    format!(
                        "The add-on NetScope knows PC-FRONTDESK by the reference n-1 and {name} \
                         by {reference}: an add-on knows an asset by one reference. If they are \
                         one asset, remove n-1 from its system first: the add-on then unlinks itself from \
                         PC-FRONTDESK, which can be linked."
                    )
                    .as_str()
                )
            ),
            "{json}"
        );
    }
    assert_eq!(api.get(&assets).await, before, "nothing changed");
    assert_eq!(
        open_proposals(&api, brightfield).await,
        links(&[("l-1", "PC-FRONTDESK")])
    );
    assert_eq!(linked_by_ticket(&api, ticket).await, ["PC-FRONTDESK"]);

    let (status, json) = unlink(&netscope, &host).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = link_into(&api, &host, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        linked_addons(&api, &computer).await,
        links(&[
            ("atlas", "a-1"),
            ("netscope", "n-3"),
            ("watchtower", "host-1")
        ])
    );
}

/// An open link proposal about the asset linked into another by hand is about the chosen one from
/// then on, and says which asset it matched, also once that one is linked into another in turn.
/// The add-on sending the asset again gets the same proposal, and accepting it links the add-on to
/// the chosen asset.
#[sqlx::test]
async fn open_link_proposals_pass_to_the_chosen_asset(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let labscan = addon(&db, &api, "labscan", &[CATALOG_WRITE]).await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let seen = created(&netscope, brightfield, "n-1", "WIN-3K2F8QJ1", json!({})).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let proposal = proposed(&labscan, brightfield, "l-1", "pc-frontdesk", json!({})).await;
    assert_eq!(proposal["matched_asset"], Value::Null, "{proposal}");

    for (asset, into, name) in [
        (&host, &seen, "WIN-3K2F8QJ1"),
        (&seen, &computer, "COMPUTER-7"),
    ] {
        let (status, json) = link_into(&api, asset, into).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let again = proposed(&labscan, brightfield, "l-1", "FRONTDESK", json!({})).await;
        assert_eq!(
            (
                &again["id"],
                &again["asset_id"],
                &again["asset_name"],
                &again["name"],
                &again["matched_by"],
                &again["matched_asset"],
            ),
            (
                &proposal["id"],
                &json!(into),
                &json!(name),
                &json!("FRONTDESK"),
                &json!("name"),
                &json!({"id": host, "name": "PC-FRONTDESK"}),
            ),
            "{again}"
        );
        assert_eq!(
            open_proposals(&api, brightfield).await,
            links(&[("l-1", name)])
        );
    }
    let (status, json) = decide(&api, &proposal, "accept").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        linked_addons(&api, &computer).await,
        links(&[
            ("labscan", "l-1"),
            ("netscope", "n-1"),
            ("watchtower", "host-1")
        ])
    );
    let (status, reached) = supply(&labscan, brightfield, "l-1", "computer-7", json!({})).await;
    assert_eq!(
        (status, &reached["id"]),
        (StatusCode::OK, &json!(computer)),
        "{reached}"
    );
}

/// The open link proposals agents could not accept on the chosen asset are discarded with the link
/// by hand: of the add-on that is its source, of one linked to it, before or by this very link, and
/// one whose hardware UUID differs from the chosen asset's or the retired one's. Each of those
/// add-ons creates its own asset at its next attempt, as after any discard.
#[sqlx::test]
async fn link_proposals_that_make_no_sense_on_the_chosen_asset_are_discarded(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let rackmon = addon(&db, &api, "rackmon", &[CATALOG_WRITE]).await;
    let labscan = addon(&db, &api, "labscan", &[CATALOG_WRITE]).await;
    let atlas = addon(&db, &api, "atlas", &[CATALOG_WRITE]).await;
    let uuid = |uuid: &str| json!({"hardware_uuid": uuid});
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    // The chosen asset is netscope's, and rackmon is linked to it.
    let seen = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        uuid(FRONT_DESK_UUID),
    )
    .await;
    linked_by_proposal(&api, &rackmon, brightfield, "r-1", "WIN-3K2F8QJ1").await;
    // labscan's two hosts are both proposed as PC-FRONTDESK, and the first is accepted.
    let first = proposed(&labscan, brightfield, "l-1", "PC-FRONTDESK", json!({})).await;
    proposed(&labscan, brightfield, "l-2", "PC-FRONTDESK", json!({})).await;
    let (status, json) = decide(&api, &first, "accept").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let other_machine = uuid(OTHER_MACHINE_UUID);
    let same_machine = uuid(FRONT_DESK_UUID);
    proposed(&netscope, brightfield, "n-2", "PC-FRONTDESK", json!({})).await;
    proposed(&rackmon, brightfield, "r-2", "PC-FRONTDESK", json!({})).await;
    proposed(&atlas, brightfield, "a-1", "PC-FRONTDESK", other_machine).await;
    // Proposed by its name, it sends the chosen asset's hardware UUID by now.
    proposed(&atlas, brightfield, "a-2", "PC-FRONTDESK", json!({})).await;
    proposed(&atlas, brightfield, "a-2", "PC-FRONTDESK", same_machine).await;

    let (status, json) = link_into(&api, &host, &seen).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        open_proposals(&api, brightfield).await,
        links(&[("a-2", "WIN-3K2F8QJ1")]),
        "only the one agents can accept passes"
    );
    for (addon, reference) in [
        (&labscan, "l-2"),
        (&netscope, "n-2"),
        (&rackmon, "r-2"),
        (&atlas, "a-1"),
    ] {
        created(addon, brightfield, reference, "WIN-3K2F8QJ1", json!({})).await;
    }

    // A proposal whose hardware UUID came to differ from the retired asset's does not become one
    // agents can accept on a chosen asset that has none.
    let back = created(
        &watchtower,
        brightfield,
        "host-2",
        "PC-BACKDESK",
        uuid(FRONT_DESK_UUID),
    )
    .await;
    proposed(&atlas, brightfield, "a-3", "PC-BACKDESK", json!({})).await;
    proposed(
        &atlas,
        brightfield,
        "a-3",
        "PC-BACKDESK",
        uuid(OTHER_MACHINE_UUID),
    )
    .await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let (status, json) = link_into(&api, &back, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        open_proposals(&api, brightfield).await,
        links(&[("a-2", "WIN-3K2F8QJ1")])
    );
}

/// The chosen asset keeps its holder; without one, it takes the retired asset's. The retired asset
/// has none either way.
#[sqlx::test]
async fn the_chosen_asset_keeps_its_holder_or_takes_the_retired_one_s(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let ivo = testing::requester(&db, brightfield, "ivo@brightfield.test").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    for (reference, its, chosen_s, after) in [
        ("host-1", Some(ada), None, json!("ada@brightfield.test")),
        (
            "host-2",
            Some(ada),
            Some(ivo),
            json!("ivo@brightfield.test"),
        ),
        ("host-3", None, Some(ivo), json!("ivo@brightfield.test")),
        ("host-4", None, None, Value::Null),
    ] {
        let name = format!("PC-{reference}");
        let host = created(&watchtower, brightfield, reference, &name, json!({})).await;
        let computer = by_hand(&api, brightfield, &format!("COMPUTER of {reference}")).await;
        for (asset, holder) in [(&host, its), (&computer, chosen_s)] {
            let (status, json) = give(&api, asset, holder).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        }

        let (status, json) = link_into(&api, &host, &computer).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(holder(&api, &computer).await, after, "{reference}");
        assert_eq!(holder(&api, &host).await, Value::Null, "{reference}");
    }
}

/// A message attributed to a customer is attached to a ticket as an asset linked to it is linked by hand
/// into another one of that customer: both are done.
#[sqlx::test]
async fn attaching_a_message_and_a_link_by_hand_at_its_customer_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    for (n, attached_first) in [true, false].into_iter().enumerate() {
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let address = format!("ada@office{n}.test");
        let ada = testing::requester(&db, customer, &address).await;
        crate::requesters::depart(&db, ada).await.unwrap();
        let message = testing::inbox_message(&db, &address).await;
        let number = testing::ticket(&db, customer, None, &format!("<one@office{n}.test>")).await;
        let reference = format!("host-{n}");
        let host = created(&watchtower, customer, &reference, "PC-FRONTDESK", json!({})).await;
        let computer = by_hand(&api, customer, "COMPUTER-7").await;
        crate::catalog::link_asset(&db, number, host.parse().unwrap(), true)
            .await
            .unwrap();
        let uri = format!("/api/inbox/{message}/attach");
        let onto = json!({"ticket_number": number});
        let (attached, linked) = crossed(
            &db,
            (
                "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE",
                ticket_id(&db, number).await,
            ),
            attached_first,
            api.call("POST", &uri, Some(onto)),
            link_into(&api, &host, &computer),
        )
        .await;
        assert!(attached.0.is_success(), "{attached_first}: {}", attached.1);
        assert!(linked.0.is_success(), "{attached_first}: {}", linked.1);
        let ticket = api.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(ticket["assets"][0]["id"], json!(computer), "{ticket}");
    }
}

/// The changes that cross a link by hand on the retired asset, the chosen one, their add-ons, link
/// proposals and holder wait for it, or it for them, and both are done, whichever comes first:
/// what the first did is what the second finds.
#[sqlx::test]
async fn changes_crossing_a_link_by_hand_are_all_done(db: PgPool) {
    let api = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let labscan = addon(&db, &api, "labscan", &[CATALOG_WRITE]).await;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Other {
        Supply,
        Unlink,
        Accept,
        Discard,
        Give,
        Depart,
        Move,
        Merge,
        Retire,
    }
    use Other::*;
    for (n, (change, link_first)) in [
        Supply, Unlink, Accept, Discard, Give, Depart, Move, Merge, Retire,
    ]
    .into_iter()
    .flat_map(|change| [(change, true), (change, false)])
    .enumerate()
    {
        let what = format!("{change:?}, the link first: {link_first}");
        // Ada holds watchtower's asset, which netscope is linked to and labscan has an open
        // proposal on; the computer has nobody.
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let ada = testing::requester(&db, customer, &format!("ada@office{n}.test")).await;
        let ivo = testing::requester(&db, customer, &format!("ivo@office{n}.test")).await;
        let refs = ["host", "n", "l"].map(|of| format!("{of}-{n}"));
        let [host_ref, net_ref, lab_ref] = &refs;
        let host = created(&watchtower, customer, host_ref, "PC-FRONTDESK", json!({})).await;
        linked_by_proposal(&api, &netscope, customer, net_ref, "PC-FRONTDESK").await;
        let proposal = proposed(&labscan, customer, lab_ref, "PC-FRONTDESK", json!({})).await;
        let computer = by_hand(&api, customer, "COMPUTER-7").await;
        let (status, json) = give(&api, &host, Some(ada)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let kind = read(&api, &computer).await["kind_id"].clone();

        // Every change takes the customer first; retiring an asset only the asset.
        let held = match change {
            Retire => (
                "SELECT 1 FROM assets WHERE id = $1 FOR UPDATE",
                computer.parse().unwrap(),
            ),
            _ => ("SELECT 1 FROM customers WHERE id = $1 FOR UPDATE", customer),
        };
        let post = |path: String, body: Option<Value>| {
            let api = &api;
            async move { api.call("POST", &path, body).await }
        };
        let other = async {
            match change {
                Supply => supply(&labscan, customer, lab_ref, "FRONTDESK", json!({})).await,
                Unlink => unlink(&netscope, &host).await,
                Accept => decide(&api, &proposal, "accept").await,
                Discard => decide(&api, &proposal, "discard").await,
                Give => {
                    let body = json!({"kind_id": kind, "name": "COMPUTER-7", "holder_id": ivo});
                    api.call("PUT", &format!("/api/assets/{computer}"), Some(body))
                        .await
                }
                Depart => post(format!("/api/requesters/{ada}/depart"), None).await,
                Move => {
                    let to = json!({"customer_id": harbor});
                    post(format!("/api/requesters/{ada}/move"), Some(to)).await
                }
                Merge => {
                    let merged = json!({"requester_id": ada});
                    post(format!("/api/requesters/{ivo}/merge"), Some(merged)).await
                }
                Retire => post(format!("/api/assets/{computer}/retire"), None).await,
            }
        };
        let link = link_into(&api, &host, &computer);
        let (link, other) = crossed(&db, held, link_first, link, other).await;

        let done = match change {
            Supply => StatusCode::ACCEPTED,
            Move => StatusCode::OK,
            _ => StatusCode::NO_CONTENT,
        };
        assert_eq!(other.0, done, "{what}: {}", other.1);
        if (change, link_first) == (Retire, false) {
            assert_eq!(
                (link.0, link.1["error"].as_str()),
                (
                    StatusCode::CONFLICT,
                    Some(
                        "The asset COMPUTER-7 is retired: an asset is linked only into an active \
                         one."
                    )
                ),
                "{what}"
            );
            assert_eq!(
                linked_addons(&api, &host).await,
                links(&[("netscope", net_ref)])
            );
            continue;
        }
        assert_eq!(link.0, StatusCode::NO_CONTENT, "{what}: {}", link.1);
        let mut linked = vec![("netscope", net_ref.as_str()), ("watchtower", host_ref)];
        match change {
            // An add-on that unlinked itself from the asset just before passes no more; one that
            // asks it for the asset just retired stays linked to the chosen one until it unlinks
            // itself from that, which it finds at its next round.
            Unlink if !link_first => drop(linked.remove(0)),
            Accept => linked.insert(0, ("labscan", lab_ref)),
            _ => {}
        }
        assert_eq!(
            linked_addons(&api, &computer).await,
            links(&linked),
            "{what}"
        );
        let proposals = match change {
            Accept | Discard => vec![],
            _ => links(&[(lab_ref, "COMPUTER-7")]),
        };
        assert_eq!(open_proposals(&api, customer).await, proposals, "{what}");
        let holder_after = match change {
            Give | Merge => json!(format!("ivo@office{n}.test")),
            Depart | Move | Retire => Value::Null,
            _ => json!(format!("ada@office{n}.test")),
        };
        assert_eq!(holder(&api, &computer).await, holder_after, "{what}");
    }
}

/// Adds a service called `name`; returns its address in the API.
async fn service(api: &Client, name: &str) -> String {
    let (status, json) = api
        .call("POST", "/api/services", Some(json!({"name": name})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    format!("/api/services/{}", json["id"].as_str().unwrap())
}

/// Records, as `api`, that the service runs on the asset.
async fn run_on(api: &Client, service: &str, asset: &str) {
    let (status, json) = api
        .call("PUT", &format!("{service}/assets/{asset}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// The names of the assets the service runs on, as its page shows them to `api`.
async fn runs_on(api: &Client, service: &str) -> Vec<String> {
    api.get(service).await["runs_on"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The services that run on the asset linked into another by hand run on the chosen one from then
/// on, in its place on each service's page: one that runs on both once, a retired one too, and one
/// that runs on another asset as well keeps it. A link that is refused moves none. They pass again
/// when the chosen asset is linked into another in turn.
#[sqlx::test]
async fn the_services_that_run_on_an_asset_linked_by_hand_run_on_the_chosen_one(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let host = created(&watchtower, brightfield, "host-1", "SRV-HOST", json!({})).await;
    let other_host = created(&watchtower, brightfield, "host-2", "SRV-OTHER", json!({})).await;
    let seen = created(&netscope, brightfield, "n-1", "SRV-SEEN", json!({})).await;
    let mail = service(&api, "Hosted mail").await;
    let backup = service(&api, "Backup").await;
    let fax = service(&api, "Fax gateway").await;
    let monitoring = service(&api, "Monitoring").await;
    for (service, asset) in [
        (&mail, &host),
        (&mail, &other_host),
        (&backup, &host),
        (&backup, &seen),
        (&fax, &host),
        (&monitoring, &seen),
    ] {
        run_on(&api, service, asset).await;
    }
    let (status, json) = api.call("POST", &format!("{fax}/retire"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    // Both come from watchtower: refused, and the services stay.
    let (status, json) = link_into(&api, &host, &other_host).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(runs_on(&api, &mail).await, ["SRV-HOST", "SRV-OTHER"]);
    assert_eq!(runs_on(&api, &fax).await, ["SRV-HOST"]);

    let computer = by_hand(&api, brightfield, "SRV-01").await;
    for (asset, into, name) in [(&host, &seen, "SRV-SEEN"), (&seen, &computer, "SRV-01")] {
        let (status, json) = link_into(&api, asset, into).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let mut of_mail = [name, "SRV-OTHER"];
        of_mail.sort_unstable();
        assert_eq!(runs_on(&api, &mail).await, of_mail);
        assert_eq!(runs_on(&api, &backup).await, [name]);
        assert_eq!(runs_on(&api, &fax).await, [name]);
        assert_eq!(runs_on(&api, &monitoring).await, [name]);
    }
}

/// An agent limited to Brightfield links by hand an asset of Brightfield's on which services run
/// that Oakmont uses and that run on an asset of Oakmont's too: the link is made and the services
/// pass, while neither the answer, nor a refusal, nor the services' pages tell the agent of
/// Oakmont, whose use of them and asset stay as they were.
#[sqlx::test]
async fn a_limited_agent_links_by_hand_and_learns_nothing_of_other_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &admin, "watchtower", &[CATALOG_WRITE]).await;
    let host = created(
        &watchtower,
        brightfield,
        "host-BF",
        "SRV-BF-HOST",
        json!({}),
    )
    .await;
    let computer = by_hand(&admin, brightfield, "SRV-BF-01").await;
    let theirs = by_hand(&admin, oakmont, "SRV-OM-01").await;
    let mail = service(&admin, "Hosted mail").await;
    let backup = service(&admin, "Backup").await;
    for service in [&mail, &backup] {
        let (status, json) = admin
            .call("PUT", &format!("{service}/customers/{oakmont}"), None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        run_on(&admin, service, &host).await;
    }
    run_on(&admin, &mail, &theirs).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let (status, answer) = link_into(&lena, &host, &computer).await;
    assert_eq!((status, &answer), (StatusCode::NO_CONTENT, &Value::Null));
    let (status, refused) = link_into(&lena, &host, &computer).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"],
        "The asset SRV-BF-HOST is retired: only an active asset is linked into another."
    );
    for service in [&mail, &backup] {
        assert_eq!(runs_on(&lena, service).await, ["SRV-BF-01"]);
        let page = lena.get(service).await.to_string();
        for hidden in ["Oakmont", "SRV-OM", &oakmont.to_string(), &theirs] {
            assert!(!page.contains(hidden), "{hidden} in {page}");
        }
        assert_eq!(
            admin.get(service).await["used_by"][0]["name"],
            "Oakmont",
            "still used by it"
        );
    }
    assert_eq!(runs_on(&admin, &mail).await, ["SRV-BF-01", "SRV-OM-01"]);
    assert_eq!(runs_on(&admin, &backup).await, ["SRV-BF-01"]);
}

/// A change to what runs on either asset, or a service renamed, at the same moment as the link by
/// hand waits for it, or it for the change: what the first did is what the second finds, and no
/// service is left on the retired asset. Stopping a service on the asset just retired finds nothing
/// to stop, as it runs on the chosen one by then. Retiring a service and the link do not wait for
/// each other: both are done, whichever comes first.
#[sqlx::test]
async fn changes_to_services_crossing_a_link_by_hand_end_in_one_of_the_two_orders(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Change {
        AddToFirst,
        AddToChosen,
        RemoveFromFirst,
        RemoveFromChosen,
        Rename,
        Retire,
    }
    use Change::*;
    for (n, (change, link_first)) in [
        AddToFirst,
        AddToChosen,
        RemoveFromFirst,
        RemoveFromChosen,
        Rename,
        Retire,
    ]
    .into_iter()
    .flat_map(|change| [(change, true), (change, false)])
    .enumerate()
    {
        let what = format!("{change:?}, the link first: {link_first}");
        let (its_name, chosen_name) = (format!("HOST-{n}"), format!("COMPUTER-{n}"));
        let reference = format!("host-{n}");
        let host = created(&watchtower, brightfield, &reference, &its_name, json!({})).await;
        let computer = by_hand(&api, brightfield, &chosen_name).await;
        // It runs on the first asset before the link, on both where the chosen one's is removed,
        // and on none where it is added to the first.
        let mail = service(&api, &format!("Hosted mail {n}")).await;
        if change != AddToFirst {
            run_on(&api, &mail, &host).await;
        }
        if change == RemoveFromChosen {
            run_on(&api, &mail, &computer).await;
        }

        let on = |asset: &str| format!("{mail}/assets/{asset}");
        let renamed = json!({"name": format!("Mail {n}"), "description": ""});
        let (method, path, body) = match change {
            AddToFirst => ("PUT", on(&host), None),
            AddToChosen => ("PUT", on(&computer), None),
            RemoveFromFirst => ("DELETE", on(&host), None),
            RemoveFromChosen => ("DELETE", on(&computer), None),
            Rename => ("PUT", mail.clone(), Some(renamed)),
            Retire => ("POST", format!("{mail}/retire"), None),
        };
        const ASSET: &str = "SELECT 1 FROM assets WHERE id = $1 FOR UPDATE";
        const SERVICE: &str = "SELECT 1 FROM services WHERE id = $1 FOR UPDATE";
        let held = match change {
            AddToFirst | RemoveFromFirst => (ASSET, host.parse().unwrap()),
            AddToChosen | RemoveFromChosen => (ASSET, computer.parse().unwrap()),
            Rename | Retire => (SERVICE, mail.rsplit('/').next().unwrap().parse().unwrap()),
        };
        let link = link_into(&api, &host, &computer);
        let other = api.call(method, &path, body);
        let (link, other) = crossed(&db, held, link_first, link, other).await;

        assert_eq!(link.0, StatusCode::NO_CONTENT, "{what}: {}", link.1);
        if (change, link_first) == (AddToFirst, true) {
            assert_eq!(
                (other.0, other.1["error"].as_str()),
                (StatusCode::CONFLICT, Some("The asset is retired.")),
                "{what}"
            );
        } else {
            assert_eq!(other.0, StatusCode::NO_CONTENT, "{what}: {}", other.1);
        }
        let runs_on_none = matches!(
            (change, link_first),
            (AddToFirst, true) | (RemoveFromFirst, false) | (RemoveFromChosen, true)
        );
        let after = if runs_on_none {
            vec![]
        } else {
            vec![chosen_name]
        };
        assert_eq!(runs_on(&api, &mail).await, after, "{what}");
        let page = api.get(&mail).await;
        assert_eq!(!page["retired_at"].is_null(), change == Retire, "{what}");
        if change == Rename {
            assert_eq!(page["name"], format!("Mail {n}"), "{what}");
        }
    }
}

/// While an agent links by hand two assets of the help desk's own organization, another adds a
/// service, which that organization uses from the start, and a third gives its name to the service
/// that runs on the first asset. Adding a service takes the organization before the name, so it
/// waits for the link holding nothing the others wait for: the link and the new name are done, and
/// the service that comes last is refused, its name taken.
#[sqlx::test]
async fn linking_by_hand_and_two_services_given_one_name_never_wait_in_a_circle(db: PgPool) {
    let api = Client::new(&db).await;
    let northgate = testing::help_desk(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let host = created(&watchtower, northgate, "host-1", "SRV-HOST", json!({})).await;
    let computer = by_hand(&api, northgate, "SRV-01").await;
    let mail = service(&api, "Hosted mail").await;
    run_on(&api, &mail, &host).await;

    // Holding the computer makes the link by hand wait at it, with the organization taken and the
    // service not yet, while the other two begin.
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR UPDATE")
        .bind(computer.parse::<Uuid>().unwrap())
        .execute(&mut *holder)
        .await
        .unwrap();
    let adding = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        api.call("POST", "/api/services", Some(json!({"name": "Mail"})))
            .await
    };
    let renaming = async {
        assert!(testing::statements_wait_for_locks(&db, 2).await);
        let rename = api.call(
            "PUT",
            &mail,
            Some(json!({"name": "Mail", "description": ""})),
        );
        tokio::pin!(rename);
        // The link goes on once the new name is given, or waits for the service being added.
        tokio::select! {
            answer = &mut rename => {
                holder.commit().await.unwrap();
                answer
            }
            true = testing::statements_wait_for_locks(&db, 3) => {
                holder.commit().await.unwrap();
                rename.await
            }
        }
    };
    let (link, added, renamed) = tokio::join!(link_into(&api, &host, &computer), adding, renaming);

    assert_eq!(link.0, StatusCode::NO_CONTENT, "{}", link.1);
    assert_eq!(renamed.0, StatusCode::NO_CONTENT, "{}", renamed.1);
    assert_eq!(
        (added.0, added.1["error"].as_str()),
        (
            StatusCode::CONFLICT,
            Some("There is already a service called Mail.")
        )
    );
    assert_eq!(runs_on(&api, &mail).await, ["SRV-01"]);
}

/// An attempt to open remote access is recorded on the asset while an agent links it into another
/// by hand: the record takes the customer first too, so neither waits for the other in turn, and
/// both are done. The attempt stays on the retired asset.
#[sqlx::test]
async fn linking_by_hand_and_opening_remote_access_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let ticket = testing::ticket(&db, brightfield, None, "<open@brightfield.test>").await;
    link_ticket(&api, ticket, &host).await;

    // Holding the ticket makes the link by hand wait at it, with the customer and the assets
    // taken, while the attempt is recorded.
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tickets WHERE number = $1 FOR UPDATE")
        .bind(ticket)
        .execute(&mut *holder)
        .await
        .unwrap();
    let opening = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        // Refused, and recorded, as netscope does not reach the asset.
        let body = json!({"addon": "netscope", "view": "desktop", "ticket_number": null});
        api.call(
            "POST",
            &format!("/api/assets/{host}/remote-sessions"),
            Some(body),
        )
        .await
    };
    let let_go = async {
        assert!(testing::statements_wait_for_locks(&db, 2).await);
        holder.commit().await.unwrap();
    };
    let (link, opened, ()) = tokio::join!(link_into(&api, &host, &computer), opening, let_go);

    assert_eq!(link.0, StatusCode::NO_CONTENT, "{}", link.1);
    assert_eq!(opened.0, StatusCode::CONFLICT, "{}", opened.1);
    let recorded = api
        .get(&format!("/api/assets/{host}/remote-sessions"))
        .await;
    assert_eq!(
        recorded["remote_sessions"].as_array().unwrap().len(),
        1,
        "{recorded}"
    );
    assert_eq!(
        api.get(&format!("/api/assets/{computer}/remote-sessions"))
            .await["remote_sessions"],
        json!([])
    );
}

/// While an agent links Ada's asset into one without a holder, another opens a ticket from her
/// message in the inbox: opening it takes the customer before her, as passing the asset to her
/// does, so the two never wait for each other and both are done.
#[sqlx::test]
async fn linking_by_hand_and_opening_a_ticket_from_the_holder_s_message_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let (status, json) = give(&api, &host, Some(ada)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    // Holding the computer makes the link by hand wait at it, with the customer taken, while the
    // ticket is opened.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR UPDATE")
        .bind(computer.parse::<Uuid>().unwrap())
        .execute(&mut *holding)
        .await
        .unwrap();
    let opening = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        api.call(
            "POST",
            &format!("/api/inbox/{message}/ticket"),
            Some(json!({"customer_id": brightfield})),
        )
        .await
    };
    let let_go = async {
        assert!(testing::statements_wait_for_locks(&db, 2).await);
        holding.commit().await.unwrap();
    };
    let (link, opened, ()) = tokio::join!(link_into(&api, &host, &computer), opening, let_go);

    assert_eq!(link.0, StatusCode::NO_CONTENT, "{}", link.1);
    assert_eq!(opened.0, StatusCode::CREATED, "{}", opened.1);
    assert_eq!(holder(&api, &computer).await, "ada@brightfield.test");
}

/// Switching an add-on off while an agent links the asset it is linked to into another by hand
/// waits for nothing, and its link passes all the same.
#[sqlx::test]
async fn switching_an_addon_off_does_not_wait_for_a_link_by_hand(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    linked_by_proposal(&api, &netscope, brightfield, "n-1", "PC-FRONTDESK").await;

    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR UPDATE")
        .bind(computer.parse::<Uuid>().unwrap())
        .execute(&mut *holding)
        .await
        .unwrap();
    let switching = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        crate::addons::set_enabled(&db, "netscope", false)
            .await
            .unwrap();
        holding.commit().await.unwrap();
    };
    let ((status, json), ()) = tokio::join!(link_into(&api, &host, &computer), switching);

    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        linked_addons(&api, &computer).await,
        links(&[("netscope", "n-1"), ("watchtower", "host-1")])
    );
}

/// Deactivating the agent who links by hand, or changing their customer access, waits for the link
/// or the link for it, never each for the other. The link that comes first is done, and the agent's
/// ticket loses them after it; the one that comes second is refused, and nothing changes: an agent
/// deactivated meanwhile is signed out, and for one who lost the customer the asset does not exist.
#[sqlx::test]
async fn an_agent_who_links_by_hand_and_a_change_of_that_agent_wait_for_each_other_in_turn(
    db: PgPool,
) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let watchtower = addon(&db, &admin, "watchtower", &[CATALOG_WRITE]).await;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Change {
        Deactivate,
        Narrow,
        // A list that keeps the customer refers to it, which the link holds.
        KeepTheCustomer,
    }
    use Change::*;
    for (n, (change, link_first)) in [Deactivate, Narrow, KeepTheCustomer]
        .into_iter()
        .flat_map(|change| [(change, true), (change, false)])
        .enumerate()
    {
        let what = format!("{change:?}, the link first: {link_first}");
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let host_ref = format!("host-{n}");
        let host = created(&watchtower, customer, &host_ref, "PC-FRONTDESK", json!({})).await;
        let computer = by_hand(&admin, customer, "COMPUTER-7").await;
        let message = format!("<one@office{n}.test>");
        let number = testing::ticket(&db, customer, None, &message).await;
        link_ticket(&admin, number, &host).await;
        let lena = agent_with(
            &db,
            &format!("lena{n}@northgate.test"),
            &[Permission::ManageCatalog, Permission::WorkTickets],
            &CustomerAccess::All,
        )
        .await;
        crate::tickets::assign(&db, number, Some(lena.agent))
            .await
            .unwrap();

        let of_lena = format!("/api/admin/agents/{}", lena.agent);
        let list = |customer: Uuid| Some(json!({"kind": "list", "customer_ids": [customer]}));
        let (method, path, body) = match change {
            Deactivate => ("POST", format!("{of_lena}/deactivate"), None),
            Narrow => ("PUT", format!("{of_lena}/customer-access"), list(harbor)),
            KeepTheCustomer => ("PUT", format!("{of_lena}/customer-access"), list(customer)),
        };
        // The link waits at the ticket, or, before it takes the agent, at the asset.
        let held = match change {
            Deactivate | Narrow => (
                "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE",
                ticket_id(&db, number).await,
            ),
            KeepTheCustomer if link_first => (
                "SELECT 1 FROM assets WHERE id = $1 FOR UPDATE",
                computer.parse().unwrap(),
            ),
            KeepTheCustomer => ("SELECT 1 FROM agents WHERE id = $1 FOR UPDATE", lena.agent),
        };
        let (link, changed) = crossed(
            &db,
            held,
            link_first,
            link_into(&lena, &host, &computer),
            admin.call(method, &path, body),
        )
        .await;

        assert!(changed.0.is_success(), "{what}: {}", changed.1);
        let done = match change {
            Deactivate if !link_first => StatusCode::UNAUTHORIZED,
            Narrow if !link_first => StatusCode::NOT_FOUND,
            _ => StatusCode::NO_CONTENT,
        };
        assert_eq!(link.0, done, "{what}: {}", link.1);
        let linked = if done == StatusCode::NO_CONTENT {
            "COMPUTER-7"
        } else {
            "PC-FRONTDESK"
        };
        assert_eq!(
            linked_by_ticket(&admin, number).await,
            vec![linked],
            "{what}"
        );
        let ticket = admin.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(
            ticket["assignee"].is_null(),
            change != KeepTheCustomer,
            "{what}"
        );
    }
}

/// An agent deactivated, or who lost the customer, while their link by hand waits is told only that:
/// signed out, or that the asset does not exist, before any refusal that says what became of the
/// customer or its assets meanwhile. One who still may link reads that refusal.
#[sqlx::test]
async fn an_agent_who_may_no_longer_link_by_hand_reads_nothing_of_the_customer(db: PgPool) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let watchtower = addon(&db, &admin, "watchtower", &[CATALOG_WRITE]).await;

    let signed_out = (StatusCode::UNAUTHORIZED, None);
    let not_found = (StatusCode::NOT_FOUND, None);
    let retired = "The asset COMPUTER-7 is retired: an asset is linked only into an active one.";
    let offboarded = "The customer is offboarded.";
    #[derive(Debug, Clone, Copy)]
    enum Change {
        Deactivate,
        Narrow,
        Nothing,
    }
    use Change::*;
    for (n, (change, offboard, expected)) in [
        (Deactivate, false, signed_out),
        (Deactivate, true, signed_out),
        (Narrow, false, not_found),
        (Narrow, true, not_found),
        (Nothing, false, (StatusCode::CONFLICT, Some(retired))),
        (Nothing, true, (StatusCode::CONFLICT, Some(offboarded))),
    ]
    .into_iter()
    .enumerate()
    {
        let what = format!("{change:?}, the customer offboarded: {offboard}");
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let host_ref = format!("host-{n}");
        let host = created(&watchtower, customer, &host_ref, "PC-FRONTDESK", json!({})).await;
        let computer = by_hand(&admin, customer, "COMPUTER-7").await;
        let lena = agent_with(
            &db,
            &format!("lena{n}@northgate.test"),
            &[Permission::ManageCatalog],
            &CustomerAccess::All,
        )
        .await;

        // The link waits at the customer, its agent signed in and within their access, while the
        // agent changes and is done changing.
        let mut holding = db.begin().await.unwrap();
        sqlx::query(
            "UPDATE customers SET offboarded_at = CASE WHEN $2 THEN now() END WHERE id = $1",
        )
        .bind(customer)
        .bind(offboard)
        .execute(&mut *holding)
        .await
        .unwrap();
        let meanwhile = async {
            assert!(testing::some_statement_waits_for_a_lock(&db).await);
            let of_lena = format!("/api/admin/agents/{}", lena.agent);
            let access = json!({"kind": "list", "customer_ids": [harbor]});
            let changes = [
                match change {
                    Deactivate => Some(("POST", format!("{of_lena}/deactivate"), None)),
                    Narrow => Some(("PUT", format!("{of_lena}/customer-access"), Some(access))),
                    Nothing => None,
                },
                (!offboard).then(|| ("POST", format!("/api/assets/{computer}/retire"), None)),
            ];
            for (method, path, body) in changes.into_iter().flatten() {
                let (status, json) = admin.call(method, &path, body).await;
                assert!(status.is_success(), "{what}: {json}");
            }
            holding.commit().await.unwrap();
        };
        let ((status, json), ()) = tokio::join!(link_into(&lena, &host, &computer), meanwhile);

        assert_eq!(status, expected.0, "{what}: {json}");
        if let Some(sentence) = expected.1 {
            assert_eq!(json["error"], sentence, "{what}");
        }
        let told = json.to_string();
        assert!(
            expected.1.is_some() || !told.contains("COMPUTER-7") && !told.contains("offboarded"),
            "{what}: {told}"
        );
        assert_eq!(linked_addons(&admin, &computer).await, links(&[]), "{what}");
    }
}

/// Discarding a link proposal, which also takes the customer and then the agent who decides, and
/// giving that agent a list with the customer are both done.
#[sqlx::test]
async fn discarding_a_link_proposal_and_changing_the_agent_s_access_are_both_done(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let labscan = addon(&db, &admin, "labscan", &[CATALOG_WRITE]).await;
    by_hand(&admin, brightfield, "COMPUTER-7").await;
    let proposal = proposed(&labscan, brightfield, "l-1", "COMPUTER-7", json!({})).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::All,
    )
    .await;

    let (discarded, changed) = crossed(
        &db,
        (
            "SELECT 1 FROM asset_link_proposals WHERE id = $1 FOR UPDATE",
            proposal["id"].as_str().unwrap().parse().unwrap(),
        ),
        true,
        decide(&lena, &proposal, "discard"),
        admin.call(
            "PUT",
            &format!("/api/admin/agents/{}/customer-access", lena.agent),
            Some(json!({"kind": "list", "customer_ids": [brightfield]})),
        ),
    )
    .await;

    assert_eq!(discarded.0, StatusCode::NO_CONTENT, "{}", discarded.1);
    assert!(changed.0.is_success(), "{}", changed.1);
}

/// Deactivating the assignee of several tickets takes them by number, as a link by hand does, so
/// that the two never each hold a ticket the other waits for.
#[sqlx::test]
async fn linking_by_hand_and_deactivating_the_assignee_of_its_tickets_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let first = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let second = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    let ivo = agent_with(
        &db,
        "ivo@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;
    // Assigned last, the first ticket is the last one the database comes across.
    for number in [second, first] {
        link_ticket(&api, number, &host).await;
        crate::tickets::assign(&db, number, Some(ivo.agent))
            .await
            .unwrap();
    }

    let deactivate = format!("/api/admin/agents/{}/deactivate", ivo.agent);
    let (link, deactivated) = crossed(
        &db,
        (
            "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE",
            ticket_id(&db, first).await,
        ),
        true,
        link_into(&api, &host, &computer),
        api.call("POST", &deactivate, None),
    )
    .await;

    assert_eq!(link.0, StatusCode::NO_CONTENT, "{}", link.1);
    assert!(deactivated.0.is_success(), "{}", deactivated.1);
    for number in [first, second] {
        assert_eq!(linked_by_ticket(&api, number).await, vec!["COMPUTER-7"]);
        let ticket = api.get(&format!("/api/tickets/{number}")).await;
        assert!(ticket["assignee"].is_null(), "{ticket}");
    }
}

/// The database keeps what passes with a link by hand within the rules even when the code is
/// bypassed: an add-on's link passes only from an asset linked into the one it is on and has one
/// reason, and the asset a proposal matched is told only when it is not the one it is about.
#[sqlx::test]
async fn the_database_passes_links_only_from_an_asset_linked_into_the_other(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let computer = by_hand(&api, brightfield, "COMPUTER-7").await;
    let other = by_hand(&api, brightfield, "PC-SPARE").await;
    let host = created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({}),
    )
    .await;
    let (status, json) = link_into(&api, &host, &computer).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    proposed(&netscope, brightfield, "n-1", "PC-SPARE", json!({})).await;

    let id = |asset: &str| asset.parse::<Uuid>().unwrap();
    let insert = async |on: &str, linked_from: Option<Uuid>, carried_from: Option<Uuid>| {
        sqlx::query(
            "INSERT INTO asset_linked_addons (asset_id, addon, reference, linked_from, carried_from)
             VALUES ($1, 'netscope', 'n-9', $2, $3)",
        )
        .bind(id(on))
        .bind(linked_from)
        .bind(carried_from)
        .execute(&db)
        .await
        .map_err(|e| {
            let constraint = e.as_database_error().and_then(|d| d.constraint());
            constraint.unwrap_or_default().to_owned()
        })
        .map(|_| ())
    };
    let from = Some(id(&host));
    let one_reason = Err("asset_linked_addons_one_reason".to_owned());
    assert_eq!(insert(&computer, None, None).await, one_reason);
    assert_eq!(insert(&computer, from, from).await, one_reason);
    assert_eq!(
        insert(&other, None, from).await,
        Err("asset_linked_addons_carried".to_owned())
    );
    assert_eq!(insert(&computer, None, from).await, Ok(()));
    let matched_itself = sqlx::query("UPDATE asset_link_proposals SET matched_asset_id = asset_id")
        .execute(&db)
        .await
        .unwrap_err();
    assert_eq!(
        matched_itself
            .as_database_error()
            .and_then(|d| d.constraint()),
        Some("asset_link_proposals_matched_another")
    );
}
