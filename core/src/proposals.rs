//! Proposals: what an add-on such as the Assistant suggests on an inbox message or a ticket. A
//! proposal takes effect only when an agent accepts it (ADR 0006, docs/domain-rules.md).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result, rule};
use crate::tickets::{Priority, TicketState};

/// The languages of the agents' UI; a rationale should be written in each of them. Kept equal to
/// the catalogs in web/src/i18n/locales by a test.
pub const UI_LANGUAGES: &[&str] = &["en", "it"];

/// Why a proposal is made, one sentence per language: `{"en": "...", "it": "..."}`.
pub type Rationale = crate::sentences::PerLanguage;

/// Checks a rationale: language tags of 2 to 8 lowercase letters, each with a non-empty sentence of
/// at most 500 characters. Returns it trimmed.
pub fn clean_rationale(rationale: &Rationale) -> Result<Rationale> {
    crate::sentences::clean(rationale, 500, "rationale").map_err(Error::Rule)
}

/// What is proposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    /// What to do with an inbox message.
    Triage(Triage),
    /// The ticket's priority.
    Priority { priority: Priority },
    /// Assets of the ticket's customer the ticket is about.
    Assets { asset_ids: Vec<Uuid> },
    /// Services the ticket's customer uses that the ticket is about.
    Services { service_ids: Vec<Uuid> },
    /// A draft reply to the requester; accepting it puts it in the agent's composer.
    Reply { body: String },
    /// The topic of a ticket that has none: one of the list that is not retired, at any level.
    Topic { topic_id: Uuid },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Triage {
    OpenTicket { customer_id: Uuid },
    Attach { ticket_number: i64 },
    Discard,
}

/// What a proposal is about, as it is stored and said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[schema(as = ProposalKind)]
pub enum Kind {
    Triage,
    Priority,
    Topic,
    Assets,
    Services,
    Reply,
}

impl Kind {
    /// Every kind, in the order they are told: the message first, then what its ticket is.
    pub const ALL: [Kind; 6] = [
        Kind::Triage,
        Kind::Priority,
        Kind::Topic,
        Kind::Assets,
        Kind::Services,
        Kind::Reply,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Triage => "triage",
            Kind::Priority => "priority",
            Kind::Topic => "topic",
            Kind::Assets => "assets",
            Kind::Services => "services",
            Kind::Reply => "reply",
        }
    }
}

impl Content {
    fn kind(&self) -> Kind {
        match self {
            Content::Triage(_) => Kind::Triage,
            Content::Priority { .. } => Kind::Priority,
            Content::Assets { .. } => Kind::Assets,
            Content::Services { .. } => Kind::Services,
            Content::Reply { .. } => Kind::Reply,
            Content::Topic { .. } => Kind::Topic,
        }
    }
}

/// The content of a stored proposal, on the inbox message `message` or on a ticket, when this
/// version knows it: none when it is of another kind, has a content this version cannot read, or is
/// on another target. Only reading is tolerant: an add-on proposing such a content is refused.
fn known(content: sqlx::types::Json<serde_json::Value>, message: Option<Uuid>) -> Option<Content> {
    let content = serde_json::from_value(content.0).ok()?;
    (matches!(content, Content::Triage(_)) == message.is_some()).then_some(content)
}

/// Where a proposal applies.
#[derive(Debug, Clone, Copy)]
pub enum Target {
    Message(Uuid),
    Ticket(i64),
}

/// The query of the ticket `$1` a proposal is made on, with what the proposal is checked against.
macro_rules! target_ticket {
    () => {
        "SELECT id, customer_id, state, requester_id IS NOT NULL, topic_id IS NOT NULL
         FROM tickets WHERE number = $1"
    };
}

/// Records an add-on's proposal, replacing the open one of the same kind on the same target.
/// The proposal must make sense now: the message waits in the inbox, the ticket is not closed,
/// the customer, ticket and assets exist and fit, a proposed topic is not retired and goes to a
/// ticket that has none.
pub async fn submit(
    db: &PgPool,
    addon: &str,
    target: Target,
    content: &Content,
    rationale: &Rationale,
) -> Result<Uuid> {
    let rationale = clean_rationale(rationale)?;
    let mut tx = db.begin().await?;
    let addon_id: Uuid = sqlx::query_scalar("SELECT id FROM addons WHERE name = $1")
        .bind(addon)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound("add-on"))?;
    let (message_id, ticket_id) = match (target, content) {
        (Target::Message(message), Content::Triage(triage)) => {
            let waiting: Option<bool> = sqlx::query_scalar(
                "SELECT ticket_id IS NULL AND discarded_at IS NULL FROM messages
                 WHERE id = $1 AND direction = 'inbound'",
            )
            .bind(message)
            .fetch_optional(&mut *tx)
            .await?;
            match waiting {
                None => return Err(Error::NotFound("message")),
                Some(false) => return rule("the message is no longer in the inbox"),
                Some(true) => {}
            }
            match triage {
                Triage::OpenTicket { customer_id } => {
                    let active: Option<bool> = sqlx::query_scalar(
                        "SELECT offboarded_at IS NULL FROM customers WHERE id = $1",
                    )
                    .bind(customer_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    match active {
                        None => return Err(Error::NotFound("customer")),
                        Some(false) => return rule("the customer is offboarded"),
                        Some(true) => {}
                    }
                }
                Triage::Attach { ticket_number } => {
                    let state: Option<TicketState> =
                        sqlx::query_scalar("SELECT state FROM tickets WHERE number = $1")
                            .bind(ticket_number)
                            .fetch_optional(&mut *tx)
                            .await?;
                    match state {
                        None => return Err(Error::NotFound("ticket")),
                        Some(TicketState::Closed) => return rule("the ticket is closed"),
                        Some(_) => {}
                    }
                }
                Triage::Discard => {}
            }
            (Some(message), None)
        }
        (Target::Ticket(_), Content::Triage(_)) => {
            return rule("triage is proposed on an inbox message, not on a ticket");
        }
        (Target::Message(_), _) => {
            return rule("only triage is proposed on an inbox message");
        }
        (Target::Ticket(number), content) => {
            let row: Option<(Uuid, Uuid, TicketState, bool, bool)> =
                sqlx::query_as(match content {
                    // Locked, so that a topic given by hand meanwhile is seen here, or sees and
                    // closes the proposal: none stays open on a ticket that has a topic.
                    Content::Topic { .. } => concat!(target_ticket!(), " FOR NO KEY UPDATE"),
                    _ => target_ticket!(),
                })
                .bind(number)
                .fetch_optional(&mut *tx)
                .await?;
            let (ticket, customer, state, has_requester, has_topic) =
                row.ok_or(Error::NotFound("ticket"))?;
            if state == TicketState::Closed {
                return rule("the ticket is closed");
            }
            match content {
                Content::Assets { asset_ids } => {
                    if asset_ids.is_empty() {
                        return rule("an assets proposal names at least one asset");
                    }
                    let fitting: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM assets
                         WHERE id = ANY($1) AND customer_id = $2 AND retired_at IS NULL",
                    )
                    .bind(asset_ids)
                    .bind(customer)
                    .fetch_one(&mut *tx)
                    .await?;
                    if fitting as usize != asset_ids.len() {
                        return rule(
                            "every proposed asset must be an active asset of the ticket's customer",
                        );
                    }
                }
                Content::Services { service_ids } => {
                    if service_ids.is_empty() {
                        return rule("a services proposal names at least one service");
                    }
                    let fitting: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM services s
                         JOIN customer_services cs ON cs.service_id = s.id AND cs.customer_id = $2
                         WHERE s.id = ANY($1) AND s.retired_at IS NULL",
                    )
                    .bind(service_ids)
                    .bind(customer)
                    .fetch_one(&mut *tx)
                    .await?;
                    if fitting as usize != service_ids.len() {
                        return rule(
                            "every proposed service must be an active service the ticket's customer uses",
                        );
                    }
                }
                Content::Reply { body } => {
                    if body.trim().is_empty() {
                        return rule("a draft reply cannot be empty");
                    }
                    // Without a requester, a reply goes to the customer's key requesters.
                    // A proposal sends nothing, so the key requesters are read, not locked.
                    if !has_requester {
                        crate::key_requesters::someone_to_reply_to(
                            crate::key_requesters::of_customer(&mut *tx, customer).await?,
                        )?;
                    }
                }
                Content::Topic { topic_id } => {
                    if has_topic {
                        return crate::tickets::already_has_a_topic();
                    }
                    let retired: Option<bool> = sqlx::query_scalar(
                        "SELECT retired_at IS NOT NULL FROM topics WHERE id = $1",
                    )
                    .bind(topic_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    match retired {
                        None => return Err(Error::NotFound("topic")),
                        Some(true) => {
                            return crate::tickets::retired_topic(db, Some(*topic_id)).await;
                        }
                        Some(false) => {}
                    }
                }
                Content::Priority { .. } | Content::Triage(_) => {}
            }
            (None, Some(ticket))
        }
    };

    sqlx::query(
        "UPDATE proposals SET state = 'superseded', decided_at = now()
         WHERE state = 'open' AND kind = $1
           AND (message_id = $2 OR ticket_id = $3)",
    )
    .bind(content.kind())
    .bind(message_id)
    .bind(ticket_id)
    .execute(&mut *tx)
    .await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO proposals (id, addon_id, message_id, ticket_id, kind, content, rationale)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(addon_id)
    .bind(message_id)
    .bind(ticket_id)
    .bind(content.kind())
    .bind(sqlx::types::Json(content))
    .bind(sqlx::types::Json(&rationale))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// A proposal as agents see it, with the names it refers to.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProposalView {
    pub id: Uuid,
    /// The add-on that made it.
    pub addon: String,
    /// The display name that add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// What is proposed; null when this version does not know it, a proposal of another kind or
    /// with a content it cannot read: it can only be discarded.
    pub content: Option<Content>,
    /// Why it is proposed, by language; show the agent's language, else English.
    pub rationale: Rationale,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// For triage that opens a ticket: the customer's name.
    pub customer_name: Option<String>,
    /// For an assets proposal: the assets' names.
    pub assets: Vec<ProposedAsset>,
    /// For a services proposal: the services' names.
    pub services: Vec<ProposedService>,
    /// For a topic proposal: the topic, with its path in each language of the product and when it
    /// was retired, if it was since.
    pub topic: Option<crate::topics::TicketTopic>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ProposedService {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ProposedAsset {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    addon: String,
    addon_display_name: Option<String>,
    /// The inbox message it is on; none on a ticket.
    message_id: Option<Uuid>,
    content: sqlx::types::Json<serde_json::Value>,
    rationale: sqlx::types::Json<Rationale>,
    created_at: OffsetDateTime,
}

/// The query of the [`Row`]s of open proposals, with `$rest` after its `WHERE`.
macro_rules! select_open {
    ($rest:literal) => {
        concat!(
            "SELECT p.id, a.name AS addon, a.display_name AS addon_display_name, p.message_id,
                    p.content, p.rationale, p.created_at
             FROM proposals p JOIN addons a ON a.id = p.addon_id
             WHERE p.state = 'open' AND ",
            $rest
        )
    };
}

async fn views(db: &PgPool, rows: Vec<(Row, Option<Content>)>) -> Result<Vec<ProposalView>> {
    let mut out = Vec::with_capacity(rows.len());
    // The list of topics, read once and only for a topic proposal.
    let mut topics = None;
    for (row, content) in rows {
        let topic = match &content {
            Some(Content::Topic { topic_id }) => {
                if topics.is_none() {
                    topics = Some(crate::topics::by_id(db).await?);
                }
                topics
                    .as_ref()
                    .and_then(|topics| topics.get(topic_id).cloned())
            }
            _ => None,
        };
        let customer_name = match &content {
            Some(Content::Triage(Triage::OpenTicket { customer_id })) => {
                sqlx::query_scalar("SELECT name FROM customers WHERE id = $1")
                    .bind(customer_id)
                    .fetch_optional(db)
                    .await?
            }
            _ => None,
        };
        let assets = match &content {
            Some(Content::Assets { asset_ids }) => {
                sqlx::query_as(
                    "SELECT a.id, k.name AS kind, a.name FROM assets a
                     JOIN asset_kinds k ON k.id = a.kind_id
                     WHERE a.id = ANY($1) ORDER BY a.name",
                )
                .bind(asset_ids)
                .fetch_all(db)
                .await?
            }
            _ => Vec::new(),
        };
        let services = match &content {
            Some(Content::Services { service_ids }) => {
                sqlx::query_as("SELECT id, name FROM services WHERE id = ANY($1) ORDER BY name")
                    .bind(service_ids)
                    .fetch_all(db)
                    .await?
            }
            _ => Vec::new(),
        };
        out.push(ProposalView {
            id: row.id,
            addon: row.addon,
            addon_display_name: row.addon_display_name,
            content,
            rationale: row.rationale.0,
            created_at: row.created_at,
            customer_name,
            assets,
            services,
            topic,
        });
    }
    Ok(out)
}

/// Whether a proposal of `content` names nothing outside `access`, so that it does not reveal
/// another customer (ADR 0012); it is on a ticket or a message shown to the agent. Triage opens a
/// ticket for a customer, attaches the message to a ticket of one, or discards the message, which
/// names none. An assets proposal names assets of the ticket's customer when it is made, but one
/// made before the ticket moved to another customer names assets of the customer it came from.
/// What a proposal not known here names cannot be told, and its rationale may tell it: only access
/// to all customers holds it. [`proposal_names_only_within`] says the same in SQL.
async fn names_only_within(
    db: &PgPool,
    content: Option<&Content>,
    access: &CustomerAccess,
) -> Result<bool> {
    if access.is_all() {
        return Ok(true);
    }
    Ok(match content {
        None => false,
        Some(Content::Triage(Triage::OpenTicket { customer_id })) => access.includes(*customer_id),
        Some(Content::Triage(Triage::Attach { ticket_number })) => {
            let customer: Option<Uuid> =
                sqlx::query_scalar("SELECT customer_id FROM tickets WHERE number = $1")
                    .bind(ticket_number)
                    .fetch_optional(db)
                    .await?;
            customer.is_some_and(|customer| access.includes(customer))
        }
        Some(Content::Assets { asset_ids }) => {
            sqlx::query_scalar(
                "SELECT NOT EXISTS (SELECT 1 FROM unnest($1::uuid[]) AS proposed(asset_id)
                                    LEFT JOIN assets a ON a.id = proposed.asset_id
                                    WHERE a.customer_id IS NULL OR NOT a.customer_id = ANY($2))",
            )
            .bind(asset_ids)
            .bind(access.narrowing())
            .fetch_one(db)
            .await?
        }
        Some(
            Content::Triage(Triage::Discard)
            | Content::Priority { .. }
            | Content::Services { .. }
            | Content::Reply { .. }
            | Content::Topic { .. },
        ) => true,
    })
}

/// The regular expression of an id as jsonb writes it, with its quotes.
macro_rules! id_in_json {
    () => {
        "\"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\""
    };
}

/// The SQL condition that `$list`, a jsonb value, is a list of ids and of nothing else.
macro_rules! is_list_of_ids {
    ($list:literal) => {
        concat!(
            "(",
            $list,
            ")::text ~* '^\\[(",
            $crate::proposals::id_in_json!(),
            "(, ",
            $crate::proposals::id_in_json!(),
            ")*)?\\]$'"
        )
    };
}

/// The SQL condition that the proposal `p` names nothing outside the customers of `$access`, for
/// counting many at once: what [`names_only_within`] says of one. It holds for no content this
/// version cannot read, nor for a kind it does not name: a new kind is added here too. The first
/// asset answers for all: a proposal names assets of the one customer its ticket had, and an asset
/// never changes customer. What a content names is compared as jsonb writes it, type and all, before
/// it is cast, so that one that cannot be read never fails the query. The tickets and the assets are
/// asked for so that the database can look each up by its key where those in the access are too many
/// to keep at hand. Expands to a literal, to put into `concat!`.
macro_rules! proposal_names_only_within {
    ($access:literal) => {
        concat!(
            "(p.content ->> 'kind' = p.kind AND CASE p.kind
             WHEN 'triage' THEN CASE p.content ->> 'action'
                 WHEN 'discard' THEN true
                 WHEN 'open_ticket' THEN p.content ->> 'customer_id' = ANY (",
            $access,
            "::text[])
                 WHEN 'attach' THEN CASE
                     WHEN (p.content -> 'ticket_number')::text ~ '^[0-9]{1,18}$' THEN EXISTS (
                         SELECT 1 FROM tickets named
                         WHERE named.number = (p.content ->> 'ticket_number')::bigint
                           AND named.customer_id = ANY (",
            $access,
            ")) END
                 END
             WHEN 'assets' THEN CASE
                 WHEN ",
            $crate::proposals::is_list_of_ids!("p.content -> 'asset_ids'"),
            " THEN EXISTS (
                     SELECT 1 FROM assets named
                     WHERE named.id = (p.content -> 'asset_ids' ->> 0)::uuid
                       AND named.customer_id = ANY (",
            $access,
            ")) END
             WHEN 'services' THEN ",
            $crate::proposals::is_list_of_ids!("p.content -> 'service_ids'"),
            "
             WHEN 'priority' THEN p.content ->> 'priority' IN ('low', 'normal', 'high', 'urgent')
             WHEN 'topic' THEN (p.content -> 'topic_id')::text ~* '^",
            $crate::proposals::id_in_json!(),
            "$'
             WHEN 'reply' THEN jsonb_typeof(p.content -> 'body') = 'string'
             ELSE false END)"
        )
    };
}
pub(crate) use {id_in_json, is_list_of_ids, proposal_names_only_within};

/// Of the open proposals `rows`, on tickets or messages shown to an agent with `access`, those
/// shown to them, each with its content when it is known here.
async fn shown_within(
    db: &PgPool,
    rows: Vec<Row>,
    access: &CustomerAccess,
) -> Result<Vec<(Row, Option<Content>)>> {
    let mut shown = Vec::with_capacity(rows.len());
    for mut row in rows {
        let content = known(std::mem::take(&mut row.content), row.message_id);
        if names_only_within(db, content.as_ref(), access).await? {
            shown.push((row, content));
        }
    }
    Ok(shown)
}

/// Fails as the proposal not found unless it exists and is shown to an agent with `access`: one
/// on a ticket when the ticket's customer is within the access, one on an inbox message when the
/// message is shown to them, and either when it names nothing outside the access. Checked before
/// anything is done on the proposal for them. Nothing is read for access to all customers, so
/// that what is done answers as before, a refusal of the role first.
pub async fn require_within(db: &PgPool, id: Uuid, access: &CustomerAccess) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    let row: Option<(
        sqlx::types::Json<serde_json::Value>,
        Option<Uuid>,
        Option<Uuid>,
    )> = sqlx::query_as(concat!(
        "SELECT p.content, p.message_id,
                CASE WHEN p.ticket_id IS NOT NULL THEN t.customer_id ELSE ",
        crate::triage::attributed_customer!(),
        " END
         FROM proposals p
         LEFT JOIN tickets t ON t.id = p.ticket_id
         LEFT JOIN messages m ON m.id = p.message_id
         WHERE p.id = $1"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?;
    let not_found = Error::NotFound("proposal");
    let Some((content, message, Some(customer))) = row else {
        return Err(not_found);
    };
    if access.includes(customer)
        && names_only_within(db, known(content, message).as_ref(), access).await?
    {
        Ok(())
    } else {
        Err(not_found)
    }
}

/// The open proposals on a ticket, for an agent with `access` that holds the ticket's customer: a
/// proposal that names an asset outside the access, or is not known here, is left out for a
/// limited agent.
pub async fn open_on_ticket(
    db: &PgPool,
    ticket: Uuid,
    access: &CustomerAccess,
) -> Result<Vec<ProposalView>> {
    let rows = sqlx::query_as(select_open!("p.ticket_id = $1 ORDER BY p.kind"))
        .bind(ticket)
        .fetch_all(db)
        .await?;
    views(db, shown_within(db, rows, access).await?).await
}

/// The open proposal on each of `messages`, by message, for an agent with `access` to whom the
/// messages are shown: the triage, or, on a message without one, a proposal not known here. A
/// proposal that names something outside the access, or is not known here, is left out for a
/// limited agent, the message being shown without it.
pub async fn open_on_messages(
    db: &PgPool,
    messages: &[Uuid],
    access: &CustomerAccess,
) -> Result<Vec<(Uuid, ProposalView)>> {
    let rows = sqlx::query_as(select_open!("p.message_id = ANY($1) ORDER BY p.kind"))
        .bind(messages)
        .fetch_all(db)
        .await?;
    let mut shown = shown_within(db, rows, access).await?;
    // The triage first, then one proposal for each message.
    shown.sort_by_key(|(_, content)| content.is_none());
    let mut with_one = HashSet::new();
    shown.retain(|(row, _)| with_one.insert(row.message_id));
    let ids: Vec<Uuid> = shown.iter().filter_map(|(row, _)| row.message_id).collect();
    Ok(ids.into_iter().zip(views(db, shown).await?).collect())
}

/// What accepting a proposal did.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Accepted {
    /// The ticket the proposal opened or acted on, when there is one.
    pub ticket_number: Option<i64>,
    /// For a draft reply: the text to put in the composer. Nothing has been sent.
    pub reply_body: Option<String>,
}

/// A stored proposal: its content, message, ticket number and state.
type StoredProposal = (
    sqlx::types::Json<serde_json::Value>,
    Option<Uuid>,
    Option<i64>,
    String,
);

/// Applies an open proposal through the same operations an agent would use, and records who
/// accepted it. When the operation is refused (the situation changed), the proposal stays open, as
/// does one not known here. Sorting an inbox message goes through the customer access of the
/// agent, `access`.
pub async fn accept(
    db: &PgPool,
    clock: &Clock,
    id: Uuid,
    agent: Uuid,
    access: &CustomerAccess,
) -> Result<Accepted> {
    let row: Option<StoredProposal> = sqlx::query_as(
        "SELECT p.content, p.message_id, t.number, p.state
             FROM proposals p LEFT JOIN tickets t ON t.id = p.ticket_id
             WHERE p.id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let (content, message, number, state) = row.ok_or(Error::NotFound("proposal"))?;
    if state != "open" {
        return rule("the proposal is no longer open");
    }
    let Some(content) = known(content, message) else {
        return rule(
            "this version of the help desk does not know what the proposal does: discard it, or \
             accept it once a version that knows it is installed",
        );
    };
    let mut accepted = Accepted::default();
    match (content, message, number) {
        (Content::Triage(triage), Some(message), _) => match triage {
            Triage::OpenTicket { customer_id } => {
                accepted.ticket_number = Some(
                    crate::triage::open_ticket(db, clock, message, customer_id, access).await?,
                );
            }
            Triage::Attach { ticket_number } => {
                crate::triage::attach(db, clock, message, ticket_number, agent, access).await?;
                accepted.ticket_number = Some(ticket_number);
            }
            Triage::Discard => crate::triage::discard(db, clock, message, access).await?,
        },
        (Content::Priority { priority }, _, Some(number)) => {
            crate::tickets::set_priority(db, clock, number, priority, agent).await?;
            accepted.ticket_number = Some(number);
        }
        (Content::Assets { asset_ids }, _, Some(number)) => {
            for asset in asset_ids {
                crate::catalog::link_asset(db, number, asset, true).await?;
            }
            accepted.ticket_number = Some(number);
        }
        (Content::Services { service_ids }, _, Some(number)) => {
            for service in service_ids {
                crate::catalog::link_service(db, number, service, true).await?;
            }
            accepted.ticket_number = Some(number);
        }
        (Content::Reply { body }, _, Some(number)) => {
            // The draft is kept for the agent until sent, even if they leave the ticket.
            crate::drafts::save(db, number, agent, crate::drafts::DraftMode::Reply, &body).await?;
            accepted.ticket_number = Some(number);
            accepted.reply_body = Some(body);
        }
        (Content::Topic { topic_id }, _, Some(number)) => {
            // Recorded as accepted with the topic it gives.
            let accepting = crate::tickets::Accepting {
                proposal: id,
                agent,
            };
            crate::tickets::accept_topic(db, number, topic_id, accepting).await?;
            accepted.ticket_number = Some(number);
            return Ok(accepted);
        }
        _ => {
            return Err(Error::Internal(anyhow::anyhow!(
                "proposal {id} has no target"
            )));
        }
    }
    decide(db, id, agent, "accepted").await?;
    Ok(accepted)
}

/// The permission deciding on the proposal needs (docs/domain-rules.md, "Agents, roles and
/// permissions"): sorting the inbox for one on an inbox message, replying for a draft reply when
/// accepting it, working tickets otherwise.
pub async fn needs(db: &PgPool, id: Uuid, accepting: bool) -> Result<crate::roles::Permission> {
    use crate::roles::Permission;
    let row: Option<(String, bool)> =
        sqlx::query_as("SELECT kind, message_id IS NOT NULL FROM proposals WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?;
    let (kind, on_message) = row.ok_or(Error::NotFound("proposal"))?;
    if on_message {
        return Ok(Permission::SortInbox);
    }
    Ok(match kind.as_str() {
        "reply" if accepting => Permission::Reply,
        _ => Permission::WorkTickets,
    })
}

pub async fn discard(db: &PgPool, id: Uuid, agent: Uuid) -> Result<()> {
    let state: Option<String> = sqlx::query_scalar("SELECT state FROM proposals WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?;
    match state.as_deref() {
        None => Err(Error::NotFound("proposal")),
        Some("open") => decide(db, id, agent, "discarded").await.map(|_| ()),
        Some(_) => rule("the proposal is no longer open"),
    }
}

/// Records in `tx` that `agent` accepted the topic proposal `id`, with the topic it gives; refused
/// when it is no longer open, as when the add-on replaced it meanwhile.
pub(crate) async fn topic_accepted(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    agent: Uuid,
) -> Result<()> {
    if decide(&mut **tx, id, agent, "accepted").await? {
        Ok(())
    } else {
        rule("the proposal is no longer open")
    }
}

/// Closes in `tx` the open topic proposal on a ticket that is given a topic by hand: superseded, as
/// by a newer proposal, since no agent decided on it. The ticket is locked.
pub(crate) async fn close_topic(tx: &mut Transaction<'_, Postgres>, ticket: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE proposals SET state = 'superseded', decided_at = now()
         WHERE ticket_id = $1 AND kind = 'topic' AND state = 'open'",
    )
    .bind(ticket)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Records the agent's decision on a proposal, if it is still open; whether it was.
async fn decide(db: impl PgExecutor<'_>, id: Uuid, agent: Uuid, state: &str) -> Result<bool> {
    let decided = sqlx::query(
        "UPDATE proposals SET state = $3, decided_at = now(), decided_by = $2
         WHERE id = $1 AND state = 'open'",
    )
    .bind(id)
    .bind(agent)
    .bind(state)
    .execute(db)
    .await?;
    Ok(decided.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn en(text: &str) -> Rationale {
        Rationale::from([("en".to_owned(), text.to_owned())])
    }

    #[test]
    fn rationales_are_checked_per_language() {
        let mut r = en("  Domain of Brightfield ");
        r.insert("it".into(), "Dominio di Brightfield".into());
        r.insert("de".into(), "   ".into());
        let clean = clean_rationale(&r).unwrap();
        assert_eq!(clean.len(), 2, "empty sentences are dropped");
        assert_eq!(clean["en"], "Domain of Brightfield");
        assert!(clean_rationale(&Rationale::from([("EN".into(), "x".into())])).is_err());
        assert!(clean_rationale(&Rationale::from([("en".into(), "x".repeat(501))])).is_err());
    }

    #[test]
    fn ui_languages_match_the_catalogs() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../web/src/i18n/locales");
        let mut catalogs: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                e.ok()?
                    .file_name()
                    .to_str()?
                    .strip_suffix(".json")
                    .map(str::to_owned)
            })
            .collect();
        catalogs.sort();
        let mut ours: Vec<&str> = UI_LANGUAGES.to_vec();
        ours.sort();
        assert_eq!(catalogs, ours);
    }

    async fn assistant(db: &PgPool) {
        crate::addons::register(db, "assistant", "http://127.0.0.1:9", &[], &[])
            .await
            .unwrap();
    }

    #[sqlx::test]
    async fn triage_is_accepted_through_the_normal_operation(db: PgPool) {
        assistant(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let agent = testing::agent(&db, "marco@northgate.test").await;
        let m = testing::inbox_message(&db, "ada@brightfield.test").await;

        let discard = Content::Triage(Triage::Discard);
        let first = submit(
            &db,
            "assistant",
            Target::Message(m),
            &discard,
            &en("Looks like spam"),
        )
        .await
        .unwrap();
        let open = Content::Triage(Triage::OpenTicket {
            customer_id: brightfield,
        });
        let second = submit(
            &db,
            "assistant",
            Target::Message(m),
            &open,
            &en("Domain of Brightfield"),
        )
        .await
        .unwrap();
        assert!(
            matches!(
                accept(&db, &Clock::system(), first, agent, &CustomerAccess::All).await,
                Err(Error::Rule(_))
            ),
            "superseded"
        );

        let views = open_on_messages(&db, &[m], &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].1.customer_name.as_deref(), Some("Brightfield"));

        let done = accept(&db, &Clock::system(), second, agent, &CustomerAccess::All)
            .await
            .unwrap();
        let number = done.ticket_number.unwrap();
        assert_eq!(
            crate::tickets::detail_without_remote_sessions(&db, number)
                .await
                .unwrap()
                .customer
                .id,
            brightfield
        );
        assert!(
            open_on_messages(&db, &[m], &CustomerAccess::All)
                .await
                .unwrap()
                .is_empty()
        );
        // The message left the inbox: a new triage proposal no longer applies.
        assert!(matches!(
            submit(&db, "assistant", Target::Message(m), &discard, &en("")).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn services_are_proposed_and_an_accepted_draft_is_kept(db: PgPool) {
        assistant(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let agent = testing::agent(&db, "marco@northgate.test").await;
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let n = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;
        let mail = crate::catalog::create_service(&db, "Hosted mail", "")
            .await
            .unwrap();
        let backup = crate::catalog::create_service(&db, "Backup", "")
            .await
            .unwrap();
        crate::catalog::use_service(&db, mail, brightfield)
            .await
            .unwrap();
        let t = Target::Ticket(n);

        assert!(
            matches!(
                submit(
                    &db,
                    "assistant",
                    t,
                    &Content::Services {
                        service_ids: vec![backup]
                    },
                    &en("")
                )
                .await,
                Err(Error::Rule(_))
            ),
            "the customer does not use backup"
        );
        let services = submit(
            &db,
            "assistant",
            t,
            &Content::Services {
                service_ids: vec![mail],
            },
            &en("Mail is down"),
        )
        .await
        .unwrap();
        let ticket_id: Uuid = sqlx::query_scalar("SELECT id FROM tickets WHERE number = $1")
            .bind(n)
            .fetch_one(&db)
            .await
            .unwrap();
        let views = open_on_ticket(&db, ticket_id, &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(views[0].services[0].name, "Hosted mail");
        accept(&db, &Clock::system(), services, agent, &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(
            crate::tickets::detail_without_remote_sessions(&db, n)
                .await
                .unwrap()
                .services
                .len(),
            1
        );

        let reply = submit(
            &db,
            "assistant",
            t,
            &Content::Reply {
                body: "Buongiorno Ada,".into(),
            },
            &en(""),
        )
        .await
        .unwrap();
        accept(&db, &Clock::system(), reply, agent, &CustomerAccess::All)
            .await
            .unwrap();
        let draft = crate::drafts::get(&db, n, agent).await.unwrap().unwrap();
        assert_eq!(draft.body, "Buongiorno Ada,");
        assert_eq!(draft.mode, crate::drafts::DraftMode::Reply);
    }

    /// A draft reply is proposed on a ticket without a requester when its customer has key
    /// requesters, who would get the reply; with neither there is nobody to reply to.
    #[sqlx::test]
    async fn a_draft_reply_without_a_requester_needs_key_requesters(db: PgPool) {
        assistant(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
        crate::key_requesters::mark(&db, lena, None).await.unwrap();
        let ours = testing::ticket(&db, brightfield, None, "b@monitor.test").await;
        let theirs = testing::ticket(&db, harbor, None, "h@monitor.test").await;
        let draft = || Content::Reply {
            body: "Buongiorno,".into(),
        };

        submit(&db, "assistant", Target::Ticket(ours), &draft(), &en(""))
            .await
            .unwrap();
        let Err(Error::Rule(why)) =
            submit(&db, "assistant", Target::Ticket(theirs), &draft(), &en("")).await
        else {
            panic!("a draft reply to nobody");
        };
        assert!(why.contains("key requesters"), "{why}");
    }

    #[sqlx::test]
    async fn ticket_proposals_are_checked_and_applied(db: PgPool) {
        assistant(&db).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let agent = testing::agent(&db, "marco@northgate.test").await;
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let n = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;
        let pc = testing::asset(&db, brightfield, "computer", "PC-0042").await;
        let other = testing::asset(&db, harbor, "printer", "P2").await;
        let t = Target::Ticket(n);

        assert!(matches!(
            submit(
                &db,
                "assistant",
                t,
                &Content::Assets {
                    asset_ids: vec![pc, other]
                },
                &en("")
            )
            .await,
            Err(Error::Rule(_))
        ));
        let assets = submit(
            &db,
            "assistant",
            t,
            &Content::Assets {
                asset_ids: vec![pc],
            },
            &en(""),
        )
        .await
        .unwrap();
        let priority = submit(
            &db,
            "assistant",
            t,
            &Content::Priority {
                priority: Priority::High,
            },
            &en("Nobody can work"),
        )
        .await
        .unwrap();
        let reply = submit(
            &db,
            "assistant",
            t,
            &Content::Reply {
                body: "Please restart.".into(),
            },
            &en(""),
        )
        .await
        .unwrap();
        let ticket_id: Uuid = sqlx::query_scalar("SELECT id FROM tickets WHERE number = $1")
            .bind(n)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(
            open_on_ticket(&db, ticket_id, &CustomerAccess::All)
                .await
                .unwrap()
                .len(),
            3
        );

        accept(&db, &Clock::system(), assets, agent, &CustomerAccess::All)
            .await
            .unwrap();
        accept(&db, &Clock::system(), priority, agent, &CustomerAccess::All)
            .await
            .unwrap();
        let drafted = accept(&db, &Clock::system(), reply, agent, &CustomerAccess::All)
            .await
            .unwrap();
        assert_eq!(drafted.reply_body.as_deref(), Some("Please restart."));
        let ticket = crate::tickets::detail_without_remote_sessions(&db, n)
            .await
            .unwrap();
        assert_eq!(ticket.priority, Priority::High);
        assert_eq!(ticket.assets.len(), 1);
        let outbound: i64 =
            sqlx::query_scalar("SELECT count(*) FROM messages WHERE direction = 'outbound'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(outbound, 0, "an accepted draft is not sent");
        assert!(
            open_on_ticket(&db, ticket_id, &CustomerAccess::All)
                .await
                .unwrap()
                .is_empty()
        );

        let again = submit(
            &db,
            "assistant",
            t,
            &Content::Priority {
                priority: Priority::Low,
            },
            &en(""),
        )
        .await
        .unwrap();
        discard(&db, again, agent).await.unwrap();
        assert!(matches!(
            discard(&db, again, agent).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            submit(
                &db,
                "assistant",
                t,
                &Content::Triage(Triage::Discard),
                &en("")
            )
            .await,
            Err(Error::Rule(_))
        ));
    }
}
