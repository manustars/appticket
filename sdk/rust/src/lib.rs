//! Building blocks for add-ons of the help desk core, following the contract in `sdk/README.md`:
//!
//! - [`events`]: the envelope the core posts to `<url>/events` and the typed data of each kind;
//! - [`signature`]: checking the `hd-signature` of an event before trusting its body;
//! - [`Client`]: the add-on API, called with the add-on's token;
//! - [`proposals`]: what an add-on can propose to the agents;
//! - [`tickets`]: the tickets an add-on opens;
//! - [`names`]: the names of the add-on's system that agents pick external references from;
//! - [`coverage`]: who covers each of those names, from the customers' external references, and
//!   where a thing of the system goes from the names it is in;
//! - [`conflicts`]: the conflicts the add-on reports, which those who manage add-ons read in its
//!   state, and the sentences of those between customers;
//! - [`catalog`]: the round with which an add-on brings the catalog in line with its system;
//! - [`live_details`]: what the add-on answers when the core asks for an asset's live details,
//!   with typed values (problems, measures, times and standard measures) and the contract's
//!   limits checked before answering;
//! - [`remote_access`]: the views of an asset an add-on offers, the link it answers the core's
//!   request with or its refusal, and [`Client::end_remote_session`] to say a session ended;
//! - [`asset_states`]: what an add-on that offers the bulk read answers when the core asks for the
//!   state of all its assets at once, and the limits the core takes it within;
//! - `server` (feature `axum`): a ready `/events` endpoint that verifies events for a handler,
//!   a ready `/assets/{reference}` endpoint that verifies the core's reads of live details, with
//!   or without typed values, and does not send what the core would refuse, for
//!   an add-on that offers remote access, one that also answers the core's verified requests for a
//!   link, and for one that offers the bulk read, a ready `/assets` endpoint that verifies the
//!   core's reads and keeps the answer within the contract.

pub mod api;
pub mod asset_states;
pub mod catalog;
mod client;
pub mod conflicts;
pub mod coverage;
pub mod events;
pub mod live_details;
pub mod names;
pub mod proposals;
pub mod remote_access;
#[cfg(feature = "axum")]
pub mod server;
pub mod signature;
pub mod tickets;

pub use client::{Client, Error, http_client};
pub use conflicts::Conflict;
pub use events::{
    Envelope, Event, MessageReceived, StateChangedBy, TicketOpened, TicketStateChanged,
    WaitingReason,
};
pub use live_details::{DetailState, Field, Link, LiveDetails};
pub use names::{SystemName, SystemNames};
pub use proposals::{Content, Rationale, Target, Triage};
pub use signature::{Verifier, VerifyError};
pub use tickets::{NewTicket, OpenedTicket};
