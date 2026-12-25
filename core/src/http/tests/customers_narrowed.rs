//! Customers within the customer access (ADR 0012): a limited agent finds only their customers in
//! the lists of customers, with counts made of them only, and any other customer is not found.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::Client;
use crate::customer_access::CustomerAccess;
use crate::testing;
use crate::tickets::TicketState;

/// Two customers with different counts, so that a count mixing them shows: Brightfield with one
/// requester, one active ticket and one closed, and Oakmont with two requesters and three active
/// tickets. The help desk's own organization is there too, a customer like any other.
struct Customers {
    brightfield: Uuid,
    oakmont: Uuid,
    help_desk: Uuid,
}

async fn customers(db: &PgPool) -> Customers {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let help_desk = testing::help_desk(db).await;
    crate::customers::add_domain(db, brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    crate::customers::add_domain(db, oakmont, "oakmont.test", &CustomerAccess::All)
        .await
        .unwrap();

    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    testing::ticket(db, brightfield, Some(ada), "<b1@brightfield.test>").await;
    let closed = testing::ticket(db, brightfield, Some(ada), "<b2@brightfield.test>").await;
    testing::set_state(db, closed, TicketState::Closed)
        .await
        .unwrap();

    let ivo = testing::requester(db, oakmont, "ivo@oakmont.test").await;
    let lia = testing::requester(db, oakmont, "lia@oakmont.test").await;
    for (requester, message_id) in [
        (ivo, "<o1@oakmont.test>"),
        (ivo, "<o2@oakmont.test>"),
        (lia, "<o3@oakmont.test>"),
    ] {
        testing::ticket(db, oakmont, Some(requester), message_id).await;
    }
    Customers {
        brightfield,
        oakmont,
        help_desk,
    }
}

/// Signed in with the default role and the customer access `access`.
async fn agent_with(db: &PgPool, email: &str, access: CustomerAccess) -> Client {
    let role: Uuid = sqlx::query_scalar("SELECT id FROM roles WHERE is_default")
        .fetch_one(db)
        .await
        .unwrap();
    Client::with_access(db, email, role, &access).await
}

/// Agents with access to all customers: an Administrator, who always has it, and an agent with
/// the default role who was given it.
async fn all_customers(db: &PgPool) -> [Client; 2] {
    [
        Client::new(db).await,
        agent_with(db, "bo@northgate.test", CustomerAccess::All).await,
    ]
}

/// The SLA of a customer nobody chose one for, while no SLA exists.
fn no_sla_yet() -> Value {
    json!({"choice": "default", "id": null, "name": null, "retired": false})
}

fn brightfield_summary(c: &Customers) -> Value {
    json!({"id": c.brightfield, "name": "Brightfield", "is_help_desk": false,
           "offboarded_at": null, "domains": ["brightfield.test"],
           "requesters": 1, "active_tickets": 1, "sla": no_sla_yet()})
}

#[sqlx::test]
async fn the_list_of_all_customers_holds_only_those_within_the_access(db: PgPool) {
    let c = customers(&db).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    assert_eq!(
        lena.get("/api/customers/all").await,
        json!([brightfield_summary(&c)])
    );

    for everyone in all_customers(&db).await {
        assert_eq!(
            everyone.get("/api/customers/all").await,
            json!([
                brightfield_summary(&c),
                {"id": c.help_desk, "name": "Northgate", "is_help_desk": true,
                 "offboarded_at": null, "domains": [], "requesters": 0, "active_tickets": 0,
                 "sla": no_sla_yet()},
                {"id": c.oakmont, "name": "Oakmont", "is_help_desk": false,
                 "offboarded_at": null, "domains": ["oakmont.test"],
                 "requesters": 2, "active_tickets": 3, "sla": no_sla_yet()},
            ])
        );
    }
}

/// The customers that can get new tickets, as the pickers of the UI offer them: those within the
/// access that are not offboarded.
#[sqlx::test]
async fn the_list_of_active_customers_holds_only_those_within_the_access(db: PgPool) {
    let c = customers(&db).await;
    let fernhill = testing::customer(&db, "Fernhill").await;
    crate::customers::offboard(&db, fernhill).await.unwrap();
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        CustomerAccess::Only(vec![c.brightfield, fernhill]),
    )
    .await;
    assert_eq!(
        lena.get("/api/customers").await,
        json!([{"id": c.brightfield, "name": "Brightfield", "is_help_desk": false}])
    );
    let all = lena.get("/api/customers/all").await;
    let names: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Brightfield", "Fernhill"], "offboarded last");

    for everyone in all_customers(&db).await {
        assert_eq!(
            everyone.get("/api/customers").await,
            json!([
                {"id": c.brightfield, "name": "Brightfield", "is_help_desk": false},
                {"id": c.help_desk, "name": "Northgate", "is_help_desk": true},
                {"id": c.oakmont, "name": "Oakmont", "is_help_desk": false},
            ])
        );
    }
}

/// A customer outside the access answers as one that does not exist: same status, same body.
#[sqlx::test]
async fn a_customer_outside_the_access_is_not_found(db: PgPool) {
    let c = customers(&db).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    let nobody = lena
        .call("GET", &format!("/api/customers/{}", Uuid::new_v4()), None)
        .await;
    assert_eq!(
        nobody,
        (
            StatusCode::NOT_FOUND,
            json!({"error": "Customer not found."})
        )
    );
    for hidden in [c.oakmont, c.help_desk] {
        let answer = lena
            .call("GET", &format!("/api/customers/{hidden}"), None)
            .await;
        assert_eq!(answer, nobody);
    }
    let brightfield = lena.get(&format!("/api/customers/{}", c.brightfield)).await;
    assert_eq!(brightfield["name"], "Brightfield");
    assert_eq!(brightfield["active_tickets"], 1);
    assert_eq!(
        brightfield["requester_list"][0]["addresses"],
        json!(["ada@brightfield.test"])
    );

    for everyone in all_customers(&db).await {
        let oakmont = everyone.get(&format!("/api/customers/{}", c.oakmont)).await;
        assert_eq!(oakmont["requesters"], 2);
        assert_eq!(oakmont["active_tickets"], 3);
        let brightfield = everyone
            .get(&format!("/api/customers/{}", c.brightfield))
            .await;
        assert_eq!(brightfield["active_tickets"], 1);
        assert_eq!(
            everyone
                .call("GET", &format!("/api/customers/{}", Uuid::new_v4()), None)
                .await,
            nobody
        );
    }
}

/// An agent given no customers finds none: empty lists, not an error.
#[sqlx::test]
async fn an_agent_with_no_customers_finds_none(db: PgPool) {
    let c = customers(&db).await;
    let nina = agent_with(&db, "nina@northgate.test", CustomerAccess::Only(vec![])).await;
    assert_eq!(nina.get("/api/customers").await, json!([]));
    assert_eq!(nina.get("/api/customers/all").await, json!([]));
    let (status, _) = nina
        .call("GET", &format!("/api/customers/{}", c.brightfield), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
