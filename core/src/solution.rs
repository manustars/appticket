//! The solution of a ticket (docs/domain-rules.md, "Tickets"): an agent resolves a ticket only with
//! its solution written, and a ticket is closed only once it is resolved.

use std::fmt;

use crate::error::Error;
use crate::ticket_history::Changer;
use crate::tickets::TicketState;

/// What is written on a ticket together with a change of its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    /// Nothing, by who is not asked for a solution: an add-on, or a message that joins the ticket.
    Unasked,
    /// A reply, sent as the change is made: the help desk sends mail.
    Reply,
    /// Nothing, by an agent.
    Nothing(OutgoingMail),
    /// An internal note.
    Note(OutgoingMail),
    /// Anything goes, as before the solution was asked for: for the tests of tickets that were
    /// resolved or closed then.
    #[cfg(test)]
    AsBefore,
}

/// Whether the help desk sends mail, and so replies: whether it has an address to send from. While its
/// mail server does not answer, or is not set, replies wait in the outbox, and it sends mail all the
/// same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutgoingMail {
    Configured,
    NotConfigured,
}

/// Why a ticket is not resolved, or not closed, as asked: each has a code in the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolutionRefused {
    /// The ticket has a requester, and no reply was written with the change.
    NoReply,
    /// The ticket has nobody to reply to, and no internal note was written with the change.
    NoNote,
    /// The ticket has a requester, but the help desk sends no mail, and no internal note was written
    /// with the change.
    NoNoteWithoutMail,
    /// The ticket was to be closed, and is not resolved.
    NotResolved,
}

impl fmt::Display for SolutionRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SolutionRefused::NoReply => {
                "a ticket is resolved with its solution: write it in a reply to the requester \
                 that sets the ticket to resolved"
            }
            SolutionRefused::NoNote => {
                "a ticket is resolved with its solution: this one has no requester to reply to, so \
                 write it in an internal note that resolves the ticket"
            }
            SolutionRefused::NoNoteWithoutMail => {
                "a ticket is resolved with its solution: this help desk sends no mail, so write it \
                 in an internal note that resolves the ticket"
            }
            SolutionRefused::NotResolved => {
                "only a resolved ticket is closed: resolve it first, with its solution"
            }
        })
    }
}

impl From<SolutionRefused> for Error {
    fn from(why: SolutionRefused) -> Error {
        Error::Solution(why)
    }
}

/// Whether `by` moves a ticket from one state to another with `written`. `reachable` is whether it
/// has a requester with an address to reply to: the solution is a reply to them where the help desk
/// sends mail, and otherwise an internal note. Every change of state is judged here, under the
/// lock on the ticket; whoever is not named does not resolve.
pub(crate) fn judge(
    by: Changer,
    from: TicketState,
    to: TicketState,
    written: Written,
    reachable: bool,
) -> Result<(), SolutionRefused> {
    #[cfg(test)]
    if written == Written::AsBefore {
        return Ok(());
    }
    if from == to {
        return Ok(());
    }
    use OutgoingMail::NotConfigured;
    let no_mail = matches!(
        written,
        Written::Nothing(NotConfigured) | Written::Note(NotConfigured)
    );
    let replies = reachable && !no_mail;
    match (to, by, written) {
        (TicketState::Open | TicketState::Waiting, _, _) => Ok(()),
        (TicketState::Closed, _, _) if from == TicketState::Resolved => Ok(()),
        (TicketState::Closed, _, _) => Err(SolutionRefused::NotResolved),
        // An add-on resolves the tickets it opened without a text.
        (TicketState::Resolved, Changer::Addon(_), _) => Ok(()),
        (TicketState::Resolved, Changer::Agent(_), Written::Reply) => Ok(()),
        (TicketState::Resolved, Changer::Agent(_), Written::Note(_)) if !replies => Ok(()),
        (TicketState::Resolved, _, _) if replies => Err(SolutionRefused::NoReply),
        (TicketState::Resolved, _, _) if reachable => Err(SolutionRefused::NoNoteWithoutMail),
        (TicketState::Resolved, _, _) => Err(SolutionRefused::NoNote),
    }
}
