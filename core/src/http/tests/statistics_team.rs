//! The Team tab of the statistics (docs/domain-rules.md, "Statistics"; ADR 0021): the tickets open
//! now, the add-ons' proposals accepted by kind and the remote sessions by view, on small sets
//! where the answer is counted by hand, for the customers of each agent's customer access. The tickets
//! by agent are in `statistics_agents`.
//!
//! The help desk is in Rome, an hour ahead of UTC on these days of March 2026.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_messages::e_mail_by;
use super::remote_access::{LinkAnswer, offering, stub};
use super::statistics::Desk;
use super::{ADA, Client, addon, agent_with};
use crate::customer_access::CustomerAccess;
use crate::proposals::{Content, Kind};
use crate::roles::Permission;
use crate::testing::{self, Answer};

const TEAM: &str = "/api/statistics/team";
const ADMIN: &str = "marco@northgate.test";
const LENA: &str = "lena@northgate.test";
const MADE: StatusCode = StatusCode::CREATED;
const DONE: StatusCode = StatusCode::NO_CONTENT;
const OK: StatusCode = StatusCode::OK;
/// The day most of these tests read, and an instant of it.
const DAY: &str = "from=2026-03-03&to=2026-03-03";
const NOON: &str = "2026-03-03T11:00:00Z";

/// A desk with the Assistant, which proposes, and MeshCentral, which opens every view of its assets
/// for an hour.
struct Team {
    desk: Desk,
    assistant: Client,
}

impl std::ops::Deref for Team {
    type Target = Desk;

    fn deref(&self) -> &Desk {
        &self.desk
    }
}

impl Team {
    async fn new(db: PgPool) -> Team {
        let desk = Desk::new(db).await;
        let admin = desk.admin().await;
        let assistant = addon(&desk.db, &admin, "assistant", &["proposals:write"])
            .await
            .in_state(desk.state.clone());
        let (clock, opened) = (desk.state.clock.clone(), Arc::new(AtomicUsize::new(0)));
        let stub = stub(
            |_| Answer::Json(offering(&["desktop", "terminal", "files"], true)),
            move |_| LinkAnswer::Opened {
                id: format!("share-{}", opened.fetch_add(1, Ordering::Relaxed)),
                ends_at: clock.now() + time::Duration::hours(1),
            },
        )
        .await;
        crate::addons::register(&desk.db, "meshcentral", &stub.url, &[], &[])
            .await
            .unwrap();
        Team { desk, assistant }
    }

    /// A new topic's id.
    async fn topic(&self, name: &str) -> String {
        let body = json!({"parent_id": null, "names": {"en": name, "it": name}});
        let admin = self.admin().await;
        let topic = admin.does("POST", "/api/topics", body, MADE).await;
        topic["id"].as_str().unwrap().to_owned()
    }

    async fn team(&self, query: &str) -> Value {
        self.team_as(ADMIN, query).await
    }

    async fn team_as(&self, email: &str, query: &str) -> Value {
        let agent = self.signed_in(email).await;
        agent.get(&format!("{TEAM}?{query}")).await
    }

    /// The number of the ticket Ada opens by e-mail at `instant`: one with somebody to reply to.
    async fn ada_writes(&self, instant: &str) -> i64 {
        testing::requester(&self.db, self.brightfield, ADA).await;
        self.at(instant);
        e_mail_by(&self.state.clock, &self.db, ADA, "Ada", "Printer", None).await
    }

    /// The Assistant proposes `content` on the inbox message or the ticket `target`.
    async fn proposes(&self, target: Value, content: Value) -> Uuid {
        let mut proposal = json!({"content": content, "rationale": "Seen in the message."});
        let target = target.as_object().unwrap().clone();
        proposal.as_object_mut().unwrap().extend(target);
        let made = self
            .assistant
            .does("POST", "/api/addon/proposals", proposal, MADE)
            .await;
        made["id"].as_str().unwrap().parse().unwrap()
    }

    /// An agent decides on the proposal as `decision` says, accept or discard, at `instant`, which
    /// the database's own clock would not know.
    async fn decides(&self, proposal: Uuid, decision: &str, instant: &str) {
        let uri = format!("/api/proposals/{proposal}/{decision}");
        let (status, answer) = self.admin().await.call("POST", &uri, None).await;
        assert!(status.is_success(), "{decision}: {answer}");
        sqlx::query("UPDATE proposals SET decided_at = $2::text::timestamptz WHERE id = $1")
            .bind(proposal)
            .bind(instant)
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// The Assistant proposes `content` on the ticket, and an agent decides on it at `instant`.
    async fn decided(&self, number: i64, content: Value, decision: &str, instant: &str) {
        let proposal = self
            .proposes(json!({"ticket_number": number}), content)
            .await;
        self.decides(proposal, decision, instant).await;
    }

    /// The Assistant proposes to do `action` with a new inbox message of `from`, and an agent
    /// decides on it at noon.
    async fn sorted(&self, from: &str, action: Value, decision: &str) {
        let message = testing::inbox_message(&self.db, from).await;
        let mut content = json!({"kind": "triage"});
        let action = action.as_object().unwrap().clone();
        content.as_object_mut().unwrap().extend(action);
        let proposal = self.proposes(json!({"message_id": message}), content).await;
        self.decides(proposal, decision, NOON).await;
    }

    /// An asset of `customer` that MeshCentral reaches.
    async fn reached(&self, customer: Uuid, name: &str) -> Uuid {
        testing::supplied_asset(&self.db, customer, name, "meshcentral", name).await
    }

    /// An agent opens `view` of the asset at `instant`, from the ticket if any, which links it.
    async fn connects(&self, (asset, view): (Uuid, &str), ticket: Option<i64>, instant: &str) {
        self.at(instant);
        let admin = self.admin().await;
        if let Some(number) = ticket {
            let uri = format!("/api/tickets/{number}/assets/{asset}");
            let (status, answer) = admin.call("PUT", &uri, None).await;
            assert_eq!(status, DONE, "{answer}");
        }
        let (status, answer) = asks_for(&admin, asset, view, ticket).await;
        assert_eq!(status, MADE, "{answer}");
    }

    /// The ticket moves to `customer`, with no requester.
    async fn moves_to(&self, number: i64, customer: Uuid) {
        let uri = format!("/api/tickets/{number}/customer");
        let body = json!({"customer_id": customer, "requester": "remove"});
        self.admin().await.does("PUT", &uri, body, OK).await;
    }
}

/// Asks MeshCentral to open `view` of the asset, from the ticket if any.
async fn asks_for(
    agent: &Client,
    asset: Uuid,
    view: &str,
    ticket: Option<i64>,
) -> (StatusCode, Value) {
    let uri = format!("/api/assets/{asset}/remote-sessions");
    let body = json!({"addon": "meshcentral", "view": view, "ticket_number": ticket});
    agent.call("POST", &uri, Some(body)).await
}

fn high() -> Value {
    json!({"kind": "priority", "priority": "high"})
}

fn draft() -> Value {
    json!({"kind": "reply", "body": "Restart it."})
}

/// The tickets open now: all of them, those waiting for the help desk and the unassigned ones.
fn open_now(team: &Value) -> [i64; 3] {
    ["tickets", "waiting_for_help_desk", "unassigned"]
        .map(|figure| team["open_now"][figure].as_i64().unwrap())
}

/// How many proposals were accepted of those decided: `2/3`.
fn accepted(decided: &Value) -> String {
    format!("{}/{}", decided["accepted"], decided["of"])
}

/// The kinds with a proposal decided: `priority 2/3`.
fn by_kind(team: &Value) -> Vec<String> {
    let kinds = team["proposals_by_kind"].as_array().unwrap();
    kinds
        .iter()
        .filter(|kind| kind["of"] != 0)
        .map(|kind| format!("{} {}", kind["kind"].as_str().unwrap(), accepted(kind)))
        .collect()
}

/// The remote sessions opened by view, in their order: desktop, terminal and files.
fn by_view(team: &Value) -> Vec<i64> {
    let views = team["remote_sessions_by_view"].as_array().unwrap();
    let names: Vec<_> = views.iter().map(|view| view["view"].clone()).collect();
    assert_eq!(names, ["desktop", "terminal", "files"]);
    views
        .iter()
        .map(|view| view["opened"].as_i64().unwrap())
        .collect()
}

/// Open now are the tickets open or waiting as the figures are read, whatever the period: the open
/// ones wait for the help desk, as on the bench, and one that waits can have no assignee either.
#[sqlx::test]
async fn open_now_are_the_tickets_open_or_waiting_whatever_the_period(db: PgPool) {
    let team = Team::new(db).await;
    let agents = team.admin().await.get("/api/agents").await;
    let marco = &agents[0]["id"];
    for (state, assigned) in [
        ("open", true),
        ("open", true),
        ("open", false),
        ("waiting", true),
        ("waiting", false),
        ("resolved", false),
        ("closed", false),
    ] {
        let number = team.opens(team.brightfield, "2026-03-02T10:00:00Z").await;
        if assigned {
            let uri = format!("/api/tickets/{number}/assignee");
            let body = json!({"agent_id": marco});
            team.admin().await.does("PUT", &uri, body, DONE).await;
        }
        if state != "open" {
            team.moves(number, &[(state, "2026-03-02T11:00:00Z")]).await;
        }
    }
    for query in ["period=7d", "from=2025-01-01&to=2025-01-31", DAY] {
        assert_eq!(open_now(&team.team(query).await), [5, 3, 2], "{query}");
    }
}

/// A proposal counts on the day an agent accepted or discarded it, in Rome, whenever it was made.
/// The share accepted is rounded down, beside that of the period before, and told by kind, those
/// with none included.
#[sqlx::test]
async fn a_proposal_counts_in_the_period_it_was_decided_in(db: PgPool) {
    let team = Team::new(db).await;
    let number = team.ada_writes("2026-03-02T10:00:00Z").await;
    for (content, decision, instant) in [
        (high(), "discard", "2026-03-01T22:59:59Z"),
        (high(), "accept", "2026-03-01T23:00:00Z"),
        (draft(), "discard", "2026-03-02T22:59:59Z"),
        (high(), "accept", "2026-03-02T23:00:00Z"),
        (draft(), "accept", NOON),
        (draft(), "discard", "2026-03-03T22:59:59Z"),
        (draft(), "accept", "2026-03-03T23:00:00Z"),
    ] {
        team.decided(number, content, decision, instant).await;
    }
    let day = team.team(DAY).await;
    assert_eq!(
        day["proposals"],
        json!({
            "accepted": 2, "of": 3, "percent": 66,
            "before": {"accepted": 1, "of": 2, "percent": 50},
        })
    );
    let kind = |kind: &str, accepted: i64, of: i64, percent: Option<i64>| json!({"kind": kind, "accepted": accepted, "of": of, "percent": percent});
    assert_eq!(
        day["proposals_by_kind"],
        json!([
            kind("triage", 0, 0, None),
            kind("priority", 1, 1, Some(100)),
            kind("topic", 0, 0, None),
            kind("assets", 0, 0, None),
            kind("services", 0, 0, None),
            kind("reply", 1, 2, Some(50)),
        ])
    );
    assert_eq!(day["complete_from"], Value::Null);
    let none = json!({"accepted": 0, "of": 0, "percent": null});
    let after = team.team("from=2026-03-05&to=2026-03-05").await;
    assert_eq!(after["proposals"]["percent"], Value::Null);
    assert_eq!(
        after["proposals"]["before"],
        json!({"accepted": 1, "of": 1, "percent": 100})
    );
    let long_after = team.team("from=2026-04-01&to=2026-04-01").await;
    assert_eq!(long_after["proposals"]["before"], none);
}

/// A proposal that no agent decided on is neither accepted nor discarded: one replaced by a newer
/// one, one closed as the ticket was given a topic by hand, and one still open, also on a ticket
/// closed since. A link proposal, which the core makes of an asset, is none of these.
#[sqlx::test]
async fn a_proposal_nobody_decided_on_counts_nowhere(db: PgPool) {
    let team = Team::new(db).await;
    let admin = team.admin().await;
    let topics = [team.topic("Doors").await, team.topic("Badges").await];
    let topic = json!({"kind": "topic", "topic_id": topics[0]});
    let by_hand = team.opens(team.brightfield, "2026-03-03T10:00:00Z").await;
    let on = |number: i64| json!({"ticket_number": number});
    team.proposes(on(by_hand), topic.clone()).await;
    let uri = format!("/api/tickets/{by_hand}/topic");
    let body = json!({"topic_id": topics[1]});
    admin.does("PUT", &uri, body, DONE).await;
    let replaced = team.ada_writes("2026-03-03T10:00:00Z").await;
    team.proposes(on(replaced), high()).await;
    team.decided(replaced, high(), "accept", NOON).await;
    team.decided(replaced, topic, "accept", NOON).await;
    team.proposes(on(replaced), draft()).await;
    team.moves(replaced, &[("closed", "2026-03-03T10:30:00Z")])
        .await;
    // A link proposal, accepted on the day by the core's clock and by the database's.
    testing::asset(&team.db, team.brightfield, "Laptop", "PC-0042").await;
    let scope = &["catalog:write"];
    let supplier = addon(&team.db, &admin, "watchtower", scope).await;
    let supplied = json!({"reference": "pc", "customer_id": team.brightfield, "kind": "Laptop",
        "name": "PC-0042"});
    let proposed = StatusCode::ACCEPTED;
    let link = supplier
        .does("POST", "/api/addon/assets", supplied, proposed)
        .await;
    let id = link["id"].as_str().unwrap();
    let uri = format!("/api/asset-link-proposals/{id}/accept");
    let (status, answer) = admin.call("POST", &uri, None).await;
    assert!(status.is_success(), "{answer}");
    sqlx::query("UPDATE asset_link_proposals SET decided_at = $1::text::timestamptz")
        .bind(NOON)
        .execute(&team.db)
        .await
        .unwrap();
    // Those nobody decided on were closed on the day too.
    sqlx::query(
        "UPDATE proposals SET decided_at = $1::text::timestamptz WHERE state = 'superseded'",
    )
    .bind(NOON)
    .execute(&team.db)
    .await
    .unwrap();
    assert_eq!(
        by_kind(&team.team(DAY).await),
        ["priority 1/1", "topic 1/1"]
    );
}

/// A remote session counts on the day it was opened, in Rome, by its view, from a ticket or not. A
/// refused attempt and one the add-on has not answered are none.
#[sqlx::test]
async fn a_remote_session_counts_in_the_period_it_was_opened_in(db: PgPool) {
    let team = Team::new(db).await;
    let noon = "2026-03-05T11:00:00Z";
    let pc = team.reached(team.brightfield, "PC-0042").await;
    let number = team.opens(team.brightfield, "2026-03-02T10:00:00Z").await;
    for (view, ticket, instant) in [
        ("desktop", None, "2026-03-03T22:59:59Z"),
        ("desktop", None, "2026-03-04T22:59:59Z"),
        ("desktop", None, "2026-03-04T23:00:00Z"),
        ("desktop", Some(number), noon),
        ("files", Some(number), "2026-03-05T22:59:59Z"),
        ("files", None, "2026-03-05T23:00:00Z"),
    ] {
        team.connects((pc, view), ticket, instant).await;
    }
    team.at(noon);
    let other = team.opens(team.brightfield, noon).await;
    let admin = team.admin().await;
    let (status, answer) = asks_for(&admin, pc, "terminal", Some(other)).await;
    assert_eq!(status, StatusCode::CONFLICT, "not on its ticket: {answer}");
    // As when the core stopped while it asked the add-on.
    sqlx::query(
        "INSERT INTO remote_sessions (id, agent_id, asset_id, customer_id, view, addon, started_at)
         SELECT $1, agent_id, asset_id, customer_id, 'terminal', addon, $2::text::timestamptz
         FROM remote_sessions LIMIT 1",
    )
    .bind(Uuid::new_v4())
    .bind(noon)
    .execute(&team.db)
    .await
    .unwrap();
    let day = team.team("from=2026-03-05&to=2026-03-05").await;
    assert_eq!(by_view(&day), [2, 0, 1]);
    assert_eq!(
        day["remote_sessions"],
        json!({"value": 3, "before": 1, "change_percent": 200})
    );
    let before = team.team("from=2026-02-20&to=2026-02-28").await;
    assert_eq!(by_view(&before), [0, 0, 0]);
    assert_eq!(
        before["remote_sessions"],
        json!({"value": 0, "before": 0, "change_percent": null})
    );
}

/// Every filter narrows what is of a ticket by the ticket as it is now. What is of none, an inbox
/// message discarded or a remote session opened from the asset's page, is of a customer and of no
/// priority, topic or origin.
#[sqlx::test]
async fn the_figures_are_filtered_by_customer_priority_topic_and_origin(db: PgPool) {
    let team = Team::new(db).await;
    let oakmont = testing::customer(&team.db, "Oakmont").await;
    let badges = team.topic("Badges").await;
    for (customer, pc, sender) in [
        (team.brightfield, "PC-0042", "ada@brightfield.test"),
        (oakmont, "PC-0043", "otto@oakmont.test"),
    ] {
        let departed = testing::requester(&team.db, customer, sender).await;
        crate::requesters::depart(&team.db, departed).await.unwrap();
        let pc = team.reached(customer, pc).await;
        team.at("2026-03-03T09:00:00Z");
        team.sorted(sender, json!({"action": "discard"}), "accept")
            .await;
        team.connects((pc, "files"), None, NOON).await;
        if customer == oakmont {
            break;
        }
        let number = team.opens(customer, "2026-03-03T10:00:00Z").await;
        // Accepted, it makes the ticket high.
        team.decided(number, high(), "accept", NOON).await;
        let topic = json!({"kind": "topic", "topic_id": badges});
        team.decided(number, topic, "accept", NOON).await;
        team.connects((pc, "desktop"), Some(number), NOON).await;
    }
    // From a message of someone nobody knows: with the ticket it opened, and discarded, of nobody.
    let opens = json!({"action": "open_ticket", "customer_id": oakmont});
    team.sorted("ina@elsewhere.test", opens, "accept").await;
    team.sorted(
        "ina@elsewhere.test",
        json!({"action": "discard"}),
        "discard",
    )
    .await;

    let on_the_ticket = || vec!["priority 1/1", "topic 1/1"];
    let nothing = Uuid::new_v4();
    for (filter, open, kinds, views) in [
        (
            String::new(),
            2,
            vec!["triage 3/4", "priority 1/1", "topic 1/1"],
            [1, 0, 2],
        ),
        (
            format!("customer={}", team.brightfield),
            1,
            vec!["triage 1/1", "priority 1/1", "topic 1/1"],
            [1, 0, 1],
        ),
        (
            format!("customer={oakmont}"),
            1,
            vec!["triage 2/2"],
            [0, 0, 1],
        ),
        (format!("customer={nothing}"), 0, vec![], [0, 0, 0]),
        ("priority=high".to_owned(), 1, on_the_ticket(), [1, 0, 0]),
        (
            "priority=normal".to_owned(),
            1,
            vec!["triage 1/1"],
            [0, 0, 0],
        ),
        (format!("topic={badges}"), 1, on_the_ticket(), [1, 0, 0]),
        (format!("topic={nothing}"), 0, vec![], [0, 0, 0]),
        ("origin=agent".to_owned(), 1, on_the_ticket(), [1, 0, 0]),
        ("origin=mail".to_owned(), 1, vec!["triage 1/1"], [0, 0, 0]),
        (
            format!("customer={oakmont}&priority=high"),
            0,
            vec![],
            [0, 0, 0],
        ),
    ] {
        let answer = team.team(&format!("{DAY}&{filter}")).await;
        assert_eq!(open_now(&answer), [open; 3], "{filter}");
        assert_eq!(by_kind(&answer), kinds, "{filter}");
        assert_eq!(by_view(&answer), views, "{filter}");
        let sessions: i64 = views.iter().sum();
        assert_eq!(answer["remote_sessions"]["value"], sessions, "{filter}");
    }
}

/// The figures of an agent limited to Brightfield, who has no permission, are those of a help desk
/// without Oakmont, whose id finds what one that does not exist does. They leave out, as the
/// agent's lists do, a proposal that names Oakmont, its ticket or its asset, also on what is
/// Brightfield's, and the messages of senders the agent does not see in the inbox.
#[sqlx::test]
async fn the_figures_count_only_the_customers_within_the_access(db: PgPool) {
    let team = Team::new(db).await;
    let oakmont = testing::customer(&team.db, "Oakmont").await;
    for (email, customers) in [
        (LENA, vec![team.brightfield]),
        ("nina@northgate.test", vec![]),
    ] {
        agent_with(&team.db, email, &[], &CustomerAccess::Only(customers)).await;
    }
    let works = async |customer: Uuid, sender: &str| {
        let departed = testing::requester(&team.db, customer, sender).await;
        crate::requesters::depart(&team.db, departed).await.unwrap();
        let pc = team.reached(customer, sender).await;
        let monitor = testing::asset(&team.db, customer, "Monitor", "MON-0042").await;
        let number = team.opens(customer, "2026-03-03T10:00:00Z").await;
        team.decided(number, high(), "accept", NOON).await;
        let assets = json!({"kind": "assets", "asset_ids": [pc, monitor]});
        team.decided(number, assets, "accept", NOON).await;
        for (action, decision) in [
            (json!({"action": "discard"}), "accept"),
            (
                json!({"action": "open_ticket", "customer_id": customer}),
                "discard",
            ),
            (
                json!({"action": "attach", "ticket_number": number}),
                "accept",
            ),
        ] {
            team.sorted(sender, action, decision).await;
        }
        team.connects((pc, "desktop"), Some(number), NOON).await;
        team.connects((pc, "files"), None, NOON).await;
        (number, pc)
    };
    let ada = "ada@brightfield.test";
    let (ours, _) = works(team.brightfield, ada).await;
    let without_oakmont = team.team(DAY).await;
    assert_eq!(open_now(&without_oakmont), [1, 1, 1]);
    assert_eq!(
        by_kind(&without_oakmont),
        ["triage 2/3", "priority 1/1", "assets 1/1"]
    );
    assert_eq!(by_view(&without_oakmont), [1, 0, 1]);

    let (theirs, _) = works(oakmont, "otto@oakmont.test").await;
    // Naming Oakmont on Ada's messages, which Lena sees without the proposal; and a sender nobody
    // knows, whose message she does not see.
    for (action, decision) in [
        (
            json!({"action": "open_ticket", "customer_id": oakmont}),
            "discard",
        ),
        (
            json!({"action": "attach", "ticket_number": theirs}),
            "discard",
        ),
    ] {
        team.sorted(ada, action, decision).await;
    }
    team.sorted("ina@elsewhere.test", json!({"action": "discard"}), "accept")
        .await;
    let everything = team.team(DAY).await;
    assert_eq!(open_now(&everything), [2, 2, 2]);
    assert_eq!(
        by_kind(&everything),
        ["triage 5/9", "priority 2/2", "assets 2/2"]
    );
    assert_eq!(by_view(&everything), [2, 0, 2]);
    assert_eq!(team.team_as(LENA, DAY).await, without_oakmont);

    let of = |customer: Uuid| format!("{DAY}&customer={customer}");
    assert_eq!(
        team.team_as(LENA, &of(team.brightfield)).await,
        without_oakmont
    );
    let nothing = team.team_as(LENA, &of(Uuid::new_v4())).await;
    assert_eq!(team.team_as(LENA, &of(oakmont)).await, nothing);
    assert_eq!(team.team_as("nina@northgate.test", DAY).await, nothing);
    assert_eq!(open_now(&nothing), [0, 0, 0]);
    assert_eq!(accepted(&nothing["proposals"]), "0/0");
    assert_eq!(by_view(&nothing), [0, 0, 0]);

    // Oakmont's ticket comes to Brightfield with its proposals and with the message attached to it,
    // but for the proposal of Oakmont's asset, while the remote session on that asset stays
    // Oakmont's. The proposal to attach Ada's message to it names Brightfield's ticket now.
    team.moves_to(theirs, team.brightfield).await;
    let with_theirs = team.team_as(LENA, DAY).await;
    assert_eq!(open_now(&with_theirs), [2, 2, 2]);
    assert_eq!(
        by_kind(&with_theirs),
        ["triage 3/5", "priority 2/2", "assets 1/1"]
    );
    assert_eq!(by_view(&with_theirs), [1, 0, 1]);

    let badges = team.topic("Badges").await;
    let uri = format!("/api/tickets/{ours}/topic");
    let on_badges = json!({"topic_id": badges});
    team.admin().await.does("PUT", &uri, on_badges, DONE).await;
    // Brightfield's goes to Oakmont: the remote session stays with the asset, and no filter tells
    // Lena what the ticket it was opened from is now.
    team.moves_to(ours, oakmont).await;
    assert_eq!(by_view(&team.team_as(LENA, DAY).await), [1, 0, 1]);
    for filter in [
        "priority=high".to_owned(),
        "origin=agent".to_owned(),
        format!("topic={badges}"),
    ] {
        for (email, sessions) in [(LENA, 0), (ADMIN, 1)] {
            let query = format!("{}&{filter}", of(team.brightfield));
            let answer = team.team_as(email, &query).await;
            assert_eq!(by_view(&answer)[0], sessions, "{email}: {filter}");
        }
    }
}

/// On a parent ticket a limited agent is shown only the messages of requesters of their customers,
/// and a proposal on another one counts for them no more than the message shows. On a ticket that is
/// no parent they are shown every message.
#[sqlx::test]
async fn a_proposal_on_a_message_not_shown_on_a_parent_is_not_counted(db: PgPool) {
    let team = Team::new(db).await;
    let northgate = testing::help_desk(&team.db).await;
    let access = CustomerAccess::Only(vec![northgate]);
    agent_with(&team.db, LENA, &[], &access).await;
    testing::requester(&team.db, northgate, "sara@northgate.test").await;
    testing::requester(&team.db, team.brightfield, ADA).await;
    let outage = team.opens(northgate, "2026-03-03T10:00:00Z").await;
    let child = team.opens(team.brightfield, "2026-03-03T10:00:00Z").await;
    for sender in ["sara@northgate.test", ADA, "ina@elsewhere.test"] {
        let attach = json!({"action": "attach", "ticket_number": outage});
        team.sorted(sender, attach, "accept").await;
    }
    assert_eq!(by_kind(&team.team_as(LENA, DAY).await), ["triage 3/3"]);
    let uri = format!("/api/tickets/{child}/parent");
    let body = json!({"parent_number": outage});
    team.admin().await.does("PUT", &uri, body, DONE).await;
    assert_eq!(by_kind(&team.team_as(LENA, DAY).await), ["triage 1/1"]);
    assert_eq!(by_kind(&team.team(DAY).await), ["triage 3/3"]);
}

/// A message of a requester of an offboarded customer is that customer's in the inbox, and so is
/// what was proposed on it.
#[sqlx::test]
async fn a_proposal_counts_under_the_offboarded_customer_of_its_sender(db: PgPool) {
    let team = Team::new(db).await;
    let access = CustomerAccess::Only(vec![team.brightfield]);
    agent_with(&team.db, LENA, &[], &access).await;
    testing::requester(&team.db, team.brightfield, ADA).await;
    team.sorted(ADA, json!({"action": "discard"}), "accept")
        .await;
    assert_eq!(by_kind(&team.team_as(LENA, DAY).await), [""; 0]);
    crate::customers::offboard(&team.db, team.brightfield)
        .await
        .unwrap();
    assert_eq!(by_kind(&team.team_as(LENA, DAY).await), ["triage 1/1"]);
}

/// A discarded proposal with a content this version cannot read may name anyone: a limited agent's
/// figures leave it out, whatever its kind, and count those that can be read. One of a kind this
/// version does not know counts for nobody.
#[sqlx::test]
async fn a_proposal_that_cannot_be_read_counts_for_no_limited_agent(db: PgPool) {
    let team = Team::new(db).await;
    let access = CustomerAccess::Only(vec![team.brightfield]);
    agent_with(&team.db, LENA, &[], &access).await;
    let number = team.opens(team.brightfield, NOON).await;
    let pc = testing::asset(&team.db, team.brightfield, "Desktop", "PC-0042").await;
    let anything = Uuid::new_v4();
    // As a newer version's migration would for its own kinds.
    sqlx::query(
        "ALTER TABLE proposals DROP CONSTRAINT proposals_kind_check,
                               DROP CONSTRAINT proposals_check1",
    )
    .execute(&team.db)
    .await
    .unwrap();
    let discarded = async |kind: &str, on_message: bool, content: Value| {
        // One on a message is on one that joined Brightfield's ticket.
        let message = testing::inbox_message(&team.db, ADA).await;
        sqlx::query(
            "UPDATE messages SET sorted_at = now(), sorted_as = 'attached',
                                 ticket_id = (SELECT id FROM tickets WHERE number = $2)
             WHERE id = $1",
        )
        .bind(message)
        .bind(number)
        .execute(&team.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO proposals (id, addon_id, message_id, ticket_id, kind, content, state,
                                    decided_at)
             SELECT $1, a.id, CASE WHEN $2 THEN $3 END,
                    CASE WHEN NOT $2 THEN (SELECT id FROM tickets WHERE number = $4) END, $5, $6,
                    'discarded', $7::text::timestamptz
             FROM addons a WHERE a.name = 'assistant'",
        )
        .bind(Uuid::new_v4())
        .bind(on_message)
        .bind(message)
        .bind(number)
        .bind(kind)
        .bind(content)
        .bind(NOON)
        .execute(&team.db)
        .await
        .unwrap();
    };
    for kind in Kind::ALL {
        let (read, not_read) = match kind {
            Kind::Triage => (
                vec![
                    json!({"action": "discard"}),
                    json!({"action": "attach", "ticket_number": number}),
                    json!({"action": "open_ticket", "customer_id": team.brightfield}),
                ],
                vec![
                    json!({"action": "forward"}),
                    json!({"action": "attach", "ticket_number": "the first"}),
                    json!({"action": "attach", "ticket_number": 1e30}),
                    json!({"action": "attach", "ticket_number": number.to_string()}),
                    json!({"action": "attach", "ticket_number": [number]}),
                    json!({"action": "attach", "ticket_number": null}),
                    json!({"action": "open_ticket"}),
                    json!({"action": "open_ticket", "customer_id": [team.brightfield]}),
                ],
            ),
            Kind::Priority => (
                vec![json!({"priority": "low"}), json!({"priority": "urgent"})],
                vec![json!({"priority": "blocker"}), json!({})],
            ),
            Kind::Topic => (
                vec![json!({"topic_id": anything})],
                vec![
                    json!({"topic_id": "Badges"}),
                    json!({"topic_id": [anything]}),
                    json!({"topic_id": null}),
                    json!({"path": ["Badges"]}),
                ],
            ),
            Kind::Assets => (
                vec![json!({"asset_ids": [pc]}), json!({"asset_ids": [pc, pc]})],
                vec![
                    json!({"asset_ids": pc}),
                    json!({"asset_ids": [pc, "PC-0042"]}),
                    json!({"asset_ids": {"id": pc}}),
                    json!({"asset_ids": [[pc]]}),
                    json!({"asset_ids": [pc, [pc]]}),
                    json!({"asset_ids": ["null"]}),
                    json!({"asset_ids": [null]}),
                    json!({"asset_ids": [pc, null]}),
                    json!({"asset_ids": json!([pc]).to_string()}),
                ],
            ),
            Kind::Services => (
                vec![json!({"service_ids": [anything, anything]})],
                vec![
                    json!({"service_ids": "mail"}),
                    json!({"service_ids": [[anything]]}),
                    json!({"service_ids": ["null"]}),
                    json!({"service_ids": [null]}),
                    json!({"service_ids": json!([anything]).to_string()}),
                    json!({}),
                ],
            ),
            Kind::Reply => (
                vec![json!({"body": "Restart it."})],
                vec![json!({"body": {"html": "Restart it."}}), json!({})],
            ),
        };
        let word = kind.as_str();
        let [counted, not_counted] = [read, not_read].map(|contents| {
            contents.into_iter().map(|mut content| {
                content["kind"] = json!(word);
                content
            })
        });
        let (counted, not_counted): (Vec<_>, Vec<_>) = (counted.collect(), not_counted.collect());
        for (contents, known) in [(&counted, true), (&not_counted, false)] {
            for content in contents {
                let read = serde_json::from_value::<Content>(content.clone()).is_ok();
                assert_eq!(read, known, "{content}");
                discarded(word, kind == Kind::Triage, content.clone()).await;
            }
        }
        let of = |team: &Value| {
            let kinds = team["proposals_by_kind"].as_array().unwrap();
            kinds.iter().find(|of| of["kind"] == word).unwrap()["of"].clone()
        };
        assert_eq!(of(&team.team_as(LENA, DAY).await), counted.len(), "{word}");
        let all = counted.len() + not_counted.len();
        assert_eq!(of(&team.team(DAY).await), all, "{word}");
    }
    let before = team.team(DAY).await;
    discarded("merge", false, json!({"kind": "merge", "into": number})).await;
    assert_eq!(team.team(DAY).await, before);
}

/// While figures per agent are off nothing in the answer says which agent works on the tickets, decided
/// on the proposals or opened the remote sessions. Once they are on, the figures filtered on an agent
/// are those of the tickets assigned to them, whoever decided or opened: what is on no ticket, or on
/// another's, is not among them, also when that agent did it.
#[sqlx::test]
async fn an_agent_s_figures_are_of_their_tickets_whoever_did_the_work(db: PgPool) {
    let team = Team::new(db).await;
    let everywhere = &CustomerAccess::All;
    let lena = agent_with(&team.db, LENA, &[Permission::WorkTickets], everywhere)
        .await
        .agent;
    let agents = team.admin().await.get("/api/agents").await;
    let agents = agents.as_array().unwrap();
    assert_eq!(agents.len(), 2);
    let pc = team.reached(team.brightfield, "PC-0042").await;
    let number = team.opens(team.brightfield, "2026-03-03T10:00:00Z").await;
    let uri = format!("/api/tickets/{number}/assignee");
    let body = json!({"agent_id": lena});
    team.admin().await.does("PUT", &uri, body, DONE).await;
    // Marco does all the work, on Lena's ticket, on one of nobody and on none.
    team.decided(number, high(), "accept", NOON).await;
    team.connects((pc, "desktop"), Some(number), NOON).await;
    let nobody_s = team.opens(team.brightfield, "2026-03-03T10:00:00Z").await;
    team.decided(nobody_s, high(), "discard", NOON).await;
    team.connects((pc, "files"), None, NOON).await;
    let discard = json!({"action": "discard"});
    team.sorted("ina@elsewhere.test", discard, "accept").await;

    let answer = team.team(DAY).await;
    assert_eq!(open_now(&answer), [2, 2, 1]);
    assert_eq!(by_kind(&answer), ["triage 1/1", "priority 1/2"]);
    let written = answer.to_string();
    for agent in agents {
        for of in ["id", "name", "email"] {
            let word = agent[of].as_str().unwrap();
            assert!(!written.contains(word), "{word} in {written}");
        }
    }

    let turn_on = json!({"on": true, "acknowledged": true});
    let admin = team.admin().await;
    admin
        .does("PUT", "/api/figures-per-agent", turn_on, DONE)
        .await;
    let of_lena = team.team(&format!("{DAY}&agent={lena}")).await;
    assert_eq!(open_now(&of_lena), [1, 1, 0]);
    assert_eq!(by_kind(&of_lena), ["priority 1/1"]);
    assert_eq!(by_view(&of_lena), [1, 0, 0]);
    let marco = agents.iter().find(|agent| agent["email"] == ADMIN).unwrap();
    let marco = marco["id"].as_str().unwrap();
    let of_marco = team.team(&format!("{DAY}&agent={marco}")).await;
    assert_eq!(open_now(&of_marco), [0, 0, 0]);
    assert_eq!(by_kind(&of_marco), Vec::<String>::new());
    assert_eq!(by_view(&of_marco), [0, 0, 0]);
}
