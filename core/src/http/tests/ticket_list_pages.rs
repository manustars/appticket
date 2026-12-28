//! The ticket list read in pages (docs/domain-rules.md, "Tickets"): in its own order or in the
//! order of the bench, a page at a time by the cursor each page gives for the next. Every page is
//! narrowed to the agent's customer access (ADR 0012) and to the filters of its own request.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_messages::e_mail;
use super::{ADA, Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::http::tickets::NEXT_CURSOR_HEADER;
use crate::roles::Permission;
use crate::testing;

/// What an agent who works on tickets may do.
const WORK: &[Permission] = &[Permission::WorkTickets];

/// What the list answers `agent` asking for `query`, after `cursor` when given.
async fn asked(
    agent: &Client,
    query: &str,
    cursor: Option<&str>,
) -> (StatusCode, Option<String>, Value) {
    let cursor = cursor.map_or(String::new(), |cursor| format!("&cursor={cursor}"));
    let uri = format!("/api/tickets?{query}{cursor}");
    let (status, headers, body) = agent.call_with_headers("GET", &uri, None).await;
    let next = headers.get(NEXT_CURSOR_HEADER);
    let next = next.map(|cursor| cursor.to_str().unwrap().to_owned());
    (status, next, body)
}

/// The rows of one page of the list, in their order, and the cursor of the next page if any.
pub(super) async fn rows(
    agent: &Client,
    query: &str,
    cursor: Option<&str>,
) -> (Vec<Value>, Option<String>) {
    let (status, next, body) = asked(agent, query, cursor).await;
    assert_eq!(status, StatusCode::OK, "{query} after {cursor:?}: {body}");
    (body.as_array().unwrap().clone(), next)
}

pub(super) fn numbers(rows: &[Value]) -> Vec<i64> {
    let number = |row: &Value| row["number"].as_i64().unwrap();
    rows.iter().map(number).collect()
}

/// The numbers of one page of the list, in its order, and the cursor of the next page if any.
pub(super) async fn page(
    agent: &Client,
    query: &str,
    cursor: Option<&str>,
) -> (Vec<i64>, Option<String>) {
    let (rows, next) = rows(agent, query, cursor).await;
    (numbers(&rows), next)
}

/// Every page of the list for `query`, read by following the cursor to the end.
pub(super) async fn pages(agent: &Client, query: &str) -> Vec<Vec<i64>> {
    pages_after(agent, query, None).await
}

/// The pages of the list for `query` after `cursor`, read by following the cursor to the end.
pub(super) async fn pages_after(
    agent: &Client,
    query: &str,
    mut cursor: Option<String>,
) -> Vec<Vec<i64>> {
    let mut pages = Vec::new();
    loop {
        let (numbers, next) = page(agent, query, cursor.as_deref()).await;
        pages.push(numbers);
        assert!(pages.len() <= 1000, "{query} never ends");
        match next {
            None => return pages,
            // A page that gave the cursor it was asked with would be read for ever.
            Some(next) => {
                assert_ne!(Some(&next), cursor.as_ref(), "{query}");
                cursor = Some(next);
            }
        }
    }
}

/// What a refused request answers: bad request, with why.
pub(super) async fn refused(agent: &Client, query: &str, cursor: Option<&str>) -> String {
    let (status, next, body) = asked(agent, query, cursor).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{query} after {cursor:?}: {body}"
    );
    assert_eq!(next, None);
    body["error"].as_str().unwrap().to_owned()
}

/// A ticket `agent` opens by hand for `customer`; its number.
async fn opened(agent: &Client, customer: Uuid) -> i64 {
    let body = json!({"customer_id": customer, "title": "Printer jams"});
    let ticket = agent
        .does("POST", "/api/tickets", body, StatusCode::CREATED)
        .await;
    ticket["number"].as_i64().unwrap()
}

/// `agent` moves the ticket through `states`, one after the other.
async fn moved(agent: &Client, number: i64, states: &[&str]) {
    for state in states {
        agent.moves(number, state).await;
    }
}

/// Brightfield's tickets in every state, and the order the bench reads them in.
struct Bench {
    agent: Client,
    /// Open by the longest wait, then waiting by the longest wait, then resolved by the latest,
    /// then closed by the latest.
    in_order: Vec<i64>,
    /// The last changed first.
    last_changed_first: Vec<i64>,
}

async fn bench(db: &PgPool) -> Bench {
    let agent = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let mut t = Vec::new();
    for _ in 0..8 {
        t.push(opened(&agent, brightfield).await);
    }
    // In the order they change: the last of these is the last changed.
    moved(&agent, t[2], &["waiting"]).await;
    moved(&agent, t[3], &["resolved"]).await;
    moved(&agent, t[4], &["waiting"]).await;
    moved(&agent, t[5], &["resolved"]).await;
    moved(&agent, t[6], &["closed"]).await;
    moved(&agent, t[7], &["resolved", "closed"]).await;
    // Opened first, but the help desk owes its next step only since it returned to Open.
    moved(&agent, t[0], &["waiting", "open"]).await;
    // An agent's note changes a ticket and leaves its turn as it was: the two orders differ in
    // every group.
    for noted in [t[6], t[3], t[2], t[1]] {
        let uri = format!("/api/tickets/{noted}/notes");
        let note = json!({"body": "Called back."});
        agent.does("POST", &uri, note, StatusCode::CREATED).await;
    }
    Bench {
        agent,
        in_order: vec![t[1], t[0], t[2], t[4], t[5], t[3], t[7], t[6]],
        last_changed_first: vec![t[1], t[2], t[3], t[6], t[0], t[7], t[5], t[4]],
    }
}

/// The order asked for the bench: open tickets by the longest wait, then waiting ones by the
/// longest wait, then resolved ones by the latest, and the closed ones after them. Not asked for,
/// the list is in its own order, the last changed first, as before.
#[sqlx::test]
async fn the_bench_reads_open_tickets_then_waiting_ones_then_resolved_ones(db: PgPool) {
    let bench = bench(&db).await;
    let (rows, next) = rows(&bench.agent, "order=bench", None).await;
    assert_eq!(numbers(&rows), bench.in_order);
    assert_eq!(next, None, "one page holds them all");
    let states: Vec<&str> = rows.iter().map(|r| r["state"].as_str().unwrap()).collect();
    let in_groups = [
        "open", "open", "waiting", "waiting", "resolved", "resolved", "closed", "closed",
    ];
    assert_eq!(states, in_groups);

    for own_order in ["", "order=updated"] {
        let (numbers, next) = page(&bench.agent, own_order, None).await;
        assert_eq!(numbers, bench.last_changed_first, "{own_order:?}");
        assert_eq!(next, None);
    }
    let not_closed = "order=bench&state=open,waiting,resolved";
    assert_eq!(
        page(&bench.agent, not_closed, None).await.0,
        bench.in_order[..6]
    );
}

/// Following the cursor returns every ticket once, in the order asked for, whatever the size of
/// the pages: also when a page ends where a group of the bench does, and when the last page is
/// full, which gives no cursor.
#[sqlx::test]
async fn following_the_cursor_returns_every_ticket_once_in_order(db: PgPool) {
    let bench = bench(&db).await;
    for (order, in_order) in [
        ("order=bench", &bench.in_order),
        ("order=updated", &bench.last_changed_first),
        ("", &bench.last_changed_first),
    ] {
        for limit in 1..=9 {
            let read = pages(&bench.agent, &format!("{order}&limit={limit}")).await;
            let full: Vec<&[i64]> = in_order.chunks(limit).collect();
            assert_eq!(read, full, "{order}, pages of {limit}");
        }
    }
}

/// Tickets of the same instant are told apart by their number: pages through hundreds of tickets
/// opened, changed and resolved at once return each of them once, in both orders, and a list
/// asked for without a size comes 200 tickets at a time, as it did when it ended there.
#[sqlx::test]
async fn tickets_of_the_same_instant_are_each_returned_once(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut all: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO tickets (id, origin, customer_id, title, state)
         SELECT gen_random_uuid(), 'agent', $1, 'Disk full',
                CASE WHEN n % 2 = 0 THEN 'open' ELSE 'resolved' END
         FROM generate_series(1, 450) n
         RETURNING number",
    )
    .bind(brightfield)
    .fetch_all(&db)
    .await
    .unwrap();
    all.sort_unstable();

    for (query, sizes) in [
        ("order=bench&limit=100", vec![100, 100, 100, 100, 50]),
        ("order=updated&limit=150", vec![150, 150, 150]),
        ("", vec![200, 200, 50]),
        ("order=bench", vec![200, 200, 50]),
    ] {
        let read = pages(&agent, query).await;
        let read_sizes: Vec<usize> = read.iter().map(Vec::len).collect();
        assert_eq!(read_sizes, sizes, "{query}");
        let mut read = read.concat();
        read.sort_unstable();
        assert_eq!(read, all, "{query}");
    }
}

/// While tickets change between pages, a ticket that does not change is returned once: nothing
/// that is opened, moved to another group or closed around it makes it come twice or not at all.
/// A ticket that changes is where it is when its page is read: one that moved further on comes
/// again there, as it is now; one that moved back to a place already read comes no more, and is
/// there when the list is read again from its first page.
#[sqlx::test]
async fn tickets_that_change_between_pages_move_no_other_ticket(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut t = Vec::new();
    for _ in 0..7 {
        t.push(opened(&agent, brightfield).await);
    }
    let (o1, o2, o3, o4, w1, w2, r1) = (t[0], t[1], t[2], t[3], t[4], t[5], t[6]);
    moved(&agent, w1, &["waiting"]).await;
    moved(&agent, w2, &["waiting"]).await;
    moved(&agent, r1, &["resolved"]).await;
    let query = "order=bench&limit=2";

    let (first, cursor) = rows(&agent, query, None).await;
    assert_eq!(numbers(&first), [o1, o2]);
    // A ticket is opened; one already read waits; one not read yet returns to Open, further on
    // than the page read; another not read yet is resolved.
    let new = opened(&agent, brightfield).await;
    moved(&agent, o1, &["waiting"]).await;
    moved(&agent, w1, &["open"]).await;
    moved(&agent, o3, &["resolved"]).await;

    let (second, cursor) = page(&agent, query, cursor.as_deref()).await;
    assert_eq!(second, [o4, new]);
    let (third, cursor) = page(&agent, query, cursor.as_deref()).await;
    assert_eq!(third, [w1, w2]);
    // A resolved ticket not read yet returns to Open: a place already read.
    moved(&agent, r1, &["open"]).await;
    let (fourth, cursor) = rows(&agent, query, cursor.as_deref()).await;
    assert_eq!(numbers(&fourth), [o1, o3]);
    assert_eq!(fourth[0]["state"], "waiting", "as it is now");
    assert_eq!(first[0]["state"], "open", "as it was then");
    assert_eq!(cursor, None, "r1 comes no more");

    let again = pages(&agent, query).await.concat();
    assert_eq!(again, [o2, o4, new, w1, r1, w2, o1, o3]);

    // In the list's own order a ticket that changes moves to its start: read already.
    let query = "limit=3";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [r1, o3, w1]);
    moved(&agent, o4, &["waiting"]).await;
    let another = opened(&agent, brightfield).await;
    let rest = pages_after(&agent, query, cursor).await.concat();
    assert_eq!(rest, [o1, new, w2, o2]);
    let again = pages(&agent, query).await.concat();
    assert_eq!(again, [another, o4, r1, o3, w1, o1, new, w2, o2]);
}

/// A requester's message between two pages puts its ticket last among the open ones, whose turn
/// has just started. In the order of the bench that is further on than any page read among the
/// open tickets: the ticket comes there, as it is now, also when it was resolved and the message
/// reopened it, and again when it had been read already; no ticket is missed. In the list's own
/// order the message moves the ticket to the start: one read already does not come again, one
/// not read yet comes when the list is read again from its first page, and the tickets nobody
/// wrote on come once.
#[sqlx::test]
async fn a_requester_s_message_between_pages_moves_only_its_ticket(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;
    let mut t = Vec::new();
    for subject in ["Printer", "Scanner", "Fax", "Badge", "Screen", "Phone"] {
        t.push(e_mail(&db, ADA, "Ada Fenwright", subject, None).await);
    }
    let (o1, o2, o3, o4, w1, r1) = (t[0], t[1], t[2], t[3], t[4], t[5]);
    moved(&agent, w1, &["waiting"]).await;
    moved(&agent, r1, &["resolved"]).await;

    let query = "order=bench&limit=2";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [o1, o2]);
    // Ada writes on a ticket read already, on one not read yet and on the resolved one.
    ada.writes_in_the_portal(o1).await;
    ada.writes_in_the_portal(o3).await;
    ada.writes_in_the_portal(r1).await;
    let (second, cursor) = page(&agent, query, cursor.as_deref()).await;
    assert_eq!(second, [o4, o1]);
    let (third, cursor) = rows(&agent, query, cursor.as_deref()).await;
    assert_eq!(numbers(&third), [o3, r1]);
    assert_eq!(third[1]["state"], "open", "as it is now");
    // And on the waiting one, while the pages are still among the open tickets.
    ada.writes_in_the_portal(w1).await;
    let (fourth, cursor) = rows(&agent, query, cursor.as_deref()).await;
    assert_eq!(numbers(&fourth), [w1]);
    assert_eq!(fourth[0]["state"], "open");
    assert_eq!(cursor, None);

    let query = "limit=2";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [w1, r1]);
    ada.writes_in_the_portal(o2).await;
    ada.writes_in_the_portal(r1).await;
    let rest = pages_after(&agent, query, cursor).await;
    assert_eq!(rest, [vec![o3, o1], vec![o4]]);
    let again = pages(&agent, query).await.concat();
    assert_eq!(again, [r1, o2, w1, o3, o1, o4]);
}

/// The list read one group at a time, as the bench reads it: the tickets of one state in the
/// order of the bench. Among the open tickets, and among the waiting ones, a ticket the requester
/// writes on or whose state changes between two pages is last in its group from then on, further
/// on than any page read: no ticket of the group is missed, whether nothing happens to it, the
/// requester writes on it or it joins the group by a change of state meanwhile; one read already
/// that so changes comes again, and one that left the group comes no more. Among the resolved
/// tickets, the latest first, a ticket resolved meanwhile is at the start: it is there when the
/// first page is read again, and the others come once.
#[sqlx::test]
async fn a_group_read_by_itself_misses_no_ticket_while_tickets_change(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;
    let mut t = Vec::new();
    for n in 0..13 {
        t.push(e_mail(&db, ADA, "Ada Fenwright", &format!("Printer {n}"), None).await);
    }
    let (o1, o2, o3, o4, o5) = (t[0], t[1], t[2], t[3], t[4]);
    let (w1, w2, w3, w4, w5) = (t[5], t[6], t[7], t[8], t[9]);
    let (r1, r2, r3) = (t[10], t[11], t[12]);
    for waiting in [w1, w2, w3, w4, w5] {
        moved(&agent, waiting, &["waiting"]).await;
    }
    for resolved in [r1, r2, r3] {
        moved(&agent, resolved, &["resolved"]).await;
    }

    let query = "state=open&order=bench&limit=2";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [o1, o2]);
    // Ada writes on a ticket read already and on one not read yet; a waiting ticket returns to
    // Open; an open one not read yet is resolved; a ticket is opened.
    ada.writes_in_the_portal(o1).await;
    ada.writes_in_the_portal(o3).await;
    moved(&agent, w1, &["open"]).await;
    moved(&agent, o4, &["resolved"]).await;
    let new = opened(&agent, brightfield).await;
    let rest = pages_after(&agent, query, cursor).await;
    assert_eq!(rest, [vec![o5, o1], vec![o3, w1], vec![new]]);

    let query = "state=waiting&order=bench&limit=2";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [w2, w3]);
    // Ada writes on a waiting ticket not read yet, which returns to Open; one read already
    // returns to Open and waits again; an open ticket waits.
    ada.writes_in_the_portal(w4).await;
    moved(&agent, w2, &["open", "waiting"]).await;
    moved(&agent, o2, &["waiting"]).await;
    let rest = pages_after(&agent, query, cursor).await;
    assert_eq!(rest, [vec![w5, w2], vec![o2]]);

    let query = "state=resolved&order=bench&limit=2";
    let (first, cursor) = page(&agent, query, None).await;
    assert_eq!(first, [o4, r3]);
    // An open ticket is resolved; Ada writes on a resolved one not read yet, which reopens.
    moved(&agent, o5, &["resolved"]).await;
    ada.writes_in_the_portal(r2).await;
    let rest = pages_after(&agent, query, cursor).await;
    assert_eq!(rest, [vec![r1]]);
    let (first, _) = page(&agent, query, None).await;
    assert_eq!(first, [o5, o4]);
}

/// Brightfield's and Oakmont's tickets, opened in turn and in every state.
struct TwoCustomers {
    admin: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    of_brightfield: Vec<i64>,
    of_oakmont: Vec<i64>,
}

async fn two_customers(db: &PgPool) -> TwoCustomers {
    let admin = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let (mut of_brightfield, mut of_oakmont) = (Vec::new(), Vec::new());
    for states in [
        &[][..],
        &["waiting"],
        &["resolved"],
        &[],
        &["resolved", "closed"],
        &[],
    ] {
        for (customer, tickets) in [
            (brightfield, &mut of_brightfield),
            (oakmont, &mut of_oakmont),
        ] {
            let number = opened(&admin, customer).await;
            moved(&admin, number, states).await;
            tickets.push(number);
        }
    }
    TwoCustomers {
        admin,
        brightfield,
        oakmont,
        of_brightfield,
        of_oakmont,
    }
}

fn sorted(mut numbers: Vec<i64>) -> Vec<i64> {
    numbers.sort_unstable();
    numbers
}

/// The tickets of `whole`, a list read in its order, that come after the page `first` it starts
/// with and are among `of`, one customer's.
fn after_the_first(whole: &[i64], first: &[i64], of: &[i64]) -> Vec<i64> {
    let after = whole[first.len()..].iter().copied();
    after.filter(|number| of.contains(number)).collect()
}

/// Every page is narrowed to the agent's customer access, in both orders: an agent limited to
/// Brightfield gets full pages of Brightfield's tickets and none of Oakmont's, on the first page
/// and on every one after it, also with a cursor that an agent with access to all customers was
/// given.
#[sqlx::test]
async fn every_page_is_narrowed_to_the_customer_access(db: PgPool) {
    let t = two_customers(&db).await;
    let only_brightfield = CustomerAccess::Only(vec![t.brightfield]);
    let limited = agent_with(&db, "lena@northgate.test", WORK, &only_brightfield).await;
    for order in ["order=bench", "order=updated"] {
        let query = format!("{order}&limit=2");
        let read = pages(&limited, &query).await;
        let sizes: Vec<usize> = read.iter().map(Vec::len).collect();
        assert_eq!(sizes, [2, 2, 2], "{order}");
        assert_eq!(sorted(read.concat()), t.of_brightfield, "{order}");

        let everyone_s = pages(&t.admin, &query).await.concat();
        assert_eq!(everyone_s.len(), 12, "{order}");
        let (first, cursor) = page(&t.admin, &query, None).await;
        let rest = pages_after(&limited, &query, cursor).await;
        let brightfield_s = after_the_first(&everyone_s, &first, &t.of_brightfield);
        assert_eq!(rest.concat(), brightfield_s, "{order}");
    }
}

/// A customer taken out of an agent's customer access between two pages is on none of the pages
/// read afterwards, whatever cursor they are asked with.
#[sqlx::test]
async fn a_customer_taken_away_between_pages_is_on_no_later_page(db: PgPool) {
    let t = two_customers(&db).await;
    let both = CustomerAccess::Only(vec![t.brightfield, t.oakmont]);
    let agent = agent_with(&db, "lena@northgate.test", WORK, &both).await;
    for order in ["order=bench", "order=updated"] {
        let query = format!("{order}&limit=3");
        let whole = pages(&agent, &query).await.concat();
        assert_eq!(whole.len(), 12, "{order}");
        let (first, cursor) = page(&agent, &query, None).await;

        let uri = format!("/api/admin/agents/{}/customer-access", agent.agent);
        let only_brightfield = json!({"kind": "list", "customer_ids": [t.brightfield]});
        t.admin
            .does("PUT", &uri, only_brightfield, StatusCode::OK)
            .await;

        let rest = pages_after(&agent, &query, cursor).await;
        let brightfield_s = after_the_first(&whole, &first, &t.of_brightfield);
        assert_eq!(rest.concat(), brightfield_s, "{order}");
        assert!(rest.iter().all(|page| page.len() <= 3), "{order}");

        let both = json!({"kind": "list", "customer_ids": [t.brightfield, t.oakmont]});
        t.admin.does("PUT", &uri, both, StatusCode::OK).await;
    }
}

/// Today's filters keep working with the cursor: the pages of a filtered list hold what the
/// filter gives, in the order asked for. A cursor is a place in an order: asked with other
/// filters, it goes on from that place among the tickets those filters give; asked in the other
/// order, it is refused.
#[sqlx::test]
async fn the_filters_work_with_the_cursor(db: PgPool) {
    let t = two_customers(&db).await;
    let ada = testing::requester(&db, t.brightfield, ADA).await;
    let site = crate::sites::create(&db, t.brightfield, "Head office", "Via dei Tigli 1")
        .await
        .unwrap();
    let printers = json!({"names": {"en": "Printers", "it": "Stampanti"}});
    let topic = t
        .admin
        .does("POST", "/api/topics", printers, StatusCode::CREATED)
        .await;
    let topic = topic["id"].as_str().unwrap().to_owned();
    let asset = testing::asset(&db, t.brightfield, "Printer", "PRN-1").await;
    // Brightfield's first three tickets are Ada's, at the head office, about printers, assigned
    // to the agent who reads; its last two link the printer PRN-1.
    let at_site = crate::requesters::RequesterDetails {
        site_id: Some(site),
        ..Default::default()
    };
    crate::requesters::update(&db, ada, &at_site).await.unwrap();
    testing::let_tickets_change_past_the_core(&db).await;
    sqlx::query(
        "UPDATE tickets SET requester_id = $2, assignee_id = $3, topic_id = $4 WHERE number = ANY($1)",
    )
    .bind(&t.of_brightfield[..3])
    .bind(ada)
    .bind(t.admin.agent)
    .bind(Uuid::parse_str(&topic).unwrap())
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
         SELECT id, customer_id, $2 FROM tickets WHERE number = ANY($1)",
    )
    .bind(&t.of_brightfield[4..])
    .bind(asset)
    .execute(&db)
    .await
    .unwrap();

    for filter in [
        "state=open,waiting".to_owned(),
        "state=resolved,closed".to_owned(),
        "assignee=me".to_owned(),
        "assignee=none".to_owned(),
        format!("customer={}", t.oakmont),
        format!("requester={ada}"),
        format!("site={site}"),
        format!("asset={asset}"),
        format!("topic={topic}"),
        "q=oakmont".to_owned(),
        format!("customer={}&state=open&assignee=none", t.brightfield),
    ] {
        for order in ["order=bench", "order=updated"] {
            let whole = page(&t.admin, &format!("{filter}&{order}"), None).await.0;
            assert!(!whole.is_empty(), "{filter}");
            for limit in [1, 2] {
                let query = format!("{filter}&{order}&limit={limit}");
                let read = pages(&t.admin, &query).await;
                let full: Vec<&[i64]> = whole.chunks(limit).collect();
                assert_eq!(read, full, "{query}");
            }
        }
    }
    let ada_s = page(&t.admin, &format!("requester={ada}"), None).await.0;
    assert_eq!(sorted(ada_s), t.of_brightfield[..3]);

    // A cursor asked with other filters: the place stays, the filters are those of the request.
    let whole = page(&t.admin, "order=bench", None).await.0;
    let (first, cursor) = page(&t.admin, "order=bench&limit=5", None).await;
    let cursor = cursor.unwrap();
    let of_oakmont = format!("order=bench&customer={}", t.oakmont);
    assert_eq!(
        page(&t.admin, &of_oakmont, Some(&cursor)).await.0,
        after_the_first(&whole, &first, &t.of_oakmont)
    );

    // A cursor asked in the other order.
    let (_, of_own_order) = page(&t.admin, "limit=5", None).await;
    let start_again = "The cursor is of the list in another order: read the list again from its \
                       first page, without a cursor.";
    assert_eq!(
        refused(&t.admin, "order=updated", Some(&cursor)).await,
        start_again
    );
    assert_eq!(refused(&t.admin, "", Some(&cursor)).await, start_again);
    assert_eq!(
        refused(&t.admin, "order=bench", of_own_order.as_deref()).await,
        start_again
    );
}

/// What `text` is as a cursor: the list gives its cursors so written.
pub(super) fn as_cursor(text: &str) -> String {
    hex::encode(text)
}

/// What a cursor says, to write another one like it.
pub(super) fn read_cursor(cursor: &str) -> String {
    String::from_utf8(hex::decode(cursor).unwrap()).unwrap()
}

/// A cursor the list did not give, cut short, changed or made up, is refused with what to do,
/// whatever it holds; so are a page size outside 1 to 200 and an order the list does not have. A
/// cursor made to point anywhere else in the order reads only what the agent's customer access
/// and the request's filters give.
#[sqlx::test]
async fn a_cursor_the_list_did_not_give_is_refused(db: PgPool) {
    let t = two_customers(&db).await;
    let only_brightfield = CustomerAccess::Only(vec![t.brightfield]);
    let limited = agent_with(&db, "lena@northgate.test", WORK, &only_brightfield).await;
    let start_again = "The cursor is not one the list gave: read the list again from its first \
                       page, without a cursor.";
    let (_, of_the_bench) = page(&limited, "order=bench&limit=1", None).await;
    let of_the_bench = read_cursor(&of_the_bench.unwrap());
    let (_, of_own_order) = page(&limited, "limit=1", None).await;
    let of_own_order = read_cursor(&of_own_order.unwrap());
    let parts = |cursor: &str| -> Vec<String> { cursor.split(':').map(str::to_owned).collect() };
    let with = |cursor: &str, part: usize, value: &str| {
        let mut parts = parts(cursor);
        parts[part] = value.to_owned();
        parts.join(":")
    };
    let last = parts(&of_the_bench).len() - 1;

    let not_cursors = [
        "x".to_owned(),
        "zz".to_owned(),
        "0g".to_owned(),
        "00ff".to_owned(),
        as_cursor("bench"),
        as_cursor(&of_the_bench)[..20].to_owned(),
        as_cursor(&format!("{of_the_bench}:1")),
        as_cursor(&of_the_bench.replace(':', ";")),
        as_cursor(&of_the_bench.to_uppercase()),
        as_cursor(&format!(" {of_the_bench}")),
        as_cursor(&of_own_order[..of_own_order.len() - 2]).repeat(2),
    ];
    for cursor in &not_cursors {
        for query in ["order=bench", "order=updated", ""] {
            assert_eq!(
                refused(&limited, query, Some(cursor)).await,
                start_again,
                "{cursor}"
            );
        }
    }

    // Each part of a cursor, replaced: refused, or a place somewhere else in the order.
    let mut made_up = Vec::new();
    for cursor in [&of_the_bench, &of_own_order] {
        for part in 0..parts(cursor).len() {
            for value in [
                "",
                "x",
                "-1",
                "4",
                "1.5",
                "9223372036854775807",
                "99999999999999999999",
                // The most a number of 128 bits holds.
                "170141183460469231731687303715884105727",
            ] {
                made_up.push(as_cursor(&with(cursor, part, value)));
            }
        }
    }
    for cursor in &made_up {
        for query in ["order=bench", "order=updated", ""] {
            let (status, next, body) = asked(&limited, query, Some(cursor)).await;
            // Some of the values above are a place in the order: read as any other.
            if status == StatusCode::OK {
                let outside = body.as_array().unwrap().iter();
                let outside: Vec<&Value> = outside
                    .filter(|r| r["customer_name"] != "Brightfield")
                    .collect();
                assert!(outside.is_empty(), "{cursor}: {outside:?}");
                continue;
            }
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "{query} after {cursor}: {body}"
            );
            assert_eq!(next, None);
            let why = body["error"].as_str().unwrap();
            assert!(
                why.ends_with("read the list again from its first page, without a cursor."),
                "{why}"
            );
        }
    }

    // A place anywhere in the order: the first ticket of all, of Oakmont, is not read by it.
    let number_zero = as_cursor(&with(&of_the_bench, last, "0"));
    let from_the_start = as_cursor(&with(&with(&of_the_bench, last - 1, "0"), last, "0"));
    for cursor in [&number_zero, &from_the_start] {
        let read = pages_after(&limited, "order=bench", Some(cursor.clone()))
            .await
            .concat();
        assert!(
            read.iter().all(|number| t.of_brightfield.contains(number)),
            "{read:?}"
        );
    }
    let read = pages_after(&limited, "order=bench", Some(from_the_start.clone())).await;
    assert_eq!(sorted(read.concat()), t.of_brightfield);

    // An empty cursor is none, as an empty filter is.
    assert_eq!(page(&limited, "cursor=", None).await.0.len(), 6);

    for limit in ["0", "201", "-1", "x", "1.5", "99999999999999999999"] {
        let why = refused(&limited, &format!("limit={limit}"), None).await;
        assert_eq!(
            why, "The size of a page, limit, must be a number from 1 to 200.",
            "{limit}"
        );
    }
    assert_eq!(page(&limited, "limit=200", None).await.0.len(), 6);
    assert_eq!(page(&limited, "limit=", None).await.0.len(), 6);
    let why = refused(&limited, "order=newest", None).await;
    assert_eq!(why, "The order must be updated or bench.");
}
