//! The assignee in the ticket's history (docs/domain-rules.md, "Tickets"): every change of it, from
//! whom to whom, whoever asks for it or whatever else takes the assignee off, with who made it and why.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::statistics_export::File;
use super::ticket_history::{by, history, moved, opened, told};
use super::ticket_turns::instant;
use super::{ADA, Client, addon, agent_with, crossed, ticket_id};
use crate::addons::TICKETS_READ;
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const OK: StatusCode = StatusCode::OK;
const CONFLICT: StatusCode = StatusCode::CONFLICT;
const WORKS: [Permission; 2] = [Permission::WorkTickets, Permission::MoveTickets];

/// An agent as the history names them.
fn named(client: &Client, name: &str) -> Value {
    json!({"id": client.agent, "name": name})
}

/// A change of assignee somebody asked for.
fn passed(old: &Value, new: &Value) -> Value {
    json!({"kind": "assignee", "old": old, "new": new, "because": null})
}

/// The loss of the assignee `old` because of another change.
fn lost(old: &Value, because: &str) -> Value {
    json!({"kind": "assignee", "old": old, "new": null, "because": because})
}

/// `client` asks that ticket `number` be assigned to `to`.
async fn assigns(client: &Client, number: i64, to: Option<Uuid>) -> (StatusCode, Value) {
    let uri = format!("/api/tickets/{number}/assignee");
    let body = json!({"agent_id": to});
    client.call("PUT", &uri, Some(body)).await
}

/// Each change an agent asks for is in the history: a ticket assigned, taken, passed on, given up and
/// taken off somebody. What changes nothing is not, and nor is what is refused; and with a change of
/// assignee nothing else of the ticket is another, nor are add-ons told of one.
#[sqlx::test]
async fn every_change_of_assignee_asked_for_is_in_the_history(db: PgPool) {
    let marco = Client::new(&db).await;
    let nora = agent_with(&db, "nora@northgate.test", &WORKS, &CustomerAccess::All).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let body = json!({"customer_id": customer, "title": "Disk full"});
    let number = opened(&marco, "/api/tickets", body).await;
    assert_eq!(history(&marco, number).await, Vec::<Value>::new());
    let ticket = async || {
        let mut ticket = marco.get(&format!("/api/tickets/{number}")).await;
        for changes in ["assignee", "updated_at", "worked_on_by_agent"] {
            ticket[changes] = Value::Null;
        }
        ticket
    };
    let last_changed =
        async || marco.get(&format!("/api/tickets/{number}")).await["updated_at"].clone();
    let before = ticket().await;
    let (of_marco, of_nora) = (named(&marco, "marco"), named(&nora, "nora"));
    let nobody = Value::Null;

    let mut expected = Vec::new();
    for (who, name, to, change) in [
        (&marco, "marco", Some(nora.agent), passed(&nobody, &of_nora)),
        (&nora, "nora", None, passed(&of_nora, &nobody)),
        (&nora, "nora", Some(nora.agent), passed(&nobody, &of_nora)),
        (
            &marco,
            "marco",
            Some(marco.agent),
            passed(&of_nora, &of_marco),
        ),
        (
            &marco,
            "marco",
            Some(nora.agent),
            passed(&of_marco, &of_nora),
        ),
        (&marco, "marco", None, passed(&of_nora, &nobody)),
    ] {
        assert_eq!(assigns(who, number, to).await.0, DONE, "{change}");
        // The second time it changes nothing, not even when the ticket last changed.
        let changed = last_changed().await;
        assert_eq!(assigns(who, number, to).await.0, DONE, "{change}");
        assert_eq!(last_changed().await, changed, "{change}");
        expected.insert(0, (change, by(who, name)));
    }
    assert_eq!(told(&history(&marco, number).await), expected);
    assert_eq!(ticket().await, before);
    assert_eq!(testing::state_changes(&db).await, Vec::<Value>::new());

    // Nora may not assign to others, and a closed ticket has the assignee it has.
    let refused = assigns(&nora, number, Some(marco.agent)).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    marco.moves_as_before(number, "closed").await;
    assert_eq!(assigns(&marco, number, Some(nora.agent)).await.0, CONFLICT);
    assert_eq!(told(&history(&marco, number).await)[1..], expected);
}

/// What takes the assignee off tickets is in the history of each that is not closed, with why and who
/// did it: an agent deactivated, by an agent or from the command line, which names none, and one whose
/// customer access no longer has the customer. A deactivated agent keeps their name there.
#[sqlx::test]
async fn a_ticket_that_loses_its_assignee_says_why_and_by_whom(db: PgPool) {
    let marco = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let nobody = json!({"kind": "nobody"});
    for (name, because, maker) in [
        ("nora", "agent_deactivated", by(&marco, "marco")),
        ("omar", "agent_deactivated", nobody),
        ("pia", "customer_access_changed", by(&marco, "marco")),
    ] {
        let email = format!("{name}@northgate.test");
        let agent = agent_with(&db, &email, &WORKS, &CustomerAccess::All).await;
        let ticket = async |customer| {
            let id = format!("<{}@example.com>", Uuid::new_v4());
            let number = testing::ticket(&db, customer, None, &id).await;
            assert_eq!(assigns(&agent, number, Some(agent.agent)).await.0, DONE);
            number
        };
        let (one, two) = (ticket(brightfield).await, ticket(brightfield).await);
        let (closed, elsewhere) = (ticket(brightfield).await, ticket(oakmont).await);
        marco.moves_as_before(closed, "closed").await;

        let of_agent = format!("/api/admin/agents/{}", agent.agent);
        if name == "omar" {
            testing::deactivate(&db, agent.agent).await.unwrap();
        } else if name == "nora" {
            let uri = format!("{of_agent}/deactivate");
            marco.does("POST", &uri, json!({}), OK).await;
        } else {
            let list = json!({"kind": "list", "customer_ids": [oakmont]});
            let uri = format!("{of_agent}/customer-access");
            let answer = marco.does("PUT", &uri, list, OK).await;
            assert_eq!(answer["unassigned"], 2);
        }
        let they = named(&agent, name);
        let taken = (passed(&Value::Null, &they), by(&agent, name));
        for number in [one, two] {
            let expected = [(lost(&they, because), maker.clone()), taken.clone()];
            assert_eq!(told(&history(&marco, number).await), expected, "{name}");
        }
        assert_eq!(
            &told(&history(&marco, closed).await)[1..],
            std::slice::from_ref(&taken)
        );
        let kept = name == "pia";
        let elsewhere = told(&history(&marco, elsewhere).await);
        assert_eq!(elsewhere.len(), if kept { 1 } else { 2 }, "{name}");
    }
}

/// A ticket that moves to a customer its assignee has no access to says both, the move and then the
/// loss, at one instant: moved alone, or with its requester and all of theirs. A closed one keeps its
/// assignee, and so does one whose assignee has access there. An agent without access to a customer of
/// the move is told of the loss no more than of the move.
#[sqlx::test]
async fn a_move_that_takes_the_assignee_off_says_both(db: PgPool) {
    let marco = Client::new(&db).await;
    let bright = (testing::customer(&db, "Brightfield").await, "Brightfield");
    let oak = (testing::customer(&db, "Oakmont").await, "Oakmont");
    let only = |customer: Uuid| CustomerAccess::Only(vec![customer]);
    let nora = agent_with(&db, "nora@northgate.test", &WORKS, &only(bright.0)).await;
    let lin = agent_with(&db, "lin@northgate.test", &WORKS, &only(oak.0)).await;
    let ada = testing::requester(&db, bright.0, ADA).await;
    let ticket = async |requester, assignee: &Client| {
        let id = format!("<{}@example.com>", Uuid::new_v4());
        let number = testing::ticket(&db, bright.0, requester, &id).await;
        let assigned = assigns(&marco, number, Some(assignee.agent)).await;
        assert_eq!(assigned.0, DONE);
        number
    };
    let alone = ticket(None, &nora).await;
    let (hers, more) = (
        ticket(Some(ada), &nora).await,
        ticket(Some(ada), &nora).await,
    );
    let (closed, kept) = (
        ticket(Some(ada), &nora).await,
        ticket(Some(ada), &marco).await,
    );
    marco.moves_as_before(closed, "closed").await;

    for (number, requester) in [(alone, "remove"), (hers, "move")] {
        let uri = format!("/api/tickets/{number}/customer");
        let body = json!({"customer_id": oak.0, "requester": requester});
        marco.does("PUT", &uri, body, OK).await;
    }
    let of_nora = named(&nora, "nora");
    let loss = (lost(&of_nora, "ticket_moved"), by(&marco, "marco"));
    let the_move = (moved(bright, oak), by(&marco, "marco"));
    for number in [alone, hers, more] {
        let read = history(&marco, number).await;
        assert_eq!(told(&read)[..2], [loss.clone(), the_move.clone()]);
        assert_eq!(read[0]["at"], read[1]["at"]);
        assert_eq!(read.len(), 3);
    }
    for number in [closed, kept] {
        assert_eq!(told(&history(&marco, number).await)[0], the_move);
    }

    let from_nowhere = json!({"kind": "customer", "old": null,
                              "new": {"id": oak.0, "name": oak.1}});
    let read = history(&lin, alone).await;
    assert_eq!(told(&read)[0], loss);
    assert_eq!(read[1]["change"], from_nowhere);
    assert!(!json!(read).to_string().contains(bright.1));
    let uri = format!("/api/tickets/{alone}/history");
    let gone = nora.call("GET", &uri, None).await;
    assert_eq!(gone.0, StatusCode::NOT_FOUND);
}

/// Add-ons and requesters read nothing of who a ticket was assigned to, and add-ons are told of no
/// change of it.
#[sqlx::test]
async fn add_ons_and_requesters_get_nothing_of_the_assignees(db: PgPool) {
    let marco = Client::new(&db).await;
    let nora = agent_with(&db, "nora@northgate.test", &WORKS, &CustomerAccess::All).await;
    let reader = addon(&db, &marco, "reader", &[TICKETS_READ]).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, customer, ADA).await;
    let number = testing::ticket(&db, customer, Some(ada), "<1@brightfield.test>").await;
    let requester = Client::requester(&db, ADA).await;
    let events = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM events")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let before = events().await;
    assert_eq!(assigns(&marco, number, Some(nora.agent)).await.0, DONE);
    let uri = format!("/api/admin/agents/{}/deactivate", nora.agent);
    marco.does("POST", &uri, json!({}), OK).await;
    assert_eq!(history(&marco, number).await.len(), 2);
    assert_eq!(events().await, before);
    for (who, api) in [(&requester, "/api/portal"), (&reader, "/api/addon")] {
        let read = who
            .get(&format!("{api}/tickets/{number}"))
            .await
            .to_string();
        for told in ["nora", "history", "agent_deactivated"] {
            assert!(!read.contains(told), "{api}: {told}: {read}");
        }
    }
}

/// A ticket is opened with no assignee in the database too: one opened for somebody is assigned to them
/// after, which its history says.
#[sqlx::test]
async fn no_ticket_is_opened_with_an_assignee_its_history_does_not_say(db: PgPool) {
    let marco = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let refused = sqlx::query(
        "INSERT INTO tickets (id, origin, customer_id, title, assignee_id)
         VALUES (gen_random_uuid(), 'agent', $1, 'Disk full', $2)",
    )
    .bind(customer)
    .bind(marco.agent)
    .execute(&db)
    .await
    .unwrap_err();
    let refused = refused.as_database_error().unwrap();
    assert_eq!(refused.constraint(), Some("tickets_are_opened_unassigned"));
}

/// What a core whose clock is behind another's changes of the assignee comes just after the last thing
/// on the ticket.
#[sqlx::test]
async fn a_change_of_assignee_does_not_go_back(db: PgPool) {
    let behind = Client::new(&db).await;
    let ahead = agent_with(&db, "nora@northgate.test", &WORKS, &CustomerAccess::All).await;
    ahead
        .state
        .clock
        .advance(std::time::Duration::from_secs(24 * 60 * 60));
    let customer = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, customer, None, "<1@brightfield.test>").await;
    ahead.moves(number, "waiting").await;
    assert_eq!(assigns(&behind, number, Some(ahead.agent)).await.0, DONE);
    let read = history(&behind, number).await;
    assert!(instant(&read[0]["at"]) > instant(&read[1]["at"]));
    // It does not start the turn again.
    let ticket = behind.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(instant(&ticket["turn_since"]), instant(&read[1]["at"]));
}

/// The upgrade makes nothing up: a ticket assigned before has nothing of it in its history, and its
/// next change says who it was assigned to.
#[sqlx::test(migrations = false)]
async fn the_upgrade_makes_up_no_change_of_assignee(db: PgPool) {
    let migrator = super::before_the_upgrade(&db, "assignee in the ticket history").await;
    let customer = testing::customer(&db, "Brightfield").await;
    let omar = testing::agent(&db, "omar@northgate.test").await;
    let number = testing::ticket(&db, customer, None, "<1@brightfield.test>").await;
    sqlx::query("UPDATE tickets SET assignee_id = $1")
        .bind(omar)
        .execute(&db)
        .await
        .unwrap();
    migrator.run(&db).await.unwrap();

    let marco = Client::new(&db).await;
    assert_eq!(history(&marco, number).await, Vec::<Value>::new());
    let ticket = marco.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["assignee"]["name"], "omar");
    assert_eq!(assigns(&marco, number, Some(marco.agent)).await.0, DONE);
    let change = passed(
        &json!({"id": omar, "name": "omar"}),
        &named(&marco, "marco"),
    );
    let expected = [(change, by(&marco, "marco"))];
    assert_eq!(told(&history(&marco, number).await), expected);
}

/// No figure counts the changes of assignee, made before a solution and after it: every tab, the file,
/// the trial of an SLA and the deadlines are the same as with none of them in the history.
#[sqlx::test]
async fn the_statistics_do_not_count_changes_of_assignee(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let agent = async |email: &str| agent_with(&desk.db, email, &[], &CustomerAccess::All).await;
    let (nora, omar) = (
        agent("nora@northgate.test").await,
        agent("omar@northgate.test").await,
    );
    let passes_around = async |number: i64, instant: &str| {
        desk.at(instant);
        let marco = desk.admin().await;
        for to in [Some(nora.agent), Some(omar.agent), None] {
            assert_eq!(assigns(&marco, number, to).await.0, DONE);
        }
    };
    let mut tickets = Vec::new();
    for changes in [
        &[
            ("waiting", "2026-03-03T08:20:00Z"),
            ("resolved", "2026-03-03T09:00:00Z"),
        ][..],
        &[
            ("resolved", "2026-03-03T08:20:00Z"),
            ("open", "2026-03-03T09:00:00Z"),
        ],
        &[("waiting", "2026-03-03T08:20:00Z")],
        &[],
    ] {
        let number = desk.opens(desk.brightfield, "2026-03-03T08:00:00Z").await;
        passes_around(number, "2026-03-03T08:10:00Z").await;
        for change in changes {
            desk.moves(number, &[*change]).await;
            // Between the first change and the second, and after the second.
            let later = change
                .1
                .replace(":00:00Z", ":30:00Z")
                .replace(":20:", ":40:");
            passes_around(number, &later).await;
        }
        tickets.push(number);
    }
    let day = "from=2026-03-03&to=2026-03-03";
    let figures = async || {
        desk.at("2026-03-03T11:00:00Z");
        let marco = desk.admin().await;
        let mut read = Vec::new();
        for tab in ["overview", "sla", "times", "customers", "team"] {
            read.push(marco.get(&format!("/api/statistics/{tab}?{day}")).await);
        }
        for number in &tickets {
            let ticket = marco.get(&format!("/api/tickets/{number}")).await;
            read.push(ticket["deadlines"].clone());
        }
        let file = File::of(&marco, day).await;
        for column in ["reopened", "priority_changed", "solution_at", "state"] {
            read.push(json!(file.column(column)));
        }
        let draft = super::statistics_sla::at_all_hours();
        read.push(desk.what_if("Standard", &draft).await);
        read
    };
    let with_them = figures().await;
    let removed = "ALTER TABLE ticket_history DISABLE TRIGGER ticket_history_never_changed;
                   DELETE FROM ticket_history
                   WHERE num_nonnulls(old_assignee_id, new_assignee_id) > 0";
    sqlx::raw_sql(removed).execute(&desk.db).await.unwrap();
    assert_eq!(figures().await, with_them);
}

const HOLD_TICKET: &str = "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE";
const HOLD_AGENT: &str = "SELECT 1 FROM agents WHERE id = $1 FOR UPDATE";

/// Passing a ticket on crosses the deactivation of the one it is assigned to, of the one who gets it
/// and of the one who does it, whichever way round their ids are: each ends, or the later one is
/// refused, and the history leads to the assignee the ticket has.
#[sqlx::test]
async fn passing_a_ticket_on_and_deactivating_an_agent_of_it_wait_in_turn(db: PgPool) {
    let marco = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let assigns_too = [Permission::WorkTickets, Permission::AssignTickets];
    let mut n = 0;
    for who in ["has it", "gets it", "does it"] {
        for assign_first in [true, false, true, false] {
            n += 1;
            let agent = async |name: &str| {
                let email = format!("{name}{n}@northgate.test");
                agent_with(&db, &email, &assigns_too, &CustomerAccess::All).await
            };
            let (nora, omar, pia) = (agent("nora").await, agent("omar").await, agent("pia").await);
            let id = format!("<{n}@brightfield.test>");
            let number = testing::ticket(&db, customer, None, &id).await;
            assert_eq!(assigns(&nora, number, Some(nora.agent)).await.0, DONE);
            let leaves = match who {
                "has it" => &nora,
                "gets it" => &omar,
                _ => &pia,
            };
            let held = if assign_first {
                (HOLD_TICKET, ticket_id(&db, number).await)
            } else {
                (HOLD_AGENT, leaves.agent)
            };
            let uri = format!("/api/admin/agents/{}/deactivate", leaves.agent);
            let (assigned, deactivated) = crossed(
                &db,
                held,
                assign_first,
                assigns(&pia, number, Some(omar.agent)),
                marco.call("POST", &uri, None),
            )
            .await;
            let what = format!("{who}, assign first: {assign_first}: {assigned:?}");
            assert_eq!(deactivated.0, OK, "{what}: {}", deactivated.1);
            let expected = match who {
                _ if assign_first => DONE,
                "does it" => StatusCode::UNAUTHORIZED,
                _ => CONFLICT,
            };
            assert_eq!(assigned.0, expected, "{what}");
            let ticket = marco.get(&format!("/api/tickets/{number}")).await;
            let read = history(&marco, number).await;
            assert_eq!(read[0]["change"]["new"], ticket["assignee"], "{what}");
            for later in read.windows(2) {
                let (new, old) = (&later[0]["change"]["old"], &later[1]["change"]["new"]);
                assert_eq!(new, old, "{what}");
            }
        }
    }
}

/// Two agents who take a ticket at the same moment: the first has it, and the other is told that it has
/// just changed rather than taking it from them unasked.
#[sqlx::test]
async fn of_two_agents_who_take_a_ticket_together_one_has_it(db: PgPool) {
    let customer = testing::customer(&db, "Brightfield").await;
    let agent = async |email: &str| agent_with(&db, email, &WORKS, &CustomerAccess::All).await;
    let (nora, omar) = (
        agent("nora@northgate.test").await,
        agent("omar@northgate.test").await,
    );
    let number = testing::ticket(&db, customer, None, "<1@brightfield.test>").await;
    let (first, second) = crossed(
        &db,
        (HOLD_TICKET, ticket_id(&db, number).await),
        true,
        assigns(&nora, number, Some(nora.agent)),
        assigns(&omar, number, Some(omar.agent)),
    )
    .await;
    assert_eq!(first.0, DONE);
    let refused = json!({"error": "The ticket has just changed; reload and try again."});
    assert_eq!(second, (CONFLICT, refused));
    let taken = passed(&Value::Null, &named(&nora, "nora"));
    let expected = [(taken, by(&nora, "nora"))];
    assert_eq!(told(&history(&nora, number).await), expected);
}

/// Two agents who deactivate each other at the same moment, or take a customer from each other, each
/// with a ticket: the first is done, and the other, no longer signed in or without access to all
/// customers, does nothing.
#[sqlx::test]
async fn of_two_agents_who_take_each_other_s_tickets_off_one_does(db: PgPool) {
    let customer = testing::customer(&db, "Brightfield").await;
    let manages = [Permission::ManageAgents, Permission::WorkTickets];
    // An Administrator remains.
    Client::new(&db).await;
    for (n, deactivating) in [true, false, true, false].into_iter().enumerate() {
        let agent = async |name: &str| {
            let email = format!("{name}{n}@northgate.test");
            let agent = agent_with(&db, &email, &manages, &CustomerAccess::All).await;
            let id = format!("<{email}>");
            let number = testing::ticket(&db, customer, None, &id).await;
            assert_eq!(assigns(&agent, number, Some(agent.agent)).await.0, DONE);
            (agent, number)
        };
        let ((nora, hers), (omar, his)) = (agent("nora").await, agent("omar").await);
        let takes = async |who: &Client, whose: &Client| {
            let of_whose = format!("/api/admin/agents/{}", whose.agent);
            if deactivating {
                let uri = format!("{of_whose}/deactivate");
                who.call("POST", &uri, None).await
            } else {
                let none = json!({"kind": "list", "customer_ids": []});
                let uri = format!("{of_whose}/customer-access");
                who.call("PUT", &uri, Some(none)).await
            }
        };
        let (first, second) = crossed(
            &db,
            (HOLD_TICKET, ticket_id(&db, his).await),
            true,
            takes(&nora, &omar),
            takes(&omar, &nora),
        )
        .await;
        assert_eq!(first.0, OK, "{}", first.1);
        let refused = if deactivating {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(second.0, refused, "{}", second.1);
        assert_eq!(history(&nora, his).await.len(), 2);
        assert_eq!(history(&nora, hers).await.len(), 1);
    }
}

/// An agent who deactivates themselves is who made the change, and the one who lost the tickets.
#[sqlx::test]
async fn an_agent_who_deactivates_themselves_is_in_the_history(db: PgPool) {
    let marco = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let manages = [Permission::ManageAgents, Permission::WorkTickets];
    let nora = agent_with(&db, "nora@northgate.test", &manages, &CustomerAccess::All).await;
    let number = testing::ticket(&db, customer, None, "<1@brightfield.test>").await;
    assert_eq!(assigns(&nora, number, Some(nora.agent)).await.0, DONE);
    let uri = format!("/api/admin/agents/{}/deactivate", nora.agent);
    nora.does("POST", &uri, json!({}), OK).await;
    let expected = (
        lost(&named(&nora, "nora"), "agent_deactivated"),
        by(&nora, "nora"),
    );
    assert_eq!(told(&history(&marco, number).await)[0], expected);
}

/// A ticket assigned while its move waits for it, to an agent who is being changed at that moment: the
/// move does not wait for that agent, who may wait for the ticket, and is refused, to be tried again.
#[sqlx::test]
async fn a_move_waits_for_no_assignee_given_meanwhile(db: PgPool) {
    let marco = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let omar = testing::agent(&db, "omar@northgate.test").await;
    let number = testing::ticket(&db, brightfield, None, "<1@brightfield.test>").await;
    let ticket = ticket_id(&db, number).await;
    let mut assigning = db.begin().await.unwrap();
    sqlx::query(HOLD_TICKET)
        .bind(ticket)
        .execute(&mut *assigning)
        .await
        .unwrap();
    let moving = async {
        let uri = format!("/api/tickets/{number}/customer");
        let body = json!({"customer_id": oakmont, "requester": "remove"});
        marco.call("PUT", &uri, Some(body)).await
    };
    let meanwhile = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        crate::ticket_history::record_assignee(
            &mut assigning,
            &[ticket],
            crate::ticket_history::NewAssignee::Asked {
                to: Some(omar),
                by: omar,
            },
            Clock::system().now(),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE tickets SET assignee_id = $1")
            .bind(omar)
            .execute(&mut *assigning)
            .await
            .unwrap();
        assigning.commit().await.unwrap();
    };
    // Omar is being changed: what refers to him goes on, as here, and what reads him waits.
    let mut changing = db.begin().await.unwrap();
    sqlx::query("UPDATE agents SET name = 'Omar' WHERE id = $1")
        .bind(omar)
        .execute(&mut *changing)
        .await
        .unwrap();
    let (moved, ()) = tokio::join!(moving, meanwhile);
    changing.rollback().await.unwrap();
    assert_eq!(moved.0, CONFLICT, "{}", moved.1);
    let ticket = marco.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["customer"]["name"], "Brightfield");
    assert_eq!(ticket["assignee"]["name"], "omar");
}

/// The same as a requester moves with their tickets, one assigned meanwhile to an agent whose deactivation
/// then waits for that ticket: the move is refused, and the deactivation is done.
#[sqlx::test]
async fn a_requester_s_move_and_the_deactivation_of_an_assignee_given_meanwhile_both_end(
    db: PgPool,
) {
    let marco = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let omar = testing::agent(&db, "omar@northgate.test").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let first = testing::ticket(&db, brightfield, Some(ada), "<1@brightfield.test>").await;
    let second = testing::ticket(&db, brightfield, Some(ada), "<2@brightfield.test>").await;
    let (first_id, second_id) = (ticket_id(&db, first).await, ticket_id(&db, second).await);
    let hold = async |ticket: Uuid| {
        let mut holder = db.begin().await.unwrap();
        sqlx::query(HOLD_TICKET)
            .bind(ticket)
            .execute(&mut *holder)
            .await
            .unwrap();
        holder
    };
    let (mut assigning, holder) = (hold(first_id).await, hold(second_id).await);
    let moving = async {
        let uri = format!("/api/requesters/{ada}/move");
        let body = json!({"customer_id": oakmont});
        marco.call("POST", &uri, Some(body)).await
    };
    let meanwhile = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        crate::ticket_history::record_assignee(
            &mut assigning,
            &[first_id],
            crate::ticket_history::NewAssignee::Asked {
                to: Some(omar),
                by: omar,
            },
            Clock::system().now(),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE tickets SET assignee_id = $1 WHERE id = $2")
            .bind(omar)
            .bind(first_id)
            .execute(&mut *assigning)
            .await
            .unwrap();
        assigning.commit().await.unwrap();
        // Once the move has the first ticket, and waits for the second.
        let taken = "SELECT id FROM tickets WHERE id = $1 FOR UPDATE SKIP LOCKED";
        while sqlx::query(taken)
            .bind(first_id)
            .fetch_optional(&db)
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let deactivating = async {
            let uri = format!("/api/admin/agents/{omar}/deactivate");
            marco.call("POST", &uri, None).await
        };
        let let_go = async {
            assert!(testing::statements_wait_for_locks(&db, 2).await);
            holder.commit().await.unwrap();
        };
        tokio::join!(deactivating, let_go).0
    };
    let (moved, deactivated) = tokio::join!(moving, meanwhile);
    assert_eq!(moved.0, CONFLICT, "{}", moved.1);
    assert_eq!(deactivated, (OK, json!({"unassigned": 1})));
    let because = &history(&marco, first).await[0]["change"]["because"];
    assert_eq!(because, "agent_deactivated");
}
