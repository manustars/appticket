//! The tickets at risk now, or with a deadline missed and not ended yet (docs/domain-rules.md,
//! "SLAs"), as the bench reads them: the ticket list narrowed to them (`at_risk=true`) and how many
//! they are (`GET /api/tickets/at-risk-count`), the same tickets that the Overview of the statistics
//! counts, within the agent's customer access (ADR 0012).
//!
//! By the SLA of these tests a normal ticket has 4 hours for its first response and 24 for its
//! solution, by the clock, and is at risk with less than a quarter of either left.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::statistics::Desk;
use super::{ADA, Client, agent_with, statistics_sla};
use crate::customer_access::CustomerAccess;
use crate::http::tickets::NEXT_CURSOR_HEADER;
use crate::testing;

const COUNT: &str = "/api/tickets/at-risk-count";
const ADMIN: &str = "marco@northgate.test";
const LENA: &str = "lena@northgate.test";
const OMAR: &str = "omar@northgate.test";
/// When the tickets are read.
const NOW: &str = "2026-03-03T12:00:00Z";
/// Openings with, at that time, a solution missed two hours ago, one at risk and one in time.
const MISSED: &str = "2026-03-02T10:00:00Z";
const AT_RISK: &str = "2026-03-02T14:00:00Z";
const IN_TIME: &str = "2026-03-03T10:00:00Z";

async fn desk_with_its_sla(db: PgPool) -> Desk {
    let desk = Desk::new(db).await;
    statistics_sla::gets_its_sla(&desk).await;
    desk
}

fn numbers(list: &Value) -> Vec<i64> {
    let rows = list.as_array().unwrap().iter();
    rows.map(|row| row["number"].as_i64().unwrap()).collect()
}

/// The tickets the list for `query` gives `agent`, by number and in every state, read in pages of
/// `limit` to the end. Every page but the last is full.
async fn listed(agent: &Client, query: &str, limit: usize) -> Vec<i64> {
    let mut read = Vec::new();
    let mut cursor = String::new();
    loop {
        let uri = format!("/api/tickets?{query}&limit={limit}{cursor}");
        let (status, headers, page) = agent.call_with_headers("GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {page}");
        let page = numbers(&page);
        let full = page.len() == limit;
        read.extend(page);
        match headers.get(NEXT_CURSOR_HEADER) {
            None => return read,
            Some(next) => {
                assert!(full, "{uri}");
                cursor = format!("&cursor={}", next.to_str().unwrap());
            }
        }
    }
}

impl Desk {
    /// Checks that `email` finds at risk now the tickets `at_risk` and no other, `missed` of them
    /// with a deadline missed, on the list, by the count and on the Overview alike.
    async fn finds_at_risk(&self, email: &str, at_risk: &[i64], missed: usize) {
        self.at(NOW);
        let agent = self.signed_in(email).await;
        let mut expected = at_risk.to_vec();
        expected.sort_unstable();
        for order in ["updated", "bench"] {
            let query = format!("at_risk=true&order={order}");
            let mut found = listed(&agent, &query, 200).await;
            found.sort_unstable();
            assert_eq!(found, expected, "{query}");
        }
        let count = json!({"tickets": at_risk.len(), "missed": missed});
        assert_eq!(agent.get(COUNT).await, count);
        let overview = agent.get("/api/statistics/overview").await;
        assert_eq!(overview["at_risk_now"], at_risk.len());
    }
}

/// A ticket is found from when a deadline of it is at risk, whichever of its deadlines that is, until
/// the deadline ends, missed or not, or stops; one of a ticket that is resolved is not.
#[sqlx::test]
async fn the_list_the_count_and_the_overview_find_the_same_tickets_at_risk(db: PgPool) {
    let desk = desk_with_its_sla(db).await;
    let opens = async |instant: &str| desk.opens(desk.brightfield, instant).await;
    desk.finds_at_risk(ADMIN, &[], 0).await;
    // Solution due in 6 hours, a quarter of its time, and in a second less.
    opens("2026-03-02T18:00:00Z").await;
    desk.finds_at_risk(ADMIN, &[], 0).await;
    let near = opens("2026-03-02T17:59:59Z").await;
    desk.finds_at_risk(ADMIN, &[near], 0).await;
    let missed = opens(MISSED).await;
    let waits = opens(AT_RISK).await;
    desk.finds_at_risk(ADMIN, &[near, missed, waits], 1).await;
    // Stopped with two hours left; and a missed one that waits, whose deadline does not stop.
    desk.moves(waits, &[("waiting", NOW)]).await;
    desk.finds_at_risk(ADMIN, &[near, missed], 1).await;
    desk.moves(missed, &[("waiting", NOW)]).await;
    desk.finds_at_risk(ADMIN, &[near, missed], 1).await;
    // Missed for good, but ended.
    desk.moves(missed, &[("resolved", NOW)]).await;
    desk.finds_at_risk(ADMIN, &[near], 0).await;

    // First responses: due in half an hour; missed, on a ticket that waits; and never given, on a
    // ticket resolved.
    let to_answer = desk.writes(ADA, "2026-03-03T08:30:00Z").await;
    let unanswered = desk.writes(ADA, "2026-03-03T05:00:00Z").await;
    desk.moves(unanswered, &[("waiting", "2026-03-03T06:00:00Z")])
        .await;
    let resolved = desk.writes(ADA, "2026-03-03T05:00:00Z").await;
    desk.moves(resolved, &[("resolved", "2026-03-03T06:00:00Z")])
        .await;
    desk.finds_at_risk(ADMIN, &[near, to_answer, unanswered], 1)
        .await;
    desk.replies(unanswered, "open", NOW).await;
    desk.finds_at_risk(ADMIN, &[near, to_answer], 0).await;
}

/// The filter narrows with the others, whatever else is asked for, and pages as every list does.
#[sqlx::test]
async fn the_tickets_at_risk_are_read_in_full_pages_with_the_other_filters(db: PgPool) {
    let desk = desk_with_its_sla(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let mut at_risk = Vec::new();
    let mut of_oakmont = Vec::new();
    for _ in 0..3 {
        // One in time between each two at risk, in every order of the list.
        for instant in [MISSED, IN_TIME, AT_RISK, IN_TIME] {
            let number = desk.opens(desk.brightfield, instant).await;
            if instant != IN_TIME {
                at_risk.push(number);
            }
        }
        of_oakmont.push(desk.opens(oakmont, AT_RISK).await);
    }
    let waits = desk.writes(ADA, "2026-03-03T05:00:00Z").await;
    desk.moves(waits, &[("waiting", "2026-03-03T06:00:00Z")])
        .await;
    at_risk.push(waits);
    desk.at(NOW);
    let admin = desk.admin().await;
    let assignee = json!({"agent_id": admin.get("/api/session").await["id"]});
    desk.puts(&format!("/api/tickets/{}/assignee", at_risk[0]), assignee)
        .await;
    // Two of them with a topic, one with an asset, and Ada's at her site: each filter also has a
    // ticket in time to leave out, but the site.
    let site = crate::sites::create(&desk.db, desk.brightfield, "Head office", "Via dei Tigli 1");
    let site = site.await.unwrap();
    let topic = json!({"names": {"en": "Printers", "it": "Stampanti"}});
    let topic = admin.does("POST", "/api/topics", topic, StatusCode::CREATED);
    let topic = topic.await["id"].as_str().unwrap().to_owned();
    let asset = testing::asset(&desk.db, desk.brightfield, "Printer", "PRN-1").await;
    let in_time = at_risk[0] + 1;
    for number in [at_risk[0], at_risk[1], in_time] {
        let uri = format!("/api/tickets/{number}/topic");
        desk.puts(&uri, json!({"topic_id": topic})).await;
    }
    sqlx::query(
        "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
         SELECT id, customer_id, $2 FROM tickets WHERE number = ANY($1)",
    )
    .bind([at_risk[1], in_time])
    .bind(asset)
    .execute(&desk.db)
    .await
    .unwrap();
    sqlx::query("UPDATE requesters SET site_id = $1")
        .bind(site)
        .execute(&desk.db)
        .await
        .unwrap();
    let all = [&at_risk[..], &of_oakmont].concat();
    let unassigned: Vec<i64> = all.iter().copied().filter(|n| *n != at_risk[0]).collect();
    let open: Vec<i64> = all.iter().copied().filter(|n| *n != waits).collect();
    for (filter, expected) in [
        (String::new(), all.clone()),
        ("&state=open".into(), open.clone()),
        ("&state=waiting".into(), vec![waits]),
        ("&state=open,waiting,resolved".into(), all.clone()),
        ("&state=resolved".into(), vec![]),
        ("&state=closed,resolved".into(), vec![]),
        ("&assignee=me".into(), vec![at_risk[0]]),
        ("&assignee=none".into(), unassigned),
        (format!("&topic={topic}"), at_risk[..2].to_vec()),
        (format!("&topic={topic}&assignee=none"), vec![at_risk[1]]),
        (format!("&asset={asset}"), vec![at_risk[1]]),
        (format!("&site={site}"), vec![waits]),
        (format!("&customer={oakmont}"), of_oakmont.clone()),
        (format!("&customer={oakmont}&assignee=me"), vec![]),
        ("&q=oakmont".into(), of_oakmont.clone()),
        (format!("&q=%23{}", at_risk[2]), vec![at_risk[2]]),
    ] {
        for order in ["updated", "bench"] {
            let query = format!("at_risk=true&order={order}{filter}");
            let whole = listed(&admin, &query, 200).await;
            let mut found = whole.clone();
            found.sort_unstable();
            let mut expected = expected.clone();
            expected.sort_unstable();
            assert_eq!(found, expected, "{query}");
            for limit in [1, 2, 3] {
                assert_eq!(listed(&admin, &query, limit).await, whole, "{query}");
            }
        }
    }
    let every = listed(&admin, "order=bench", 200).await;
    for narrows_nothing in ["at_risk=", "at_risk=false"] {
        let query = format!("{narrows_nothing}&order=bench");
        assert_eq!(listed(&admin, &query, 200).await, every, "{query}");
    }
    let (status, refused) = admin.call("GET", "/api/tickets?at_risk=missed", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refused["error"],
        "The filter at_risk must be true or false."
    );
}

/// Each customer's own threshold says which of its tickets are at risk.
#[sqlx::test]
async fn a_customer_s_own_threshold_says_which_of_its_tickets_are_at_risk(db: PgPool) {
    let desk = desk_with_its_sla(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let at_brightfield = desk.opens(desk.brightfield, AT_RISK).await;
    let at_oakmont = desk.opens(oakmont, AT_RISK).await;
    let missed = desk.opens(oakmont, MISSED).await;
    desk.finds_at_risk(ADMIN, &[at_brightfield, at_oakmont, missed], 1)
        .await;
    // No ticket of Oakmont's is at risk any more, but those missed.
    let own = json!({"deadlines_to_respect_percent": null, "at_risk_below_percent": 0});
    desk.puts(&format!("/api/customers/{oakmont}/sla-values"), own)
        .await;
    desk.finds_at_risk(ADMIN, &[at_brightfield, missed], 1)
        .await;
}

/// An agent limited to some customers finds and counts their tickets only, also asking for another
/// customer's; one limited to none, no ticket.
#[sqlx::test]
async fn a_limited_agent_finds_the_tickets_at_risk_of_their_customers(db: PgPool) {
    let desk = desk_with_its_sla(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    let theirs = desk.opens(desk.brightfield, AT_RISK).await;
    let missed = desk.opens(oakmont, MISSED).await;
    desk.finds_at_risk(ADMIN, &[theirs, missed], 1).await;
    desk.finds_at_risk(LENA, &[theirs], 0).await;
    let lena = desk.signed_in(LENA).await;
    agent_with(&desk.db, OMAR, &[], &CustomerAccess::Only(vec![])).await;
    desk.finds_at_risk(OMAR, &[], 0).await;
    let of_oakmont = format!("at_risk=true&customer={oakmont}");
    assert_eq!(listed(&lena, &of_oakmont, 200).await, [0; 0]);
}

/// Without an SLA the count says that there is none, which is not that no ticket is at risk, and the
/// filter finds nothing: to an agent without any permission too. An SLA is never deleted, so the
/// first one made is there from then on.
#[sqlx::test]
async fn without_an_sla_no_ticket_is_at_risk_and_none_is_counted(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.opens(desk.brightfield, MISSED).await;
    agent_with(&desk.db, LENA, &[], &CustomerAccess::All).await;
    let lena = desk.signed_in(LENA).await;
    let none = json!({"tickets": null, "missed": 0});
    assert_eq!(lena.get(COUNT).await, none);
    assert_eq!(listed(&lena, "at_risk=true", 200).await, [0; 0]);
    statistics_sla::gets_its_sla(&desk).await;
    desk.finds_at_risk(LENA, &[], 0).await;
}

#[sqlx::test]
async fn nobody_signed_in_is_told_how_many_tickets_are_at_risk(db: PgPool) {
    let nobody = Client {
        cookie: String::new(),
        ..Client::new(&db).await
    };
    let (status, _) = nobody.call("GET", COUNT, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
