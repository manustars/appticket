//! Statistics (ADR 0021): one read for each tab of the page. Every agent reads them, with no
//! permission; the figures count only the customers of their customer access.

use axum::{
    Json,
    body::Body,
    extract::{Query, State},
    http::{HeaderName, header},
};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{ApiError, AppState, Problem, optional_id};
use crate::auth::SignedIn;
use crate::slas::year_month_day;
use crate::statistics::{
    self, Agent, Asked, CustomersFigures, Filters, Hours, Language, Making, Overview, Reader,
    SlaFigures, TeamFigures, TimesFigures,
};
use crate::tickets::{Priority, TicketOrigin};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(statistics_overview))
        .routes(routes!(statistics_sla))
        .routes(routes!(statistics_times))
        .routes(routes!(statistics_customers))
        .routes(routes!(statistics_team))
        .routes(routes!(statistics_agents))
        .routes(routes!(statistics_export))
}

fn reader(agent: &SignedIn) -> Reader<'_> {
    Reader {
        agent: agent.id,
        grant: &agent.grant,
        access: &agent.customer_access,
    }
}

/// The ready-made periods, which end today in the installation's time zone.
#[derive(ToSchema)]
#[expect(
    dead_code,
    reason = "read only by the specification, as the handler parses the words itself"
)]
enum ReadyMadePeriod {
    #[schema(rename = "7d")]
    SevenDays,
    #[schema(rename = "30d")]
    ThirtyDays,
    #[schema(rename = "90d")]
    NinetyDays,
    #[schema(rename = "12m")]
    TwelveMonths,
}

/// The period, the filters and the choice of hours of the statistics, the same for every tab. Every
/// filter is optional; together they all apply, each to the ticket as it is now.
// Strings parsed by the handler, so that a bad value is refused with a Problem body.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatisticsFilter {
    /// A ready-made period, which ends today: `7d`, `30d`, `90d` or `12m`; `30d` when no period is
    /// asked for. Not together with `from` and `to`.
    #[param(inline, value_type = Option<ReadyMadePeriod>)]
    period: Option<String>,
    /// The first day of the period, `2026-11-27`, in the installation's time zone; together with
    /// `to`. A period is of at most three years, within the years 2000 to 2999.
    #[param(format = Date)]
    from: Option<String>,
    /// The last day of the period, included.
    #[param(format = Date)]
    to: Option<String>,
    /// A customer's id.
    customer: Option<String>,
    /// A topic's id, retired ones included: the tickets that have that topic or any topic under it.
    topic: Option<String>,
    #[param(inline, value_type = Option<Priority>)]
    priority: Option<String>,
    #[param(inline, value_type = Option<TicketOrigin>)]
    origin: Option<String>,
    /// An agent's id: the tickets assigned to them now, and nothing that is on no ticket. Only while
    /// figures per agent are on: one's own id and, with the permission to see the figures of other
    /// agents, anyone's. No times and no deadlines are told then: `times_told` is false and their
    /// figures are null.
    agent: Option<String>,
    /// The hours the tickets' times are counted in: `sla`, those of each ticket's SLA, when it is
    /// left out. Only the reads that say how long tickets take go by it: a deadline is always
    /// counted as its SLA says.
    #[param(inline, value_type = Option<Hours>)]
    hours: Option<String>,
}

impl StatisticsFilter {
    fn asked(&self) -> Result<Asked, ApiError> {
        let day = |written: &str| {
            year_month_day(written).ok_or_else(|| {
                ApiError::BadRequest(
                    "the days of a period are written as year, month and day, such as \
                     2026-11-27, and are days of the calendar"
                        .into(),
                )
            })
        };
        match (given(&self.period), given(&self.from), given(&self.to)) {
            (None | Some("30d"), None, None) => Ok(Asked::LastDays(30)),
            (Some("7d"), None, None) => Ok(Asked::LastDays(7)),
            (Some("90d"), None, None) => Ok(Asked::LastDays(90)),
            (Some("12m"), None, None) => Ok(Asked::LastTwelveMonths),
            (Some(_), None, None) => Err(ApiError::BadRequest(
                "the period must be 7d, 30d, 90d or 12m".into(),
            )),
            (None, Some(from), Some(to)) => Ok(Asked::Between(day(from)?, day(to)?)),
            _ => Err(ApiError::BadRequest(
                "a period is either a ready-made one, period, or two days, from and to".into(),
            )),
        }
    }

    fn filters(&self) -> Result<Filters, ApiError> {
        Ok(Filters {
            customer: optional_id(self.customer.as_deref(), "customer")?,
            topic: optional_id(self.topic.as_deref(), "topic")?,
            priority: match given(&self.priority) {
                None => None,
                Some("low") => Some(Priority::Low),
                Some("normal") => Some(Priority::Normal),
                Some("high") => Some(Priority::High),
                Some("urgent") => Some(Priority::Urgent),
                Some(_) => {
                    return Err(ApiError::BadRequest(
                        "the priority must be low, normal, high or urgent".into(),
                    ));
                }
            },
            origin: match given(&self.origin) {
                None => None,
                Some("mail") => Some(TicketOrigin::Mail),
                Some("portal") => Some(TicketOrigin::Portal),
                Some("addon") => Some(TicketOrigin::Addon),
                Some("agent") => Some(TicketOrigin::Agent),
                Some(_) => {
                    return Err(ApiError::BadRequest(
                        "the origin must be mail, portal, addon or agent".into(),
                    ));
                }
            },
            agent: optional_id(self.agent.as_deref(), "agent")?,
        })
    }

    fn hours(&self) -> Result<Hours, ApiError> {
        match given(&self.hours) {
            None | Some("sla") => Ok(Hours::Sla),
            Some("clock") => Ok(Hours::Clock),
            Some(_) => Err(ApiError::BadRequest(
                "the hours must be sla or clock".into(),
            )),
        }
    }
}

/// A parameter's value; none for an empty one.
fn given(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// The Overview: the tickets opened and the tickets resolved in the period, and how long the first
/// response and the solution took, each beside the period before; the tickets through the period by
/// day, by week or by month, with how many were left open; when the tickets opened came, from where
/// and with which priority; and, whatever the period, how many are open now, how old they are and
/// how many are at risk. Only tickets of customers within the agent's
/// customer access are counted: a filter on another customer counts none, as one on a customer that
/// does not exist.
#[utoipa::path(get, path = "/api/statistics/overview", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = Overview), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, or a filter on an agent while figures \
                           per agent are off"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_overview(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<Overview>, ApiError> {
    Ok(Json(
        statistics::overview(
            &state.db,
            reader(&agent),
            filter.asked()?,
            filter.filters()?,
            filter.hours()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The SLA tab: the shares of first response and of solution deadlines met in the period against the
/// share to respect, each beside the period before, and through the period, by priority and by
/// customer; the deadlines missed one by one; the tickets whose priority changed, those reopened and the
/// inbox messages sorted within the inbox time limit, of those sorted and, when today is in the period,
/// those that still wait past it; and, whatever the period, the tickets open now by their nearest
/// deadline. Only what is of customers within the agent's customer access is counted, and of the inbox
/// the messages it showed them, or shows them now: a filter on another customer counts none, as one on a
/// customer that does not exist.
#[utoipa::path(get, path = "/api/statistics/sla", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = SlaFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, or a filter on an agent while figures \
                           per agent are off"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_sla(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<SlaFigures>, ApiError> {
    // It goes by no choice of hours, but refuses one that is none, as every tab.
    filter.hours()?;
    Ok(Json(
        statistics::sla(
            &state.db,
            reader(&agent),
            filter.asked()?,
            filter.filters()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The Times tab, how long things take: the wait for the first response and the time to the solution,
/// each as a median and as the time nine tickets in ten stay within, beside the period before, by bands
/// of duration, by priority and by topic; where the time to the solution went; and the tickets
/// resolved with a single reply. Only tickets of customers within the agent's customer access are
/// counted: a filter on another customer counts none, as one on a customer that does not exist.
#[utoipa::path(get, path = "/api/statistics/times", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = TimesFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, or a filter on an agent while figures \
                           per agent are off"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_times(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<TimesFigures>, ApiError> {
    Ok(Json(
        statistics::times(
            &state.db,
            reader(&agent),
            filter.asked()?,
            filter.filters()?,
            filter.hours()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The Customers and assets tab, who and what takes the work: how many customers had a ticket opened in
/// the period, and how many of those tickets have an asset linked, came from the portal or were opened
/// by add-ons, each beside the period before; each customer's tickets, usual time to the solution and
/// share of deadlines met; and the tickets opened by topic, with the requesters and the assets that had
/// the most. Only what is of customers within the agent's customer access is counted and named: a filter
/// on another customer counts none, as one on a customer that does not exist.
#[utoipa::path(get, path = "/api/statistics/customers", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = CustomersFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, or a filter on an agent while figures \
                           per agent are off"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_customers(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<CustomersFigures>, ApiError> {
    Ok(Json(
        statistics::customers(
            &state.db,
            reader(&agent),
            filter.asked()?,
            filter.filters()?,
            filter.hours()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The Team tab, how the help desk works as a whole: the tickets open now, the proposals accepted
/// and the remote sessions opened in the period, each beside the period before and by its kinds. Only
/// while figures per agent are on, also the tickets of each agent that the reading one may see: their
/// own and, with the permission to see the figures of other agents, everyone's. Only what is of
/// customers within the agent's customer access is counted: a filter on another customer counts none,
/// as one on a customer that does not exist. What is of no ticket is not counted while a topic, a
/// priority, an origin or an agent is filtered on.
#[utoipa::path(get, path = "/api/statistics/team", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = TeamFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, or a filter on an agent while figures \
                           per agent are off"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_team(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<TeamFigures>, ApiError> {
    // It goes by no choice of hours, but refuses one that is none, as every tab.
    filter.hours()?;
    Ok(Json(
        statistics::team(
            &state.db,
            reader(&agent),
            filter.asked()?,
            filter.filters()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The agents the statistics can be filtered on, by name: none while figures per agent are off, else
/// the agent who asks and, with the permission to see the figures of other agents, every agent who is
/// not deactivated and the deactivated ones a ticket within the customer access is assigned to.
#[utoipa::path(get, path = "/api/statistics/agents", tag = "statistics",
    responses((status = OK, body = Vec<Agent>), (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_agents(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Vec<Agent>>, ApiError> {
    Ok(Json(
        statistics::agents_to_filter_on(&state.db, reader(&agent)).await?,
    ))
}

/// What the file of the tickets is written for, beside the filters of the page.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatisticsExport {
    /// The language of the agent who asks: that of the topics' names, and of the separator of decimals.
    /// `en` when it is left out.
    #[param(inline, value_type = Option<Language>)]
    language: Option<String>,
    /// `true` for the file of the report that goes to the customer filtered on: it has no `assignee`,
    /// whatever is turned on and whoever asks, and leaves empty the title of a parent ticket and the due
    /// instant of a deadline that has no outcome yet, or that another customer's SLA gave. It needs a
    /// filter on a customer, and takes none on an agent.
    #[param(value_type = Option<bool>)]
    for_customer: Option<String>,
}

impl StatisticsExport {
    fn language(&self) -> Result<Language, ApiError> {
        let Some(asked) = given(&self.language) else {
            return Ok(Language::En);
        };
        Language::named(asked).ok_or_else(|| {
            let known = Language::ALL.map(Language::tag).join(" or ");
            ApiError::BadRequest(format!("the language must be {known}"))
        })
    }

    /// Whether the file goes to the customer that `filters` are on.
    fn for_customer(&self, filters: &Filters) -> Result<bool, ApiError> {
        let why = match given(&self.for_customer) {
            None | Some("false") => return Ok(false),
            Some("true") if filters.customer.is_none() => {
                "a report for the customer needs a filter on one customer"
            }
            Some("true") if filters.agent.is_some() => {
                "a report for the customer takes no filter on an agent: take it off"
            }
            Some("true") => return Ok(true),
            Some(_) => "the parameter for_customer must be true or false",
        };
        Err(ApiError::BadRequest(why.into()))
    }
}

/// The tickets opened in the period as a CSV file to go on with in a spreadsheet, one row for each by
/// number: separated by semicolons, in UTF-8 with a byte order mark, its columns named in the first row.
/// A ticket's times are in hours and counted as on the Times tab, in the hours asked for; those of its
/// deadlines are of the last of each kind that did not end as neither met nor missed, or else the last;
/// of one from before the ticket moved to another customer the time the SLA gave is left out.
/// Filtered on an agent, those columns, `first_response_at` and `solution_at` are empty, and the name of the file says so.
/// Only while figures per agent are on, and for an agent who may see those of others, a last column,
/// `assignee`, names who each ticket is assigned to; never in the file of a report for the customer,
/// which also leaves out the due instant of a deadline with no outcome yet, or that another customer's
/// SLA gave, and the title of a parent ticket.
/// In a cell of text an apostrophe stands before each sign that a spreadsheet would start a formula at.
/// Only tickets of customers within the agent's customer access are in it: a filter on another customer
/// finds none, as one on a customer that does not exist.
#[utoipa::path(get, path = "/api/statistics/export", tag = "statistics",
    params(StatisticsFilter, StatisticsExport),
    responses((status = OK, body = String, content_type = "text/csv",
            description = "The file",
            headers(("content-disposition" = String,
                description = "`attachment`, with the name of the file, which says the period and, of a \
                               report for the customer, the customer"))),
        (status = SERVICE_UNAVAILABLE, body = Problem,
            description = "Other exports are being made, or read, and the turn of this one did not \
                           come in time",
            headers(("Retry-After" = u64, description = "Seconds to wait before trying again"))),
        (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, a time zone of the installation \
                           that the core does not know, a filter on an agent while figures \
                           per agent are off, or a file larger than the core \
                           makes, or one that takes it too long"),
        (status = FORBIDDEN, body = Problem,
            description = "A filter on another agent without the permission to see their figures"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_export(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
    Query(export): Query<StatisticsExport>,
) -> Result<([(HeaderName, String); 4], Body), ApiError> {
    let (asked, filters) = (filter.asked()?, filter.filters()?);
    let (hours, language) = (filter.hours()?, export.language()?);
    let for_customer = export.for_customer(&filters)?;
    // Before a connection to the database, which it would keep from the others while it waits.
    let turn = state.exports.turn().await?;
    // On its own, for the turn to last as long as the read: the database goes on with one whose agent has
    // gone away, and the file nobody waits for is dropped with the turn.
    let made = tokio::spawn(async move {
        let now = state.clock.now();
        let agent = reader(&agent);
        let making = Making {
            hours,
            language,
            for_customer,
            for_the_database: turn.for_the_database(),
        };
        let file = statistics::tickets_file(&state.db, agent, asked, filters, making, now);
        (turn.make(file).await, turn)
    });
    let (file, turn) = made.await?;
    let file = file?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", file.name),
            ),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_LENGTH, file.content.len().to_string()),
        ],
        turn.hand_over(file.content),
    ))
}
