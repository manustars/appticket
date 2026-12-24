//! The requesters' portal: signing in with a link sent by e-mail to one of their addresses, and
//! the sessions requesters sign in to, apart from the agents' (docs/domain-rules.md, "Portal";
//! ADR 0017). A requester's session follows the agents' limits (ADR 0013).

use serde::{Deserialize, Serialize};
use sqlx::{Acquire, PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{
    Activity, IdToken, OpenedWith, Remaining, SessionLimits, SessionOwner, SessionStore,
    end_session, live_session, open_session_of, token_hash,
};
use crate::error::{Error, Result};
use crate::identities::AuthorizedGroup;
use crate::outbound::Sender;
use crate::requesters::{self, Recognised};
use crate::sign_in_limits::SignInLimits;

/// Name of the cookie that carries a requester's session token: apart from the agents' one, so
/// that a person who is both signs in to each separately.
pub const SESSION_COOKIE: &str = "hd_portal_session";

/// The only path the browser sends the requester's session cookie to: the portal's API, never the
/// agents'.
pub const API_PATH: &str = "/api/portal";

/// How long a sign-in link works after it was asked for.
pub const LINK_LIFETIME: Duration = Duration::minutes(15);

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
/// other address gets nothing, and so does an address of nobody once its domain has had as many
/// links as `limits` allow within their window. The link works once, for [`LINK_LIFETIME`] from
/// `now`, and voids the links sent before to the address or to any of the requester's; a link not
/// sent voids nothing. The e-mail is written in the
/// requester's portal language, or before their first sign-in in `language`, the page's, and
/// queued for the loop that delivers the outbox. Nothing is sent while the e-mail link is off with
/// an identity provider for requesters configured (`provider_configured`), even if it went off
/// since the request was let through.
pub async fn send_link(
    db: &PgPool,
    links: &LinkSender,
    limits: &SignInLimits,
    address: &str,
    language: Language,
    provider_configured: bool,
    now: OffsetDateTime,
) -> Result<()> {
    let mut tx = db.begin().await?;
    if !crate::email_link::usable_for_a_link(&mut tx, provider_configured).await? {
        return Ok(());
    }
    // Requests for the same address take their turn, so that the last one voids the others'
    // links, also for an address of nobody, which has no requester.
    take_turn(&mut tx, address).await?;
    let (requester, name, portal_language) = match requesters::recognise(&mut tx, address).await? {
        Recognised::Requester { id, .. } => {
            // And so do requests for any of the requester's addresses.
            take_turn(&mut tx, &id.to_string()).await?;
            // The requester before their links, in the order of every change to them, so that an
            // address taken from them at the same time either is seen here, and no link is sent,
            // or waits for the link and voids it. Shared by a link being followed, which holds
            // them too.
            sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR KEY SHARE")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            let theirs = matches!(requesters::recognise(&mut tx, address).await?,
                Recognised::Requester { id: now, .. } if now == id);
            if !theirs {
                return Ok(());
            }
            let (name, portal_language): (Option<String>, Option<Language>) =
                sqlx::query_as("SELECT name, portal_language FROM requesters WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            (Some(id), name, portal_language)
        }
        Recognised::Domain { .. } => {
            // Made-up addresses of the domain, asked for from many network addresses, must not
            // flood the customer's mailbox; a requester's addresses are never counted here.
            let domain = address
                .rsplit_once('@')
                .map_or(address, |(_, domain)| domain);
            if !limits.count_domain_link(&mut tx, domain).await? {
                return Ok(());
            }
            (None, None, None)
        }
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
        .bind(crate::advisory_locks::PORTAL_LINKS_TO_ONE)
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
    let Ok(requester) = admit(tx, sent_to, address, None, language, now).await? else {
        return Ok(None);
    };
    Ok(Some(
        open_session(&mut **tx, requester, address, now).await?,
    ))
}

/// The requester who signs in at `now` with `address`, `sent_to` when it must be theirs
/// ([`who_signs_in`]; a requester made now is called `name`), let in ([`let_in`]) while the
/// address is still theirs; or why not.
async fn admit(
    tx: &mut Transaction<'_, Postgres>,
    sent_to: Option<Uuid>,
    address: &str,
    name: Option<&str>,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<Uuid, ProviderRefusal>> {
    let requester = match who_signs_in(tx, sent_to, address, name).await? {
        Ok(requester) => requester,
        Err(refusal) => return Ok(Err(refusal)),
    };
    Ok(let_in(tx, requester, Some(address), language, now)
        .await?
        .map(|()| requester))
}

/// Lets `requester` in at `now`, with `address` when it must still be theirs, unless they have
/// departed or their customer is offboarded; marks them as signed in, with `language` unless they
/// have one. The session is the caller's to open.
async fn let_in(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
    address: Option<&str>,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<(), ProviderRefusal>> {
    // Locks the requester's customer, then the requester, in the order of every change to them, so
    // that a change made at the same time either is seen here, and the sign-in refused, or waits
    // for the session and ends it: the customer offboarded, or the requester departing, moving to
    // another customer, merged away or losing the address they sign in with.
    let customer: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT c.id, r.departed_at IS NOT NULL OR c.offboarded_at IS NOT NULL
         FROM requesters r JOIN customers c ON c.id = r.customer_id
         WHERE r.id = $1
         FOR SHARE OF c",
    )
    .bind(requester)
    .fetch_optional(&mut **tx)
    .await?;
    let customer = match customer {
        Some((customer, false)) => customer,
        Some((_, true)) => return Ok(Err(ProviderRefusal::DepartedOrOffboarded)),
        // Merged into another requester meanwhile.
        None => return Ok(Err(ProviderRefusal::ChangedMeanwhile)),
    };
    // The lock above is on the customer, not the requester: a requester moved to another customer
    // or departed while this waited is still read as they were, so the update checks it again.
    let may_enter = sqlx::query(
        "UPDATE requesters r SET portal_language = coalesce(r.portal_language, $3),
                                 portal_signed_in_at = $4
         WHERE r.id = $1 AND r.customer_id = $5 AND r.departed_at IS NULL
           AND ($2::text IS NULL OR EXISTS (SELECT 1 FROM requester_addresses a
                                             WHERE a.address = $2 AND a.requester_id = r.id))",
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
    Ok(if may_enter {
        Ok(())
    } else {
        Err(ProviderRefusal::ChangedMeanwhile)
    })
}

/// The requester who signs in with `address`, `sent_to` when a link was sent to a requester: that
/// requester while the address is still theirs. An address of nobody leads to whoever the address
/// is now: a requester it has become meanwhile, or one made now of the customer its domain is
/// registered on, called `name`. Anyone else is refused: nobody is made for an address of a
/// departed requester, nor is a departed requester brought back.
async fn who_signs_in(
    tx: &mut Transaction<'_, Postgres>,
    sent_to: Option<Uuid>,
    address: &str,
    name: Option<&str>,
) -> Result<std::result::Result<Uuid, ProviderRefusal>> {
    match (requesters::recognise(tx, address).await?, sent_to) {
        (Recognised::Requester { id, .. }, None) => Ok(Ok(id)),
        (Recognised::Requester { id, .. }, Some(sent_to)) if id == sent_to => Ok(Ok(id)),
        (Recognised::Domain { customer }, None) => {
            // Locked, so that the customer is not offboarded until the requester is made.
            let active: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM customers WHERE id = $1 AND offboarded_at IS NULL FOR SHARE",
            )
            .bind(customer)
            .fetch_optional(&mut **tx)
            .await?;
            if active.is_none() {
                return Ok(Err(ProviderRefusal::ChangedMeanwhile));
            }
            let mut attempt = tx.begin().await?;
            match requesters::create_with_new_addresses(
                &mut attempt,
                customer,
                name,
                &[address.to_owned()],
            )
            .await
            {
                Ok(id) => {
                    attempt.commit().await?;
                    Ok(Ok(id))
                }
                // The only rule it can break, with the customer locked and the address clean, is
                // that an address belongs to one requester: a first e-mail or an agent made it a
                // requester's at the same time. The address leads to them, as long as they may
                // enter.
                Err(Error::Rule(_)) => {
                    attempt.rollback().await?;
                    match requesters::recognise(tx, address).await? {
                        Recognised::Requester { id, .. } => Ok(Ok(id)),
                        _ => Ok(Err(ProviderRefusal::ChangedMeanwhile)),
                    }
                }
                Err(error) => Err(error),
            }
        }
        (Recognised::Excluded, _) => Ok(Err(ProviderRefusal::DepartedOrOffboarded)),
        (Recognised::Unknown, _) => Ok(Err(ProviderRefusal::UnknownAddress)),
        // A link sent to a requester, whose address it no longer is.
        (Recognised::Requester { .. } | Recognised::Domain { .. }, Some(_)) => {
            Ok(Err(ProviderRefusal::ChangedMeanwhile))
        }
    }
}

/// Why a sign-in through the identity provider for requesters was refused. It goes to the log
/// only: the browser is told the same whatever the reason, so that the sign-in tells nobody who
/// is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderRefusal {
    /// An authorized group is configured, and the provider does not put the person in it.
    NotInAuthorizedGroup,
    /// At the first sign-in, the provider sent no e-mail address, or one that is not an address.
    NoAddress,
    /// At the first sign-in, the provider did not say the address is verified.
    AddressNotVerified,
    /// The address is nobody's, and its domain is registered on no customer that is not
    /// offboarded.
    UnknownAddress,
    /// The requester the address or the identity leads to has departed, or their customer is
    /// offboarded.
    DepartedOrOffboarded,
    /// The address's requester is linked to another identity of the provider.
    LinkedToAnotherIdentity,
    /// The requester or their customer changed at the same moment, such as moved, merged or
    /// offboarded: a sign-in again goes by what they are now.
    ChangedMeanwhile,
}

impl ProviderRefusal {
    /// The reason as the log names it.
    pub fn code(self) -> &'static str {
        match self {
            ProviderRefusal::NotInAuthorizedGroup => "not_in_authorized_group",
            ProviderRefusal::NoAddress => "no_address",
            ProviderRefusal::AddressNotVerified => "address_not_verified",
            ProviderRefusal::UnknownAddress => "unknown_address",
            ProviderRefusal::DepartedOrOffboarded => "departed_or_offboarded",
            ProviderRefusal::LinkedToAnotherIdentity => "linked_to_another_identity",
            ProviderRefusal::ChangedMeanwhile => "changed_meanwhile",
        }
    }
}

/// The constraint that gives a requester at most one identity per provider.
const ONE_IDENTITY_PER_PROVIDER: &str = "requester_identities_requester_id_issuer_key";

/// Signs in at `now` the requester the identity provider for requesters says signed in, by the
/// rules of the portal (docs/domain-rules.md, "Portal"). The first time, the identity is linked
/// by its address, which the provider must have verified, as a link sent there would lead: to its
/// requester, or to a requester made then, with the provider's name, of the customer its domain is
/// registered on. From then on it signs in as the requester it is linked to, whatever address the
/// provider gives ([`sign_in_again`]). Nothing of the requester changes but the link, and
/// `language` becomes theirs unless they have one. With an authorized group configured, every
/// sign-in needs the provider to put the person in it; being in it makes nobody the rules would
/// not make. Returns the session's token.
pub async fn sign_in_through_provider(
    db: &PgPool,
    identity: &crate::identities::Identity,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<String, ProviderRefusal>> {
    if identity.authorized_group == AuthorizedGroup::NotMember {
        return Ok(Err(ProviderRefusal::NotInAuthorizedGroup));
    }
    let address = identity
        .email
        .as_deref()
        .and_then(|address| requesters::clean_address(address).ok());
    let verified = address.as_deref().filter(|_| identity.email_verified);
    let mut tx = db.begin().await?;
    let signed_in = match (linked_requester(&mut tx, identity).await?, verified) {
        (Some((requester, linked_by)), _) => {
            sign_in_again(&mut tx, requester, verified, &linked_by, language, now)
                .await?
                .map(|address| (requester, address))
        }
        (None, Some(verified)) => link(&mut tx, identity, verified, language, now)
            .await?
            .map(|requester| (requester, verified.to_owned())),
        (None, None) if address.is_none() => Err(ProviderRefusal::NoAddress),
        (None, None) => Err(ProviderRefusal::AddressNotVerified),
    };
    let (requester, address) = match signed_in {
        Ok(signed_in) => signed_in,
        Err(refusal) => {
            tx.rollback().await?;
            return Ok(Err(refusal));
        }
    };
    let owner = SessionOwner::Requester {
        id: requester,
        address: &address,
    };
    let token = open_session_of(
        &mut *tx,
        owner,
        OpenedWith::OpenIdConnect,
        identity.id_token.as_ref(),
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(token))
}

/// The requester the identity is linked to, and the address it was linked by; none before its
/// first sign-in. Read without a lock: the requester's customer and the requester are locked
/// next, in the order of every change to them, a merge included, which passes the requester's
/// identity to the one that remains or removes it.
async fn linked_requester(
    tx: &mut Transaction<'_, Postgres>,
    identity: &crate::identities::Identity,
) -> Result<Option<(Uuid, String)>> {
    Ok(sqlx::query_as(
        "SELECT requester_id, linked_by FROM requester_identities
         WHERE issuer = $1 AND subject = $2",
    )
    .bind(&identity.issuer)
    .bind(&identity.subject)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Links the identity, at its first sign-in at `now`, by its verified `address`, to the requester
/// [`admit`] lets in with it; or why not.
async fn link(
    tx: &mut Transaction<'_, Postgres>,
    identity: &crate::identities::Identity,
    address: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<Uuid, ProviderRefusal>> {
    let name = crate::identities::provider_name(identity);
    let requester = match admit(tx, None, address, name, language, now).await? {
        Ok(requester) => requester,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let mut attempt = tx.begin().await?;
    let linking = sqlx::query(
        "INSERT INTO requester_identities (issuer, subject, requester_id, linked_by)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (issuer, subject) DO NOTHING",
    )
    .bind(&identity.issuer)
    .bind(&identity.subject)
    .bind(requester)
    .bind(address)
    .execute(&mut *attempt)
    .await;
    match linking {
        Ok(_) => attempt.commit().await?,
        Err(sqlx::Error::Database(error))
            if error.constraint() == Some(ONE_IDENTITY_PER_PROVIDER) =>
        {
            attempt.rollback().await?;
            return Ok(Err(ProviderRefusal::LinkedToAnotherIdentity));
        }
        Err(error) => return Err(error.into()),
    }
    // A first sign-in of the same identity at the same moment may have linked it first.
    let linked = linked_requester(tx, identity).await?;
    Ok(match linked {
        Some((linked_to, _)) if linked_to == requester => Ok(requester),
        _ => Err(ProviderRefusal::ChangedMeanwhile),
    })
}

/// Lets in again at `now` the `requester` an identity is linked to, by the address `linked_by`,
/// whatever address the provider gives now, so that changing it there locks nobody out; or why
/// not. Returns the address they sign in with, which replies to the tickets they open in the
/// portal go to, always one of theirs: `verified`, the provider's address it verified, when it is
/// theirs, else `linked_by` while it is theirs, else the first of theirs registered.
async fn sign_in_again(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
    verified: Option<&str>,
    linked_by: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<std::result::Result<String, ProviderRefusal>> {
    if let Err(refusal) = let_in(tx, requester, None, language, now).await? {
        return Ok(Err(refusal));
    }
    // Read with the requester locked, so that their addresses stay as read until the session is
    // open. A requester who has not departed has at least one.
    let address = address_signed_in_with(tx, requester, verified, linked_by).await?;
    Ok(address.ok_or(ProviderRefusal::ChangedMeanwhile))
}

/// The address `requester` is signed in with by an identity linked by `linked_by`: `verified`, the
/// one the provider verified, when it is theirs, else `linked_by` while it is theirs, else the
/// first of theirs registered.
async fn address_signed_in_with(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
    verified: Option<&str>,
    linked_by: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT address FROM requester_addresses WHERE requester_id = $1
         ORDER BY address IS NOT DISTINCT FROM $2 DESC, address = $3 DESC, created_at, address
         LIMIT 1",
    )
    .bind(requester)
    .bind(verified)
    .bind(linked_by)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Opens a session at `now` for the requester, signed in with `address` by an e-mail link.
/// Returns its token.
pub(crate) async fn open_session(
    db: impl sqlx::PgExecutor<'_>,
    requester: Uuid,
    address: &str,
    now: OffsetDateTime,
) -> Result<String> {
    let owner = SessionOwner::Requester {
        id: requester,
        address,
    };
    Ok(open_session_of(db, owner, OpenedWith::EmailLink, None, now).await?)
}

/// A requester signed in to the portal, as of the request.
#[derive(Debug, Clone)]
pub struct SignedInRequester {
    pub id: Uuid,
    /// The hash of their session's token, which finds the session again as it is by the time what
    /// they write is written.
    pub(crate) session: Vec<u8>,
    pub name: Option<String>,
    /// The address they signed in with, or go on with since it was taken from them
    /// ([`end_sign_ins_with`]).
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
    let hash = token_hash(token);
    // Name, address signed in with, customer's id and name, portal language.
    type Row = (Option<String>, String, Uuid, String, Option<Language>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT r.name, s.address, c.id, c.name, r.portal_language
         FROM requester_sessions s
         JOIN requesters r ON r.id = s.requester_id
         JOIN customers c ON c.id = r.customer_id
         WHERE s.token_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(name, address, customer_id, customer, language)| SignedInRequester {
            id: session.owner,
            session: hash,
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
/// again. Returns the ID token it kept when it was opened through the identity provider and still
/// live, for signing out there too: a session that had ended on its own ends only the portal's.
pub async fn sign_out(db: &PgPool, token: &str, limits: &SessionLimits) -> Result<Option<IdToken>> {
    Ok(end_session(db, SessionStore::Requesters, token, limits).await?)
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

/// Ends what was opened with `addresses`, which have just left `requester`, removed or passed to
/// another requester, in that same transaction, with the requester locked (docs/domain-rules.md,
/// "Portal"): the links sent to them are void, their e-mail with them if still queued, and the
/// requester's sessions opened with them end. A session opened through the identity provider for
/// requesters stays when the requester's identity is linked at `issuer`, the provider configured
/// now, as that identity leads to them whatever their address: it goes on with the address they
/// would sign in with there now, so that nothing is written from one no longer theirs.
pub(crate) async fn end_sign_ins_with(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
    addresses: &[String],
    issuer: Option<&str>,
) -> Result<()> {
    // Links before sessions, as switching the e-mail link off takes them. Whoever the links were
    // sent to: one sent before the address was this requester's too.
    sqlx::query("DELETE FROM portal_sign_in_links WHERE address = ANY($1)")
        .bind(addresses)
        .execute(&mut **tx)
        .await?;
    let linked_by: Option<String> = sqlx::query_scalar(
        "SELECT linked_by FROM requester_identities WHERE requester_id = $1 AND issuer = $2",
    )
    .bind(requester)
    .bind(issuer)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(linked_by) = linked_by
        && let Some(address) = address_signed_in_with(tx, requester, None, &linked_by).await?
    {
        sqlx::query(
            "UPDATE requester_sessions SET address = $3
             WHERE requester_id = $1 AND address = ANY($2) AND opened_with = 'openid_connect'",
        )
        .bind(requester)
        .bind(addresses)
        .bind(address)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query("DELETE FROM requester_sessions WHERE requester_id = $1 AND address = ANY($2)")
        .bind(requester)
        .bind(addresses)
        .execute(&mut **tx)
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
