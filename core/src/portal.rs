//! The requesters' portal: signing in with a link sent by e-mail to one of their addresses, and
//! the sessions requesters sign in to, apart from the agents' (docs/domain-rules.md, "Portal";
//! ADR 0017). A requester's session follows the agents' limits (ADR 0013).

use serde::{Deserialize, Serialize};
use sqlx::{Acquire, PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{Activity, Remaining, SessionLimits, SessionStore, live_session, token_hash};
use crate::error::{Error, Result};
use crate::outbound::Sender;
use crate::requesters::{self, Recognised};

/// Name of the cookie that carries a requester's session token: apart from the agents' one, so
/// that a person who is both signs in to each separately.
pub const SESSION_COOKIE: &str = "hd_portal_session";

/// The only path the browser sends the requester's session cookie to: the portal's API, never the
/// agents'.
pub const API_PATH: &str = "/api/portal";

/// How long a sign-in link works after it was asked for.
pub const LINK_LIFETIME: Duration = Duration::minutes(15);

/// The class of the advisory locks that requests for links take their turn under: one that no other
/// `pg_advisory_xact_lock` of the core takes, so that they wait for nothing else.
const LINKS_LOCK_CLASS: i32 = 5;

/// The languages the portal speaks to requesters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Language {
    En,
    It,
}

/// What sign-in links need: the portal's address, under the help desk's public address
/// (HD_PUBLIC_URL), which the links lead to, and the help desk's own address, which they are sent
/// from. Built only from the deployment's settings, never from a request, so that nobody can have
/// a link sent that leads elsewhere.
#[derive(Debug, Clone)]
pub struct LinkSender {
    portal: String,
    sender: Sender,
}

impl LinkSender {
    pub fn new(public_url: &str, sender: Sender) -> LinkSender {
        LinkSender {
            portal: format!("{}/portal/", public_url.trim_end_matches('/')),
            sender,
        }
    }

    /// The link with the token, in the part of the address after `#`, which the browser keeps to
    /// itself: neither the core nor a proxy before it sees it in a request's address, nor logs it.
    fn link(&self, token: &LinkToken) -> String {
        format!("{}#/sign-in/{}", self.portal, token.0)
    }
}

/// The token of a sign-in link. It is in the e-mail only: the core keeps its hash, and the e-mail
/// in its queue only until it is sent. Never shown nor logged.
struct LinkToken(String);

impl std::fmt::Debug for LinkToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinkToken(***)")
    }
}

/// Sends a link to sign in to the portal to `address`, already clean, when the address is
/// recognised as an incoming message's sender is: an address of a requester who has not departed,
/// of a customer not offboarded, or an address of nobody whose domain is registered on a customer
/// not offboarded, which becomes a requester of that customer only when the link is followed. Any
/// other address gets nothing. The link works once, for [`LINK_LIFETIME`] from `now`, and voids
/// the links sent before to the address or to any of the requester's. The e-mail is written in the
/// requester's portal language, or before their first sign-in in `language`, the page's, and
/// queued for the loop that delivers the outbox.
pub async fn send_link(
    db: &PgPool,
    links: &LinkSender,
    address: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<()> {
    let mut tx = db.begin().await?;
    // Requests for the same address take their turn, so that the last one voids the others'
    // links, also for an address of nobody, which has no requester.
    take_turn(&mut tx, address).await?;
    let (requester, name, portal_language) = match requesters::recognise(&mut tx, address).await? {
        Recognised::Requester { id, .. } => {
            // And so do requests for any of the requester's addresses. Their row is not locked:
            // following a link locks the requester's customer and the requester, then the link,
            // and locking them here after the links could deadlock with it.
            take_turn(&mut tx, &id.to_string()).await?;
            let (name, portal_language): (Option<String>, Option<Language>) =
                sqlx::query_as("SELECT name, portal_language FROM requesters WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            (Some(id), name, portal_language)
        }
        Recognised::Domain { .. } => (None, None, None),
        Recognised::Excluded | Recognised::Unknown => return Ok(()),
    };
    // The links sent before to the address and to any of the requester's, their e-mail with them
    // if still queued; a link sent to one of their addresses before it was theirs too.
    sqlx::query(
        "DELETE FROM portal_sign_in_links
         WHERE address = $1 OR requester_id = $2
            OR address IN (SELECT address FROM requester_addresses WHERE requester_id = $2)",
    )
    .bind(address)
    .bind(requester)
    .execute(&mut *tx)
    .await?;
    let token = LinkToken(crate::agents::generate_password());
    let hash = token_hash(&token.0);
    sqlx::query(
        "INSERT INTO portal_sign_in_links (token_hash, requester_id, address, created_at, ends_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&hash)
    .bind(requester)
    .bind(address)
    .bind(now)
    .bind(now + LINK_LIFETIME)
    .execute(&mut *tx)
    .await?;
    let (subject, body) = link_mail(
        portal_language.unwrap_or(language),
        name.as_deref(),
        &links.sender.name,
        &links.link(&token),
    );
    sqlx::query(
        "INSERT INTO portal_sign_in_mail
             (link_token_hash, from_address, from_name, to_address, subject, body_text, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&hash)
    .bind(&links.sender.address)
    .bind(&links.sender.name)
    .bind(address)
    .bind(subject)
    .bind(body)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Waits for the other requests for links that took their turn under `key`, an address or a
/// requester's id, until `tx` ends.
async fn take_turn(tx: &mut Transaction<'_, Postgres>, key: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2))")
        .bind(LINKS_LOCK_CLASS)
        .bind(key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The subject and text of the e-mail with a sign-in link, in `language`, to the requester called
/// `name`, from the help desk whose sender is called `help_desk`.
fn link_mail(
    language: Language,
    name: Option<&str>,
    help_desk: &str,
    link: &str,
) -> (String, String) {
    let minutes = LINK_LIFETIME.whole_minutes();
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let help_desk = help_desk.trim();
    match language {
        Language::En => {
            let portal = if help_desk.is_empty() {
                "the portal".to_owned()
            } else {
                format!("the {help_desk} portal")
            };
            let greeting = name.map_or_else(|| "Hello,".to_owned(), |n| format!("Hello {n},"));
            (
                format!("Your link to sign in to {portal}"),
                format!(
                    "{greeting}\n\nto sign in to {portal}, open this link:\n\n{link}\n\n\
                     It works once, within {minutes} minutes. If you did not ask for it, ignore \
                     this e-mail: without the link nobody signs in as you.\n"
                ),
            )
        }
        Language::It => {
            let portal = if help_desk.is_empty() {
                "al portale".to_owned()
            } else {
                format!("al portale {help_desk}")
            };
            let greeting = name.map_or_else(|| "Ciao,".to_owned(), |n| format!("Ciao {n},"));
            (
                format!("Il tuo link per accedere {portal}"),
                format!(
                    "{greeting}\n\nper accedere {portal}, apri questo link:\n\n{link}\n\n\
                     Funziona una volta sola, entro {minutes} minuti. Se non l'hai chiesto tu, \
                     ignora questa e-mail: senza il link nessuno accede al tuo posto.\n"
                ),
            )
        }
    }
}

/// Signs in with the token of a sign-in link, at `now`: opens a session for the requester the link
/// leads to, with the address it was sent to, and returns the session's token. The link is used
/// up whatever the outcome. None for a token of no link, of one already followed or ended, or of
/// one whose requester has since departed or lost that address, or whose customer was offboarded.
/// A link sent to an address of nobody leads to whoever the address is now: a requester made then
/// for a domain still registered on a customer not offboarded, or one the address has become
/// meanwhile. A requester without a portal language yet gets `language`, their browser's.
pub async fn follow_link(
    db: &PgPool,
    token: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<Option<String>> {
    let mut tx = db.begin().await?;
    let hash = token_hash(token);
    // Read without a lock: the link is used up last, after the requester's customer and the
    // requester are locked, in the order of every change to them, a merge included, which removes
    // the requester's links with them.
    let link: Option<(Option<Uuid>, String, OffsetDateTime)> = sqlx::query_as(
        "SELECT requester_id, address, ends_at FROM portal_sign_in_links WHERE token_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((sent_to, address, ends_at)) = link else {
        tx.commit().await?;
        return Ok(None);
    };
    let session = if ends_at > now {
        enter(&mut tx, sent_to, &address, language, now).await?
    } else {
        None
    };
    // A link used meanwhile, followed in another browser, voided by a new one or removed by a
    // merge, opens nothing, and this attempt leaves nothing behind.
    let used = sqlx::query("DELETE FROM portal_sign_in_links WHERE token_hash = $1")
        .bind(&hash)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 1;
    if !used {
        tx.rollback().await?;
        return Ok(None);
    }
    tx.commit().await?;
    Ok(session)
}

/// Opens a session at `now` for whoever follows a link sent to `address`, `sent_to` when it was a
/// requester's, if they may enter; see [`follow_link`].
async fn enter(
    tx: &mut Transaction<'_, Postgres>,
    sent_to: Option<Uuid>,
    address: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<Option<String>> {
    let Some(requester) = admit(tx, sent_to, address, None, language, now).await? else {
        return Ok(None);
    };
    Ok(Some(
        open_session(&mut **tx, requester, address, now).await?,
    ))
}

/// The requester who signs in at `now` with `address`, `sent_to` when it must be theirs, if they
/// may enter ([`who_follows`]; a requester made now is called `name`), with their customer and
/// then them locked; marked as signed in, with `language` unless they have one. The session is
/// the caller's to open.
async fn admit(
    tx: &mut Transaction<'_, Postgres>,
    sent_to: Option<Uuid>,
    address: &str,
    name: Option<&str>,
    language: Language,
    now: OffsetDateTime,
) -> Result<Option<Uuid>> {
    let Some(requester) = who_follows(tx, sent_to, address, name).await? else {
        return Ok(None);
    };
    // Locks the requester's customer, then the requester, in the order of every change to them, so
    // that a change made at the same time either is seen here, and the link refused, or waits for
    // the session and ends it: the customer offboarded, or the requester departing, moving to
    // another customer or merged away.
    let customer: Option<Uuid> = sqlx::query_scalar(
        "SELECT c.id FROM requesters r JOIN customers c ON c.id = r.customer_id
         WHERE r.id = $1 AND c.offboarded_at IS NULL
         FOR SHARE OF c",
    )
    .bind(requester)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(customer) = customer else {
        return Ok(None);
    };
    // The lock above is on the customer, not the requester: a requester moved to another customer
    // while this waited is still read with the customer they had, so the update checks it again.
    let may_enter = sqlx::query(
        "UPDATE requesters r SET portal_language = coalesce(r.portal_language, $3),
                                 portal_signed_in_at = $4
         WHERE r.id = $1 AND r.customer_id = $5 AND r.departed_at IS NULL
           AND EXISTS (SELECT 1 FROM requester_addresses a
                       WHERE a.address = $2 AND a.requester_id = r.id)",
    )
    .bind(requester)
    .bind(address)
    .bind(language)
    .bind(now)
    .bind(customer)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    Ok(may_enter.then_some(requester))
}

/// The requester who follows a link sent to `address`, `sent_to` when it was a requester's: that
/// requester while the address is still theirs. A link sent to an address of nobody leads to
/// whoever the address is now: a requester it has become meanwhile, or one made now of the
/// customer its domain is registered on, called `name`. None for anyone else: nobody is made for
/// an address of a departed requester, nor is a departed requester brought back.
async fn who_follows(
    tx: &mut Transaction<'_, Postgres>,
    sent_to: Option<Uuid>,
    address: &str,
    name: Option<&str>,
) -> Result<Option<Uuid>> {
    match (requesters::recognise(tx, address).await?, sent_to) {
        (Recognised::Requester { id, .. }, None) => Ok(Some(id)),
        (Recognised::Requester { id, .. }, Some(sent_to)) if id == sent_to => Ok(Some(id)),
        (Recognised::Domain { customer }, None) => {
            // Locked, so that the customer is not offboarded until the requester is made.
            let active: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM customers WHERE id = $1 AND offboarded_at IS NULL FOR SHARE",
            )
            .bind(customer)
            .fetch_optional(&mut **tx)
            .await?;
            if active.is_none() {
                return Ok(None);
            }
            let mut attempt = tx.begin().await?;
            match requesters::create_with_new_addresses(
                &mut attempt,
                customer,
                &[address.to_owned()],
            )
            .await
            {
                Ok(id) => {
                    // Named only as they are made: a requester who exists keeps their name.
                    if let Some(name) = name {
                        sqlx::query("UPDATE requesters SET name = $2 WHERE id = $1")
                            .bind(id)
                            .bind(name)
                            .execute(&mut *attempt)
                            .await?;
                    }
                    attempt.commit().await?;
                    Ok(Some(id))
                }
                // The only rule it can break, with the customer locked and the address clean, is
                // that an address belongs to one requester: a first e-mail or an agent made it a
                // requester's at the same time. The link leads to them, as long as they may enter.
                Err(Error::Rule(_)) => {
                    attempt.rollback().await?;
                    match requesters::recognise(tx, address).await? {
                        Recognised::Requester { id, .. } => Ok(Some(id)),
                        _ => Ok(None),
                    }
                }
                Err(error) => Err(error),
            }
        }
        _ => Ok(None),
    }
}

/// Why a sign-in through the identity provider for requesters was refused. It goes to the log
/// only: the browser is told the same whatever the reason, so that the sign-in tells nobody who
/// is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderRefusal {
    /// The provider sent no e-mail address, or one that is not an address.
    NoAddress,
    /// The provider did not say the address is verified.
    AddressNotVerified,
    /// The address is nobody's, and its domain is registered on no customer that is not
    /// offboarded.
    UnknownAddress,
    /// The address is a departed requester's, or one of an offboarded customer's.
    DepartedOrOffboarded,
    /// The identity is linked to a requester whose address it is not, or no longer.
    NotTheLinkedRequestersAddress,
    /// The address's requester is linked to another identity of the provider.
    LinkedToAnotherIdentity,
    /// The requester changed at the same moment, such as moved or merged: a sign-in again goes by
    /// what they are now.
    ChangedMeanwhile,
}

impl ProviderRefusal {
    /// The reason as the log names it.
    pub fn code(self) -> &'static str {
        match self {
            ProviderRefusal::NoAddress => "no_address",
            ProviderRefusal::AddressNotVerified => "address_not_verified",
            ProviderRefusal::UnknownAddress => "unknown_address",
            ProviderRefusal::DepartedOrOffboarded => "departed_or_offboarded",
            ProviderRefusal::NotTheLinkedRequestersAddress => "not_the_linked_requesters_address",
            ProviderRefusal::LinkedToAnotherIdentity => "linked_to_another_identity",
            ProviderRefusal::ChangedMeanwhile => "changed_meanwhile",
        }
    }
}

/// The constraint that gives a requester at most one identity per provider.
const ONE_IDENTITY_PER_PROVIDER: &str = "requester_identities_requester_id_issuer_key";

/// Signs in at `now` the requester the identity provider for requesters says signed in, by the
/// rules of the portal (docs/domain-rules.md, "Portal"): an identity linked to a requester signs
/// in as them; one not linked yet is linked by its address as a link sent there would lead, to its
/// requester, or to a requester made then, with the provider's name, of the customer its domain is
/// registered on. Either way only an address the provider verified counts, and it must be the
/// requester's: it is the address they sign in with, which replies to the tickets they open in
/// the portal go to. Nothing of the requester changes but the link, and `language` becomes theirs
/// unless they have one. Returns the session's token.
pub async fn sign_in_through_provider(
    db: &PgPool,
    identity: &crate::identities::Identity,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<String, ProviderRefusal>> {
    let Some(address) = identity
        .email
        .as_deref()
        .and_then(|address| requesters::clean_address(address).ok())
    else {
        return Ok(Err(ProviderRefusal::NoAddress));
    };
    if !identity.email_verified {
        return Ok(Err(ProviderRefusal::AddressNotVerified));
    }
    let mut tx = db.begin().await?;
    // Read without a lock: the requester's customer and the requester are locked first, in the
    // order of every change to them, a merge included, which removes the requester's identity
    // with them.
    let linked: Option<Uuid> = sqlx::query_scalar(
        "SELECT requester_id FROM requester_identities WHERE issuer = $1 AND subject = $2",
    )
    .bind(&identity.issuer)
    .bind(&identity.subject)
    .fetch_optional(&mut *tx)
    .await?;
    let name = crate::identities::provider_name(identity);
    // Only a requester made now takes the provider's name.
    let name = if linked.is_none() { name } else { None };
    let Some(requester) = admit(&mut tx, linked, &address, name, language, now).await? else {
        let why = why_not_admitted(&mut tx, linked, &address).await?;
        tx.rollback().await?;
        return Ok(Err(why));
    };
    if linked.is_none() {
        let mut attempt = tx.begin().await?;
        let linking = sqlx::query(
            "INSERT INTO requester_identities (issuer, subject, requester_id) VALUES ($1, $2, $3)
             ON CONFLICT (issuer, subject) DO NOTHING",
        )
        .bind(&identity.issuer)
        .bind(&identity.subject)
        .bind(requester)
        .execute(&mut *attempt)
        .await;
        match linking {
            Ok(_) => attempt.commit().await?,
            Err(error) if violates(&error, ONE_IDENTITY_PER_PROVIDER) => {
                attempt.rollback().await?;
                tx.rollback().await?;
                return Ok(Err(ProviderRefusal::LinkedToAnotherIdentity));
            }
            Err(error) => return Err(error.into()),
        }
        // A first sign-in of the same identity at the same moment may have linked it first.
        let linked_to: Uuid = sqlx::query_scalar(
            "SELECT requester_id FROM requester_identities WHERE issuer = $1 AND subject = $2",
        )
        .bind(&identity.issuer)
        .bind(&identity.subject)
        .fetch_one(&mut *tx)
        .await?;
        if linked_to != requester {
            tx.rollback().await?;
            return Ok(Err(ProviderRefusal::ChangedMeanwhile));
        }
    }
    let token = open_session(&mut *tx, requester, &address, now).await?;
    tx.commit().await?;
    Ok(Ok(token))
}

/// Why [`admit`] let nobody in with `address`, for an identity `linked` to a requester or not.
async fn why_not_admitted(
    tx: &mut Transaction<'_, Postgres>,
    linked: Option<Uuid>,
    address: &str,
) -> Result<ProviderRefusal> {
    Ok(match (requesters::recognise(tx, address).await?, linked) {
        (Recognised::Unknown, None) => ProviderRefusal::UnknownAddress,
        (Recognised::Excluded, _) => ProviderRefusal::DepartedOrOffboarded,
        (Recognised::Requester { id, .. }, Some(linked)) if id == linked => {
            ProviderRefusal::ChangedMeanwhile
        }
        (_, Some(_)) => ProviderRefusal::NotTheLinkedRequestersAddress,
        (_, None) => ProviderRefusal::ChangedMeanwhile,
    })
}

/// Whether the database refused a row for the constraint `constraint`.
fn violates(error: &sqlx::Error, constraint: &str) -> bool {
    error
        .as_database_error()
        .is_some_and(|error| error.constraint() == Some(constraint))
}

/// Opens a session at `now` for the requester, signed in with `address`. Returns its token.
pub(crate) async fn open_session(
    db: impl sqlx::PgExecutor<'_>,
    requester: Uuid,
    address: &str,
    now: OffsetDateTime,
) -> Result<String> {
    let token = crate::agents::generate_password();
    sqlx::query(
        "INSERT INTO requester_sessions
             (token_hash, requester_id, address, created_at, last_active_at)
         VALUES ($1, $2, $3, $4, $4)",
    )
    .bind(token_hash(&token))
    .bind(requester)
    .bind(address)
    .bind(now)
    .execute(db)
    .await?;
    Ok(token)
}

/// A requester signed in to the portal, as of the request.
#[derive(Debug, Clone)]
pub struct SignedInRequester {
    pub id: Uuid,
    pub name: Option<String>,
    /// The address they signed in with.
    pub address: String,
    /// Their customer, as of the request.
    pub customer_id: Uuid,
    /// Their customer's name.
    pub customer: String,
    /// The portal's language they chose, or their browser's at their first sign-in.
    pub language: Option<Language>,
    /// How long the session has left.
    pub time_left: Remaining,
}

/// The requester a session token belongs to, if the session is live. A request of the requester's
/// (`Activity::Person`) starts the time without activity again.
pub async fn requester_for(
    db: &PgPool,
    token: &str,
    limits: &SessionLimits,
    activity: Activity,
) -> Result<Option<SignedInRequester>> {
    let Some(session) = live_session(db, SessionStore::Requesters, token, limits, activity).await?
    else {
        return Ok(None);
    };
    // Name, address signed in with, customer's id and name, portal language.
    type Row = (Option<String>, String, Uuid, String, Option<Language>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT r.name, s.address, c.id, c.name, r.portal_language
         FROM requester_sessions s
         JOIN requesters r ON r.id = s.requester_id
         JOIN customers c ON c.id = r.customer_id
         WHERE s.token_hash = $1",
    )
    .bind(token_hash(token))
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(name, address, customer_id, customer, language)| SignedInRequester {
            id: session.owner,
            name,
            address,
            customer_id,
            customer,
            language,
            time_left: session.time_left,
        },
    ))
}

/// Ends the session, if there is one with that token: on signing out, or when the browser signs in
/// again.
pub async fn sign_out(db: &PgPool, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM requester_sessions WHERE token_hash = $1")
        .bind(token_hash(token))
        .execute(db)
        .await?;
    Ok(())
}

/// Ends every portal session of the requester, in the transaction that departs them or moves them
/// to another customer (docs/domain-rules.md, "Portal"). A merge needs none: it removes the
/// requester merged away, and their sessions with them.
pub(crate) async fn end_sessions(db: impl sqlx::PgExecutor<'_>, requester: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM requester_sessions WHERE requester_id = $1")
        .bind(requester)
        .execute(db)
        .await?;
    Ok(())
}

/// Ends the portal sessions of every requester of the customer, in the transaction that offboards
/// it.
pub(crate) async fn end_customer_sessions(
    db: impl sqlx::PgExecutor<'_>,
    customer: Uuid,
) -> Result<()> {
    sqlx::query(
        "DELETE FROM requester_sessions
         WHERE requester_id IN (SELECT id FROM requesters WHERE customer_id = $1)",
    )
    .bind(customer)
    .execute(db)
    .await?;
    Ok(())
}

/// Keeps the language the requester chose for the portal.
pub async fn choose_language(db: &PgPool, requester: Uuid, language: Language) -> Result<()> {
    sqlx::query("UPDATE requesters SET portal_language = $2 WHERE id = $1")
        .bind(requester)
        .bind(language)
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes the sign-in links that have ended by `now`, with the e-mail that carried one if it is
/// still queued, so that its token in clear goes too. A failure is only logged.
pub async fn forget_ended_links(db: &PgPool, now: OffsetDateTime) {
    let links = sqlx::query(
        "DELETE FROM portal_sign_in_links WHERE token_hash IN (
             SELECT token_hash FROM portal_sign_in_links WHERE ends_at <= $1
             LIMIT 1000 FOR UPDATE SKIP LOCKED)",
    )
    .bind(now)
    .execute(db)
    .await;
    if let Err(error) = links {
        tracing::warn!(%error, "deleting ended sign-in links");
    }
}
