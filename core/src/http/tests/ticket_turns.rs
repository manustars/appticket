//! What a row of the ticket list says of whose turn it is (docs/domain-rules.md, "Tickets"): who
//! the requester is, when the ticket was opened, and since when the help desk owes the next step,
//! the ticket waits, or it is resolved. Read through the list as agents read it, against the
//! instants the ticket's own page gives.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::portal_messages::e_mail;
use super::{ADA, Client};
use crate::customer_access::CustomerAccess;
use crate::testing;

/// Brightfield with Ada, whose e-mail opened a ticket; an agent, and Ada in the portal.
struct Desk {
    db: PgPool,
    agent: Client,
    portal: Client,
    brightfield: Uuid,
    /// Ada's ticket.
    number: i64,
}

impl Desk {
    async fn new(db: &PgPool) -> Desk {
        let brightfield = testing::customer(db, "Brightfield").await;
        let mut tx = db.begin().await.unwrap();
        let name = Some("Ada Fenwright");
        crate::requesters::create(&mut tx, brightfield, ADA, name, &CustomerAccess::All)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let number = e_mail(db, ADA, "Ada Fenwright", "Printer jams", None).await;
        Desk {
            db: db.clone(),
            agent: Client::new(db).await,
            portal: Client::requester(db, ADA).await,
            brightfield,
            number,
        }
    }

    /// Puts Ada at a site of Brightfield's, the Depot, where her tickets then are. Its id.
    async fn ada_is_at_the_depot(&self) -> Uuid {
        let depot = crate::sites::create(&self.db, self.brightfield, "Depot", "Via dei Tigli 1")
            .await
            .unwrap();
        let ticket = self.ticket().await;
        let ada = ticket["requester"]["id"].as_str().unwrap();
        let there = crate::requesters::RequesterDetails {
            site_id: Some(depot),
            ..Default::default()
        };
        crate::requesters::update(&self.db, ada.parse().unwrap(), &there)
            .await
            .unwrap();
        depot
    }

    /// The row of ticket `number` in the list.
    async fn row(&self, number: i64) -> Value {
        let list = self.agent.get("/api/tickets").await;
        let rows = list.as_array().unwrap();
        let row = rows.iter().find(|row| row["number"] == number);
        row.unwrap_or_else(|| panic!("ticket {number} is not in {list}"))
            .clone()
    }

    /// Since when it is the turn the row of Ada's ticket says.
    async fn turn_since(&self) -> OffsetDateTime {
        instant(&self.row(self.number).await["turn_since"])
    }

    /// Ada's ticket as its own page gives it.
    async fn ticket(&self) -> Value {
        self.agent
            .get(&format!("/api/tickets/{}", self.number))
            .await
    }

    /// When Ada's ticket last changed state, as its history says.
    async fn last_change_at(&self) -> OffsetDateTime {
        let uri = format!("/api/tickets/{}/history", self.number);
        instant(&self.agent.get(&uri).await[0]["at"])
    }

    /// When the last message on Ada's ticket was received or written, as its own page says.
    async fn last_message_at(&self) -> OffsetDateTime {
        let ticket = self.ticket().await;
        let timeline = ticket["timeline"].as_array().unwrap();
        let mut messages = timeline.iter().filter(|entry| entry["kind"] == "message");
        instant(&messages.next_back().unwrap()["created_at"])
    }

    /// The agent moves Ada's ticket to `state`.
    async fn move_to(&self, state: &str) {
        self.agent.moves(self.number, state).await;
    }

    /// The agent replies on Ada's ticket, which goes to the state `then`.
    async fn reply(&self, then: &str) {
        let uri = format!("/api/tickets/{}/replies", self.number);
        let body = json!({"body": "Restart it.", "then": then});
        self.agent
            .does("POST", &uri, body, StatusCode::ACCEPTED)
            .await;
    }

    /// The Message-ID of the e-mail that opened Ada's ticket, for another to answer it.
    async fn opening_message_id(&self) -> String {
        sqlx::query_scalar(
            "SELECT m.rfc_message_id FROM messages m JOIN tickets t ON t.id = m.ticket_id
             WHERE t.number = $1 ORDER BY m.created_at LIMIT 1",
        )
        .bind(self.number)
        .fetch_one(&self.db)
        .await
        .unwrap()
    }

    /// Ada answers by e-mail the message that opened her ticket.
    async fn ada_writes_by_e_mail(&self) {
        let first = self.opening_message_id().await;
        let landed = e_mail(
            &self.db,
            ADA,
            "Ada Fenwright",
            "Re: Printer jams",
            Some(&first),
        )
        .await;
        assert_eq!(landed, self.number);
    }

    /// Ada's mail system answers by itself the message that opened her ticket.
    async fn ada_s_mail_system_answers(&self) {
        let first = self.opening_message_id().await;
        let raw = format!(
            "From: Ada Fenwright <{ADA}>\r\nTo: helpdesk@helpdesk.test\r\n\
             Message-ID: <{}@mail.test>\r\nIn-Reply-To: {first}\r\n\
             Auto-Submitted: auto-replied\r\nSubject: Out of office\r\n\r\nBack on Monday.\r\n",
            Uuid::new_v4()
        );
        let mut tx = self.db.begin().await.unwrap();
        let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
        let routed = crate::mail::route(&mut tx, &crate::clock::Clock::system(), &incoming)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(
            matches!(routed, crate::mail::Routed::Reply { .. }),
            "{routed:?}"
        );
    }

    /// Ada writes on her ticket in the portal.
    async fn ada_writes_in_the_portal(&self) {
        self.portal.writes_in_the_portal(self.number).await;
    }
}

pub(super) fn instant(value: &Value) -> OffsetDateTime {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is no instant"));
    OffsetDateTime::parse(text, &Rfc3339).unwrap()
}

/// A row says who the requester is and when the ticket was opened, and the help desk owes the
/// next step on a ticket just opened since its opening. A ticket without a requester names none.
#[sqlx::test]
async fn a_row_names_the_requester_and_says_when_the_ticket_was_opened(db: PgPool) {
    let desk = Desk::new(&db).await;
    let row = desk.row(desk.number).await;
    assert_eq!(row["requester_name"], "Ada Fenwright");
    assert_eq!(row["state"], "open");
    let opened_at = instant(&desk.ticket().await["created_at"]);
    assert_eq!(instant(&row["created_at"]), opened_at);
    assert_eq!(instant(&row["turn_since"]), opened_at);

    let by_hand = json!({"customer_id": desk.brightfield, "title": "Planned work"});
    let opened = desk
        .agent
        .does("POST", "/api/tickets", by_hand, StatusCode::CREATED)
        .await;
    let row = desk.row(opened["number"].as_i64().unwrap()).await;
    assert_eq!(row["requester_name"], Value::Null);
    assert_eq!(row["turn_since"], row["created_at"]);
}

/// On an open ticket the requester's last message counts, by e-mail or written in the portal, and
/// an agent's reply that leaves it open does not, nor does a note: the help desk still owes the
/// next step since she last wrote.
#[sqlx::test]
async fn the_requester_s_message_counts_on_an_open_ticket_and_an_agent_s_reply_does_not(
    db: PgPool,
) {
    let desk = Desk::new(&db).await;
    let opened = desk.turn_since().await;

    desk.reply("open").await;
    assert_eq!(desk.row(desk.number).await["state"], "open");
    assert_eq!(desk.turn_since().await, opened, "the agent's reply");

    desk.ada_writes_by_e_mail().await;
    let by_e_mail = desk.turn_since().await;
    assert!(by_e_mail > opened);
    assert_eq!(by_e_mail, desk.last_message_at().await);

    let note = format!("/api/tickets/{}/notes", desk.number);
    let body = json!({"body": "Called her back."});
    desk.agent
        .does("POST", &note, body, StatusCode::CREATED)
        .await;
    desk.reply("open").await;
    assert_eq!(desk.turn_since().await, by_e_mail, "a note and a reply");

    desk.ada_writes_in_the_portal().await;
    let in_the_portal = desk.turn_since().await;
    assert!(in_the_portal > by_e_mail);
    assert_eq!(in_the_portal, desk.last_message_at().await);
    assert_eq!(desk.row(desk.number).await["state"], "open");
}

/// An automatic message that joins its ticket by itself is not the requester's: the help desk
/// owes the next step on an open ticket since the same instant as before it, and a waiting or a
/// resolved ticket, which it does not reopen, keeps its own.
#[sqlx::test]
async fn an_automatic_message_leaves_the_turn_as_it_was(db: PgPool) {
    let desk = Desk::new(&db).await;
    let opened = desk.turn_since().await;
    desk.ada_s_mail_system_answers().await;
    assert_eq!(desk.turn_since().await, opened, "on an open ticket");
    assert!(desk.last_message_at().await > opened, "the message joined");

    for state in ["waiting", "resolved"] {
        desk.move_to(state).await;
        let since = desk.turn_since().await;
        desk.ada_s_mail_system_answers().await;
        assert_eq!(desk.row(desk.number).await["state"], state);
        assert_eq!(desk.turn_since().await, since, "on a {state} ticket");
    }
}

/// A message that answers a ticket joins it and reopens it whoever sent it, so it counts whoever
/// sent it: the turn follows what reopens. A colleague of Ada's answers her ticket by e-mail: on
/// the open ticket the help desk owes the next step since her message, on the waiting one since
/// it returned to Open with it.
#[sqlx::test]
async fn a_message_from_another_sender_counts_as_the_requester_s_does(db: PgPool) {
    let desk = Desk::new(&db).await;
    let opened = desk.turn_since().await;
    let first = desk.opening_message_id().await;
    let lena_writes = async || {
        let (lena, subject) = ("lena@brightfield.test", "Re: Printer jams");
        let landed = e_mail(&db, lena, "Lena Marsh", subject, Some(&first)).await;
        assert_eq!(landed, desk.number);
    };

    lena_writes().await;
    let hers = desk.turn_since().await;
    assert!(hers > opened);
    assert_eq!(hers, desk.last_message_at().await);
    assert_eq!(
        desk.row(desk.number).await["requester_name"],
        "Ada Fenwright"
    );

    desk.move_to("waiting").await;
    lena_writes().await;
    let row = desk.row(desk.number).await;
    assert_eq!(row["state"], "open");
    assert!(instant(&row["turn_since"]) > hers);
    assert_eq!(instant(&row["turn_since"]), desk.last_change_at().await);
}

/// A ticket an agent opens from a message waiting in the inbox counts from its opening, as any
/// ticket just opened, not from when the message was received.
#[sqlx::test]
async fn a_ticket_opened_from_the_inbox_counts_from_its_opening(db: PgPool) {
    let desk = Desk::new(&db).await;
    let message = testing::inbox_message(&db, "ada@home.test").await;
    let waiting = desk.agent.get(&format!("/api/inbox/{message}")).await;
    let received = instant(&waiting["received_at"]);

    let uri = format!("/api/inbox/{message}/ticket");
    let customer = json!({"customer_id": desk.brightfield});
    let opened = desk
        .agent
        .does("POST", &uri, customer, StatusCode::CREATED)
        .await;
    let row = desk.row(opened["number"].as_i64().unwrap()).await;
    assert_eq!(row["state"], "open");
    assert_eq!(row["turn_since"], row["created_at"]);
    assert!(instant(&row["created_at"]) > received);
}

/// A waiting row says since when it waits, a resolved one when it was resolved and a closed one
/// when it was closed: the instant of that change, whatever is written on the ticket afterwards.
#[sqlx::test]
async fn a_waiting_row_says_since_when_it_waits_and_a_resolved_one_when_it_was_resolved(
    db: PgPool,
) {
    let desk = Desk::new(&db).await;
    let mut before = desk.turn_since().await;

    // A reply leaves the ticket waiting unless the agent says otherwise.
    let uri = format!("/api/tickets/{}/replies", desk.number);
    let body = json!({"body": "Restart it."});
    desk.agent
        .does("POST", &uri, body, StatusCode::ACCEPTED)
        .await;
    for state in ["waiting", "resolved", "closed"] {
        if state != "waiting" {
            desk.move_to(state).await;
        }
        let row = desk.row(desk.number).await;
        assert_eq!(row["state"], state);
        let since = instant(&row["turn_since"]);
        assert!(since > before, "{state}");
        assert_eq!(since, desk.last_change_at().await, "{state}");

        let note = format!("/api/tickets/{}/notes", desk.number);
        let body = json!({"body": "Nothing new."});
        desk.agent
            .does("POST", &note, body, StatusCode::CREATED)
            .await;
        assert_eq!(desk.turn_since().await, since, "a note on a {state} ticket");
        before = since;
    }
    let row = desk.row(desk.number).await;
    assert_eq!(row["created_at"], desk.ticket().await["created_at"]);
}

/// The return to Open counts from when the ticket returned: reopened by an agent, by the
/// requester's message by e-mail and in the portal, from Waiting and from Resolved.
#[sqlx::test]
async fn a_reopened_ticket_counts_from_its_return_to_open(db: PgPool) {
    let desk = Desk::new(&db).await;
    let mut before = desk.turn_since().await;
    for (left, reopening) in [
        ("waiting", "agent"),
        ("resolved", "agent"),
        ("waiting", "e-mail"),
        ("resolved", "e-mail"),
        ("waiting", "portal"),
        ("resolved", "portal"),
    ] {
        desk.move_to(left).await;
        let left_at = desk.turn_since().await;
        assert!(left_at > before, "{left}");
        match reopening {
            "agent" => desk.move_to("open").await,
            "e-mail" => desk.ada_writes_by_e_mail().await,
            _ => desk.ada_writes_in_the_portal().await,
        }
        let row = desk.row(desk.number).await;
        assert_eq!(row["state"], "open", "{left}, {reopening}");
        let returned = instant(&row["turn_since"]);
        assert!(returned > left_at, "{left}, {reopening}");
        assert_eq!(returned, desk.last_change_at().await, "{left}, {reopening}");
        if reopening != "agent" {
            assert_eq!(
                returned,
                desk.last_message_at().await,
                "{left}, {reopening}"
            );
        }
        before = returned;
    }
}

/// A message an agent attaches from the inbox counts from when the help desk received it, not
/// from when it was attached, on a ticket that was open; one received before the help desk came
/// to owe the next step changes nothing. Attached to a waiting ticket, it reopens it, which
/// counts from the return to Open.
#[sqlx::test]
async fn a_message_attached_from_the_inbox_counts_from_when_it_was_received(db: PgPool) {
    let desk = Desk::new(&db).await;
    let opened = desk.turn_since().await;
    let attach = async |message: Uuid| {
        let uri = format!("/api/inbox/{message}/attach");
        let body = json!({"ticket_number": desk.number});
        desk.agent
            .does("POST", &uri, body, StatusCode::NO_CONTENT)
            .await;
    };
    let received_at = async |message: Uuid| {
        let inbox = desk.agent.get(&format!("/api/inbox/{message}")).await;
        instant(&inbox["received_at"])
    };

    let later = testing::inbox_message(&db, "ada@home.test").await;
    let received = received_at(later).await;
    assert!(received > opened);
    let early = testing::inbox_message(&db, "ada@home.test").await;
    assert!(
        OffsetDateTime::now_utc() > received,
        "attached after it came"
    );
    attach(later).await;
    assert_eq!(desk.turn_since().await, received);

    // The ticket returns to Open after `early` came: that message is no news.
    desk.move_to("waiting").await;
    desk.move_to("open").await;
    let returned = desk.turn_since().await;
    attach(early).await;
    assert_eq!(desk.turn_since().await, returned);

    let last = testing::inbox_message(&db, "ada@home.test").await;
    let received = received_at(last).await;
    desk.move_to("waiting").await;
    attach(last).await;
    let row = desk.row(desk.number).await;
    assert_eq!(row["state"], "open");
    assert!(instant(&row["turn_since"]) > received);
    assert_eq!(instant(&row["turn_since"]), desk.last_change_at().await);
}

/// The ticket's own page says what its row says, whichever pages of the list were read: whose turn
/// it is and since when, and the sites the ticket is at.
#[sqlx::test]
async fn the_ticket_gives_the_turn_and_the_sites_its_row_gives(db: PgPool) {
    let desk = Desk::new(&db).await;
    let agrees = async |state: &str| {
        let (ticket, row) = (desk.ticket().await, desk.row(desk.number).await);
        assert_eq!(ticket["state"], state);
        for fact in ["state", "turn_since", "sites"] {
            assert_eq!(
                ticket[fact], row[fact],
                "{fact} of a ticket that is {state}"
            );
        }
        ticket
    };

    let opened = agrees("open").await;
    assert_eq!(opened["turn_since"], opened["created_at"]);
    assert_eq!(opened["sites"], json!([]));

    let depot = desk.ada_is_at_the_depot().await;
    let at_the_depot = agrees("open").await;
    assert_eq!(
        at_the_depot["sites"],
        json!([{"id": depot, "name": "Depot"}])
    );

    for state in ["waiting", "resolved", "open", "closed"] {
        let before = instant(&desk.ticket().await["turn_since"]);
        desk.move_to(state).await;
        assert!(instant(&agrees(state).await["turn_since"]) > before);
    }
}

/// An agent whose customer access holds the ticket's customer reads its turn and its sites as any
/// other does; for one whose access leaves it out, there is no such ticket.
#[sqlx::test]
async fn an_agent_limited_to_some_customers_reads_the_turn_of_their_tickets(db: PgPool) {
    let desk = Desk::new(&db).await;
    let depot = desk.ada_is_at_the_depot().await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let role = super::role_with(&db, "Front desk", &[]).await;
    let limited = async |email: &str, customer: Uuid| {
        let access = CustomerAccess::Only(vec![customer]);
        Client::with_access(&db, email, role, &access).await
    };
    let uri = format!("/api/tickets/{}", desk.number);

    let read = limited("lena@northgate.test", desk.brightfield).await;
    let read = read.get(&uri).await;
    assert_eq!(read["turn_since"], desk.ticket().await["turn_since"]);
    assert_eq!(read["sites"], json!([{"id": depot, "name": "Depot"}]));

    let outside = limited("omar@northgate.test", oakmont).await;
    let (status, _) = outside.call("GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The turn and the sites are for agents: no add-on reads them, by the ticket's number or by its
/// ticket reference.
#[sqlx::test]
async fn an_addon_reads_neither_the_turn_of_a_ticket_nor_its_sites(db: PgPool) {
    let desk = Desk::new(&db).await;
    let depot = desk.ada_is_at_the_depot().await;
    let server = testing::asset_kind(&db, "Server").await;
    let details = testing::asset_details(server, "SRV-01", None, Some(depot), None);
    let srv = crate::catalog::create_asset(&db, desk.brightfield, &details)
        .await
        .unwrap();
    let scopes = ["tickets:read", "tickets:write"];
    let addon = super::addon(&db, &desk.agent, "watchtower", &scopes).await;
    let disk = json!({
        "customer_id": desk.brightfield, "title": "Disk full", "asset_ids": [srv],
        "reference": "4711",
    });
    let uri = "/api/addon/tickets";
    let opened = addon.does("POST", uri, disk, StatusCode::CREATED).await;
    let number = &opened["number"];

    let by_agent = desk.agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(by_agent["sites"][0]["name"], "Depot");
    assert!(by_agent["turn_since"].is_string());
    let by_number = format!("{uri}/{number}");
    for read in [by_number, format!("{uri}/by-reference?reference=4711")] {
        let ticket = addon.get(&read).await;
        assert_eq!(&ticket["number"], number, "{read}");
        for withheld in ["turn_since", "sites"] {
            assert!(ticket.get(withheld).is_none(), "{withheld} at {read}");
        }
    }
}

/// The database as it was before the upgrade that gave tickets their turn, and what upgrades it.
async fn before_the_upgrade(db: &PgPool) -> sqlx::migrate::Migrator {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "ticket turns")
        .unwrap()
        .version;
    migrator.run_to(this - 1, db).await.unwrap();
    migrator
}

/// An hour of the day the tickets of before the upgrade were opened on.
pub(super) fn at(hour: u8) -> String {
    format!("2026-03-02T{hour:02}:00:00Z")
}

/// A ticket titled `title` as the database held it before the upgrade: opened at 8, in `state` now
/// and last changed, in any way, at `changed`. Its number.
pub(super) async fn ticket_there_was(
    db: &PgPool,
    customer: Uuid,
    requester: Option<Uuid>,
    title: &str,
    state: &str,
    changed: u8,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO tickets (id, customer_id, requester_id, title, state, created_at, updated_at)
         VALUES (gen_random_uuid(), $1, $2, $3, $4, $5::timestamptz, $6::timestamptz)
         RETURNING number",
    )
    .bind(customer)
    .bind(requester)
    .bind(title)
    .bind(state)
    .bind(at(8))
    .bind(at(changed))
    .fetch_one(db)
    .await
    .unwrap()
}

/// The upgrade gives the tickets there are their turn from what the database kept: the last
/// change to the state they are in and, for an open ticket, the last message received on it when
/// later, an automatic one aside. An agent's reply does not count, and a ticket that left Open
/// before changes of state were recorded has when it last changed.
#[sqlx::test(migrations = false)]
async fn the_upgrade_gives_the_tickets_there_are_their_turn(db: PgPool) {
    let migrator = before_the_upgrade(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let agent = testing::agent(&db, "omar@northgate.test").await;

    // A ticket of Ada's that is in `state` now and last changed, in any way, at 20.
    let ticket = async |state: &str| {
        ticket_there_was(&db, brightfield, Some(ada), "Printer jams", state, 20).await
    };
    // The ticket went from the state `from` to `to` at `hour`, as recorded for the add-ons.
    let changed = async |number: i64, from: &str, to: &str, hour: u8| {
        let by = json!({"kind": "agent", "agent": {"id": agent, "name": "omar"}});
        let data =
            json!({"ticket_number": number, "old_state": from, "new_state": to, "changed_by": by});
        sqlx::query(
            "INSERT INTO events (id, kind, data, created_at)
             VALUES (gen_random_uuid(), 'ticket.state_changed', $1, $2::timestamptz)",
        )
        .bind(data)
        .bind(at(hour))
        .execute(&db)
        .await
        .unwrap();
    };
    // A message on the ticket at `hour`: received, automatic or not, or an agent's reply.
    let message = async |number: i64, direction: &str, automatic: bool, hour: u8| {
        let outbound = direction == "outbound";
        sqlx::query(
            "INSERT INTO messages (id, ticket_id, direction, from_address, author_id, to_address,
                                   automatic, created_at)
             SELECT gen_random_uuid(), id, $2, $3, $4, $5, $6, $7::timestamptz
             FROM tickets WHERE number = $1",
        )
        .bind(number)
        .bind(direction)
        .bind(ADA)
        .bind(outbound.then_some(agent))
        .bind(outbound.then_some(ADA))
        .bind(automatic)
        .bind(at(hour))
        .execute(&db)
        .await
        .unwrap();
    };

    let untouched = ticket("open").await;
    let written_on = ticket("open").await;
    message(written_on, "inbound", false, 9).await;
    message(written_on, "inbound", false, 11).await;
    message(written_on, "inbound", true, 12).await;
    message(written_on, "outbound", false, 13).await;
    let reopened = ticket("open").await;
    changed(reopened, "open", "waiting", 9).await;
    message(reopened, "inbound", false, 10).await;
    changed(reopened, "waiting", "open", 10).await;
    changed(reopened, "open", "resolved", 14).await;
    changed(reopened, "resolved", "open", 15).await;
    let written_on_since = ticket("open").await;
    changed(written_on_since, "open", "waiting", 9).await;
    changed(written_on_since, "waiting", "open", 10).await;
    message(written_on_since, "inbound", false, 16).await;
    let waiting = ticket("waiting").await;
    message(waiting, "inbound", false, 9).await;
    changed(waiting, "open", "waiting", 10).await;
    changed(waiting, "waiting", "open", 11).await;
    changed(waiting, "open", "waiting", 12).await;
    message(waiting, "inbound", true, 17).await;
    let resolved = ticket("resolved").await;
    changed(resolved, "open", "resolved", 9).await;
    changed(resolved, "resolved", "open", 10).await;
    changed(resolved, "open", "resolved", 18).await;
    let closed = ticket("closed").await;
    changed(closed, "open", "resolved", 9).await;
    changed(closed, "resolved", "closed", 19).await;
    let closed_long_ago = ticket("closed").await;
    message(closed_long_ago, "inbound", false, 9).await;
    let waiting_long_ago = ticket("waiting").await;
    message(waiting_long_ago, "inbound", false, 9).await;
    let resolved_long_ago = ticket("resolved").await;
    message(resolved_long_ago, "outbound", false, 9).await;

    migrator.run(&db).await.unwrap();
    let list = Client::new(&db).await.get("/api/tickets").await;
    let turn_since = |number: i64| {
        let rows = list.as_array().unwrap();
        let row = rows.iter().find(|row| row["number"] == number).unwrap();
        assert_eq!(instant(&row["created_at"]), instant(&json!(at(8))));
        instant(&row["turn_since"])
    };
    for (number, hour, what) in [
        (untouched, 8, "its opening"),
        (written_on, 11, "the requester's last message"),
        (reopened, 15, "its last return to Open"),
        (
            written_on_since,
            16,
            "the requester's message after it returned to Open",
        ),
        (waiting, 12, "since it last waits"),
        (resolved, 18, "when it was last resolved"),
        (closed, 19, "when it was closed"),
        (closed_long_ago, 20, "when it last changed"),
        (waiting_long_ago, 20, "when it last changed"),
        (resolved_long_ago, 20, "when it last changed"),
    ] {
        assert_eq!(turn_since(number), instant(&json!(at(hour))), "{what}");
    }
}

/// The upgrade writes every ticket there is and changes nothing else of it: the ticket of a
/// requester who departed since, one of a customer offboarded since, a closed one, which stays at
/// the site it was closed at, a child of a parent ticket and one an add-on opened all pass, and
/// are in the list's own order by when they last changed, as before.
#[sqlx::test(migrations = false)]
async fn the_upgrade_changes_nothing_else_of_the_tickets_there_are(db: PgPool) {
    let migrator = before_the_upgrade(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let ben = testing::requester(&db, brightfield, "ben@brightfield.test").await;
    let otto = testing::requester(&db, oakmont, "otto@oakmont.test").await;
    let mut sites = Vec::new();
    for name in ["Head office", "Depot"] {
        let site = crate::sites::create(&db, brightfield, name, "Via dei Tigli 1");
        sites.push(site.await.unwrap());
    }
    let ada_is_at = async |site: Uuid| {
        let at_site = crate::requesters::RequesterDetails {
            site_id: Some(site),
            ..Default::default()
        };
        crate::requesters::update(&db, ada, &at_site).await.unwrap();
    };

    // Closed while Ada was at the head office; she is at the depot since.
    ada_is_at(sites[0]).await;
    let closed = ticket_there_was(&db, brightfield, Some(ada), "Printer jams", "closed", 10).await;
    ada_is_at(sites[1]).await;
    let departed =
        ticket_there_was(&db, brightfield, Some(ben), "Printer jams", "waiting", 11).await;
    crate::requesters::depart(&db, ben).await.unwrap();
    let offboarded = ticket_there_was(&db, oakmont, Some(otto), "Printer jams", "open", 12).await;
    crate::customers::offboard(&db, oakmont).await.unwrap();
    let parent = ticket_there_was(&db, brightfield, None, "Printer jams", "open", 13).await;
    let child = ticket_there_was(&db, brightfield, Some(ada), "Printer jams", "resolved", 14).await;
    sqlx::query(
        "UPDATE tickets SET parent_id = (SELECT id FROM tickets WHERE number = $2) WHERE number = $1",
    )
    .bind(child)
    .bind(parent)
    .execute(&db)
    .await
    .unwrap();
    // Opened by an add-on, with the reference it keeps.
    let watchtower = testing::addon(&db, "watchtower").await;
    let by_addon: i64 = sqlx::query_scalar(
        "INSERT INTO tickets (id, customer_id, title, opened_by_addon_id, addon_reference,
                              created_at, updated_at)
         VALUES (gen_random_uuid(), $1, 'Disk full', $2, 'disk-7', $3::timestamptz, $4::timestamptz)
         RETURNING number",
    )
    .bind(brightfield)
    .bind(watchtower.id)
    .bind(at(8))
    .bind(at(15))
    .fetch_one(&db)
    .await
    .unwrap();

    migrator.run(&db).await.unwrap();
    let agent = Client::new(&db).await;
    let list = agent.get("/api/tickets").await;
    let rows = list.as_array().unwrap();
    let numbers: Vec<i64> = rows.iter().map(|r| r["number"].as_i64().unwrap()).collect();
    assert_eq!(
        numbers,
        [by_addon, child, parent, offboarded, departed, closed]
    );
    let changed: Vec<OffsetDateTime> = rows.iter().map(|r| instant(&r["updated_at"])).collect();
    let as_before = [15, 14, 13, 12, 11, 10].map(|hour| instant(&json!(at(hour))));
    assert_eq!(changed, as_before);
    let row = |number: i64| rows.iter().find(|r| r["number"] == number).unwrap();
    assert_eq!(
        row(closed)["sites"],
        json!([{"id": sites[0], "name": "Head office"}])
    );
    assert_eq!(
        row(child)["sites"],
        json!([{"id": sites[1], "name": "Depot"}])
    );
    assert_eq!(row(departed)["requester_departed"], true);
    assert_eq!(row(offboarded)["customer_name"], "Oakmont");
    let ticket = async |number: i64| agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket(child).await["parent"]["number"], parent);
    assert_eq!(ticket(by_addon).await["opened_by_addon"], "watchtower");
    assert_eq!(ticket(by_addon).await["worked_on_by_agent"], false);
}
