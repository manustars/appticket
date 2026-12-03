//! Customer access: the customers an agent may see and act on, apart from their role (ADR 0012).
//! For an agent, a customer outside their access does not exist.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::catalog::CustomerRef;
use crate::error::{Error, Result};

/// The SQL condition that the agent `a` has access to the customer of the ticket `t`, for a query
/// that names both: the agent has access to all customers, or their list holds it. Expands to a
/// literal, to put into `concat!`.
macro_rules! agent_has_ticket_customer {
    () => {
        "(a.all_customers
          OR EXISTS (SELECT 1 FROM agent_customers ac
                     WHERE ac.agent_id = a.id AND ac.customer_id = t.customer_id))"
    };
}
pub(crate) use agent_has_ticket_customer;

/// The customers an agent may see and act on, read with the session on every request beside what
/// their role allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomerAccess {
    All,
    /// Only these customers; none when empty.
    Only(Vec<Uuid>),
}

impl CustomerAccess {
    /// As stored: the flag for all customers and the list, which is empty when the flag is set.
    pub fn from_stored(all_customers: bool, customers: Vec<Uuid>) -> CustomerAccess {
        if all_customers {
            CustomerAccess::All
        } else {
            CustomerAccess::Only(customers)
        }
    }

    pub fn is_all(&self) -> bool {
        matches!(self, CustomerAccess::All)
    }

    /// Fails unless the access is to all customers, which what belongs to the whole installation
    /// needs whatever the role allows; `what` completes "only an agent with access to all
    /// customers can …".
    pub fn require_all(&self, what: &str) -> Result<()> {
        if self.is_all() {
            Ok(())
        } else {
            Err(Error::Forbidden(format!(
                "only an agent with access to all customers can {what}"
            )))
        }
    }

    /// Fails as `what` not found unless `customer` is within the access: a customer outside it
    /// does not exist for the agent, so the answer is the one for something that does not exist,
    /// and it names neither the customer nor that it was the reason.
    pub fn require_customer(&self, customer: Uuid, what: &'static str) -> Result<()> {
        if self.includes(customer) {
            Ok(())
        } else {
            Err(Error::NotFound(what))
        }
    }

    /// Whether `customer` is within the access.
    pub fn includes(&self, customer: Uuid) -> bool {
        match self {
            CustomerAccess::All => true,
            CustomerAccess::Only(customers) => customers.contains(&customer),
        }
    }

    /// How a refusal names `customer`, called `name`: by its name within the access, and as
    /// "another customer" outside it, since a refusal never names a customer the agent cannot see.
    pub fn name_in_refusal<'a>(&self, customer: Uuid, name: &'a str) -> &'a str {
        if self.includes(customer) {
            name
        } else {
            "another customer"
        }
    }

    /// The narrowing of a query to the access, to bind as `$n` with the condition
    /// `($n::uuid[] IS NULL OR <customer column> = ANY($n))`: `None`, bound as null, for all
    /// customers, so that nothing is narrowed; otherwise the customers, an empty list matching none.
    pub fn narrowing(&self) -> Option<&[Uuid]> {
        match self {
            CustomerAccess::All => None,
            CustomerAccess::Only(customers) => Some(customers),
        }
    }
}

/// A customer access as the API shows it: all customers, or the list with the customers' names.
// Deserialized too: the list of agents reads it from the database as JSON (`agents::list`).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CustomerAccessView {
    /// Every customer, those added later included.
    All,
    /// Only these customers, by name; none when empty.
    List { customers: Vec<CustomerRef> },
}

/// The access as the API shows it, with the customers' names.
pub async fn view(db: &PgPool, access: &CustomerAccess) -> Result<CustomerAccessView> {
    Ok(match access {
        CustomerAccess::All => CustomerAccessView::All,
        CustomerAccess::Only(customers) => CustomerAccessView::List {
            customers: sqlx::query_as(
                "SELECT id, name, is_help_desk FROM customers WHERE id = ANY($1)
                 ORDER BY lower(name), id",
            )
            .bind(customers)
            .fetch_all(db)
            .await?,
        },
    })
}

/// A customer access to give an agent.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CustomerAccessChange {
    /// Every customer, those added later included.
    All,
    /// Only these customers; none when empty.
    List { customer_ids: Vec<Uuid> },
}

/// The customer access new agents get, an installation setting: all customers unless it says none.
/// An Administrator gets access to all customers whatever it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DefaultCustomerAccess {
    /// Every customer, those added later included.
    All,
    /// No customer, until they are given some.
    #[serde(rename = "none")]
    NoCustomer,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    /// The customers' names, by name, that a query narrowed to `access` reads.
    async fn narrowed(db: &PgPool, access: &CustomerAccess) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT name FROM customers WHERE ($1::uuid[] IS NULL OR id = ANY($1)) ORDER BY name",
        )
        .bind(access.narrowing())
        .fetch_all(db)
        .await
        .unwrap()
    }

    #[sqlx::test]
    async fn a_query_narrowed_to_an_access_reads_only_its_customers(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        testing::customer(&db, "Oakmont").await;
        assert_eq!(
            narrowed(&db, &CustomerAccess::All).await,
            ["Brightfield", "Oakmont"]
        );
        assert_eq!(
            narrowed(&db, &CustomerAccess::Only(vec![brightfield])).await,
            ["Brightfield"]
        );
        assert!(
            narrowed(&db, &CustomerAccess::Only(vec![]))
                .await
                .is_empty()
        );
    }

    #[sqlx::test]
    async fn a_customer_outside_the_access_is_not_found(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let oakmont = testing::customer(&db, "Oakmont").await;
        let limited = CustomerAccess::Only(vec![brightfield]);
        assert!(limited.require_customer(brightfield, "ticket").is_ok());
        let refused = limited.require_customer(oakmont, "ticket");
        assert!(
            matches!(refused, Err(Error::NotFound("ticket"))),
            "{refused:?}"
        );
        for customer in [brightfield, oakmont] {
            assert!(
                CustomerAccess::All
                    .require_customer(customer, "ticket")
                    .is_ok()
            );
        }
    }

    #[test]
    fn what_belongs_to_the_whole_installation_needs_access_to_all_customers() {
        assert!(CustomerAccess::All.require_all("manage agents").is_ok());
        match CustomerAccess::Only(vec![]).require_all("manage agents") {
            Err(Error::Forbidden(why)) => assert_eq!(
                why,
                "only an agent with access to all customers can manage agents"
            ),
            other => panic!("not refused: {other:?}"),
        }
    }

    /// A list given while the agent is being given access to all customers waits for it and is
    /// refused, so that no agent is left with both.
    #[sqlx::test]
    async fn a_list_and_access_to_all_customers_at_the_same_time_never_both_stay(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let bo: Uuid = sqlx::query_scalar(
            "INSERT INTO agents (id, email, name, password_hash, role_id, all_customers)
             VALUES (gen_random_uuid(), 'bo@northgate.test', 'Bo', 'x',
                     (SELECT id FROM roles WHERE is_default), false)
             RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        let mut widening = db.begin().await.unwrap();
        sqlx::query("UPDATE agents SET all_customers = true WHERE id = $1")
            .bind(bo)
            .execute(&mut *widening)
            .await
            .unwrap();
        let listing = tokio::spawn({
            let db = db.clone();
            async move {
                sqlx::query("INSERT INTO agent_customers (agent_id, customer_id) VALUES ($1, $2)")
                    .bind(bo)
                    .bind(brightfield)
                    .execute(&db)
                    .await
            }
        });
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        widening.commit().await.unwrap();
        assert!(
            listing.await.unwrap().is_err(),
            "refused once the agent has all customers"
        );
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_customers")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    /// Agents who are there when the installation upgrades keep access to all customers, the
    /// Administrator as everyone else.
    #[sqlx::test(migrations = false)]
    async fn agents_there_before_keep_access_to_all_customers(db: PgPool) {
        let migrator = sqlx::migrate!();
        let this = migrator
            .iter()
            .find(|m| &*m.description == "customer access")
            .unwrap()
            .version;
        migrator.run_to(this - 1, &db).await.unwrap();
        for (email, administrator) in [("ada@northgate.test", true), ("bo@northgate.test", false)] {
            // Written directly: the code of today writes columns this schema does not have yet.
            sqlx::query(
                "INSERT INTO agents (id, email, name, password_hash, role_id)
                 VALUES (gen_random_uuid(), $1, $1, 'x',
                         (SELECT id FROM roles WHERE is_administrator = $2))",
            )
            .bind(email)
            .bind(administrator)
            .execute(&db)
            .await
            .unwrap();
        }

        migrator.run(&db).await.unwrap();
        let agents = crate::agents::list(&db).await.unwrap();
        assert_eq!(agents.len(), 2);
        for agent in agents {
            assert!(
                matches!(agent.customer_access, CustomerAccessView::All),
                "{agent:?}"
            );
        }
    }
}
