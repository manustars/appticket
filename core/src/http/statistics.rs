//! Statistics (ADR 0021): one read for each tab of the page. Every agent reads them, with no
//! permission; the figures count only the customers of their customer access.

use axum::{
    Json,
    extract::{Query, State},
};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{ApiError, AppState, Problem, optional_id};
use crate::auth::SignedIn;
use crate::slas::year_month_day;
use crate::statistics::{self, Asked, Filters, Overview, SlaFigures, TeamFigures};
use crate::tickets::{Priority, TicketOrigin};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(statistics_overview))
        .routes(routes!(statistics_sla))
        .routes(routes!(statistics_team))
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

/// The period and the filters of the statistics, the same for every tab. Every filter is
/// optional; together they all apply, each to the ticket as it is now.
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
        })
    }
}

/// A parameter's value; none for an empty one.
fn given(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// The Overview: the tickets opened and the tickets resolved in the period, each beside the period
/// before, and through the period by day, by week or by month, with how many were left open; when the
/// tickets opened came, from where and with which priority; and, whatever the period, how many are
/// open now, how old they are and how many are at risk. Only tickets of customers within the agent's
/// customer access are counted: a filter on another customer counts none, as one on a customer that
/// does not exist.
#[utoipa::path(get, path = "/api/statistics/overview", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = Overview), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, or a time zone of the \
                           installation that the core does not know"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_overview(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<Overview>, ApiError> {
    Ok(Json(
        statistics::overview(
            &state.db,
            &agent.customer_access,
            filter.asked()?,
            filter.filters()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The SLA tab: the shares of first response and of solution deadlines met in the period against the
/// share to respect, each beside the period before, and through the period, by priority and by
/// customer. Only deadlines of tickets of customers within the agent's customer access are counted:
/// a filter on another customer counts none, as one on a customer that does not exist.
#[utoipa::path(get, path = "/api/statistics/sla", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = SlaFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, or a time zone of the \
                           installation that the core does not know"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_sla(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<SlaFigures>, ApiError> {
    Ok(Json(
        statistics::sla(
            &state.db,
            &agent.customer_access,
            filter.asked()?,
            filter.filters()?,
            state.clock.now(),
        )
        .await?,
    ))
}

/// The Team tab, how the help desk works as a whole: the tickets open now, the proposals accepted
/// and the remote sessions opened in the period, each beside the period before and by its kinds. It
/// names no agent. Only what is of customers within the agent's customer access is counted: a
/// filter on another customer counts none, as one on a customer that does not exist. What is of no
/// ticket is not counted while a topic, a priority or an origin is filtered on.
#[utoipa::path(get, path = "/api/statistics/team", tag = "statistics",
    params(StatisticsFilter),
    responses((status = OK, body = TeamFigures), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem,
            description = "A period that ends before it starts, is longer than three years or is \
                           not within the years 2000 to 2999, or a time zone of the \
                           installation that the core does not know"),
        (status = UNAUTHORIZED, body = Problem)))]
async fn statistics_team(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<StatisticsFilter>,
) -> Result<Json<TeamFigures>, ApiError> {
    Ok(Json(
        statistics::team(
            &state.db,
            &agent.customer_access,
            filter.asked()?,
            filter.filters()?,
            state.clock.now(),
        )
        .await?,
    ))
}
