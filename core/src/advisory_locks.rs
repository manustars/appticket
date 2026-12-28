//! The classes of the core's advisory locks, the first of the two keys `pg_advisory_xact_lock` takes:
//! one for each thing that takes its turn, listed here together so that none is given twice and
//! no two of them wait for each other. (An add-on's ticket references take their turn under a single
//! 64-bit key instead, which PostgreSQL keeps apart from these.)
//!
//! # The order of locks
//!
//! Two changes made at the same moment never each wait for the other as long as both take what they
//! lock, advisory locks and rows, in one order. A change skips the steps it does not need, and never
//! goes back to an earlier one:
//!
//! 1. The turns taken before anything else: the sign-in counts ([`SIGN_INS_OF_ACCOUNT`] before
//!    [`SIGN_INS_FROM_ADDRESS`], and so [`LINK_REQUESTS_OF_ACCOUNT`] before
//!    [`LINK_REQUESTS_FROM_ADDRESS`]), then the failures they count, and
//!    [`PROVIDER_SIGN_INS_FROM_ADDRESS`], each in a transaction that takes nothing else; an add-on's
//!    ticket reference as it opens a ticket; [`ADDON_NAMES`], then the add-ons and their undelivered
//!    events; an add-on's list of names or of conflicts, taken with nothing else.
//! 2. The settings of the installation (`installation_settings`): whoever changes them takes after
//!    them only the sessions and portal links that end with the change, so that a session being
//!    opened reads them when it is written, after whose it is.
//! 3. The message of the inbox an agent sorts.
//! 4. Customers, the one the message is attributed to included: one, or several after
//!    [`SEVERAL_CUSTOMERS`], by id, or in its files' order for an import, which takes that turn before
//!    anything else and sorts no message; then their external references and mail domains, a domain
//!    read for a new address after that address.
//! 5. Requesters with their addresses, after [`PORTAL_LINKS_TO_ONE`] when a portal link is sent to
//!    them; then their portal links, after [`PORTAL_LINKS_TO_DOMAIN`], and portal sessions; then key
//!    requesters.
//! 6. An asset link proposal being decided; sites and assets. A change to several of them holds their
//!    customer `FOR UPDATE`, under which their order among themselves is free; one to an asset alone,
//!    such as retiring it by hand, takes only that asset, and one that only refers to an asset takes
//!    it here, before any ticket.
//! 7. The Administrator role, for a change that takes an agent and roles, or several roles
//!    (`roles::lock_administrator_role`); then agents, by id, after [`FIRST_SIGN_INS`] when one signs in through
//!    an identity provider for the first time; then their roles, sessions and identities. An agent
//!    whom a change records, as the author of what they write or in the ticket's history, is taken
//!    here too (`agents::lock_signed_in`), and so are the assignees a change takes off tickets, whom
//!    the history names. One given to a ticket while its move waited for it is taken after the ticket,
//!    but not waited for: the move is refused instead (`tickets::hold_assignees`).
//! 8. Tickets, by number (their numbers follow the order they were opened in), a parent and its
//!    children included.
//! 9. What is written on tickets or after them: their history, deadlines, services, topics (of two
//!    changes of the list of topics that cross, one is refused, to be tried again), an add-on's
//!    references to assets, proposals closed with the change, the author's draft; the list of SLAs
//!    ([`SLAS`]), then the SLAs and their versions, or one SLA alone, shared, as it is chosen for a
//!    customer taken before; [`FIGURES_PER_AGENT`], with nothing else after the agent who turns
//!    them on or off; last the mailbox's cursor, after the message read.
//!
//! A ticket being opened takes no lock on the SLAs, and nor does one that moves to another customer or
//! changes priority: it reads its customer's, or its own, in the statement that writes the ticket
//! (`tickets::insert_opened`), and refers to a version, which nothing locks more than that.
//!
//! Writing a row that refers to another one locks that one too (`FOR KEY SHARE`), which waits only for
//! whoever holds it `FOR UPDATE`: what is written after the tickets refers to rows taken before
//! them. An update does so only for the references it changes, but the second update of a row in one
//! transaction does so for all of them: a ticket's customer, requester, assignee, parent and topic.
//! So **a ticket is written once** by a change that has not taken those: `worked_on_by_agent` is set
//! by the statement that changes the ticket, before the note or message that would set it.
//!
//! What is known to depart from this order still, where the database ends a circle by failing one of
//! the changes in it:
//!
//! - moving a ticket on its own takes its parent after the ticket, as it writes the ticket more
//!   than once;
//! - a ticket being closed takes the sites it keeps after it;
//! - an e-mail that opens a ticket takes the requester, then their customer;
//! - an address passing from a requester who departed from another customer is taken after the customer
//!   it passes to;
//! - discarding a proposal takes the proposal, then the agent;
//! - an import goes back to customers row by row, after the requesters, sites and assets of the rows
//!   before; when it is the one that fails, it is refused, to be run again.

use sqlx::PgConnection;

/// Password sign-ins as one account.
pub const SIGN_INS_OF_ACCOUNT: i32 = 1;
/// Password sign-ins from one network address.
pub const SIGN_INS_FROM_ADDRESS: i32 = 2;
/// Sign-ins through an identity provider setting out from one network address.
pub const PROVIDER_SIGN_INS_FROM_ADDRESS: i32 = 3;
/// First sign-ins through an identity provider.
pub const FIRST_SIGN_INS: i32 = 4;
/// Portal sign-in links to one e-mail address or requester.
pub const PORTAL_LINKS_TO_ONE: i32 = 5;
/// Requests for portal sign-in links for one account.
pub const LINK_REQUESTS_OF_ACCOUNT: i32 = 6;
/// Requests for portal sign-in links from one network address.
pub const LINK_REQUESTS_FROM_ADDRESS: i32 = 7;
/// Portal sign-in links to new addresses of one domain.
pub const PORTAL_LINKS_TO_DOMAIN: i32 = 8;
/// The names of add-ons: display names given and registrations.
pub const ADDON_NAMES: i32 = 9;
/// An import, alone, and the changes that lock several customers, together: these do not wait for one
/// another, only for the import, and it for them.
pub const SEVERAL_CUSTOMERS: i32 = 10;
/// The SLAs: every change of one, making, renaming, editing, making the default and retiring, so
/// that each reads the SLAs as the change before it left them. That is what keeps exactly one
/// default while any SLA exists, makes a name another SLA has just taken a refusal rather than an
/// error of the database, and gives the versions of an SLA their numbers one after the other.
pub const SLAS: i32 = 11;
/// Turning figures per agent on and off, so that each finds them as the one before it left them and
/// the record has no two in a row that did the same.
pub const FIGURES_PER_AGENT: i32 = 12;

/// Takes the turn of the class `class`, which has one for everything, until the transaction of `tx`
/// ends.
pub(crate) async fn take_the_turn(tx: &mut PgConnection, class: i32) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(class)
        .execute(tx)
        .await?;
    Ok(())
}

/// Takes the turn of `key` among those of the class `class` until the transaction of `tx` ends.
pub(crate) async fn take_turn(tx: &mut PgConnection, class: i32, key: &str) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2))")
        .bind(class)
        .bind(key)
        .execute(tx)
        .await?;
    Ok(())
}
