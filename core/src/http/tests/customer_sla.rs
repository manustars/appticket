//! A customer's SLA and its own standard values (ADR 0019, docs/domain-rules.md "SLAs"): the
//! default, an SLA by name or none, chosen by who manages customers within their customer access.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{answer, code, conflict, make, office_hours};
use super::{Client, agent_with, crossed};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const HOLD_SLA: &str = "SELECT 1 FROM slas WHERE id = $1 FOR UPDATE";

fn default() -> Value {
    json!({"choice": "default"})
}

fn named(id: &str) -> Value {
    json!({"choice": "named", "sla_id": id})
}

fn none() -> Value {
    json!({"choice": "none"})
}

fn values(to_respect: Option<i32>, at_risk: Option<i32>) -> Value {
    json!({"deadlines_to_respect_percent": to_respect, "at_risk_below_percent": at_risk})
}

/// Gives the customer an SLA; the answer.
async fn choose(api: &Client, customer: Uuid, choice: Value) -> (StatusCode, String) {
    let uri = format!("/api/customers/{customer}/sla");
    answer(api, "PUT", &uri, Some(choice)).await
}

/// Gives the customer its own standard values; the answer.
async fn set_values(api: &Client, customer: Uuid, values: Value) -> (StatusCode, String) {
    let uri = format!("/api/customers/{customer}/sla-values");
    answer(api, "PUT", &uri, Some(values)).await
}

fn done() -> (StatusCode, String) {
    (StatusCode::NO_CONTENT, String::new())
}

/// The customer's SLA in a few words, `choice: name`, with `(retired)` for one that is; its page
/// and the list of customers say the same.
async fn sla(api: &Client, customer: Uuid) -> String {
    let page = api.get(&format!("/api/customers/{customer}")).await["sla"].clone();
    let list = api.get("/api/customers/all").await;
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == customer.to_string())
        .unwrap_or_else(|| panic!("{customer} is not listed: {list}"));
    assert_eq!(row["sla"], page);
    assert_eq!(page["id"].is_string(), page["name"].is_string(), "{page}");
    let retired = if page["retired"] == true {
        " (retired)"
    } else {
        ""
    };
    let choice = page["choice"].as_str().unwrap();
    match page["name"].as_str() {
        Some(name) => format!("{choice}: {name}{retired}"),
        None => format!("{choice}{retired}"),
    }
}

/// The customer's own values, as its page gives them.
async fn own_values(api: &Client, customer: Uuid) -> Value {
    let page = api.get(&format!("/api/customers/{customer}")).await;
    json!({
        "deadlines_to_respect_percent": page["deadlines_to_respect_percent"],
        "at_risk_below_percent": page["at_risk_below_percent"],
    })
}

/// A customer added now starts on the default, which is no SLA until the first is made and then
/// whichever is the default at the time. Its SLA is then one by name, which stays when the default
/// changes hands, or none, and the default again.
#[sqlx::test]
async fn a_customer_has_the_default_an_sla_by_name_or_none(db: PgPool) {
    let admin = Client::new(&db).await;
    let body = json!({"name": "Brightfield", "domains": []});
    let (status, created) = admin.call("POST", "/api/customers/all", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let customer: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(sla(&admin, customer).await, "default");

    let standard = make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    assert_eq!(sla(&admin, customer).await, "default: Standard");
    admin
        .call("POST", &format!("/api/slas/{premium}/default"), None)
        .await;
    assert_eq!(sla(&admin, customer).await, "default: Premium");

    assert_eq!(choose(&admin, customer, named(&premium)).await, done());
    assert_eq!(sla(&admin, customer).await, "named: Premium");
    admin
        .call("POST", &format!("/api/slas/{standard}/default"), None)
        .await;
    assert_eq!(sla(&admin, customer).await, "named: Premium");

    assert_eq!(choose(&admin, customer, none()).await, done());
    assert_eq!(sla(&admin, customer).await, "none");
    assert_eq!(choose(&admin, customer, default()).await, done());
    assert_eq!(sla(&admin, customer).await, "default: Standard");
}

/// The customers there are at the upgrade, offboarded ones and the help desk's own organization
/// included, start on the default, without values of their own.
#[sqlx::test(migrations = false)]
async fn after_the_upgrade_every_customer_has_the_default(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "customer sla")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    sqlx::query(
        "INSERT INTO customers (id, name, is_help_desk, offboarded_at) VALUES
             (gen_random_uuid(), 'Northgate', true, NULL),
             (gen_random_uuid(), 'Brightfield', false, NULL),
             (gen_random_uuid(), 'Oakmont', false, now())",
    )
    .execute(&db)
    .await
    .unwrap();
    migrator.run(&db).await.unwrap();

    let admin = Client::new(&db).await;
    let list = admin.get("/api/customers/all").await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 3, "{list}");
    for row in rows {
        let id = row["id"].as_str().unwrap().parse().unwrap();
        assert_eq!(sla(&admin, id).await, "default");
        assert_eq!(own_values(&admin, id).await, values(None, None));
    }
    make(&admin, "Standard", office_hours()).await;
    for row in rows {
        let id = row["id"].as_str().unwrap().parse().unwrap();
        assert_eq!(sla(&admin, id).await, "default: Standard");
    }
}

/// A retired SLA cannot be chosen, not even by the customer that has it, and one that does not
/// exist is not found; the choice there was stays. A customer whose SLA by name is retired keeps
/// it, said to be retired, until another choice is made for it, also when its own values change
/// or another SLA takes the name.
#[sqlx::test]
async fn a_retired_sla_is_not_chosen_and_stays_on_the_customer_that_has_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    assert_eq!(choose(&admin, brightfield, named(&premium)).await, done());

    let (status, _) = admin
        .call("POST", &format!("/api/slas/{premium}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(sla(&admin, brightfield).await, "named: Premium (retired)");

    let no_retired = conflict("A retired SLA cannot be chosen for a customer.");
    for customer in [oakmont, brightfield] {
        assert_eq!(
            choose(&admin, customer, named(&premium)).await,
            no_retired,
            "{customer}"
        );
    }
    assert_eq!(
        choose(&admin, oakmont, named(&Uuid::new_v4().to_string()))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(sla(&admin, oakmont).await, "default: Standard");

    make(&admin, "Premium", office_hours()).await;
    let own = values(Some(95), None);
    assert_eq!(set_values(&admin, brightfield, own.clone()).await, done());
    assert_eq!(own_values(&admin, brightfield).await, own);
    assert_eq!(sla(&admin, brightfield).await, "named: Premium (retired)");

    assert_eq!(choose(&admin, brightfield, default()).await, done());
    assert_eq!(sla(&admin, brightfield).await, "default: Standard");
}

/// An SLA retired at the same moment it is chosen: chosen first, it is retired on the customer
/// that has it; retired first, it is not chosen.
#[sqlx::test]
async fn an_sla_retired_as_it_is_chosen_is_chosen_before_or_not_at_all(db: PgPool) {
    let admin = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    make(&admin, "Standard", office_hours()).await;
    for chosen_first in [true, false] {
        assert_eq!(choose(&admin, customer, none()).await, done());
        let id = make(&admin, "Premium", office_hours()).await;
        let choice = format!("/api/customers/{customer}/sla");
        let retire = format!("/api/slas/{id}/retire");
        let (chosen, retired) = crossed(
            &db,
            (HOLD_SLA, id.parse().unwrap()),
            chosen_first,
            admin.call("PUT", &choice, Some(named(&id))),
            admin.call("POST", &retire, None),
        )
        .await;
        assert_eq!(retired.0, StatusCode::NO_CONTENT, "{}", retired.1);
        if chosen_first {
            assert_eq!(chosen.0, StatusCode::NO_CONTENT, "{}", chosen.1);
            assert_eq!(sla(&admin, customer).await, "named: Premium (retired)");
        } else {
            assert_eq!(chosen.0, StatusCode::CONFLICT, "{}", chosen.1);
            assert_eq!(sla(&admin, customer).await, "none");
        }
    }
}

/// Each standard value is replaced on its own and given back to the standard; one equal to the
/// standard is still the customer's own, and none moves when the standard changes. The two go
/// from 1 and from 0 to 100, as the standard ones, and a body without one of them is no change.
#[sqlx::test]
async fn a_customer_has_values_of_its_own_or_the_standard_ones(db: PgPool) {
    let admin = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    assert_eq!(own_values(&admin, customer).await, values(None, None));

    for own in [
        values(Some(1), Some(0)),
        values(Some(100), Some(100)),
        values(None, Some(25)),
        values(Some(90), None),
    ] {
        assert_eq!(set_values(&admin, customer, own.clone()).await, done());
        assert_eq!(own_values(&admin, customer).await, own);
    }

    // 90 is the standard too: it is the customer's own all the same.
    let (status, _) = admin
        .call(
            "PUT",
            "/api/sla-settings",
            Some(json!({
                "country": "IT", "time_zone": "Europe/Rome",
                "deadlines_to_respect_percent": 80, "at_risk_below_percent": 30,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let kept = values(Some(90), None);
    assert_eq!(own_values(&admin, customer).await, kept);

    let share = conflict("The share of deadlines to respect goes from 1 to 100 percent.");
    let threshold = conflict("The threshold for at risk goes from 0 to 100 percent.");
    let (no_share, no_threshold) = ("share_to_respect_out_of_range", "at_risk_out_of_range");
    let uri = format!("/api/customers/{customer}/sla-values");
    for (wrong, answer, coded) in [
        (values(Some(0), None), &share, no_share),
        (values(Some(101), None), &share, no_share),
        (values(None, Some(-1)), &threshold, no_threshold),
        (values(None, Some(101)), &threshold, no_threshold),
    ] {
        assert_eq!(set_values(&admin, customer, wrong.clone()).await, *answer);
        assert_eq!(code(&admin, "PUT", &uri, Some(wrong)).await, coded);
    }
    let half = json!({"at_risk_below_percent": 10});
    assert_eq!(
        set_values(&admin, customer, half).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(own_values(&admin, customer).await, kept);

    assert_eq!(
        set_values(&admin, customer, values(None, None)).await,
        done()
    );
    assert_eq!(own_values(&admin, customer).await, values(None, None));
}

/// Choosing the SLA and replacing the values need the permission to manage customers, and not the
/// one to manage SLAs, and access to the customer: another customer is not found, as one that does
/// not exist, whatever the role allows. An agent who only reads sees both.
#[sqlx::test]
async fn a_customer_s_sla_is_for_who_manages_customers_within_their_access(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let only = CustomerAccess::Only(vec![brightfield]);
    let manager = [Permission::ManageCustomers];
    let lena = agent_with(&db, "lena@northgate.test", &manager, &only).await;
    let rita = agent_with(&db, "rita@northgate.test", &[], &only).await;
    let all_but = Permission::ALL
        .into_iter()
        .filter(|p| *p != Permission::ManageCustomers)
        .collect::<Vec<_>>();
    let noel = agent_with(&db, "noel@northgate.test", &all_but, &CustomerAccess::All).await;

    assert_eq!(choose(&lena, brightfield, named(&premium)).await, done());
    let own = values(Some(95), Some(40));
    assert_eq!(set_values(&lena, brightfield, own.clone()).await, done());

    for missing in [oakmont, Uuid::new_v4()] {
        let not_found = (StatusCode::NOT_FOUND, "Customer not found.".to_owned());
        for agent in [&lena, &rita] {
            assert_eq!(choose(agent, missing, none()).await, not_found);
            assert_eq!(set_values(agent, missing, own.clone()).await, not_found);
        }
    }
    for agent in [&rita, &noel] {
        assert_eq!(
            choose(agent, brightfield, none()).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            set_values(agent, brightfield, values(None, None)).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(sla(agent, brightfield).await, "named: Premium");
        assert_eq!(own_values(agent, brightfield).await, own);
    }
    assert_eq!(sla(&admin, oakmont).await, "default: Standard");
    assert_eq!(own_values(&admin, oakmont).await, values(None, None));
}

/// An offboarded customer keeps the SLA and the values it had, and neither changes until it is
/// brought back.
#[sqlx::test]
async fn an_offboarded_customer_s_sla_does_not_change(db: PgPool) {
    let admin = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    assert_eq!(choose(&admin, customer, named(&premium)).await, done());
    let own = values(Some(95), None);
    assert_eq!(set_values(&admin, customer, own.clone()).await, done());
    crate::customers::offboard(&db, customer).await.unwrap();

    let offboarded = conflict("The customer is offboarded.");
    assert_eq!(choose(&admin, customer, none()).await, offboarded);
    assert_eq!(
        set_values(&admin, customer, values(None, None)).await,
        offboarded
    );
    assert_eq!(sla(&admin, customer).await, "named: Premium");
    assert_eq!(own_values(&admin, customer).await, own);

    crate::customers::bring_back(&db, customer).await.unwrap();
    assert_eq!(choose(&admin, customer, none()).await, done());
}

/// An open ticket reads the same after its customer gets another SLA and values of its own, alone,
/// with its timeline, and in the ticket list.
#[sqlx::test]
async fn a_customer_s_sla_changes_no_open_ticket(db: PgPool) {
    let admin = Client::new(&db).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, customer, "ada@brightfield.test").await;
    let number = testing::ticket(&db, customer, Some(ada), "<one@brightfield.test>").await;
    make(&admin, "Standard", office_hours()).await;
    let premium = make(&admin, "Premium", office_hours()).await;
    let read = async || {
        [
            admin.get(&format!("/api/tickets/{number}")).await,
            admin.get("/api/tickets").await,
        ]
    };
    let before = read().await;

    assert_eq!(
        set_values(&admin, customer, values(Some(99), Some(50))).await,
        done()
    );
    for choice in [named(&premium), none(), default()] {
        assert_eq!(choose(&admin, customer, choice).await, done());
        assert_eq!(read().await, before);
    }
}
