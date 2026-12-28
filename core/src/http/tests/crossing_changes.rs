//! Two changes made at the same moment both end, in one order or the other, each with the answer it
//! would give alone: they take what they lock in the one order of `advisory_locks`, so that neither
//! waits for the other while the other waits for it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with, crossed, role_with, sign_in_from, ticket_id};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const HOLD_TICKET: &str = "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE";
const HOLD_CUSTOMER: &str = "SELECT 1 FROM customers WHERE id = $1 FOR UPDATE";
const HOLD_REQUESTER: &str = "SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE";
const HOLD_AGENT: &str = "SELECT 1 FROM agents WHERE id = $1 FOR UPDATE";
const HOLD_ROLE: &str = "SELECT 1 FROM roles WHERE id = $1 FOR UPDATE";

/// What an agent does on a ticket.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Work {
    Attach,
    Detach,
    Note,
    Reply,
    ResolveChildren,
    Announce,
    Priority,
    /// Resolves the ticket with its solution.
    Resolve,
    Topic,
    LinkAsset,
    LinkService,
    /// Moves the ticket to another customer without its requester.
    MoveAlone,
    /// Moves the ticket's requester to another customer, with their tickets.
    MoveRequester,
    /// Attaches a message of the inbox to the ticket.
    AttachMessage,
}
use Work::*;

/// A customer's ticket, and a parent ticket of the help desk's own organization, which it is a
/// child of for the work that needs one.
struct Tickets {
    child: i64,
    parent: i64,
    topic: Uuid,
    asset: Uuid,
    service: Uuid,
    /// A message waiting in the inbox.
    message: Uuid,
    /// Another customer, to move to.
    elsewhere: Uuid,
}

impl Tickets {
    /// The tickets of `own`, the help desk's organization, and of `customer`, the `n`th, whose
    /// requester is a key requester.
    async fn for_work(
        api: &Client,
        work: Work,
        (own, customer): (Uuid, Uuid),
        n: usize,
    ) -> Tickets {
        let db = &api.state.db;
        let address = format!("ada@office{n}.test");
        let ada = testing::requester(db, customer, &address).await;
        crate::key_requesters::mark(db, ada, None).await.unwrap();
        let parent = testing::ticket(db, own, None, &format!("<outage@office{n}.test>")).await;
        let child =
            testing::ticket(db, customer, Some(ada), &format!("<one@office{n}.test>")).await;
        testing::message_from(db, child, &address).await;
        let created = async |path: &str, body: Value| -> Uuid {
            let (status, json) = api.call("POST", path, Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{json}");
            json["id"].as_str().unwrap().parse().unwrap()
        };
        let names = json!({"en": format!("Printers {n}"), "it": format!("Stampanti {n}")});
        let topic = created("/api/topics", json!({"parent_id": null, "names": names})).await;
        let service = json!({"name": format!("Print server {n}"), "description": ""});
        let service = created("/api/services", service).await;
        let used = format!("/api/services/{service}/customers/{customer}");
        assert!(api.call("PUT", &used, None).await.0.is_success());
        let tickets = Tickets {
            child,
            parent,
            topic,
            asset: testing::asset(db, customer, "Laptop", "PC-0042").await,
            service,
            message: testing::inbox_message(db, &format!("ben@office{n}.test")).await,
            elsewhere: testing::customer(db, &format!("Branch {n}")).await,
        };
        if matches!(work, Detach | ResolveChildren | Announce) {
            assert_eq!(tickets.done(api, Attach).await.0, StatusCode::NO_CONTENT);
        }
        tickets
    }

    /// The ticket `work` writes on, the last it takes when it takes both.
    fn last(&self, work: Work) -> i64 {
        if work == Announce {
            self.parent
        } else {
            self.child
        }
    }

    /// `agent` does `work`.
    async fn done(&self, agent: &Client, work: Work) -> (StatusCode, Value) {
        let (child, parent) = (self.child, self.parent);
        let (method, path, body) = match work {
            Attach => (
                "PUT",
                format!("{child}/parent"),
                Some(json!({"parent_number": parent})),
            ),
            Detach => ("DELETE", format!("{child}/parent"), None),
            Note => (
                "POST",
                format!("{child}/notes"),
                Some(json!({"body": "Called back."})),
            ),
            Reply => (
                "POST",
                format!("{child}/replies"),
                Some(json!({"body": "It is mended."})),
            ),
            ResolveChildren => (
                "POST",
                format!("{parent}/resolve-children"),
                Some(json!({"body": "It is mended."})),
            ),
            Announce => (
                "POST",
                format!("{parent}/announcements"),
                Some(json!({"body": "We are on it."})),
            ),
            Priority => (
                "PUT",
                format!("{child}/priority"),
                Some(json!({"priority": "high"})),
            ),
            Resolve => (
                "POST",
                format!("{child}/replies"),
                Some(json!({"body": "It is mended.", "then": "resolved"})),
            ),
            Topic => (
                "PUT",
                format!("{child}/topic"),
                Some(json!({"topic_id": self.topic})),
            ),
            LinkAsset => ("PUT", format!("{child}/assets/{}", self.asset), None),
            LinkService => ("PUT", format!("{child}/services/{}", self.service), None),
            MoveAlone | MoveRequester => {
                let requester = if work == MoveAlone { "remove" } else { "move" };
                let to = json!({"customer_id": self.elsewhere, "requester": requester});
                ("PUT", format!("{child}/customer"), Some(to))
            }
            AttachMessage => {
                let uri = format!("/api/inbox/{}/attach", self.message);
                let to = json!({"ticket_number": child});
                return agent.call("POST", &uri, Some(to)).await;
            }
        };
        agent
            .call(method, &format!("/api/tickets/{path}"), body)
            .await
    }

    /// What the agents' work leaves on the two tickets, whoever their assignee is and whenever
    /// they changed.
    async fn written(&self, db: &PgPool) -> Value {
        sqlx::query_scalar(
            "SELECT jsonb_agg(jsonb_build_array(
                 (SELECT number FROM tickets p WHERE p.id = t.parent_id), t.state, t.priority,
                 t.customer_id, t.topic_id, t.worked_on_by_agent,
                 (SELECT count(*) FROM notes WHERE ticket_id = t.id),
                 (SELECT count(*) FROM messages WHERE ticket_id = t.id),
                 (SELECT count(*) FROM announcements WHERE ticket_id = t.id),
                 (SELECT count(*) FROM ticket_assets WHERE ticket_id = t.id),
                 (SELECT count(*) FROM ticket_services WHERE ticket_id = t.id)) ORDER BY t.number)
             FROM tickets t WHERE t.number IN ($1, $2)",
        )
        .bind(self.child)
        .bind(self.parent)
        .fetch_one(db)
        .await
        .unwrap()
    }
}

/// An agent does `work`, which records who did it, on a ticket assigned to them, while they are
/// deactivated or lose the ticket's customer. The work that comes first is done, and the ticket
/// loses its assignee after it; the one that comes second is refused with `narrowed`, or as signed
/// out for an agent deactivated, and leaves nothing.
async fn the_agent_who_works_changes(db: PgPool, work: Work, narrowed: (StatusCode, &str)) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let own = testing::help_desk(&db).await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    for (n, (deactivated, work_first)) in
        [(true, true), (true, false), (false, true), (false, false)]
            .into_iter()
            .enumerate()
    {
        let what = format!("{work:?}, deactivated: {deactivated}, the work first: {work_first}");
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let tickets = Tickets::for_work(&admin, work, (own, customer), n).await;
        let lena = agent_with(
            &db,
            &format!("lena{n}@northgate.test"),
            &[
                Permission::WorkTickets,
                Permission::Reply,
                Permission::MoveTickets,
                Permission::SortInbox,
            ],
            &CustomerAccess::All,
        )
        .await;
        let number = tickets.last(work);
        crate::tickets::assign(&db, number, Some(lena.agent))
            .await
            .unwrap();
        let before = tickets.written(&db).await;

        let of_lena = format!("/api/admin/agents/{}", lena.agent);
        let change = async {
            if deactivated {
                let path = format!("{of_lena}/deactivate");
                admin.call("POST", &path, None).await
            } else {
                let list = json!({"kind": "list", "customer_ids": [harbor]});
                let path = format!("{of_lena}/customer-access");
                admin.call("PUT", &path, Some(list)).await
            }
        };
        // The work that comes second is signed in already, and waits for the agent.
        let held = if work_first {
            (HOLD_TICKET, ticket_id(&db, number).await)
        } else {
            (HOLD_AGENT, lena.agent)
        };
        let (worked, changed) =
            crossed(&db, held, work_first, tickets.done(&lena, work), change).await;

        assert!(changed.0.is_success(), "{what}: {}", changed.1);
        let ticket = admin.get(&format!("/api/tickets/{number}")).await;
        assert!(ticket["assignee"].is_null(), "{what}: {ticket}");
        let after = tickets.written(&db).await;
        if work_first {
            assert!(worked.0.is_success(), "{what}: {}", worked.1);
            assert_ne!(after, before, "{what}");
        } else {
            let refused = if deactivated {
                (StatusCode::UNAUTHORIZED, "Not signed in.")
            } else {
                narrowed
            };
            assert_eq!(
                (worked.0, worked.1["error"].as_str()),
                (refused.0, Some(refused.1)),
                "{what}"
            );
            assert_eq!(after, before, "{what}");
        }
    }
}

const NO_TICKET: (StatusCode, &str) = (StatusCode::NOT_FOUND, "Ticket not found.");

#[sqlx::test]
async fn attaching_a_ticket_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, Attach, NO_TICKET).await;
}

#[sqlx::test]
async fn writing_a_note_and_a_change_of_its_author_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, Note, NO_TICKET).await;
}

/// A note on a parent ticket needs access to all customers as it is written, even for an agent who
/// keeps the help desk's own organization.
#[sqlx::test]
async fn an_agent_narrowed_meanwhile_writes_no_note_on_a_parent_ticket(db: PgPool) {
    let admin = Client::new(&db).await;
    let own = testing::help_desk(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let parent = testing::ticket(&db, own, None, "<outage@northgate.test>").await;
    let child = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    testing::attach(&db, child, parent).await.unwrap();
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;
    let narrow = format!("/api/admin/agents/{}/customer-access", lena.agent);
    let list = json!({"kind": "list", "customer_ids": [own]});
    let (narrowed, noted) = crossed(
        &db,
        (HOLD_AGENT, lena.agent),
        true,
        admin.call("PUT", &narrow, Some(list)),
        lena.call(
            "POST",
            &format!("/api/tickets/{parent}/notes"),
            Some(json!({"body": "Called back."})),
        ),
    )
    .await;
    assert!(narrowed.0.is_success(), "{}", narrowed.1);
    assert_eq!(
        (noted.0, noted.1["error"].as_str()),
        (
            StatusCode::FORBIDDEN,
            Some(
                "Only an agent with access to all customers can write internal notes on a parent \
                 ticket."
            )
        )
    );
}

#[sqlx::test]
async fn sending_a_reply_and_a_change_of_its_author_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, Reply, NO_TICKET).await;
}

#[sqlx::test]
async fn resolving_the_children_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    let refused = "Only an agent with access to all customers can resolve the children of a parent \
                   ticket.";
    the_agent_who_works_changes(db, ResolveChildren, (StatusCode::FORBIDDEN, refused)).await;
}

#[sqlx::test]
async fn sending_an_announcement_and_a_change_of_its_author_wait_in_turn(db: PgPool) {
    let refused = "Only an agent with access to all customers can send announcements from a parent \
                   ticket.";
    the_agent_who_works_changes(db, Announce, (StatusCode::FORBIDDEN, refused)).await;
}

#[sqlx::test]
async fn resolving_a_ticket_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, Resolve, NO_TICKET).await;
}

#[sqlx::test]
async fn changing_the_priority_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, Priority, NO_TICKET).await;
}

#[sqlx::test]
async fn attaching_a_message_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    let refused = (StatusCode::NOT_FOUND, "Message not found.");
    the_agent_who_works_changes(db, AttachMessage, refused).await;
}

#[sqlx::test]
async fn moving_a_ticket_alone_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, MoveAlone, NO_TICKET).await;
}

#[sqlx::test]
async fn moving_a_requester_and_a_change_of_the_agent_who_does_wait_in_turn(db: PgPool) {
    the_agent_who_works_changes(db, MoveRequester, NO_TICKET).await;
}

/// An agent who loses, while they wait to do `work`, only the customer `work` reaches beyond the
/// ticket's own, the one moved to or the sender's of the message attached, is told that `missing`,
/// and nothing changes.
async fn the_other_customer_is_lost_meanwhile(db: PgPool, work: Work, missing: &str) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let own = testing::help_desk(&db).await;
    let customer = testing::customer(&db, "Office 0").await;
    let tickets = Tickets::for_work(&admin, work, (own, customer), 0).await;
    // The message waiting in the inbox is from a departed requester of the other customer's.
    let ben = testing::requester(&db, tickets.elsewhere, "ben@office0.test").await;
    sqlx::query("UPDATE requesters SET departed_at = now() WHERE id = $1")
        .bind(ben)
        .execute(&db)
        .await
        .unwrap();
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::MoveTickets, Permission::SortInbox],
        &CustomerAccess::Only([customer, tickets.elsewhere].into()),
    )
    .await;
    let before = tickets.written(&db).await;
    let narrow = format!("/api/admin/agents/{}/customer-access", lena.agent);
    let list = json!({"kind": "list", "customer_ids": [customer]});
    let (narrowed, worked) = crossed(
        &db,
        (HOLD_AGENT, lena.agent),
        true,
        admin.call("PUT", &narrow, Some(list)),
        tickets.done(&lena, work),
    )
    .await;
    assert!(narrowed.0.is_success(), "{}", narrowed.1);
    assert_eq!(
        (worked.0, worked.1["error"].as_str()),
        (StatusCode::NOT_FOUND, Some(missing))
    );
    assert_eq!(tickets.written(&db).await, before);
}

#[sqlx::test]
async fn a_ticket_does_not_move_to_a_customer_the_agent_lost_meanwhile(db: PgPool) {
    the_other_customer_is_lost_meanwhile(db, MoveAlone, "Customer not found.").await;
}

#[sqlx::test]
async fn a_requester_does_not_move_to_a_customer_the_agent_lost_meanwhile(db: PgPool) {
    the_other_customer_is_lost_meanwhile(db, MoveRequester, "Customer not found.").await;
}

#[sqlx::test]
async fn a_message_of_a_customer_the_agent_lost_meanwhile_is_not_attached(db: PgPool) {
    the_other_customer_is_lost_meanwhile(db, AttachMessage, "Message not found.").await;
}

/// A ticket moved alone crosses the move of its requester, from the same customer to the same one,
/// which takes both customers and then the ticket: whichever is first is done, and the other is
/// done after it or told that the ticket is there already.
#[sqlx::test]
async fn a_ticket_moved_alone_and_its_requester_moved_wait_in_turn(db: PgPool) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let own = testing::help_desk(&db).await;
    for (n, alone_first) in [true, false].into_iter().enumerate() {
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let tickets = Tickets::for_work(&admin, MoveAlone, (own, customer), n).await;
        let ticket = admin.get(&format!("/api/tickets/{}", tickets.child)).await;
        let uri = format!(
            "/api/requesters/{}/move",
            ticket["requester"]["id"].as_str().unwrap()
        );
        let to = json!({"customer_id": tickets.elsewhere});
        let (alone, moved) = crossed(
            &db,
            (HOLD_TICKET, ticket_id(&db, tickets.child).await),
            alone_first,
            tickets.done(&admin, MoveAlone),
            admin.call("POST", &uri, Some(to)),
        )
        .await;
        assert_eq!(moved.0, StatusCode::OK, "{}", moved.1);
        let expected = if alone_first {
            StatusCode::OK
        } else {
            StatusCode::CONFLICT
        };
        assert_eq!(alone.0, expected, "{}", alone.1);
        let ticket = admin.get(&format!("/api/tickets/{}", tickets.child)).await;
        assert_eq!(ticket["customer"]["id"], json!(tickets.elsewhere));
    }
}

/// Two customers by the order of their ids: at the first Ada, who has departed, and Ivo, with a ticket;
/// and a message of Ada's waiting in the inbox, which is attributed to that customer.
struct Departed {
    from: Uuid,
    to: Uuid,
    ada: Uuid,
    ivo: Uuid,
    ivo_s: i64,
    message: Uuid,
}

impl Departed {
    async fn new(db: &PgPool, n: usize) -> Departed {
        let ([from, to], _) = two_customers(db, n).await;
        let address = format!("ada@office{n}.test");
        let ada = testing::requester(db, from, &address).await;
        crate::requesters::depart(db, ada).await.unwrap();
        let ivo = testing::requester(db, from, &format!("ivo@office{n}.test")).await;
        Departed {
            from,
            to,
            ada,
            ivo,
            ivo_s: testing::ticket(db, from, Some(ivo), &format!("<one@office{n}.test>")).await,
            message: testing::inbox_message(db, &address).await,
        }
    }

    /// Ivo moves to the other customer.
    async fn ivo_moves(&self, api: &Client) -> (StatusCode, Value) {
        let to = json!({"customer_id": self.to});
        let uri = format!("/api/requesters/{}/move", self.ivo);
        api.call("POST", &uri, Some(to)).await
    }

    /// The message is on the ticket `number`, sorted for the customer it was attributed to.
    async fn is_sorted(&self, db: &PgPool, number: i64) {
        let sorted: (Option<Uuid>, Option<Uuid>) =
            sqlx::query_as("SELECT ticket_id, sorted_for_customer_id FROM messages WHERE id = $1")
                .bind(self.message)
                .fetch_one(db)
                .await
                .unwrap();
        let ticket = ticket_id(db, number).await;
        assert_eq!(sorted, (Some(ticket), Some(self.from)));
    }
}

/// A message attributed to a customer is attached to a ticket as the ticket's requester moves away from
/// that customer: both are done.
#[sqlx::test]
async fn attaching_a_message_and_a_move_from_its_customer_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    for (n, attached_first) in [true, false].into_iter().enumerate() {
        let desk = Departed::new(&db, n).await;
        let uri = format!("/api/inbox/{}/attach", desk.message);
        let onto = json!({"ticket_number": desk.ivo_s});
        let (attached, moved) = crossed(
            &db,
            (HOLD_TICKET, ticket_id(&db, desk.ivo_s).await),
            attached_first,
            api.call("POST", &uri, Some(onto)),
            desk.ivo_moves(&api),
        )
        .await;
        assert!(attached.0.is_success(), "{attached_first}: {}", attached.1);
        assert!(moved.0.is_success(), "{attached_first}: {}", moved.1);
        desk.is_sorted(&db, desk.ivo_s).await;
    }
}

/// A ticket of one customer is opened from a message attributed to another one, as a requester moves
/// between the two: both are done.
#[sqlx::test]
async fn opening_a_ticket_from_a_message_and_a_move_from_its_customer_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    for (n, opened_first) in [true, false].into_iter().enumerate() {
        let desk = Departed::new(&db, n).await;
        let uri = format!("/api/inbox/{}/ticket", desk.message);
        let of = json!({"customer_id": desk.to});
        // Each has taken what it takes of the customers when it waits for the requester.
        let held = if opened_first { desk.ada } else { desk.ivo };
        let (opened, moved) = crossed(
            &db,
            (HOLD_REQUESTER, held),
            opened_first,
            api.call("POST", &uri, Some(of)),
            desk.ivo_moves(&api),
        )
        .await;
        assert!(opened.0.is_success(), "{opened_first}: {}", opened.1);
        assert!(moved.0.is_success(), "{opened_first}: {}", moved.1);
        desk.is_sorted(&db, opened.1["number"].as_i64().unwrap())
            .await;
    }
}

/// Whatever an agent does on a ticket assigned to another one crosses the deactivation of that one:
/// both are done, and the ticket has no assignee.
#[sqlx::test]
async fn work_on_a_ticket_and_the_deactivation_of_its_assignee_are_both_done(db: PgPool) {
    let admin = Client::new(&db).await;
    testing::asset_kind(&db, "Laptop").await;
    let own = testing::help_desk(&db).await;
    let mut wrong = Vec::new();
    for (n, (work, work_first)) in [
        Attach,
        Detach,
        Note,
        Reply,
        ResolveChildren,
        Announce,
        Priority,
        Resolve,
        Topic,
        LinkAsset,
        LinkService,
        MoveAlone,
        MoveRequester,
        AttachMessage,
    ]
    .into_iter()
    .flat_map(|work| [(work, true), (work, false)])
    .enumerate()
    {
        let customer = testing::customer(&db, &format!("Office {n}")).await;
        let tickets = Tickets::for_work(&admin, work, (own, customer), n).await;
        let ivo = testing::agent(&db, &format!("ivo{n}@northgate.test")).await;
        let number = tickets.last(work);
        crate::tickets::assign(&db, number, Some(ivo))
            .await
            .unwrap();
        let before = tickets.written(&db).await;

        let deactivate = format!("/api/admin/agents/{ivo}/deactivate");
        let (worked, deactivated) = crossed(
            &db,
            (HOLD_TICKET, ticket_id(&db, number).await),
            work_first,
            tickets.done(&admin, work),
            admin.call("POST", &deactivate, None),
        )
        .await;

        let ticket = admin.get(&format!("/api/tickets/{number}")).await;
        if !(worked.0.is_success()
            && deactivated.0.is_success()
            && ticket["assignee"].is_null()
            && tickets.written(&db).await != before)
        {
            wrong.push(format!(
                "{work:?}, first: {work_first}: {worked:?}, {deactivated:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Three ways round: attaching a ticket holds one assigned to Lena and waits for the other, on which
/// she saves her first draft while she loses their customers. All three end, and she keeps none.
#[sqlx::test]
async fn a_first_draft_waits_for_no_change_of_its_agent_while_it_holds_the_ticket(db: PgPool) {
    let admin = Client::new(&db).await;
    let own = testing::help_desk(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let parent = testing::ticket(&db, own, None, "<outage@northgate.test>").await;
    let child = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let work = [Permission::WorkTickets];
    let lena = agent_with(&db, "lena@northgate.test", &work, &CustomerAccess::All).await;
    crate::tickets::assign(&db, parent, Some(lena.agent))
        .await
        .unwrap();
    // Held as by another draft being written on it, which lets hers refer to it.
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tickets WHERE number = $1 FOR KEY SHARE")
        .bind(child)
        .execute(&mut *holder)
        .await
        .unwrap();

    let once_waiting = async |count: i64| {
        assert!(testing::statements_wait_for_locks(&db, count).await);
    };
    let attach = async {
        let to = json!({"parent_number": parent});
        let path = format!("/api/tickets/{child}/parent");
        admin.call("PUT", &path, Some(to)).await
    };
    let narrow = async {
        once_waiting(1).await;
        let path = format!("/api/admin/agents/{}/customer-access", lena.agent);
        let none = json!({"kind": "list", "customer_ids": []});
        admin.call("PUT", &path, Some(none)).await
    };
    let save = async {
        once_waiting(2).await;
        let draft = json!({"mode": "note", "body": "Called back."});
        let path = format!("/api/tickets/{child}/draft");
        lena.call("PUT", &path, Some(draft)).await
    };
    let let_go = async {
        once_waiting(3).await;
        holder.commit().await.unwrap();
    };
    let (attached, narrowed, saved, ()) = tokio::join!(attach, narrow, save, let_go);
    assert_eq!(attached.0, StatusCode::NO_CONTENT, "{}", attached.1);
    assert!(narrowed.0.is_success(), "{}", narrowed.1);
    assert_eq!(saved.0, StatusCode::NOT_FOUND, "{}", saved.1);
    let drafts: i64 = sqlx::query_scalar("SELECT count(*) FROM drafts")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(drafts, 0);
}

/// Two customers, by the order of their ids, which every change that takes several follows, while
/// an import takes them as its files name them: here the last one first.
async fn two_customers(db: &PgPool, n: usize) -> ([Uuid; 2], Value) {
    let mut customers = Vec::new();
    for name in [format!("Brightfield {n}"), format!("Oakmont {n}")] {
        customers.push((testing::customer(db, &name).await, name));
    }
    customers.sort();
    let mut file = "customer,email_addresses\n".to_owned();
    for (i, (_, name)) in customers.iter().enumerate().rev() {
        file.push_str(&format!("{name},person{i}@office{n}.test\n"));
    }
    let import = json!({"files": [{"kind": "requesters", "content": file}]});
    ([customers[0].0, customers[1].0], import)
}

/// An import and a change that takes several of its customers wait for one another in turn.
#[sqlx::test]
async fn an_import_and_a_change_of_several_of_its_customers_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    let mut wrong = Vec::new();
    for (n, (moved, import_first)) in [(false, true), (false, false), (true, true), (true, false)]
        .into_iter()
        .enumerate()
    {
        let (customers, import) = two_customers(&db, n).await;
        let lena = testing::agent(&db, &format!("lena{n}@northgate.test")).await;
        let role = role_with(&db, &format!("Desk {n}"), &[Permission::WorkTickets]).await;
        let role = json!({"role_id": role});
        let (status, json) = api
            .call("PUT", &format!("/api/admin/agents/{lena}/role"), Some(role))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let ada = testing::requester(&db, customers[0], &format!("ada@office{n}.test")).await;

        let change = async {
            if moved {
                let to = json!({"customer_id": customers[1]});
                api.call("POST", &format!("/api/requesters/{ada}/move"), Some(to))
                    .await
            } else {
                let list = json!({"kind": "list", "customer_ids": customers});
                let path = format!("/api/admin/agents/{lena}/customer-access");
                api.call("PUT", &path, Some(list)).await
            }
        };
        let (imported, changed) = crossed(
            &db,
            (HOLD_CUSTOMER, customers[0]),
            import_first,
            api.call("POST", "/api/imports", Some(import)),
            change,
        )
        .await;

        let created = imported.1["files"][0]["rows"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["outcome"] == "create"));
        if !(imported.0 == StatusCode::OK && created && changed.0.is_success()) {
            wrong.push(format!(
                "moved: {moved}, the import first: {import_first}: {imported:?}, {changed:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A change of one customer crosses no import: it waits for none but at that customer.
#[sqlx::test]
async fn giving_access_to_one_customer_waits_for_no_import_of_others(db: PgPool) {
    let api = Client::new(&db).await;
    let ([held, _], import) = two_customers(&db, 0).await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let role = role_with(&db, "Desk", &[Permission::WorkTickets]).await;
    let lena = Client::with_role(&db, "lena@northgate.test", role).await;
    let mut holder = db.begin().await.unwrap();
    sqlx::query(HOLD_CUSTOMER)
        .bind(held)
        .execute(&mut *holder)
        .await
        .unwrap();

    let importing = api.call("POST", "/api/imports", Some(import));
    let changing = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        let list = json!({"kind": "list", "customer_ids": [harbor]});
        let path = format!("/api/admin/agents/{}/customer-access", lena.agent);
        let changed = api.call("PUT", &path, Some(list)).await;
        // Only now can the import go on.
        holder.commit().await.unwrap();
        changed
    };
    let (imported, changed) = tokio::join!(importing, changing);
    assert!(changed.0.is_success(), "{}", changed.1);
    assert_eq!(imported.0, StatusCode::OK, "{}", imported.1);
}

/// Runs `one`, then `other`, which both check the password of Marco's account, so that both have
/// counted their attempt before either succeeds, and both clear the same earlier failure at once.
async fn succeeding_together(
    api: &Client,
    one: impl Future<Output = (StatusCode, Value)>,
    other: impl Future<Output = (StatusCode, Value)>,
) -> ((StatusCode, Value), (StatusCode, Value)) {
    let db = &api.state.db;
    let failed = sign_in_from(
        &api.state,
        "198.51.100.4",
        &[],
        "marco@northgate.test",
        "guess",
    );
    assert_eq!(failed.await.status, StatusCode::UNAUTHORIZED);
    // Both wait for the agent once their attempt is counted, then for the earlier failure.
    let mut failure = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM sign_in_failures FOR UPDATE")
        .execute(&mut *failure)
        .await
        .unwrap();
    let cleared = async {
        assert!(testing::statements_wait_for_locks(db, 2).await);
        let counted: i64 = sqlx::query_scalar("SELECT count(*) FROM sign_in_failures")
            .fetch_one(db)
            .await
            .unwrap();
        assert_eq!(counted, 3, "both attempts are counted");
    };
    let (answers, ()) = tokio::join!(
        crossed(db, (HOLD_AGENT, api.agent), true, one, other),
        async {
            cleared.await;
            // The agent is let go by now or soon: both come to wait for the failure's sake, told
            // from waiting for the agent by what they run.
            let mut both_clear = false;
            for _ in 0..200 {
                let clearing: i64 = sqlx::query_scalar(
                    "SELECT count(DISTINCT l.pid) FROM pg_locks l
                     JOIN pg_stat_activity a ON a.pid = l.pid
                     WHERE NOT l.granted AND a.datname = current_database()
                       AND (a.query LIKE '%UPDATE sign_in_failures%'
                            OR a.query LIKE '%pg_advisory_xact_lock%')",
                )
                .fetch_one(db)
                .await
                .unwrap();
                if clearing == 2 {
                    both_clear = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert!(both_clear, "both clear the earlier failure at once");
            failure.commit().await.unwrap();
        }
    );
    answers
}

/// The earlier failures of Marco's account, which signing in forgets.
async fn remembered(db: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM sign_in_failures WHERE account = 'marco@northgate.test'",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn two_sign_ins_to_one_account_succeed_together(db: PgPool) {
    let api = Client::new(&db).await;
    let sign_in = async |from: &str| {
        let answer = sign_in_from(&api.state, from, &[], "marco@northgate.test", "pw").await;
        (answer.status, answer.body)
    };
    let (one, other) =
        succeeding_together(&api, sign_in("198.51.100.5"), sign_in("198.51.100.6")).await;
    assert_eq!(
        (one, other),
        (
            (StatusCode::NO_CONTENT, Value::Null),
            (StatusCode::NO_CONTENT, Value::Null)
        )
    );
    assert_eq!(remembered(&db).await, 0);
}

/// A password that was changed is answered so, never with an error that comes after.
#[sqlx::test]
async fn changing_the_password_and_a_sign_in_succeed_together(db: PgPool) {
    let api = Client::new(&db).await;
    const NEW: &str = "a long new password";
    let sign_in = async {
        let answer = sign_in_from(
            &api.state,
            "198.51.100.5",
            &[],
            "marco@northgate.test",
            "pw",
        )
        .await;
        (answer.status, answer.body)
    };
    let change = json!({"current_password": "pw", "new_password": NEW});
    let change = api.call("PUT", "/api/session/password", Some(change));
    let (signed_in, changed) = succeeding_together(&api, sign_in, change).await;
    assert_eq!(signed_in, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(changed, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(remembered(&db).await, 0);
    let new = sign_in_from(&api.state, "198.51.100.5", &[], "marco@northgate.test", NEW).await;
    assert_eq!(new.status, StatusCode::NO_CONTENT);
}

/// The role new agents get.
async fn default_role(db: &PgPool) -> Uuid {
    sqlx::query_scalar("SELECT id FROM roles WHERE is_default")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test]
async fn two_roles_made_the_default_together_leave_the_last_one(db: PgPool) {
    let api = Client::new(&db).await;
    let front = role_with(&db, "Front desk", &[Permission::Reply]).await;
    let back = role_with(&db, "Back office", &[Permission::WorkTickets]).await;
    let make = async |role: Uuid| {
        api.call("POST", &format!("/api/admin/roles/{role}/default"), None)
            .await
    };
    let held = default_role(&db).await;
    let (one, other) = crossed(&db, (HOLD_ROLE, held), true, make(front), make(back)).await;
    assert_eq!(one.0, StatusCode::NO_CONTENT, "{}", one.1);
    assert_eq!(other.0, StatusCode::NO_CONTENT, "{}", other.1);
    assert_eq!(default_role(&db).await, back);
}

/// Giving an agent who has the default role another one takes the two roles, as making that other
/// one the default does.
#[sqlx::test]
async fn making_a_role_the_default_and_giving_it_to_an_agent_are_both_done(db: PgPool) {
    let api = Client::new(&db).await;
    for given_first in [true, false] {
        let had = default_role(&db).await;
        let name = format!("Desk {given_first}");
        let role = role_with(&db, &name, &[Permission::Reply]).await;
        let lena = Client::with_role(&db, &format!("{given_first}@northgate.test"), had).await;
        let give = format!("/api/admin/agents/{}/role", lena.agent);
        let make = format!("/api/admin/roles/{role}/default");
        let (given, made) = crossed(
            &db,
            (HOLD_ROLE, had),
            given_first,
            api.call("PUT", &give, Some(json!({"role_id": role}))),
            api.call("POST", &make, None),
        )
        .await;
        assert_eq!(
            given.0,
            StatusCode::NO_CONTENT,
            "{given_first}: {}",
            given.1
        );
        assert_eq!(made.0, StatusCode::NO_CONTENT, "{given_first}: {}", made.1);
        assert_eq!(default_role(&db).await, role);
        let agents = api.get("/api/admin/agents").await;
        let agents = agents.as_array().unwrap();
        let lena = agents.iter().find(|a| a["id"] == json!(lena.agent));
        assert_eq!(lena.unwrap()["role_id"], json!(role));
    }
}

/// Merging a requester takes their tickets by number, as deactivating the assignee of several does.
#[sqlx::test]
async fn merging_a_requester_and_deactivating_the_assignee_of_their_tickets_are_both_done(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let twin = testing::requester(&db, brightfield, "ada.f@brightfield.test").await;
    let first = testing::ticket(&db, brightfield, Some(twin), "<one@brightfield.test>").await;
    let second = testing::ticket(&db, brightfield, Some(twin), "<two@brightfield.test>").await;
    let ivo = testing::agent(&db, "ivo@northgate.test").await;
    for number in [first, second] {
        crate::tickets::assign(&db, number, Some(ivo))
            .await
            .unwrap();
    }
    // Given a topic, which the database keeps an index of, the first ticket is the last one it
    // comes across.
    let names = json!({"en": "Printers", "it": "Stampanti"});
    let topic = json!({"parent_id": null, "names": names});
    let (_, topic) = api.call("POST", "/api/topics", Some(topic)).await;
    let topic = json!({"topic_id": topic["id"]});
    let path = format!("/api/tickets/{first}/topic");
    assert!(api.call("PUT", &path, Some(topic)).await.0.is_success());
    let merge = format!("/api/requesters/{ada}/merge");
    let deactivate = format!("/api/admin/agents/{ivo}/deactivate");
    let (merged, deactivated) = crossed(
        &db,
        (HOLD_TICKET, ticket_id(&db, first).await),
        false,
        api.call("POST", &merge, Some(json!({"requester_id": twin}))),
        api.call("POST", &deactivate, None),
    )
    .await;
    assert_eq!(merged.0, StatusCode::NO_CONTENT, "{}", merged.1);
    assert!(deactivated.0.is_success(), "{}", deactivated.1);
    for number in [first, second] {
        let ticket = api.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(ticket["requester"]["id"], json!(ada));
        assert!(ticket["assignee"].is_null(), "{ticket}");
    }
}
