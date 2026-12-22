//! Linking by hand, through the agents' API and the add-on API with the add-ons' tokens: for the
//! pair no link proposal matched, an agent who manages the catalog links the asset an add-on
//! supplied into the asset the customer already had; the add-on's reference then reaches the chosen
//! asset, as after an accepted link proposal, and the add-on's own asset is retired without it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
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
