//! What agents do with a message waiting in the inbox: open a ticket for it, attach it to an
//! existing ticket, or discard it.

use std::collections::HashSet;

use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result, rule};
use crate::tickets::{FollowedTicket, Opener, Opening, Priority};

/// The SQL expression for the customer an inbound message `m` is attributed to, for certain: its
/// sender's address belongs to a departed requester or to a requester of an offboarded customer,
/// or its domain to an offboarded customer, and nothing about the sender leads to another
/// customer. Null for every other sender, whom only agents with access to all customers see: the
/// customer of an unidentified sender is never guessed (ADR 0012). Read with the inbox, so that a
/// requester or a customer brought back takes their messages back to those agents. Its aliases
/// start with `sender_` so that they shadow none of the query it is put into; `sender_row` is a
/// single empty row for the left joins to start from, so that a sender nobody knows still gives
/// a row, with null. The domain is taken from the address in a query of its own, once for the message
/// rather than once for each domain it is compared with, which over a full inbox takes seconds.
/// Expands to a literal, to put into `concat!`.
macro_rules! attributed_customer {
    () => {
        "(SELECT CASE WHEN (sender_requester.departed_at IS NOT NULL
                            OR sender_requester_customer.offboarded_at IS NOT NULL
                            OR sender_domain_customer.offboarded_at IS NOT NULL)
                       AND (sender_requester.customer_id IS NULL
                            OR sender_domain_customer.id IS NULL
                            OR sender_requester.customer_id = sender_domain_customer.id)
                      THEN coalesce(sender_requester.customer_id, sender_domain_customer.id) END
          FROM (SELECT) sender_row
          LEFT JOIN requester_addresses sender_address ON sender_address.address = m.from_address
          LEFT JOIN requesters sender_requester
                 ON sender_requester.id = sender_address.requester_id
          LEFT JOIN customers sender_requester_customer
                 ON sender_requester_customer.id = sender_requester.customer_id
          LEFT JOIN customer_domains sender_domain
                 ON sender_domain.domain = (SELECT substring(m.from_address FROM '@([^@]+)$'))
          LEFT JOIN customers sender_domain_customer
                 ON sender_domain_customer.id = sender_domain.customer_id)"
    };
}
pub(crate) use attributed_customer;

/// The SQL condition that the message `m` waits in the inbox and is shown there to an agent whose
/// narrowing is `$1`: what the inbox lists, and what is counted as waiting there. Expands to a literal,
/// to put into `concat!`.
macro_rules! shown_in_the_inbox {
    () => {
        concat!(
            "m.direction = 'inbound' AND m.ticket_id IS NULL AND m.discarded_at IS NULL
             AND ($1::uuid[] IS NULL OR ",
            $crate::triage::attributed_customer!(),
            " = ANY($1))"
        )
    };
}
pub(crate) use shown_in_the_inbox;

/// The closed ticket an inbox message answers, which a ticket opened from the message follows.
#[derive(sqlx::FromRow)]
pub struct AnsweredClosed {
    /// The inbox message.
    pub message: Uuid,
    /// The closed ticket's id.
    id: Uuid,
    /// The closed ticket as an agent reads it.
    #[sqlx(flatten)]
    pub ticket: FollowedTicket,
}

/// The closed tickets that those of `messages` answer by their mail headers, as a routed reply
/// does, each as an agent with `access` reads it; nothing for a message answering a ticket that is
/// not closed, or none. The inbox shows them and a ticket opened from the message follows its own.
/// Judged now, closed being final: a ticket that was open when the message came and was closed
/// since counts too.
pub async fn answered_closed(
    db: impl PgExecutor<'_>,
    messages: &[Uuid],
    access: &CustomerAccess,
) -> sqlx::Result<Vec<AnsweredClosed>> {
    sqlx::query_as(concat!(
        "SELECT m.id AS message, t.id, t.number, ",
        crate::tickets::title_within_access!("t"),
        " AS title
         FROM messages m
         JOIN tickets t ON t.state = 'closed' AND t.id = ",
        crate::mail::answered_ticket!(
            "array_remove(ARRAY[m.in_reply_to], NULL) || m.\"references\""
        ),
        " WHERE m.id = ANY($1)"
    ))
    .bind(messages)
    .bind(access.narrowing())
    .fetch_all(db)
    .await
}

/// A message waiting in the inbox: sender's address and name, and subject.
struct Waiting {
    id: Uuid,
    arrived_at: OffsetDateTime,
    from: String,
    from_name: Option<String>,
    subject: String,
    /// The customer it is attributed to, if any.
    attributed: Option<Uuid>,
}

/// Fails as not found unless the message is shown to an agent with `access`: one with access to
/// all customers sees every message, a limited agent only those attributed to their customers.
fn require_shown(attributed: Option<Uuid>, access: &CustomerAccess) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    match attributed {
        Some(customer) => access.require_customer(customer, "message"),
        None => Err(Error::NotFound("message")),
    }
}

/// Fails as not found unless the inbound message exists and is shown to an agent with `access`,
/// whether it still waits in the inbox or not. Reads nothing for access to all customers.
pub async fn require_within(db: &PgPool, message: Uuid, access: &CustomerAccess) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    let attributed: Option<Option<Uuid>> = sqlx::query_scalar(concat!(
        "SELECT ",
        attributed_customer!(),
        " FROM messages m WHERE m.id = $1 AND m.direction = 'inbound'"
    ))
    .bind(message)
    .fetch_optional(db)
    .await?;
    require_shown(attributed.ok_or(Error::NotFound("message"))?, access)
}

/// An inbound message as locked: when it arrived, sender's address and name, subject, whether it still
/// waits in the inbox, and the customer it is attributed to.
type LockedMessage = (
    OffsetDateTime,
    String,
    Option<String>,
    String,
    bool,
    Option<Uuid>,
);

/// Locks the message for an agent with `access`: one not shown to them is not found, before
/// whether it still waits, which it must.
///
/// Only the message is locked, not the address, requester or customers its attribution reads: a
/// requester or a customer brought back, or an address passing to another requester, can commit
/// before this transaction does, and the agent then sorts a message that was attributed to their
/// customer when they acted. That reaches nothing of another customer: the message itself was
/// theirs to see, and what the sorting reaches beyond it, the customer or the ticket and the
/// sender's requester, is checked against the access in this transaction. Locking those rows too
/// would put locks of requesters and customers before the message's in every sorting, for no
/// more confidentiality.
async fn lock_waiting(
    tx: &mut Transaction<'_, Postgres>,
    message: Uuid,
    access: &CustomerAccess,
) -> Result<Waiting> {
    let row: Option<LockedMessage> = sqlx::query_as(concat!(
        "SELECT m.created_at, m.from_address, m.from_name, m.subject,
                m.ticket_id IS NULL AND m.discarded_at IS NULL, ",
        attributed_customer!(),
        " FROM messages m WHERE m.id = $1 AND m.direction = 'inbound' FOR UPDATE OF m"
    ))
    .bind(message)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((arrived_at, from, from_name, subject, waiting, attributed)) = row else {
        return Err(Error::NotFound("message"));
    };
    require_shown(attributed, access)?;
    if !waiting {
        return rule("the message is no longer in the inbox");
    }
    Ok(Waiting {
        id: message,
        arrived_at,
        from,
        from_name: from_name.filter(|n| !n.trim().is_empty()),
        subject,
        attributed,
    })
}

/// What sorting a message does with it, naming the ticket it is on from then on.
enum Sorted {
    Opened(Uuid),
    Attached(Uuid),
    Discarded,
}

/// Takes a message locked by [`lock_waiting`] out of the inbox, sorted `at` that instant, or as it
/// arrived when the clock of the replica that received it runs ahead. Every way out of the inbox
/// goes through here, so that when and how is always kept; the database refuses one that does not.
///
/// Kept with it is what tells whether that was within the inbox time limit, and to whom the inbox showed
/// it: a limit that cannot be counted keeps no message from being sorted, which is then without one.
/// Whoever sorts it onto a ticket has taken that customer before the ticket.
async fn leave_inbox(
    tx: &mut Transaction<'_, Postgres>,
    message: &Waiting,
    sorted: Sorted,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    let (how, ticket) = match sorted {
        Sorted::Opened(ticket) => ("opened", Some(ticket)),
        Sorted::Attached(ticket) => ("attached", Some(ticket)),
        Sorted::Discarded => ("discarded", None),
    };
    let limit = crate::inbox_time_limit::counted(tx).await?;
    sqlx::query(
        "UPDATE messages
         SET ticket_id = $2, sorted_as = $3, sorted_at = greatest($4, created_at),
             discarded_at = CASE WHEN $3 = 'discarded' THEN greatest($4, created_at) END,
             to_be_sorted_by = $5, sorted_for_customer_id = $6
         WHERE id = $1",
    )
    .bind(message.id)
    .bind(ticket)
    .bind(how)
    .bind(at)
    .bind(limit.and_then(|limit| limit.due_at(message.arrived_at)))
    .bind(message.attributed)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Of `senders`, those of messages waiting in the inbox, the ones from whose messages only an
/// agent with access to all customers can open a ticket: they belong to nobody, and [`open_ticket`]
/// would refuse an agent with `access` to register them with any customer they can choose. Any
/// other refusal gives its own reason: the requester departed from the customer chosen, the address
/// belongs to a requester of another customer, or the customer is offboarded. A message without a
/// readable sender, which registers no address, is never shown to a limited agent.
pub async fn senders_needing_all_customers(
    db: &PgPool,
    senders: Vec<String>,
    access: &CustomerAccess,
) -> Result<HashSet<String>> {
    // The rule refuses them nothing: reading for it is spared.
    if access.is_all() {
        return Ok(HashSet::new());
    }
    let customers: Vec<Uuid> = crate::customers::getting_tickets(db, access)
        .await?
        .into_iter()
        .map(|customer| customer.id)
        .collect();
    crate::requesters::outside_domains(db, &senders, &customers, access).await
}

/// Opens a ticket of `customer` for the message, as an agent with `access`, which holds both the
/// message and the customer, or neither is found. The sender becomes the ticket's requester,
/// registered with that customer if new, by the rule of `requesters::source_of`; a message without a readable sender gets no requester.
/// A departed requester gets no ticket, but an address of one who departed from another customer
/// passes to a new requester of `customer`. A message answering a closed ticket by its mail
/// headers, as a routed reply does, opens a ticket that follows that closed ticket, whatever
/// `customer` is. Returns the new ticket's number.
pub async fn open_ticket(
    db: &PgPool,
    clock: &Clock,
    message: Uuid,
    customer: Uuid,
    access: &CustomerAccess,
) -> Result<i64> {
    let mut tx = db.begin().await?;
    let waiting = lock_waiting(&mut tx, message, access).await?;
    let Waiting {
        from,
        from_name,
        subject,
        ..
    } = &waiting;
    access.require_customer(customer, "customer")?;

    let attributed = waiting.attributed;
    crate::customers::share_for_ticket_from_message(&mut tx, customer, attributed).await?;

    let requester = if from.contains('@') {
        // A known requester learns their name from the message when it was not known yet.
        Some(
            crate::requesters::find_or_create(
                &mut tx,
                customer,
                from,
                from_name.as_deref(),
                access,
            )
            .await?,
        )
    } else {
        None
    };

    // It may be of another customer than `customer`, even one outside the agent's access, who then
    // sees its number only.
    let follows = answered_closed(&mut *tx, &[message], access)
        .await?
        .pop()
        .map(|closed| closed.id);

    let ticket = Uuid::new_v4();
    let title = if subject.trim().is_empty() {
        "(no subject)"
    } else {
        subject.trim()
    };
    let at = clock.now();
    let number = crate::tickets::insert_opened(
        &mut tx,
        Opening {
            id: ticket,
            opener: Opener::Mail,
            customer,
            requester,
            title,
            priority: Priority::Normal,
            topic: None,
            follows,
            at,
        },
    )
    .await?;
    leave_inbox(&mut tx, &waiting, Sorted::Opened(ticket), at).await?;
    crate::tickets::emit_opened(&mut tx, number).await?;
    tx.commit().await?;
    Ok(number)
}

/// Attaches the message to an existing, not closed ticket, which reopens if it was waiting or
/// resolved, as a reply from the requester would: a change of state by `agent`, who attached it.
/// Their `access` holds both the message and the ticket's customer, or neither is found.
pub async fn attach(
    db: &PgPool,
    clock: &Clock,
    message: Uuid,
    number: i64,
    agent: Uuid,
    access: &CustomerAccess,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let waiting = lock_waiting(&mut tx, message, access).await?;
    // The message sorted refers to the customer it was attributed to, taken before the agent and the
    // ticket (`advisory_locks`, "The order of locks").
    if let Some(attributed) = waiting.attributed {
        crate::customers::lock_to_refer_to(&mut tx, &[attributed]).await?;
    }
    // Their access as it is now, which a change of it under way is waited for.
    let access = crate::agents::lock_signed_in(&mut tx, agent).await?;
    require_shown(waiting.attributed, &access)?;
    let ticket: Option<(Uuid, String, Uuid)> =
        sqlx::query_as("SELECT id, state, customer_id FROM tickets WHERE number = $1 FOR UPDATE")
            .bind(number)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((ticket, state, customer)) = ticket else {
        return Err(Error::NotFound("ticket"));
    };
    access.require_customer(customer, "ticket")?;
    if state == "closed" {
        return rule("the ticket is closed; open a new ticket instead");
    }
    leave_inbox(&mut tx, &waiting, Sorted::Attached(ticket), clock.now()).await?;
    let at = crate::ticket_history::instant_on(&mut tx, ticket, clock).await?;
    crate::tickets::reopen(&mut tx, ticket, message, Some(agent), at).await?;
    tx.commit().await?;
    Ok(())
}

/// Discards the message, as an agent with `access`, which holds it or it is not found.
pub async fn discard(
    db: &PgPool,
    clock: &Clock,
    message: Uuid,
    access: &CustomerAccess,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let waiting = lock_waiting(&mut tx, message, access).await?;
    leave_inbox(&mut tx, &waiting, Sorted::Discarded, clock.now()).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::testing::{self, state};

    #[sqlx::test]
    async fn opening_a_ticket_registers_the_sender_with_the_customer(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let m = testing::inbox_message(&db, "new.person@mail.test").await;
        let n = open_ticket(&db, &Clock::system(), m, c, &CustomerAccess::All)
            .await
            .unwrap();
        let (customer, email): (Uuid, String) = sqlx::query_as(
            "SELECT t.customer_id, a.address FROM tickets t
             JOIN requester_addresses a ON a.requester_id = t.requester_id
             WHERE t.number = $1",
        )
        .bind(n)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!((customer, email.as_str()), (c, "new.person@mail.test"));
        // The message has left the inbox.
        assert!(matches!(
            discard(&db, &Clock::system(), m, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn the_sender_s_name_is_kept(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let m = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO messages (id, direction, from_address, from_name, subject, body_text)
             VALUES ($1, 'inbound', 'lena.moro@mail.test', 'Lena Moro', 'VPN', '...')",
        )
        .bind(m)
        .execute(&db)
        .await
        .unwrap();
        let n = open_ticket(&db, &Clock::system(), m, c, &CustomerAccess::All)
            .await
            .unwrap();
        let ticket = crate::tickets::detail_without_remote_sessions(&db, n)
            .await
            .unwrap();
        assert_eq!(ticket.requester.unwrap().name.as_deref(), Some("Lena Moro"));
    }

    #[sqlx::test]
    async fn a_requester_of_another_customer_is_refused(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let m = testing::inbox_message(&db, "ada@brightfield.test").await;
        assert!(matches!(
            open_ticket(&db, &Clock::system(), m, harbor, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
        assert!(
            open_ticket(&db, &Clock::system(), m, brightfield, &CustomerAccess::All)
                .await
                .is_ok()
        );
    }

    /// No ticket is opened for a departed requester; for another customer, the address passes to a
    /// new requester of that customer.
    #[sqlx::test]
    async fn a_departed_requester_gets_no_ticket(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        crate::requesters::depart(&db, ada).await.unwrap();
        let m = testing::inbox_message(&db, "ada@brightfield.test").await;

        let Err(Error::Rule(why)) =
            open_ticket(&db, &Clock::system(), m, brightfield, &CustomerAccess::All).await
        else {
            panic!("a ticket opened for a departed requester");
        };
        assert!(why.contains("departed"), "{why}");

        let n = open_ticket(&db, &Clock::system(), m, harbor, &CustomerAccess::All)
            .await
            .unwrap();
        let requester = crate::tickets::detail_without_remote_sessions(&db, n)
            .await
            .unwrap()
            .requester
            .unwrap();
        assert_ne!(requester.id, ada);
        assert_eq!(requester.addresses, ["ada@brightfield.test"]);
        assert!(!requester.departed);
    }

    #[sqlx::test]
    async fn an_unreadable_sender_gets_a_ticket_without_requester(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let m = testing::inbox_message(&db, "(unreadable)").await;
        let n = open_ticket(&db, &Clock::system(), m, c, &CustomerAccess::All)
            .await
            .unwrap();
        let requester: Option<Uuid> =
            sqlx::query_scalar("SELECT requester_id FROM tickets WHERE number = $1")
                .bind(n)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(requester.is_none());
    }

    #[sqlx::test]
    async fn offboarded_customers_get_no_new_tickets(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(c)
            .execute(&db)
            .await
            .unwrap();
        let m = testing::inbox_message(&db, "ada@brightfield.test").await;
        assert!(matches!(
            open_ticket(&db, &Clock::system(), m, c, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn attaching_reopens_a_resolved_ticket_but_not_a_closed_one(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let marco = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "first@brightfield.test").await;
        testing::set_state(&db, n, crate::tickets::TicketState::Resolved)
            .await
            .unwrap();
        let m = testing::inbox_message(&db, "ada@brightfield.test").await;
        attach(&db, &Clock::system(), m, n, marco, &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(state(&db, n).await, "open");

        testing::set_state(&db, n, crate::tickets::TicketState::Closed)
            .await
            .unwrap();
        let m2 = testing::inbox_message(&db, "ada@brightfield.test").await;
        assert!(matches!(
            attach(&db, &Clock::system(), m2, n, marco, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            attach(&db, &Clock::system(), m2, 9999, marco, &CustomerAccess::All).await,
            Err(Error::NotFound(_))
        ));
    }

    /// Attaching a message reopens a resolved ticket as a change of state by the agent who
    /// attached it; attaching one to an open ticket changes no state and records nothing.
    #[sqlx::test]
    async fn the_agent_attaching_a_message_reopens_the_ticket(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let marco = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "first@brightfield.test").await;
        let first = testing::inbox_message(&db, "ada@brightfield.test").await;
        attach(&db, &Clock::system(), first, n, marco, &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(
            testing::state_changes(&db).await,
            Vec::<serde_json::Value>::new()
        );

        testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query("UPDATE tickets SET state = 'resolved' WHERE number = $1")
            .bind(n)
            .execute(&db)
            .await
            .unwrap();
        let second = testing::inbox_message(&db, "ada@brightfield.test").await;
        attach(
            &db,
            &Clock::system(),
            second,
            n,
            marco,
            &CustomerAccess::All,
        )
        .await
        .unwrap();
        assert_eq!(
            testing::state_changes(&db).await,
            [
                serde_json::json!({"ticket_number": n, "old_state": "resolved",
                "new_state": "open",
                "changed_by": {"kind": "agent", "agent": {"id": marco, "name": "marco"}}})
            ]
        );
    }

    #[sqlx::test]
    async fn a_discarded_message_leaves_the_inbox(db: PgPool) {
        let m = testing::inbox_message(&db, "someone@elsewhere.test").await;
        discard(&db, &Clock::system(), m, &CustomerAccess::All)
            .await
            .unwrap();
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM messages WHERE ticket_id IS NULL AND discarded_at IS NULL",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(waiting, 0);
    }
}
