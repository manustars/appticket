//! The Assistant's proposals within the customer access (ADR 0012): a proposal is shown only to
//! agents with access to the customer it names, or to the customer of the ticket it names or is
//! on; one not shown is not found, to accept and to discard alike.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield and Oakmont, each with its mail domain, a ticket with a priority proposal and a
/// departed requester, Ada of Brightfield and Otto of Oakmont. The Assistant proposed, through the
/// add-on API, on one message of Ada each: to open a ticket of Brightfield, one of Oakmont, to
/// attach it to Brightfield's ticket, to Oakmont's, and to discard it; and to discard Otto's
/// message and to open a ticket of Brightfield for a sender nobody knows. Lena, limited to
/// Brightfield, and Omar, with access to all customers, may decide on every proposal; Rita,
/// limited to Brightfield, on none.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    brightfield_ticket: i64,
    oakmont_ticket: i64,
    open_for_brightfield: Uuid,
    open_for_oakmont: Uuid,
    attach_to_brightfield: Uuid,
    attach_to_oakmont: Uuid,
    discard_ada: Uuid,
    discard_otto: Uuid,
    open_for_someone: Uuid,
    brightfield_priority: Uuid,
    oakmont_priority: Uuid,
    assistant: Client,
    lena: Client,
    rita: Client,
    omar: Client,
}

impl Desk {
    /// The proposals on Ada's messages that Lena sees: they name Brightfield or its ticket, or
    /// discard the message.
    fn shown_on_ada(&self) -> [Uuid; 3] {
        [
            self.open_for_brightfield,
            self.attach_to_brightfield,
            self.discard_ada,
        ]
    }

    /// The proposals Lena does not see: on Ada's messages naming Oakmont or its ticket, on
    /// messages she does not see, and on Oakmont's ticket.
    fn not_shown(&self) -> [Uuid; 5] {
        [
            self.open_for_oakmont,
            self.attach_to_oakmont,
            self.discard_otto,
            self.open_for_someone,
            self.oakmont_priority,
        ]
    }
}

/// The Assistant's proposal through the add-on API; returns its id.
async fn propose(assistant: &Client, target: Value, content: Value) -> Uuid {
    let mut proposal = json!({"content": content, "rationale": "Seen in the message."});
    proposal
        .as_object_mut()
        .unwrap()
        .extend(target.as_object().unwrap().clone());
    let (status, created) = assistant
        .call("POST", "/api/addon/proposals", Some(proposal))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created["id"].as_str().unwrap().parse().unwrap()
}

/// The Assistant's triage proposal on a new message from `sender`, with `action`.
async fn triage(db: &PgPool, assistant: &Client, sender: &str, action: Value) -> Uuid {
    let message = testing::inbox_message(db, sender).await;
    let mut content = json!({"kind": "triage"});
    content
        .as_object_mut()
        .unwrap()
        .extend(action.as_object().unwrap().clone());
    propose(assistant, json!({"message_id": message}), content).await
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    for (customer, domain, departed) in [
        (brightfield, "brightfield.test", "ada@brightfield.test"),
        (oakmont, "oakmont.test", "otto@oakmont.test"),
    ] {
        crate::customers::add_domain(db, customer, domain, &CustomerAccess::All)
            .await
            .unwrap();
        let requester = testing::requester(db, customer, departed).await;
        crate::requesters::depart(db, requester).await.unwrap();
    }
    let brightfield_ticket = testing::ticket(db, brightfield, None, "<b@brightfield.test>").await;
    let oakmont_ticket = testing::ticket(db, oakmont, None, "<o@oakmont.test>").await;
    let deciding = [
        Permission::SortInbox,
        Permission::WorkTickets,
        Permission::Reply,
        Permission::MoveTickets,
    ];
    let brightfield_only = CustomerAccess::Only(vec![brightfield]);
    let omar = agent_with(db, "omar@northgate.test", &deciding, &CustomerAccess::All).await;
    let assistant = addon(db, &omar, "assistant", &["proposals:write"]).await;
    let ada = "ada@brightfield.test";
    let proposing = &assistant;
    let priority = |number: i64| async move {
        propose(
            proposing,
            json!({"ticket_number": number}),
            json!({"kind": "priority", "priority": "high"}),
        )
        .await
    };
    Desk {
        brightfield,
        oakmont,
        brightfield_ticket,
        oakmont_ticket,
        open_for_brightfield: triage(
            db,
            &assistant,
            ada,
            json!({"action": "open_ticket", "customer_id": brightfield}),
        )
        .await,
        open_for_oakmont: triage(
            db,
            &assistant,
            ada,
            json!({"action": "open_ticket", "customer_id": oakmont}),
        )
        .await,
        attach_to_brightfield: triage(
            db,
            &assistant,
            ada,
            json!({"action": "attach", "ticket_number": brightfield_ticket}),
        )
        .await,
        attach_to_oakmont: triage(
            db,
            &assistant,
            ada,
            json!({"action": "attach", "ticket_number": oakmont_ticket}),
        )
        .await,
        discard_ada: triage(db, &assistant, ada, json!({"action": "discard"})).await,
        discard_otto: triage(
            db,
            &assistant,
            "otto@oakmont.test",
            json!({"action": "discard"}),
        )
        .await,
        open_for_someone: triage(
            db,
            &assistant,
            "someone@elsewhere.test",
            json!({"action": "open_ticket", "customer_id": brightfield}),
        )
        .await,
        brightfield_priority: priority(brightfield_ticket).await,
        oakmont_priority: priority(oakmont_ticket).await,
        lena: agent_with(db, "lena@northgate.test", &deciding, &brightfield_only).await,
        rita: agent_with(db, "rita@northgate.test", &[], &brightfield_only).await,
        assistant,
        omar,
    }
}

/// The proposals shown with the messages of `api`'s inbox, by sender, in its order: none where a
/// message is shown without its proposal.
async fn inbox_proposals(api: &Client) -> Vec<(String, Option<Uuid>)> {
    let inbox = api.get("/api/inbox").await;
    inbox
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let proposal = m["proposal"]["id"].as_str().map(|id| id.parse().unwrap());
            (m["from_address"].as_str().unwrap().to_owned(), proposal)
        })
        .collect()
}

/// The proposals shown on the ticket `number` to `api`.
async fn ticket_proposals(api: &Client, number: i64) -> Vec<Uuid> {
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    ticket["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().parse().unwrap())
        .collect()
}

/// A limited agent sees every message of their customers' senders, but a proposal on one only
/// when it names one of their customers or their tickets, or names none, as discarding does; on
/// a ticket they see, every proposal. An agent with access to all customers sees every proposal.
#[sqlx::test]
async fn a_limited_agent_sees_only_the_proposals_naming_their_customers(db: PgPool) {
    let desk = desk(&db).await;
    let ada = |proposal: Option<Uuid>| ("ada@brightfield.test".to_owned(), proposal);
    assert_eq!(
        inbox_proposals(&desk.lena).await,
        [
            ada(Some(desk.open_for_brightfield)),
            ada(None),
            ada(Some(desk.attach_to_brightfield)),
            ada(None),
            ada(Some(desk.discard_ada)),
        ]
    );
    assert_eq!(
        inbox_proposals(&desk.rita).await,
        inbox_proposals(&desk.lena).await,
        "seeing needs no permission"
    );
    let every_proposal: Vec<Option<Uuid>> = inbox_proposals(&desk.omar)
        .await
        .into_iter()
        .map(|(_, proposal)| proposal)
        .collect();
    assert_eq!(
        every_proposal,
        [
            desk.open_for_brightfield,
            desk.open_for_oakmont,
            desk.attach_to_brightfield,
            desk.attach_to_oakmont,
            desk.discard_ada,
            desk.discard_otto,
            desk.open_for_someone,
        ]
        .map(Some)
    );

    assert_eq!(
        ticket_proposals(&desk.lena, desk.brightfield_ticket).await,
        [desk.brightfield_priority]
    );
    let (status, _) = desk
        .lena
        .call(
            "GET",
            &format!("/api/tickets/{}", desk.oakmont_ticket),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        ticket_proposals(&desk.omar, desk.oakmont_ticket).await,
        [desk.oakmont_priority]
    );
}

/// Accepting or discarding a proposal not shown answers as for one that does not exist, before
/// the role's refusal, so that neither tells it exists; an agent with access to all customers
/// decides on them as before.
#[sqlx::test]
async fn deciding_on_a_proposal_not_shown_is_not_found_as_one_that_does_not_exist(db: PgPool) {
    let desk = desk(&db).await;
    let on = |proposal: Uuid, decision: &str| format!("/api/proposals/{proposal}/{decision}");
    for decision in ["accept", "discard"] {
        for proposal in desk.not_shown().into_iter().chain([Uuid::new_v4()]) {
            for api in [&desk.lena, &desk.rita] {
                let (status, json) = api.call("POST", &on(proposal, decision), None).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{decision}: {json}");
                assert_eq!(json["error"], "Proposal not found.");
            }
        }
        for proposal in desk
            .shown_on_ada()
            .into_iter()
            .chain([desk.brightfield_priority])
        {
            let (status, _) = desk.rita.call("POST", &on(proposal, decision), None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "the role, once shown");
        }
    }
    assert_eq!(
        inbox_proposals(&desk.omar).await.len(),
        7,
        "nothing was sorted"
    );

    for proposal in desk.not_shown() {
        let (status, json) = desk.omar.call("POST", &on(proposal, "discard"), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
}

/// A limited agent accepts and discards the proposals shown to them as before.
#[sqlx::test]
async fn proposals_within_the_access_are_decided_as_before(db: PgPool) {
    let desk = desk(&db).await;
    let on = |proposal: Uuid, decision: &str| format!("/api/proposals/{proposal}/{decision}");
    let (status, attached) = desk
        .lena
        .call("POST", &on(desk.attach_to_brightfield, "accept"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{attached}");
    assert_eq!(attached["ticket_number"], desk.brightfield_ticket);
    for (proposal, decision) in [
        (desk.discard_ada, "accept"),
        (desk.open_for_brightfield, "discard"),
        (desk.brightfield_priority, "accept"),
    ] {
        let (status, json) = desk.lena.call("POST", &on(proposal, decision), None).await;
        assert!(status.is_success(), "{decision}: {status} {json}");
    }
    let ticket = desk
        .lena
        .get(&format!("/api/tickets/{}", desk.brightfield_ticket))
        .await;
    assert_eq!(ticket["priority"], "high");
    assert!(
        ticket["proposals"].as_array().unwrap().is_empty(),
        "{ticket}"
    );
    assert_eq!(
        inbox_proposals(&desk.lena).await,
        vec![("ada@brightfield.test".to_owned(), None); 3],
        "the discarded proposal leaves its message waiting, without it"
    );
}

/// An assets proposal on a ticket that moved to another customer names assets of the customer it
/// came from: a limited agent who sees the ticket now does not see it, nor those assets, and
/// cannot accept or discard it, while an agent with access to all customers sees it as before.
#[sqlx::test]
async fn an_assets_proposal_left_behind_by_a_move_is_hidden_from_a_limited_agent(db: PgPool) {
    let desk = desk(&db).await;
    let printer = testing::asset(&db, desk.oakmont, "printer", "OAK-PRN-7").await;
    let assets = propose(
        &desk.assistant,
        json!({"ticket_number": desk.oakmont_ticket}),
        json!({"kind": "assets", "asset_ids": [printer]}),
    )
    .await;
    let both = [assets, desk.oakmont_priority];
    assert_eq!(
        ticket_proposals(&desk.omar, desk.oakmont_ticket).await,
        both
    );

    let (status, json) = desk
        .omar
        .call(
            "PUT",
            &format!("/api/tickets/{}/customer", desk.oakmont_ticket),
            Some(json!({"customer_id": desk.brightfield, "requester": "remove"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");

    let ticket = desk
        .lena
        .get(&format!("/api/tickets/{}", desk.oakmont_ticket))
        .await;
    assert!(!ticket.to_string().contains("OAK-PRN-7"), "{ticket}");
    assert_eq!(
        ticket_proposals(&desk.lena, desk.oakmont_ticket).await,
        [desk.oakmont_priority]
    );
    for decision in ["accept", "discard"] {
        let (status, json) = desk
            .lena
            .call("POST", &format!("/api/proposals/{assets}/{decision}"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{decision}: {json}");
        assert_eq!(json["error"], "Proposal not found.");
    }
    assert_eq!(
        ticket_proposals(&desk.omar, desk.oakmont_ticket).await,
        both,
        "as before for access to all customers"
    );
}
