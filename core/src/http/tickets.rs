use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::directory::AgentEntry;
use super::{ApiError, AppState, Problem, optional_id};
use crate::asset_states;
use crate::auth::SignedIn;
use crate::catalog;
use crate::error::Error;
use crate::requesters::SiteRef;
use crate::roles::Permission;
use crate::slas::{self, TicketSla, written_day, year_month_day};
use crate::solution::{OutgoingMail, SolutionRefused};
use crate::ticket_deadlines::{self, Risk, TicketDeadline};
use crate::ticket_history::{self, TicketChange};
use crate::tickets::{
    self, AgentTicket, Moved, Priority, RequesterMove, TicketOrigin, TicketState,
};
use crate::topics::{self, TicketTopic};
use crate::waiting::{AgreedDateReached, NewState, WaitingReason, agreed_date_as_written};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_tickets, open_ticket))
        .routes(routes!(my_open_count))
        .routes(routes!(at_risk_count))
        .routes(routes!(get_ticket))
        .routes(routes!(get_history))
        .routes(routes!(add_note))
        .routes(routes!(reply))
        .routes(routes!(set_state))
        .routes(routes!(set_priority))
        .routes(routes!(set_topic))
        .routes(routes!(get_draft, save_draft))
        .routes(routes!(accept_proposal))
        .routes(routes!(discard_proposal))
        .routes(routes!(set_assignee))
        .routes(routes!(assignable_agents))
        .routes(routes!(move_ticket))
        .routes(routes!(set_parent, clear_parent))
        .routes(routes!(resolve_children))
        .routes(routes!(announce))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct TicketSummary {
    id: Uuid,
    /// The number agents and requesters see.
    number: i64,
    title: String,
    state: TicketState,
    priority: Priority,
    #[serde(skip)]
    topic_id: Option<Uuid>,
    /// What the ticket is about, from the list of topics; none until an agent gives it one.
    #[sqlx(skip)]
    topic: Option<TicketTopic>,
    customer_name: String,
    /// The address a reply goes to: the one the requester last wrote from on the ticket, else the
    /// one an agent last picked there, else the first they registered.
    requester_email: Option<String>,
    /// The requester's name, when the ticket has a requester and they have one.
    requester_name: Option<String>,
    /// The ticket's requester has left their customer.
    requester_departed: bool,
    assignee_name: Option<String>,
    /// How the ticket came to be.
    origin: TicketOrigin,
    /// What a waiting ticket waits for; none in any other state.
    waiting_reason: Option<WaitingReason>,
    /// The day the intervention the ticket waits for is agreed for, as year, month and day; none
    /// with any other reason.
    #[serde(serialize_with = "agreed_date_as_written")]
    #[schema(value_type = Option<String>, format = Date)]
    agreed_date: Option<Date>,
    /// Whether that day has come, by the installation's time zone: `today`, or `passed` from the day
    /// after it; null for a later day, and while the core does not know the time zone.
    #[sqlx(skip)]
    agreed_date_reached: Option<AgreedDateReached>,
    /// The add-on that opened the ticket, if one did.
    opened_by_addon: Option<String>,
    /// The display name that add-on gave, if any: agents read it in place of its name.
    opened_by_addon_display_name: Option<String>,
    /// One of the ticket's assets has a problem: its asset state is `problem` in the list of
    /// assets now, from the same bulk reads of the add-ons, for which this list waits no longer
    /// than that one does. False when none has, and when the add-ons that would say so do not
    /// answer, do not offer the read or are switched off.
    #[sqlx(skip)]
    asset_problem: bool,
    /// The sites the ticket is at: those of the assets it links, else its requester's; a closed
    /// ticket stays at the sites it was at when it was closed. By name.
    #[sqlx(skip)]
    sites: Vec<SiteRef>,
    /// The SLA the ticket took from its customer when it was opened or, since, when it moved to
    /// another one, in the version it read in then or when the ticket's priority last changed; none
    /// when the customer had none, and never one on a ticket an add-on opened.
    #[sqlx(skip)]
    sla: Option<TicketSla>,
    /// The ticket's deadlines, as they stand now: the first response's, on a ticket from mail or
    /// from the portal, and the solution's, each when its SLA gives the ticket's priority a time for
    /// it. A change of priority, or a move to another customer, replaces those that have not ended,
    /// and the solution's of a resolved ticket once it is reopened or put in Waiting. One replaced,
    /// or not ended when the ticket was closed, is given only if it was missed: there can then be
    /// several of a kind, in the order they started in, of which at most the last has not ended.
    #[sqlx(skip)]
    deadlines: Vec<TicketDeadline>,
    /// When the ticket was opened.
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    /// Since when it is the turn the state says. On an open ticket, since when the help desk owes
    /// the next step: the last of its opening, its return to Open and the last message received on
    /// it, an automatic one that joined it by itself aside; an agent's reply does not change it.
    /// On a waiting ticket, since when it waits; on a resolved or closed one, when it was resolved
    /// or closed.
    #[serde(with = "time::serde::rfc3339")]
    turn_since: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

/// Which tickets to list, in which order and from where. Every filter is optional; together they
/// all apply.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TicketFilter {
    /// Comma-separated states, e.g. `open,waiting`.
    state: Option<String>,
    /// `me` (the signed-in agent), `none` (unassigned) or an agent's id.
    assignee: Option<String>,
    /// A customer's id.
    customer: Option<String>,
    /// A requester's id.
    requester: Option<String>,
    /// A site's id, retired ones included: the tickets at that site.
    site: Option<String>,
    /// An asset's id, retired ones included: the tickets linking that asset.
    asset: Option<String>,
    /// A topic's id, retired ones included: the tickets that have that topic or any topic under it.
    topic: Option<String>,
    /// Text found in the title, any of the requester's addresses or the customer's name; `#12` or
    /// `12` also finds ticket 12.
    q: Option<String>,
    /// `true` for only the tickets at risk now: open or waiting, with a deadline that is at risk, or
    /// missed and not ended yet. `at-risk-count` says how many they are.
    // A string parsed by the handler, so that a bad value is refused with a Problem body.
    #[param(value_type = Option<bool>)]
    at_risk: Option<String>,
    /// `updated`, the last changed first, which is the order when none is asked for; or `bench`,
    /// whose turn it is: open tickets by the longest wait, then waiting ones by the longest wait,
    /// then resolved ones by the latest, then closed ones by the latest, each by `turn_since`. The
    /// waiting ones whose agreed date has passed come before the other waiting ones, the earliest
    /// date first.
    // The order and the size are strings parsed by the handler, so that a bad value is refused
    // with a Problem body; the specification still says what they are.
    #[param(inline, value_type = Option<ListOrder>)]
    order: Option<String>,
    /// How many tickets a page holds at most, from 1 to 200; 200 when omitted.
    #[param(value_type = Option<i64>, minimum = 1, maximum = 200)]
    limit: Option<String>,
    /// Where the page starts: the `hd-next-cursor` the page before answered with, asked with the
    /// same order. None for the first page.
    cursor: Option<String>,
}

/// The states a `state` filter names, comma-separated as `open,waiting`; none for no filter or an
/// empty one. Refused when it names a state tickets do not have.
pub(super) fn states(filter: Option<&str>) -> Result<Option<Vec<TicketState>>, ApiError> {
    use serde::de::{IntoDeserializer, value::Error};
    match filter.map(str::trim) {
        None | Some("") => Ok(None),
        Some(list) => list
            .split(',')
            .map(str::trim)
            .map(|s| {
                TicketState::deserialize(IntoDeserializer::<Error>::into_deserializer(s))
                    .map_err(|_| ApiError::BadRequest(format!("unknown ticket state {s:?}")))
            })
            .collect::<Result<_, _>>()
            .map(Some),
    }
}

/// The header in which a page of the ticket list gives the cursor of the next page.
pub const NEXT_CURSOR_HEADER: &str = "hd-next-cursor";

/// The most tickets a page of the list holds, and how many it holds when no size is asked for.
const PAGE_LIMIT: u16 = 200;

/// Whether the `at_risk` parameter asks for the tickets at risk alone.
fn only_at_risk(filter: Option<&str>) -> Result<bool, ApiError> {
    match filter.map(str::trim) {
        None | Some("" | "false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(ApiError::BadRequest(
            "the filter at_risk must be true or false".into(),
        )),
    }
}

/// The size of a page the `limit` parameter asks for.
fn page_limit(limit: Option<&str>) -> Result<u16, ApiError> {
    match limit.map(str::trim) {
        None | Some("") => Ok(PAGE_LIMIT),
        Some(limit) => match limit.parse() {
            Ok(limit) if (1..=PAGE_LIMIT).contains(&limit) => Ok(limit),
            _ => Err(ApiError::BadRequest(format!(
                "the size of a page, limit, must be a number from 1 to {PAGE_LIMIT}"
            ))),
        },
    }
}

/// The orders the ticket list is read in. Each ends with the ticket's number, so that tickets of
/// the same instant keep one place and a page starts right after the ticket the one before ended
/// with.
#[derive(Clone, Copy, PartialEq, Eq, ToSchema)]
#[schema(rename_all = "lowercase")]
enum ListOrder {
    /// The last changed first.
    Updated,
    /// Whose turn it is: by group, and in each group by `turn_since`, but for the waiting tickets
    /// whose agreed date has passed, which come first in theirs, by that date.
    Bench,
}

impl ListOrder {
    fn asked(order: Option<&str>) -> Result<ListOrder, ApiError> {
        match order.map(str::trim) {
            None | Some("" | UPDATED) => Ok(ListOrder::Updated),
            Some(BENCH) => Ok(ListOrder::Bench),
            Some(_) => Err(ApiError::BadRequest(
                "the order must be updated or bench".into(),
            )),
        }
    }
}

/// The orders as the `order` parameter names them, and as a cursor says which one it is of.
const UPDATED: &str = "updated";
const BENCH: &str = "bench";

/// The groups of the bench: a ticket's state says its group.
const GROUPS: [TicketState; 4] = [
    TicketState::Open,
    TicketState::Waiting,
    TicketState::Resolved,
    TicketState::Closed,
];

/// A group of the bench as a cursor names it.
fn group_name(group: TicketState) -> &'static str {
    match group {
        TicketState::Open => "open",
        TicketState::Waiting => "waiting",
        TicketState::Resolved => "resolved",
        TicketState::Closed => "closed",
    }
}

/// A place in the list in one of its orders: that of the last ticket of a page, after which the
/// next page starts. It says nothing of which tickets are listed: every page is narrowed by the
/// filters and the customer access of its own request, so that a cursor made up or given to
/// someone else reads nothing more than a first page would.
enum Place {
    /// In the list's own order: when the ticket last changed, and its number.
    Updated {
        updated_at: OffsetDateTime,
        number: i64,
    },
    /// In the order of the bench.
    Bench {
        /// The installation's day as the reading began, by which an agreed date has passed or not on
        /// every page of it: a day that ends between two pages moves no ticket. None when nothing has
        /// passed: while the core does not know the time zone, and for a cursor of a core from
        /// before such tickets came first, whose reading goes on in the order it began in.
        day: Option<Date>,
        /// The agreed date of a ticket among those whose date has passed.
        passed: Option<Date>,
        turn: Turn,
    },
}

/// A place among the tickets by their turn: the ticket's group, which its state says, since when it
/// is its turn, and its number.
#[derive(Clone, Copy)]
struct Turn {
    group: TicketState,
    since: OffsetDateTime,
    number: i64,
}

impl Turn {
    /// The place before every ticket of `group`, open or waiting: no ticket's turn is of before 1970,
    /// and numbers start from 1.
    fn before_all(group: TicketState) -> Turn {
        Turn {
            group,
            since: OffsetDateTime::UNIX_EPOCH,
            number: 0,
        }
    }
}

/// What a cursor starts with, so that one written in another way later is told apart: the second is
/// that of the bench with its day.
const CURSOR_VERSION: &str = "1";
const CURSOR_WITH_DAY: &str = "2";

/// What a cursor names in place of a group for a ticket whose agreed date has passed.
const PASSED: &str = "passed";

impl Place {
    /// The place of `ticket` in `order`, in a reading of the bench that began on `day`.
    fn of(ticket: &TicketSummary, order: ListOrder, day: Option<Date>) -> Place {
        match order {
            ListOrder::Updated => Place::Updated {
                updated_at: ticket.updated_at,
                number: ticket.number,
            },
            ListOrder::Bench => Place::Bench {
                day,
                passed: match AgreedDateReached::on(ticket.agreed_date, day) {
                    Some(AgreedDateReached::Passed) => ticket.agreed_date,
                    Some(AgreedDateReached::Today) | None => None,
                },
                turn: Turn {
                    group: ticket.state,
                    since: ticket.turn_since,
                    number: ticket.number,
                },
            },
        }
    }

    /// The order the place is of.
    fn order(&self) -> ListOrder {
        match self {
            Place::Updated { .. } => ListOrder::Updated,
            Place::Bench { .. } => ListOrder::Bench,
        }
    }

    /// The place as a cursor: its parts in hexadecimal, for clients to give back as they got it.
    fn cursor(&self) -> String {
        // In microseconds, the most the database keeps. Both instants are ones the database
        // took from its own clock, so none is before 1970 and no sign is written; `asked` reads
        // none.
        let micros = |instant: &OffsetDateTime| instant.unix_timestamp_nanos() / 1000;
        hex::encode(match self {
            Place::Updated { updated_at, number } => {
                format!("{CURSOR_VERSION}:{UPDATED}:{}:{number}", micros(updated_at))
            }
            Place::Bench { day, passed, turn } => {
                let from = match day {
                    Some(day) => format!("{CURSOR_WITH_DAY}:{BENCH}:{}", written_day(*day)),
                    None => format!("{CURSOR_VERSION}:{BENCH}"),
                };
                let group = match passed {
                    Some(date) => format!("{PASSED}:{}", written_day(*date)),
                    None => group_name(turn.group).to_owned(),
                };
                format!("{from}:{group}:{}:{}", micros(&turn.since), turn.number)
            }
        })
    }

    /// The place a cursor asked with `order` says; none without a cursor. Refused when the list
    /// gave no such cursor, or gave it in the other order.
    fn asked(cursor: Option<&str>, order: ListOrder) -> Result<Option<Place>, ApiError> {
        let cursor = match cursor.map(str::trim) {
            None | Some("") => return Ok(None),
            Some(cursor) => cursor,
        };
        let unknown = || {
            ApiError::BadRequest(
                "the cursor is not one the list gave: read the list again from its first page, \
                 without a cursor"
                    .into(),
            )
        };
        let text = hex::decode(cursor)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(unknown)?;
        let place = Place::read(&text).ok_or_else(unknown)?;
        if place.order() != order {
            return Err(ApiError::BadRequest(
                "the cursor is of the list in another order: read the list again from its first \
                 page, without a cursor"
                    .into(),
            ));
        }
        Ok(Some(place))
    }

    /// The place `text` says, as [`Place::cursor`] writes it, before the hexadecimal.
    fn read(text: &str) -> Option<Place> {
        // Only what `cursor` writes is read: digits, as it writes them, and an instant the
        // database could not hold is refused here, not by the database.
        let digits = |text: &&str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let instant = |micros: &str| {
            Some(micros)
                .filter(digits)
                .and_then(|micros| micros.parse::<i128>().ok())
                .and_then(|micros| micros.checked_mul(1000))
                .and_then(|nanos| OffsetDateTime::from_unix_timestamp_nanos(nanos).ok())
        };
        let number = |number: &str| {
            Some(number)
                .filter(digits)
                .and_then(|number| number.parse::<i64>().ok())
        };
        let turn = |group: &str, since: &str, n: &str| {
            Some(Turn {
                group: GROUPS
                    .into_iter()
                    .find(|state| group_name(*state) == group)?,
                since: instant(since)?,
                number: number(n)?,
            })
        };
        let parts: Vec<&str> = text.split(':').collect();
        Some(match parts[..] {
            [CURSOR_VERSION, UPDATED, at, n] => Place::Updated {
                updated_at: instant(at)?,
                number: number(n)?,
            },
            [CURSOR_VERSION, BENCH, group, since, n] => Place::Bench {
                day: None,
                passed: None,
                turn: turn(group, since, n)?,
            },
            [CURSOR_WITH_DAY, BENCH, day, PASSED, date, since, n] => {
                let (day, date) = (year_month_day(day)?, year_month_day(date)?);
                if date >= day {
                    return None;
                }
                Place::Bench {
                    day: Some(day),
                    passed: Some(date),
                    turn: turn(group_name(TicketState::Waiting), since, n)?,
                }
            }
            [CURSOR_WITH_DAY, BENCH, day, group, since, n] => Place::Bench {
                day: Some(year_month_day(day)?),
                passed: None,
                turn: turn(group, since, n)?,
            },
            _ => return None,
        })
    }
}

/// A stretch of the list, from a place on, that the database finds by one index. All but `Passed`
/// it also reads in the order of that index.
enum Stretch {
    /// The whole list, the last changed first, after the ticket last changed then with that number.
    Updated(Option<(OffsetDateTime, i64)>),
    /// The whole order of the bench by each ticket's turn, which it is while nothing has passed.
    ByTurn(Option<Turn>),
    /// The open tickets, before the waiting ones.
    Open(Turn),
    /// The waiting tickets whose agreed date has passed on `day`, by that date, then by the longest
    /// wait; after the one of that date and turn. The index is of the date alone: they are sorted.
    Passed { day: Date, date: Date, turn: Turn },
    /// The other waiting tickets and the groups after them.
    NotPassed { day: Date, after: Turn },
}

/// What of the list there is after a place, or from its start, a stretch after the other. `day` is
/// the one a reading of the bench began on, and `states` the states asked for.
fn stretches(
    order: ListOrder,
    after: Option<Place>,
    day: Option<Date>,
    states: Option<&[TicketState]>,
) -> Vec<Stretch> {
    let (passed, turn) = match after {
        Some(Place::Updated { updated_at, number }) => {
            return vec![Stretch::Updated(Some((updated_at, number)))];
        }
        None if order == ListOrder::Updated => return vec![Stretch::Updated(None)],
        None => (None, None),
        Some(Place::Bench { passed, turn, .. }) => (passed, Some(turn)),
    };
    let asked = |state| states.is_none_or(|states| states.contains(&state));
    let waiting = Turn::before_all(TicketState::Waiting);
    // Only a waiting ticket has an agreed date.
    let Some(day) = day.filter(|_| asked(TicketState::Waiting)) else {
        // Those whose date has passed are the first waiting ones.
        return vec![Stretch::ByTurn(if passed.is_some() {
            Some(waiting)
        } else {
            turn
        })];
    };
    let first_passed = Stretch::Passed {
        day,
        // No date was agreed before that day.
        date: waiting.since.date(),
        turn: waiting,
    };
    let the_others = Stretch::NotPassed {
        day,
        after: waiting,
    };
    match (passed, turn) {
        (Some(date), Some(turn)) => vec![Stretch::Passed { day, date, turn }, the_others],
        (None, Some(after)) if after.group != TicketState::Open => {
            vec![Stretch::NotPassed { day, after }]
        }
        (_, after) if asked(TicketState::Open) => {
            let after = after.unwrap_or(Turn::before_all(TicketState::Open));
            vec![Stretch::Open(after), first_passed, the_others]
        }
        _ => vec![first_passed, the_others],
    }
}

/// What the order of the bench ascends by, an interval: the wait of an open ticket, the longest
/// first; then, a million days on, that of a waiting one, but for those whose agreed date has passed
/// (`Stretch::Passed`), which this order cannot tell; then, as far on again, how long ago a
/// ticket was resolved, the latest first; then how long ago one was closed. One value and not the
/// group followed by the wait, so that the database knows how many tickets come after a place:
/// of a comparison of rows it weighs the first part only. `$group` is the state that says the
/// group and `$turn_since` the instant. For the ticket `t` it is the very expression of the index
/// `tickets_bench_order` (migration 0072), which gives this order only while they are the same.
///
/// The four groups stay apart while every `turn_since` is within 500,000 days of the year 2000,
/// which is until the year 3369: each group then spans less than the million days to the next.
/// That is enough, as `turn_since` is only ever an instant the core or the database took from
/// its clock.
macro_rules! bench_place {
    ($group:literal, $turn_since:literal) => {
        concat!(
            "(CASE ",
            $group,
            " WHEN 'open' THEN ",
            $turn_since,
            " - timestamptz '2000-01-01 00:00:00+00' WHEN 'waiting' THEN ",
            $turn_since,
            " - timestamptz '2000-01-01 00:00:00+00' + interval '1000000 days'",
            " WHEN 'resolved' THEN timestamptz '2000-01-01 00:00:00+00' - ",
            $turn_since,
            " + interval '2000000 days' ELSE timestamptz '2000-01-01 00:00:00+00' - ",
            $turn_since,
            " + interval '3000000 days' END)"
        )
    };
}

/// The query of the ticket list: `$1` to `$12` are the filters and the customer access, `$13` the
/// most rows to read; `$after`, empty for the first page, is ` AND ` what holds for the tickets
/// after the place a later page starts at, in the order `$order`. The first page and the later
/// ones are queries of their own, so that the database starts a later page at its place in the
/// order's index however it plans the query.
macro_rules! list_query {
    ($after:expr, $order:expr) => {
        concat!(
            "SELECT t.id, t.number, t.title, t.state, t.priority, t.topic_id, c.name AS customer_name,
                    ticket_requester_address(t.id) AS requester_email, r.name AS requester_name,
                    coalesce(r.departed_at IS NOT NULL, false) AS requester_departed,
                    a.name AS assignee_name, t.origin,
                    t.waiting_reason, t.agreed_date, ad.name AS opened_by_addon,
                    ad.display_name AS opened_by_addon_display_name,
                    t.created_at, t.turn_since, t.updated_at
             FROM tickets t
             JOIN customers c ON c.id = t.customer_id
             LEFT JOIN requesters r ON r.id = t.requester_id
             LEFT JOIN agents a ON a.id = t.assignee_id
             LEFT JOIN addons ad ON ad.id = t.opened_by_addon_id
             WHERE ($1::text[] IS NULL OR t.state = ANY($1))
               AND (NOT $2 OR t.assignee_id IS NULL)
               AND ($3::uuid IS NULL OR t.assignee_id = $3)
               AND ($4::uuid IS NULL OR t.customer_id = $4)
               AND ($7::uuid IS NULL OR t.requester_id = $7)
               AND ($8::uuid IS NULL
                    OR EXISTS (SELECT 1 FROM ticket_sites ts WHERE ts.ticket_id = t.id AND ts.site_id = $8))
               AND ($5::text IS NULL OR t.number = $6
                    OR t.title ILIKE $5 OR c.name ILIKE $5
                    OR EXISTS (SELECT 1 FROM requester_addresses ra
                               WHERE ra.requester_id = t.requester_id AND ra.address ILIKE $5))
               AND ($9::uuid[] IS NULL OR t.customer_id = ANY($9))
               AND ($10::uuid IS NULL
                    OR EXISTS (SELECT 1 FROM ticket_assets ta WHERE ta.ticket_id = t.id AND ta.asset_id = $10))
               AND ",
            topics::topic_or_under!("t.topic_id", "$11"),
            " AND ($12::uuid[] IS NULL OR t.id = ANY($12))",
            $after,
            " ORDER BY ",
            $order,
            " LIMIT $13"
        )
    };
}

/// The list's own order, the last changed first, and what comes after the place of a ticket last
/// changed at `$14`, with the number `$15`.
macro_rules! updated_order {
    () => {
        "t.updated_at DESC, t.number DESC"
    };
}
const UPDATED_FIRST_PAGE: &str = list_query!("", updated_order!());
const UPDATED_NEXT_PAGE: &str = list_query!(
    " AND (t.updated_at, t.number) < ($14::timestamptz, $15::bigint)",
    updated_order!()
);

/// The order of the bench.
macro_rules! bench_order {
    () => {
        concat!(bench_place!("t.state", "t.turn_since"), ", t.number")
    };
}

/// What comes, in that order, after the place of a ticket of the group `$16` whose turn it is since
/// `$14`, with the number `$15`.
macro_rules! after_bench_place {
    () => {
        concat!(
            " AND (",
            bench_order!(),
            ") > (",
            bench_place!("$16::text", "$14::timestamptz"),
            ", $15::bigint)"
        )
    };
}
const BENCH_FIRST_PAGE: &str = list_query!("", bench_order!());
const BENCH_NEXT_PAGE: &str = list_query!(after_bench_place!(), bench_order!());

/// The open tickets alone, which are before half the way to the waiting ones.
const BENCH_OPEN: &str = list_query!(
    concat!(
        after_bench_place!(),
        " AND ",
        bench_place!("t.state", "t.turn_since"),
        " < interval '500000 days'"
    ),
    bench_order!()
);

/// What comes after a place among the tickets whose agreed date has not passed on `$17`, or that
/// have none.
const BENCH_NOT_PASSED: &str = list_query!(
    concat!(
        after_bench_place!(),
        " AND (t.agreed_date < $17::date) IS NOT TRUE"
    ),
    bench_order!()
);

/// The tickets whose agreed date has passed on `$17`, after the one of the date `$16`, whose turn it
/// is since `$14`, with the number `$15`. The index `tickets_waiting_for_a_date` (migration 0086)
/// finds them.
const BENCH_PASSED: &str = list_query!(
    " AND t.agreed_date < $17::date
      AND (t.agreed_date, t.turn_since, t.number) > ($16::date, $14::timestamptz, $15::bigint)",
    "t.agreed_date, t.turn_since, t.number"
);

/// Tickets within the agent's customer access, a page at a time.
///
/// The last changed first, or in the order of the bench (`order`). A page that is not the last
/// answers with the header `hd-next-cursor`: asked again with it as `cursor`, in the same order,
/// the list goes on from there. Every page takes the filters and the customer access of its own
/// request. A ticket that does not change meanwhile comes once, whatever happens to the others.
///
/// In the order of the bench the waiting tickets whose agreed date has passed come first among the
/// waiting ones, the earliest date first and then by the longest wait. Which have passed is told by the
/// day the reading began on, in the installation's time zone, on all its pages; what a row says of its
/// date (`agreed_date_reached`) is as of the moment it is read.
///
/// Read one state at a time in the order of the bench (`state=open&order=bench`), the open
/// tickets and the waiting ones are read forwards: a turn that changes moves its ticket further
/// on, never back, and so does a change of the waiting reason or of the agreed date, so that no ticket
/// already among them is missed. Only a date that passes moves its ticket back, to the start of the
/// waiting ones, when they are read again from the first page. A ticket whose turn starts
/// now, by a change of state or a message just received, is last among them, and comes again if
/// it was read already. An open ticket an agent attaches a message to from the inbox counts from
/// when the message was received, if that is later than its turn: it stays where it is or moves
/// further on, and need not be last nor come again. Attached to a waiting or resolved ticket,
/// the message reopens it, which counts from now as any return to Open.
///
/// A ticket that joins what is being read with its turn as it was (for instance one assigned
/// to the agent, moved to the customer, of a customer added to the agent's customer access,
/// given the topic, the site or the asset asked for, or at risk since a moment ago) can be
/// behind the place already read, and so can one whose change is saved only after the page was
/// read: it is there when the tickets are read again from the first page. Among the resolved
/// and the closed ones a ticket resolved or closed meanwhile is first, on the first page when
/// that is read again.
///
/// A row says whether one of its ticket's assets has a problem by the asset states of the list of
/// assets: the add-ons of the page's assets are read as that list reads them, each at most once
/// in 30 seconds for every agent. Every request of the list that arrives while an add-on is being
/// read waits for that read, at most 5 seconds; the assets of one that does not answer then say
/// nothing.
///
/// Read across the states, the order of the bench misses a ticket that moves back to a group
/// already read (one opened or returned to Open past the open tickets, one that goes from
/// Resolved back to Waiting past the waiting ones), and the list's own order every ticket not
/// read yet that changes, until the list is read again from its first page.
#[utoipa::path(get, path = "/api/tickets", tag = "tickets", params(TicketFilter),
    responses(
        (status = OK, body = Vec<TicketSummary>,
            headers(("hd-next-cursor" = String,
                description = "The cursor of the next page; absent on the last page"))),
        (status = BAD_REQUEST, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn list_tickets(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<TicketFilter>,
) -> Result<(HeaderMap, Json<Vec<TicketSummary>>), ApiError> {
    let states = states(filter.state.as_deref())?;
    let (unassigned, assignee) = match filter.assignee.as_deref().map(str::trim) {
        None | Some("") => (false, None),
        Some("none") => (true, None),
        Some("me") => (false, Some(agent.id)),
        Some(id) => (
            false,
            Some(Uuid::parse_str(id).map_err(|_| {
                ApiError::BadRequest("assignee must be me, none or an agent's id".into())
            })?),
        ),
    };
    let customer = optional_id(filter.customer.as_deref(), "customer")?;
    let requester = optional_id(filter.requester.as_deref(), "requester")?;
    let site = optional_id(filter.site.as_deref(), "site")?;
    let asset = optional_id(filter.asset.as_deref(), "asset")?;
    let topic = optional_id(filter.topic.as_deref(), "topic")?;
    let q = filter.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let number: Option<i64> = q.and_then(|q| q.trim_start_matches('#').parse().ok());
    let pattern = q.map(crate::catalog::containing);
    let order = ListOrder::asked(filter.order.as_deref())?;
    let limit = page_limit(filter.limit.as_deref())?;
    let after = Place::asked(filter.cursor.as_deref(), order)?;
    let now = state.clock.now();
    let at_risk: Option<Vec<Uuid>> = if !only_at_risk(filter.at_risk.as_deref())? {
        None
    } else if states.as_ref().is_some_and(|states| {
        !(states.contains(&TicketState::Open) || states.contains(&TicketState::Waiting))
    }) {
        // No ticket of these states is: the bench asks each state by itself, again and again.
        Some(Vec::new())
    } else {
        // Which they are takes the coverage of each SLA, which the database does not count by, so
        // they are found first and the pages are read among them.
        let at_risk = ticket_deadlines::at_risk_within(&state.db, &agent.customer_access, now);
        Some(at_risk.await?.into_keys().collect())
    };

    let today = slas::today_if_known(&state.db, now).await?;
    let day = match &after {
        Some(Place::Bench { day, .. }) => *day,
        Some(Place::Updated { .. }) | None => today,
    };
    let stretches = stretches(order, after, day, states.as_deref());
    // One more than the page holds, to know whether another page follows.
    let wanted = usize::from(limit) + 1;
    let mut tickets: Vec<TicketSummary> = Vec::new();
    let mut tx = state.db.begin().await?;
    if stretches.len() > 1 {
        // The stretches of one moment: a ticket that changes meanwhile is not in two of them.
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
    }
    for stretch in stretches {
        let left = wanted - tickets.len();
        if left == 0 {
            break;
        }
        let filtered = |query: &'static str| {
            sqlx::query_as(query)
                .bind(states.as_deref())
                .bind(unassigned)
                .bind(assignee)
                .bind(customer)
                .bind(pattern.as_deref())
                .bind(number)
                .bind(requester)
                .bind(site)
                .bind(agent.customer_access.narrowing())
                .bind(asset)
                .bind(topic)
                .bind(at_risk.as_deref())
                .bind(i64::try_from(left).unwrap_or(i64::MAX))
        };
        let after = |query, turn: Turn| filtered(query).bind(turn.since).bind(turn.number);
        let query = match stretch {
            Stretch::Updated(None) => filtered(UPDATED_FIRST_PAGE),
            Stretch::Updated(Some((updated_at, number))) => {
                filtered(UPDATED_NEXT_PAGE).bind(updated_at).bind(number)
            }
            Stretch::ByTurn(None) => filtered(BENCH_FIRST_PAGE),
            Stretch::ByTurn(Some(turn)) => after(BENCH_NEXT_PAGE, turn).bind(turn.group),
            Stretch::Open(turn) => after(BENCH_OPEN, turn).bind(turn.group),
            Stretch::Passed { day, date, turn } => after(BENCH_PASSED, turn).bind(date).bind(day),
            Stretch::NotPassed { day, after: turn } => {
                after(BENCH_NOT_PASSED, turn).bind(turn.group).bind(day)
            }
        };
        tickets.append(&mut query.fetch_all(&mut *tx).await?);
    }
    tx.commit().await?;

    let mut headers = HeaderMap::new();
    if tickets.len() > usize::from(limit) {
        tickets.truncate(usize::from(limit));
        if let Some(last) = tickets.last() {
            let cursor = Place::of(last, order, day).cursor();
            // Hexadecimal digits, which any header takes.
            if let Ok(cursor) = HeaderValue::from_str(&cursor) {
                headers.insert(HeaderName::from_static(NEXT_CURSOR_HEADER), cursor);
            }
        }
    }
    let ids: Vec<Uuid> = tickets.iter().map(|t| t.id).collect();
    let mut sites = tickets::sites(&state.db, &ids).await?;
    let mut slas = slas::of_tickets(&state.db, &ids).await?;
    let mut deadlines = ticket_deadlines::of_tickets(&state.db, &ids, now).await?;
    let topics = topics::by_id(&state.db).await?;
    let with_problem = asset_states::tickets_with_a_problem(
        &state.db,
        &state.addon_client,
        &state.clock,
        &state.asset_states,
        &ids,
        &agent.customer_access,
    )
    .await?;
    for ticket in &mut tickets {
        ticket.agreed_date_reached = AgreedDateReached::on(ticket.agreed_date, today);
        ticket.asset_problem = with_problem.contains(&ticket.id);
        ticket.sites = sites.remove(&ticket.id).unwrap_or_default();
        ticket.sla = slas.remove(&ticket.id);
        ticket.deadlines = deadlines.remove(&ticket.id).unwrap_or_default();
        ticket.topic = ticket.topic_id.and_then(|id| topics.get(&id).cloned());
    }
    Ok((headers, Json(tickets)))
}

/// How many tickets wait for the signed-in agent.
#[derive(Serialize, ToSchema)]
struct MyOpenCount {
    open: i64,
}

/// The number of Open tickets assigned to the signed-in agent, within their customer access: all
/// of them, where the ticket list ends each page at 200, and with no add-on to wait for.
#[utoipa::path(get, path = "/api/tickets/my-open-count", tag = "tickets",
    responses((status = OK, body = MyOpenCount), (status = UNAUTHORIZED, body = Problem)))]
async fn my_open_count(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<MyOpenCount>, ApiError> {
    let open = sqlx::query_scalar(
        "SELECT count(*) FROM tickets
         WHERE state = 'open' AND assignee_id = $1
           AND ($2::uuid[] IS NULL OR customer_id = ANY($2))",
    )
    .bind(agent.id)
    .bind(agent.customer_access.narrowing())
    .fetch_one(&state.db)
    .await?;
    Ok(Json(MyOpenCount { open }))
}

/// How many tickets are at risk now.
#[derive(Serialize, ToSchema)]
struct AtRiskCount {
    /// The tickets open or waiting with a deadline at risk, or missed and not ended yet. Null while
    /// the help desk has no SLA, when no ticket can have a deadline.
    tickets: Option<usize>,
    /// How many of them have a deadline missed and not ended yet.
    missed: usize,
}

/// The number of tickets at risk now within the agent's customer access, whoever they are assigned
/// to: those the ticket list gives for `at_risk=true`, all of them, where the list ends each page at
/// 200, and with no add-on to wait for.
#[utoipa::path(get, path = "/api/tickets/at-risk-count", tag = "tickets",
    responses((status = OK, body = AtRiskCount), (status = UNAUTHORIZED, body = Problem)))]
async fn at_risk_count(
    State(AppState { db, clock, .. }): State<AppState>,
    agent: SignedIn,
) -> Result<Json<AtRiskCount>, ApiError> {
    if !slas::any(&db).await? {
        return Ok(Json(AtRiskCount {
            tickets: None,
            missed: 0,
        }));
    }
    let at_risk =
        ticket_deadlines::at_risk_within(&db, &agent.customer_access, clock.now()).await?;
    Ok(Json(AtRiskCount {
        tickets: Some(at_risk.len()),
        missed: at_risk.values().filter(|r| **r == Risk::Missed).count(),
    }))
}

/// A ticket with its messages and notes. Its parent, children and announcements leave out the
/// customers outside the agent's customer access: a parent of such a customer is given by its
/// number and title only. On a parent, a limited agent gets only the messages received from
/// requesters of their customers, and no internal note.
#[utoipa::path(get, path = "/api/tickets/{number}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = AgentTicket), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<AgentTicket>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    Ok(Json(
        tickets::detail_within(
            &state.db,
            number,
            &agent.customer_access,
            state.clock.now(),
            state.outgoing_mail(),
        )
        .await?,
    ))
}

/// The ticket's history: every change of its state, of what it waits for, of its priority, of its
/// customer and of its assignee, newest first, with who or what made it. A customer outside the agent's customer
/// access that the ticket moved from or to is null. Changes made before the help desk ran the
/// release that brought the history are there only where it had recorded them, which it did for
/// those of state.
#[utoipa::path(get, path = "/api/tickets/{number}/history", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Vec<TicketChange>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_history(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Vec<TicketChange>>, ApiError> {
    Ok(Json(
        ticket_history::of_ticket(&state.db, number, &agent.customer_access).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewNote {
    body: String,
    /// Resolve the ticket with the note as its solution, both or neither. For a ticket with nobody to
    /// reply to, and for any ticket while the help desk sends no mail; any other is resolved with a
    /// reply.
    #[serde(default)]
    resolve: bool,
}

/// Adds an internal note, seen only by agents. With `resolve` it is also the solution the ticket is
/// resolved with, for a ticket with nobody to reply to: without a requester, or whose requester has no
/// address left. While the help desk sends no mail (`can_send_mail` of the ticket) it is so for any
/// ticket. Otherwise the change is refused with the `code` `solution_missing`, and nothing is written.
/// On a parent ticket, which has children or sent
/// announcements, it needs access to all customers: notes there are about every customer the
/// failure affects, and a limited agent does not see them.
#[utoipa::path(post, path = "/api/tickets/{number}/notes", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = NewNote,
    responses((status = CREATED), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn add_note(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(note): Json<NewNote>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    if crate::parents::is_parent(&state.db, number).await? {
        agent
            .customer_access
            .require_all(tickets::NOTE_ON_A_PARENT)?;
    }
    agent.grant.require(Permission::WorkTickets)?;
    let AppState { db, clock, .. } = &state;
    if note.resolve {
        let mail = state.outgoing_mail();
        let resolved =
            tickets::resolve_with_note(db, clock, number, agent.id, &note.body, mail).await;
        if let Err(why) = resolved {
            return Err(not_resolved(&state, &agent, number, why).await);
        }
    } else {
        tickets::add_note(db, clock, number, agent.id, &note.body).await?;
    }
    Ok(StatusCode::CREATED)
}

/// Why a ticket was not resolved, as `agent` reads it: one who could not write the solution reads
/// that, and not that it is missing.
async fn not_resolved(state: &AppState, agent: &SignedIn, number: i64, why: Error) -> ApiError {
    let may_write = async {
        match why {
            Error::Solution(SolutionRefused::NoReply) => agent.grant.require(Permission::Reply),
            Error::Solution(SolutionRefused::NoNote | SolutionRefused::NoNoteWithoutMail)
                if crate::parents::is_parent(&state.db, number).await? =>
            {
                agent.customer_access.require_all(tickets::NOTE_ON_A_PARENT)
            }
            _ => Ok(()),
        }
    };
    match may_write.await {
        Err(not_allowed) => not_allowed.into(),
        Ok(()) => why.into(),
    }
}

#[derive(Deserialize, ToSchema)]
pub struct NewReply {
    body: String,
    /// The state the ticket moves to; waiting when omitted. A reply that leaves the ticket waiting
    /// gives it the reason `customer`, whatever it waited for before. One that resolves the ticket is
    /// its solution, and `closed` is only for a ticket already resolved: moving a ticket to either
    /// needs the permission to work tickets too.
    #[serde(default)]
    then: Option<TicketState>,
    /// One of the requester's addresses, picked by the agent on a ticket the requester has not
    /// written on; needed then when they have several. Where they last wrote from on the ticket,
    /// the reply goes there, and any other address is refused. On a ticket without a requester
    /// none is picked.
    #[serde(default)]
    to: Option<String>,
}

/// Queues a reply to the ticket's requester or, on a ticket without one, to each key requester of
/// its customer at their contact address, in a message of their own; a ticket with neither cannot
/// be replied to. It is sent by e-mail shortly after.
///
/// With `resolved` in `then` the reply is the solution the ticket is resolved with; an empty one is
/// refused with the `code` `solution_missing`. On a ticket without a requester the solution is kept as
/// an internal note too. With `closed`, a ticket that is not resolved is refused with
/// `ticket_not_resolved`, and the reply is not sent.
///
/// While the help desk sends no mail (`can_send_mail` of the ticket) every reply is refused with the
/// `code` `mail_not_configured`, and a ticket is resolved with a note.
#[utoipa::path(post, path = "/api/tickets/{number}/replies", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = NewReply,
    responses((status = ACCEPTED), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn reply(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(reply): Json<NewReply>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::Reply)?;
    let sender = state.sender.as_ref().ok_or(ApiError::NoMail)?;
    tickets::reply(
        &state.db,
        &state.clock,
        sender,
        number,
        &tickets::Reply {
            author: agent.id,
            body: &reply.body,
            then: reply.then.unwrap_or(TicketState::Waiting),
            works: agent.grant.has(Permission::WorkTickets),
        },
        reply.to.as_deref(),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize, ToSchema)]
pub struct StateChange {
    state: TicketState,
    /// What the ticket waits for: needed to move it to `waiting`, and refused with any other state.
    #[serde(default)]
    waiting_reason: Option<WaitingReason>,
    /// The day the intervention is agreed for, as year, month and day: needed with the reason
    /// `agreed_intervention`, and refused with any other. Not before today, by the installation's
    /// time zone.
    #[serde(default)]
    #[schema(format = Date)]
    agreed_date: Option<String>,
    /// Change the ticket only if it is still waiting, as when only what it waits for is to change:
    /// a message can have reopened it since it was read.
    #[serde(default)]
    only_if_waiting: bool,
}

/// Moves the ticket to another state. A closed ticket never changes.
///
/// A ticket is put in `waiting` only with a waiting reason, and an `agreed_intervention` needs its
/// date: without them the change is refused with the `code` `waiting_reason_missing` or
/// `agreed_date_missing`, and with `agreed_date_past` for a day that is past. Put in `waiting`
/// again, a waiting ticket changes its reason, or the date, and waits since when it did; with
/// `only_if_waiting` a ticket that waits no longer, a closed one too, is left as it is, and the
/// change refused with `ticket_not_waiting`. A ticket that leaves `waiting` has no reason.
///
/// A ticket is resolved only with its solution, which this call does not take: with a reply that has
/// `resolved` in `then` or, on a ticket with nobody to reply to and on any while the help desk sends
/// no mail, with a note that has `resolve`. Asked for here, the change is refused with the `code`
/// `solution_missing`, unless the ticket is resolved already. Only a resolved ticket is closed:
/// another is refused with `ticket_not_resolved`.
#[utoipa::path(put, path = "/api/tickets/{number}/state", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = StateChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_state(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<StateChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    let to = NewState::asked(
        change.state,
        change.waiting_reason,
        change.agreed_date.as_deref(),
    )?;
    let AppState { db, clock, .. } = &state;
    let mail = state.outgoing_mail();
    let moved = if change.only_if_waiting {
        tickets::set_state_if_waiting(db, clock, number, to, agent.id, mail).await
    } else {
        tickets::set_state(db, clock, number, to, agent.id, mail).await
    };
    match moved {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(why) => Err(not_resolved(&state, &agent, number, why).await),
    }
}

#[derive(Deserialize, ToSchema)]
pub struct AssigneeChange {
    /// The agent responsible from now on; null leaves the ticket unassigned.
    agent_id: Option<Uuid>,
}

/// Sets or clears the ticket's assignee, which is in its history. Giving the one it has changes
/// nothing; a ticket that got another one while this was asked is refused, to be read again first.
#[utoipa::path(put, path = "/api/tickets/{number}/assignee", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = AssigneeChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_assignee(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<AssigneeChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // Taking a ticket for oneself, or giving back one's own, is working on it; anything else is
    // assigning to others.
    let current: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT assignee_id FROM tickets WHERE number = $1")
            .bind(number)
            .fetch_optional(&state.db)
            .await?;
    let current = current.ok_or(ApiError::NotFound("ticket"))?;
    let own = match change.agent_id {
        Some(target) => target == agent.id,
        None => current.is_none_or(|assignee| assignee == agent.id),
    };
    agent.grant.require(if own {
        Permission::WorkTickets
    } else {
        Permission::AssignTickets
    })?;
    let assigning = tickets::Assigning {
        from: current,
        to: change.agent_id,
        by: agent.id,
    };
    tickets::assign(&state.db, &state.clock, number, assigning).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The agents the ticket can be assigned to, for its choice of assignee: those who are not
/// deactivated and have access to its customer, by name.
#[utoipa::path(get, path = "/api/tickets/{number}/assignable-agents", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Vec<AgentEntry>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn assignable_agents(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Vec<AgentEntry>>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE number = $1)")
            .bind(number)
            .fetch_one(&state.db)
            .await?;
    if !exists {
        return Err(ApiError::NotFound("ticket"));
    }
    Ok(Json(
        sqlx::query_as(concat!(
            "SELECT a.id, a.name, a.email FROM agents a, tickets t
             WHERE t.number = $1 AND a.deactivated_at IS NULL AND ",
            crate::customer_access::agent_has_ticket_customer!(),
            " ORDER BY a.name"
        ))
        .bind(number)
        .fetch_all(&state.db)
        .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct CustomerChange {
    customer_id: Uuid,
    /// When the ticket has a requester: move the requester (and all of their tickets) too, or
    /// remove the requester from this ticket.
    requester: RequesterMove,
}

/// Moves the ticket to another customer, for when it was assigned to the wrong one. It takes that
/// customer's SLA as it reads now, or none, and its deadlines are replaced as on a change of priority.
#[utoipa::path(put, path = "/api/tickets/{number}/customer", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = CustomerChange,
    responses((status = OK, body = Moved), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn move_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<CustomerChange>,
) -> Result<Json<Moved>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // The customer moved to, like the ticket's, does not exist for the agent outside their access;
    // the move checks the ticket's again in its transaction, in case it moved since.
    agent
        .customer_access
        .require_customer(change.customer_id, "customer")?;
    agent.grant.require(Permission::MoveTickets)?;
    Ok(Json(
        tickets::move_to_customer(
            &state.db,
            &state.clock,
            number,
            change.customer_id,
            change.requester,
            agent.id,
            &agent.customer_access,
        )
        .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct ParentChange {
    /// The number of the help desk's ticket that tracks the failure.
    parent_number: i64,
}

/// Makes the ticket a child of a parent ticket of the help desk's own organization.
#[utoipa::path(put, path = "/api/tickets/{number}/parent", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = ParentChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_parent(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<ParentChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    // After the permission, which does not depend on the parent, so that the order tells nothing.
    tickets::require_within(&state.db, change.parent_number, &agent.customer_access).await?;
    crate::parents::attach(&state.db, number, change.parent_number, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Detaches the ticket from its parent.
#[utoipa::path(delete, path = "/api/tickets/{number}/parent", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn clear_parent(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    // Detaching writes on the parent too, which a limited agent may see the number of but not
    // reach: a parent outside the access is not found, as when attaching.
    if !agent.customer_access.is_all()
        && let Some(customer) = crate::parents::customer_of_parent(&state.db, number).await?
    {
        agent.customer_access.require_customer(customer, "ticket")?;
    }
    crate::parents::detach(&state.db, number).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct ResolveChildren {
    /// The solution of the children: the message sent to each child's requester and to the key
    /// requesters of each child's customer, each person once, or with `as_note` an internal note on each
    /// child.
    body: String,
    /// Write `body` as an internal note on each child, and to nobody: for while the help desk sends no
    /// mail, and refused while it does.
    #[serde(default)]
    as_note: bool,
}

/// Resolves every open or waiting child of this parent ticket, writing to each child's requester
/// and to the key requesters of each child's customer, one message to each person. The message is the
/// solution of every child: a reply also on one whose requester is written to on another child, and an
/// internal note on one with nobody to reply to. Needs access to all customers, and the permissions to
/// work tickets and to reply.
///
/// While the help desk sends no mail (`can_send_mail` of the ticket) this is refused with the `code`
/// `mail_not_configured`. With `as_note` the solution is then an internal note on every child, nobody is
/// written to, and the permission to reply is not needed; while the help desk sends mail that is refused
/// with `mail_configured`. Nothing changes when refused.
#[utoipa::path(post, path = "/api/tickets/{number}/resolve-children", tag = "tickets",
    params(("number" = i64, Path, description = "The parent ticket's number")),
    request_body = ResolveChildren,
    responses((status = OK, body = crate::parents::ResolvedChildren),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn resolve_children(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(request): Json<ResolveChildren>,
) -> Result<Json<crate::parents::ResolvedChildren>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // It writes to the key requesters of every child's customer.
    agent
        .customer_access
        .require_all(crate::parents::RESOLVE_CHILDREN)?;
    agent.grant.require(Permission::WorkTickets)?;
    // What is asked for is what is done, never the other: a text for agents alone is not sent, and one
    // for the requesters is not left in a note.
    match (request.as_note, state.outgoing_mail()) {
        (true, OutgoingMail::NotConfigured) => {}
        (true, OutgoingMail::Configured) => return Err(ApiError::MailIsSent),
        (false, mail) => {
            agent.grant.require(Permission::Reply)?;
            if mail == OutgoingMail::NotConfigured {
                return Err(ApiError::NoMail);
            }
        }
    }
    Ok(Json(
        crate::parents::resolve_children(
            &state.db,
            &state.clock,
            state.sender.as_ref(),
            number,
            agent.id,
            &request.body,
        )
        .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewAnnouncement {
    /// Sent to each key requester of the customers the failure affects, each person once.
    body: String,
}

/// Sends an announcement from this parent ticket, which is not closed, to the key requesters of
/// its children's customers and of the customers that use the services it links, one message to
/// each person. No ticket changes state. Needs access to all customers.
#[utoipa::path(post, path = "/api/tickets/{number}/announcements", tag = "tickets",
    params(("number" = i64, Path, description = "The parent ticket's number")),
    request_body = NewAnnouncement,
    responses((status = CREATED, body = crate::announcements::Announcement),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn announce(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(request): Json<NewAnnouncement>,
) -> Result<(StatusCode, Json<crate::announcements::Announcement>), ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // It writes to the key requesters of every customer the failure affects.
    agent
        .customer_access
        .require_all(crate::announcements::ANNOUNCE)?;
    agent.grant.require(Permission::Reply)?;
    let sender = state.sender.as_ref().ok_or(ApiError::NoMail)?;
    let sent = crate::announcements::send(
        &state.db,
        &state.clock,
        sender,
        number,
        agent.id,
        &request.body,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(sent)))
}

/// The most assets a ticket opened by hand links as it is opened: far more than one ticket is
/// about, and few enough that checking each stays quick.
const MAX_ASSETS_ON_OPENING: usize = 100;

#[derive(Serialize, ToSchema)]
pub struct OpenedTicket {
    number: i64,
}

/// Opens a ticket by hand for a customer within the agent's customer access, with the assets it is
/// about linked; an asset outside that access is not found. A new requester's address must be at
/// one of the customer's mail domains, unless the agent has access to all customers. A priority other
/// than normal needs the permission to work tickets too.
#[utoipa::path(post, path = "/api/tickets", tag = "tickets", request_body = tickets::NewTicket,
    responses((status = CREATED, body = OpenedTicket), (status = BAD_REQUEST, body = Problem),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn open_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(new): Json<tickets::NewTicket>,
) -> Result<(StatusCode, Json<OpenedTicket>), ApiError> {
    agent
        .customer_access
        .require_customer(new.customer_id, "customer")?;
    agent.grant.require(Permission::OpenTickets)?;
    if new.priority.is_some_and(|p| p != tickets::Priority::Normal) {
        agent.grant.require(Permission::WorkTickets)?;
    }
    // Each asset is read on its own: a bound keeps one request from asking for thousands.
    if new.asset_ids.len() > MAX_ASSETS_ON_OPENING {
        return Err(ApiError::BadRequest(format!(
            "a ticket links at most {MAX_ASSETS_ON_OPENING} assets as it is opened: open it with \
             fewer, and link the others from the ticket"
        )));
    }
    // After the permission, which does not depend on the assets, so that the order tells nothing:
    // an asset outside the access is not found, as one that does not exist, rather than refused
    // by its name as another customer's.
    for &asset in &new.asset_ids {
        catalog::require_asset_within(&state.db, asset, &agent.customer_access).await?;
    }
    let number = tickets::open(
        &state.db,
        &state.clock,
        &new,
        agent.id,
        &agent.customer_access,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(OpenedTicket { number })))
}

#[derive(Deserialize, ToSchema)]
pub struct PriorityChange {
    priority: Priority,
}

/// Changes the ticket's priority. Its deadlines are replaced, as `deadlines` of the ticket says, by
/// those its SLA gives the new priority as it reads now; the same priority given again changes none.
#[utoipa::path(put, path = "/api/tickets/{number}/priority", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = PriorityChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_priority(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<PriorityChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    tickets::set_priority(&state.db, &state.clock, number, change.priority, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct TopicChange {
    /// A topic of the list, at any level and not retired, those requesters do not see included;
    /// null removes the ticket's topic. The topic the ticket already has is accepted even once
    /// retired.
    topic_id: Option<Uuid>,
}

/// Gives the ticket a topic, changes it or removes it, except on a closed ticket. A topic given
/// closes the open topic proposal on the ticket; removing the topic closes none and brings none
/// back.
#[utoipa::path(put, path = "/api/tickets/{number}/topic", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = TopicChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn set_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<TopicChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    tickets::set_topic(&state.db, number, change.topic_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Accepts a proposal: it is applied as if the agent did it. A draft reply comes back to be put
/// in the composer; nothing is sent. A proposal whose content is null cannot be accepted. A
/// proposal not shown to the agent is not found. One that opens a ticket for an inbox message
/// registers a sender nobody knows with the customer, whose address must be at one of the
/// customer's mail domains, unless the agent has access to all customers.
#[utoipa::path(post, path = "/api/proposals/{id}/accept", tag = "proposals",
    params(("id" = Uuid, Path, description = "The proposal")),
    responses((status = OK, body = crate::proposals::Accepted), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn accept_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::proposals::Accepted>, ApiError> {
    crate::proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent
        .grant
        .require(crate::proposals::needs(&state.db, id, true).await?)?;
    Ok(Json(
        crate::proposals::accept(
            &state.db,
            &state.clock,
            id,
            agent.id,
            &agent.customer_access,
        )
        .await?,
    ))
}

/// Discards a proposal. A proposal not shown to the agent is not found.
#[utoipa::path(post, path = "/api/proposals/{id}/discard", tag = "proposals",
    params(("id" = Uuid, Path, description = "The proposal")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn discard_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    crate::proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent
        .grant
        .require(crate::proposals::needs(&state.db, id, false).await?)?;
    crate::proposals::discard(&state.db, id, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The signed-in agent's unsent draft on the ticket, or null.
#[utoipa::path(get, path = "/api/tickets/{number}/draft", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Option<crate::drafts::Draft>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_draft(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Option<crate::drafts::Draft>>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    Ok(Json(crate::drafts::get(&state.db, number, agent.id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct DraftChange {
    mode: crate::drafts::DraftMode,
    /// The text so far; empty removes the draft.
    body: String,
}

/// Saves the signed-in agent's draft on the ticket. Sending a reply or a note clears it.
#[utoipa::path(put, path = "/api/tickets/{number}/draft", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = DraftChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn save_draft(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<DraftChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(match change.mode {
        crate::drafts::DraftMode::Reply => Permission::Reply,
        crate::drafts::DraftMode::Note => Permission::WorkTickets,
    })?;
    crate::drafts::save(&state.db, number, agent.id, change.mode, &change.body).await?;
    Ok(StatusCode::NO_CONTENT)
}
