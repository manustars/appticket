//! Errors of the domain operations, independent of how they are reached (HTTP, command line).

use std::fmt;

use crate::slas::SlaRefused;
use crate::solution::SolutionRefused;
use crate::waiting::WaitingRefused;

#[derive(Debug)]
pub enum Error {
    /// The named thing does not exist.
    NotFound(&'static str),
    /// The operation would break a rule of docs/domain-rules.md; the text says which. Like that of
    /// `Forbidden`, it never starts with a name or other data, as the API capitalises every
    /// error it answers ("the asset mac-03 is offline", never "mac-03 is offline"; see
    /// `http::sentence`).
    Rule(String),
    /// The agent's role does not allow it, or it needs access to all customers, which the agent
    /// does not have; the text says what, starting with a word as `Rule`'s does.
    Forbidden(String),
    /// The agent is limited to some customers and gives one of their requesters an address nobody
    /// has, outside the mail domains registered on that customer (ADR 0012): the same whatever the
    /// address is, so that it tells nothing of other customers' domains.
    AddressOutsideDomains,
    /// The ticket is not put in Waiting as asked: a rule as `Rule`, with a code in the API.
    Waiting(WaitingRefused),
    /// The ticket is not resolved or closed as asked: a rule as `Rule`, with a code in the API.
    Solution(SolutionRefused),
    /// The SLA, the installation's settings that go with the SLAs or a customer's own values do not
    /// change as asked: a rule as `Rule`, with a code in the API.
    Sla(SlaRefused),
    /// The session the agent asked from has ended since: they are no longer signed in.
    SessionEnded,
    Internal(anyhow::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn rule<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Rule(why.into()))
}

/// Whether the database stopped a write because it crossed another change made at the same time:
/// a deadlock (40P01) or, under a stricter isolation, a serialization failure (40001), which the
/// database ends by stopping one of them. Such a write is refused as a rule, to be tried again on
/// the data as it is now, rather than answered as an internal error; the caller logs what the
/// database said, should a bug of the core hide behind it.
pub fn crossed_another_change(e: &dyn sqlx::error::DatabaseError) -> bool {
    matches!(e.code().as_deref(), Some("40P01" | "40001"))
}

impl Error {
    /// The error for a caller that works with `anyhow`: an internal error as it came, so that the
    /// database error inside it can still be told apart.
    pub fn into_anyhow(self) -> anyhow::Error {
        match self {
            Error::Internal(error) => error,
            other => anyhow::anyhow!("{other}"),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(error: E) -> Self {
        Error::Internal(error.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(what) => write!(f, "{what} not found"),
            Error::Rule(why) | Error::Forbidden(why) => f.write_str(why),
            Error::AddressOutsideDomains => f.write_str(
                "only an agent with access to all customers can register an address outside the \
                 customer's mail domains",
            ),
            Error::Waiting(why) => write!(f, "{why}"),
            Error::Solution(why) => write!(f, "{why}"),
            Error::Sla(why) => write!(f, "{why}"),
            Error::SessionEnded => f.write_str("the session has ended"),
            Error::Internal(error) => write!(f, "{error:#}"),
        }
    }
}
