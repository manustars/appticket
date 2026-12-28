//! What a ticket waits for (docs/domain-rules.md, "Tickets"; ADR 0020): a ticket is put in Waiting
//! only with a waiting reason, from a list the product defines, and has one only while it waits.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize, Serializer};
use time::Date;
use utoipa::ToSchema;

use crate::error::{Error, Result, rule};
use crate::slas::{written_day, year_month_day};
use crate::tickets::TicketState;

/// Why a ticket is waiting: for the `customer`, for a supplier or another `third_party`, or for an
/// `agreed_intervention`, one agreed for a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum WaitingReason {
    Customer,
    ThirdParty,
    AgreedIntervention,
}

/// A waiting reason with what it needs: only an agreed intervention has a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    Customer,
    ThirdParty,
    AgreedIntervention(Date),
}

impl Waiting {
    pub fn reason(self) -> WaitingReason {
        match self {
            Waiting::Customer => WaitingReason::Customer,
            Waiting::ThirdParty => WaitingReason::ThirdParty,
            Waiting::AgreedIntervention(_) => WaitingReason::AgreedIntervention,
        }
    }

    pub fn agreed_date(self) -> Option<Date> {
        match self {
            Waiting::AgreedIntervention(date) => Some(date),
            Waiting::Customer | Waiting::ThirdParty => None,
        }
    }
}

/// How a waiting ticket stands with the date of its agreed intervention: `today` on the day itself,
/// `passed` from the day after it. The ticket stays waiting all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgreedDateReached {
    Today,
    Passed,
}

impl AgreedDateReached {
    /// How `agreed` stands on `today`, the installation's day (`slas::today_if_known`): none for a
    /// later day, for a ticket without a date and while which day it is cannot be told. The order of
    /// the bench, whose queries compare the two themselves, goes by the same.
    pub fn on(agreed: Option<Date>, today: Option<Date>) -> Option<AgreedDateReached> {
        match agreed?.cmp(&today?) {
            Ordering::Less => Some(AgreedDateReached::Passed),
            Ordering::Equal => Some(AgreedDateReached::Today),
            Ordering::Greater => None,
        }
    }
}

/// A state a ticket is moved to: to Waiting never without saying what for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewState {
    Open,
    Waiting(Waiting),
    Resolved,
    Closed,
}

impl NewState {
    /// The state `state` as an agent asks for it, with the waiting reason and the date they give,
    /// written as year, month and day. Whether the date is past is not looked at here.
    pub fn asked(
        state: TicketState,
        reason: Option<WaitingReason>,
        agreed_date: Option<&str>,
    ) -> Result<NewState> {
        if state != TicketState::Waiting && (reason.is_some() || agreed_date.is_some()) {
            return rule("only a waiting ticket has a waiting reason or the date of one");
        }
        let agreed = reason == Some(WaitingReason::AgreedIntervention);
        if reason.is_some() && !agreed && agreed_date.is_some() {
            return rule("only an intervention agreed for a date has a date");
        }
        Ok(match (state, reason) {
            (TicketState::Open, _) => NewState::Open,
            (TicketState::Resolved, _) => NewState::Resolved,
            (TicketState::Closed, _) => NewState::Closed,
            (TicketState::Waiting, None) => return Err(WaitingRefused::NoReason.into()),
            (TicketState::Waiting, Some(WaitingReason::Customer)) => {
                NewState::Waiting(Waiting::Customer)
            }
            (TicketState::Waiting, Some(WaitingReason::ThirdParty)) => {
                NewState::Waiting(Waiting::ThirdParty)
            }
            (TicketState::Waiting, Some(WaitingReason::AgreedIntervention)) => {
                let date = agreed_date.ok_or(WaitingRefused::NoDate)?;
                let date = year_month_day(date).ok_or_else(|| {
                    Error::Rule(
                        "the date of an agreed intervention is written as year, month and day, \
                         such as 2027-06-29, and is a day of the calendar"
                            .to_owned(),
                    )
                })?;
                NewState::Waiting(Waiting::AgreedIntervention(date))
            }
        })
    }

    /// The state `state` a reply moves its ticket to: one that leaves the ticket waiting means
    /// waiting for the customer, who has been answered.
    pub fn after_a_reply(state: TicketState) -> NewState {
        match state {
            TicketState::Open => NewState::Open,
            TicketState::Waiting => NewState::Waiting(Waiting::Customer),
            TicketState::Resolved => NewState::Resolved,
            TicketState::Closed => NewState::Closed,
        }
    }

    pub fn state(self) -> TicketState {
        match self {
            NewState::Open => TicketState::Open,
            NewState::Waiting(_) => TicketState::Waiting,
            NewState::Resolved => TicketState::Resolved,
            NewState::Closed => TicketState::Closed,
        }
    }

    /// What the ticket waits for in this state, if it does.
    pub fn waiting(self) -> Option<Waiting> {
        match self {
            NewState::Waiting(waiting) => Some(waiting),
            NewState::Open | NewState::Resolved | NewState::Closed => None,
        }
    }
}

/// Why a ticket is not put in Waiting, or what it waits for not changed, as asked: each has a code
/// of its own in the API, for whoever asks to know what to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingRefused {
    /// No waiting reason was given.
    NoReason,
    /// An agreed intervention without its date.
    NoDate,
    /// The date is before today, by the installation's time zone.
    PastDate,
    /// The change was asked for only if the ticket still waits, and it waits no longer.
    NotWaiting,
}

impl fmt::Display for WaitingRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WaitingRefused::NoReason => {
                "a ticket is put in waiting only with a reason: say whether it waits for the \
                 customer, for a supplier or another third party, or for an intervention agreed \
                 for a date"
            }
            WaitingRefused::NoDate => "an intervention agreed for a date needs the date",
            WaitingRefused::PastDate => {
                "the date of the agreed intervention is past: choose today or a later day"
            }
            WaitingRefused::NotWaiting => {
                "the ticket is no longer waiting, so it was left as it is"
            }
        })
    }
}

impl From<WaitingRefused> for Error {
    fn from(why: WaitingRefused) -> Error {
        Error::Waiting(why)
    }
}

/// Writes the date of an agreed intervention, if any, as year, month and day.
pub fn agreed_date_as_written<S: Serializer>(
    date: &Option<Date>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    date.map(written_day).serialize(serializer)
}
