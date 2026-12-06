//! Errors of the domain operations, independent of how they are reached (HTTP, command line).

use std::fmt;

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
    Internal(anyhow::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn rule<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Rule(why.into()))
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
            Error::Internal(error) => write!(f, "{error:#}"),
        }
    }
}
