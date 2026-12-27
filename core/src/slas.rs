//! The SLAs the help desk makes, and what the installation says for all of them: its country, its
//! time zone and the two standard values (ADR 0019). Rules are in docs/domain-rules.md ("SLAs");
//! the database keeps those of the default and of names too, and refuses the deletion of an SLA
//! and any update or deletion of what a version holds (migration 0073, which says what it leaves
//! to the core).
//!
//! What an SLA says, its coverage, closed days and times, is kept as versions that never change:
//! an edit makes a new version, and the one made last is the SLA as it reads now. Whether hours
//! are a coverage and whether a time can be counted is asked of the calculator of working time
//! (`crate::working_time`), with the version's own coverage and closed days, and refused with the
//! calculator's sentence: no second set of rules for counting stands beside it. The SLA's own
//! bounds are how things are written, a time of at least 1 and how many closed days it lists.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};
use sqlx::postgres::PgQueryResult;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::{Date, Duration, Month, OffsetDateTime, Time, Weekday};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::advisory_locks::SLAS;
use crate::customer_access::CustomerAccess;
use crate::customers::is_sla_of_customer;
use crate::error::{Error, Result, rule};
use crate::sentences::breaks_the_line;
use crate::tickets::Priority;
use crate::working_time::{Calculator, Counting, Country, Coverage, DayHours, NoAnswer, TimeZone};

/// The longest name of an SLA, in characters.
const MAX_NAME: usize = 100;

/// The most closed days a version lists by hand: more than the days of two years, and a bound on
/// what one request makes the core keep.
const MAX_CLOSED_DAYS: usize = 1000;

/// Why an SLA, one of the settings that go with the SLAs or a customer's own value in place of a
/// standard one does not change as asked: each has a code of its own in the API, for the UI to say
/// it in the agent's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlaRefused {
    /// The SLA to make the default is retired.
    RetiredAsDefault,
    /// The SLA to retire is retired already.
    AlreadyRetired,
    /// The SLA to retire is the default.
    RetiringDefault,
    /// The time-zone database has no time zone of that name.
    UnknownTimeZone,
    /// The share of deadlines to respect is not from 1 to 100.
    ShareOutOfRange,
    /// The threshold for at risk is not from 0 to 100.
    ThresholdOutOfRange,
}

impl fmt::Display for SlaRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SlaRefused::RetiredAsDefault => "a retired SLA cannot be the default",
            SlaRefused::AlreadyRetired => "the SLA is already retired",
            SlaRefused::RetiringDefault => {
                "the default SLA cannot be retired: make another SLA the default first"
            }
            SlaRefused::UnknownTimeZone => {
                "the time zone is not one the product knows: give its name in the IANA time-zone \
                 database, letter for letter, such as Europe/Rome"
            }
            SlaRefused::ShareOutOfRange => {
                "the share of deadlines to respect goes from 1 to 100 percent"
            }
            SlaRefused::ThresholdOutOfRange => {
                "the threshold for at risk goes from 0 to 100 percent"
            }
        })
    }
}

impl From<SlaRefused> for Error {
    fn from(why: SlaRefused) -> Error {
        Error::Sla(why)
    }
}

/// What the installation says for every SLA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaSettings)]
pub struct Settings {
    /// The country whose national holidays the product computes, by its ISO 3166-1 code.
    pub country: Country,
    /// The installation's one time zone, by its name in the IANA time-zone database, letter for
    /// letter: `Europe/Rome`.
    pub time_zone: String,
    /// The share of deadlines the help desk means to respect, in hundredths: from 1 to 100.
    pub deadlines_to_respect_percent: i16,
    /// A ticket is at risk when less than this share of a deadline's time is left, in hundredths:
    /// from 0, with which no ticket is, to 100. A message waiting in the inbox is near the inbox time
    /// limit when less than this share of it is left.
    pub at_risk_below_percent: i16,
}

/// The installation's country, time zone and standard values.
pub async fn settings(db: &PgPool) -> Result<Settings> {
    stored_settings(db).await?
}

/// [`settings`], with the error of the database apart from that of settings the core cannot read,
/// for who goes on without them.
pub(crate) async fn stored_settings(db: impl PgExecutor<'_>) -> sqlx::Result<Result<Settings>> {
    let (country, time_zone, deadlines_to_respect_percent, at_risk_below_percent): (
        String,
        String,
        i16,
        i16,
    ) = sqlx::query_as(
        "SELECT country, time_zone, deadlines_to_respect_percent, at_risk_below_percent
         FROM installation_settings",
    )
    .fetch_one(db)
    .await?;
    let Some(country) = Country::of_code(&country) else {
        let unknown = anyhow::anyhow!("the installation's country, {country}, is not known");
        return Ok(Err(unknown.into()));
    };
    Ok(Ok(Settings {
        country,
        time_zone,
        deadlines_to_respect_percent,
        at_risk_below_percent,
    }))
}

/// The installation's time zone, for who counts by its days and needs none of the other settings.
pub(crate) async fn installation_time_zone(db: impl PgExecutor<'_>) -> Result<TimeZone> {
    let name: String = sqlx::query_scalar("SELECT time_zone FROM installation_settings")
        .fetch_one(db)
        .await?;
    known_time_zone(&name)
}

/// The installation's time zone by the name it is kept with. One the core does not know, as after
/// its database of time zones changed, is refused with what to do.
fn known_time_zone(name: &str) -> Result<TimeZone> {
    TimeZone::named(name).ok_or_else(|| {
        Error::Rule(format!(
            "the help desk's time zone, {name}, is not one the core knows, so it cannot tell what \
             day it is: someone who manages SLAs has to set it again"
        ))
    })
}

/// Which day it is at `now` by the installation's time zone.
pub(crate) async fn today(db: impl PgExecutor<'_>, now: OffsetDateTime) -> Result<Date> {
    Ok(installation_time_zone(db).await?.day_at(now)?)
}

/// Refuses a share of deadlines to respect, the installation's or a customer's own, that is none.
pub(crate) fn check_share(percent: i16) -> Result<()> {
    if !(1..=100).contains(&percent) {
        return Err(SlaRefused::ShareOutOfRange.into());
    }
    Ok(())
}

/// Refuses a threshold for at risk, the installation's or a customer's own, that is none.
pub(crate) fn check_threshold(percent: i16) -> Result<()> {
    if !(0..=100).contains(&percent) {
        return Err(SlaRefused::ThresholdOutOfRange.into());
    }
    Ok(())
}

/// Changes the installation's country, time zone and standard values. What was worked out before
/// stays as it was: nothing is counted again. The time zone there is passes also when the core no
/// longer knows it, as after its database of time zones changed, so that the other values can change.
pub async fn change_settings(db: &PgPool, settings: &Settings) -> Result<()> {
    check_share(settings.deadlines_to_respect_percent)?;
    check_threshold(settings.at_risk_below_percent)?;
    let changed = sqlx::query(
        "UPDATE installation_settings
         SET country = $1, time_zone = $2, deadlines_to_respect_percent = $3,
             at_risk_below_percent = $4
         WHERE $5 OR time_zone = $2",
    )
    .bind(settings.country.code())
    .bind(&settings.time_zone)
    .bind(settings.deadlines_to_respect_percent)
    .bind(settings.at_risk_below_percent)
    .bind(TimeZone::named(&settings.time_zone).is_some())
    .execute(db)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(SlaRefused::UnknownTimeZone.into());
    }
    Ok(())
}

/// A day of the week.
// Kept in the database by its number: from 1, Monday, to 7, Sunday.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[schema(as = Weekday)]
#[repr(i16)]
pub enum Day {
    Monday = 1,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    /// All of them, in the order of the week.
    pub const ALL: [Day; 7] = [
        Day::Monday,
        Day::Tuesday,
        Day::Wednesday,
        Day::Thursday,
        Day::Friday,
        Day::Saturday,
        Day::Sunday,
    ];

    fn weekday(self) -> Weekday {
        match self {
            Day::Monday => Weekday::Monday,
            Day::Tuesday => Weekday::Tuesday,
            Day::Wednesday => Weekday::Wednesday,
            Day::Thursday => Weekday::Thursday,
            Day::Friday => Weekday::Friday,
            Day::Saturday => Weekday::Saturday,
            Day::Sunday => Weekday::Sunday,
        }
    }
}

/// The hours of one day of a coverage, by the clock of the installation's time zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DayOfCoverage {
    pub day: Day,
    /// When the day opens, as hours and minutes: `08:30`.
    pub opens: String,
    /// When it closes, after it opens: `18:00`. `00:00` is the end of the day, so that a day can
    /// be covered up to midnight, or whole (from `00:00` to `00:00`).
    pub closes: String,
}

/// A unit a time is given in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = SlaTimeUnit)]
pub enum Unit {
    /// Minutes of coverage, or of the clock for a priority that counts at all hours and for the
    /// inbox time limit while no SLA exists.
    Minutes,
    /// Hours of coverage, or of the clock as for minutes.
    Hours,
    /// Each worth the hours of the longest day of the coverage, and 24 hours for a priority that
    /// counts at all hours. Not a unit of the inbox time limit.
    WorkingDays,
}

/// A time an SLA gives, or the inbox time limit, which is part of no SLA: a number with its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaTime)]
pub struct Amount {
    /// At least 1.
    pub amount: i32,
    pub unit: Unit,
}

impl Amount {
    pub(crate) fn of((amount, unit): (i32, Unit)) -> Amount {
        Amount { amount, unit }
    }

    /// The working time it comes to in a coverage, counted in it or at all hours. It has no
    /// answer in working days of a coverage with no hours on any day, and is too far when it
    /// comes to more than the core can hold.
    pub fn working_time(
        self,
        coverage: &Coverage,
        counting: Counting,
    ) -> std::result::Result<Duration, NoAnswer> {
        let one = match self.unit {
            Unit::Minutes => Duration::MINUTE,
            Unit::Hours => Duration::HOUR,
            Unit::WorkingDays => coverage.working_day(counting)?,
        };
        one.checked_mul(self.amount).ok_or(NoAnswer::TooFar)
    }

    /// The working time it comes to by `calculator`, and when that is used up from `start`.
    pub(crate) fn counted_from(
        self,
        calculator: &Calculator,
        counting: Counting,
        start: OffsetDateTime,
    ) -> std::result::Result<(Duration, OffsetDateTime), NoAnswer> {
        let working_time = self.working_time(&calculator.coverage, counting)?;
        let ends_at = calculator.ends_at(counting, start, working_time)?;
        Ok((working_time, ends_at))
    }
}

/// The times an SLA gives the tickets of one priority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaPriorityTimes)]
pub struct PriorityTimes {
    /// Until an agent's first reply; none for no deadline of this kind.
    #[serde(default)]
    pub first_response: Option<Amount>,
    /// Until the ticket is resolved; none for no deadline of this kind.
    #[serde(default)]
    pub solution: Option<Amount>,
    /// Whether the priority counts at all hours of every day, closed days included, rather than
    /// in the coverage.
    #[serde(default)]
    pub at_all_hours: bool,
}

impl PriorityTimes {
    /// Which hours the priority's times are counted in.
    pub fn counting(&self) -> Counting {
        if self.at_all_hours {
            Counting::AtAllHours
        } else {
            Counting::InCoverage
        }
    }
}

/// The times of an SLA, by priority. A priority left out has no time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaTimes)]
pub struct Times {
    #[serde(default)]
    pub low: PriorityTimes,
    #[serde(default)]
    pub normal: PriorityTimes,
    #[serde(default)]
    pub high: PriorityTimes,
    #[serde(default)]
    pub urgent: PriorityTimes,
}

impl Times {
    /// The times of the tickets of a priority.
    pub fn of(&self, priority: Priority) -> &PriorityTimes {
        match priority {
            Priority::Low => &self.low,
            Priority::Normal => &self.normal,
            Priority::High => &self.high,
            Priority::Urgent => &self.urgent,
        }
    }

    fn of_mut(&mut self, priority: Priority) -> &mut PriorityTimes {
        match priority {
            Priority::Low => &mut self.low,
            Priority::Normal => &mut self.normal,
            Priority::High => &mut self.high,
            Priority::Urgent => &mut self.urgent,
        }
    }
}

const PRIORITIES: [(Priority, &str); 4] = [
    (Priority::Low, "low"),
    (Priority::Normal, "normal"),
    (Priority::High, "high"),
    (Priority::Urgent, "urgent"),
];

/// What an SLA says: what one version of it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaContent)]
pub struct Content {
    /// The hours of each day of the week that has any, one interval a day, by the clock of the
    /// installation's time zone. A day left out has no coverage; read back, the days come from
    /// Monday.
    pub coverage: Vec<DayOfCoverage>,
    /// Whether the national holidays of the installation's country are closed days.
    pub national_holidays_closed: bool,
    /// The other closed days, listed by hand, each as year, month and day, `2027-06-29`; read
    /// back, in order and each once.
    #[serde(default)]
    pub closed_days: Vec<String>,
    #[serde(default)]
    pub times: Times,
}

/// A content the calculator counts: its hours as the calculator reads them and its closed days
/// each once, ready to be kept.
struct Counted {
    hours: Vec<(Day, Time, Time)>,
    closed_days: BTreeSet<Date>,
}

impl Content {
    /// The hours of each day as they are written, from Monday; refused if not written as hours
    /// and minutes.
    fn hours(&self) -> Result<Vec<(Day, Time, Time)>> {
        let mut hours = Vec::new();
        for day in &self.coverage {
            hours.push((
                day.day,
                hour_and_minute(&day.opens)?,
                hour_and_minute(&day.closes)?,
            ));
        }
        hours.sort_by_key(|(day, ..)| *day);
        Ok(hours)
    }

    /// The coverage as the calculator reads it: what the calculator refuses of the hours is
    /// refused with its own sentence.
    pub fn coverage(&self) -> Result<Coverage> {
        let mut days = Vec::new();
        for (day, opens, closes) in self.hours()? {
            let hours = DayHours::new(opens, closes).or_else(|e| rule(e.to_string()))?;
            days.push((day.weekday(), hours));
        }
        Coverage::new(days).or_else(|e| rule(e.to_string()))
    }

    /// What working time is counted by under this content, in the installation's country and time
    /// zone.
    pub fn calculator(&self, settings: &Settings) -> Result<Calculator> {
        let time_zone = known_time_zone(&settings.time_zone)?;
        Ok(Calculator {
            coverage: self.coverage()?,
            closed_days: self
                .closed_days
                .iter()
                .map(|day| closed_day(day))
                .collect::<Result<_>>()?,
            national_holidays_closed: self.national_holidays_closed,
            country: settings.country,
            time_zone,
        })
    }

    /// Refuses what the calculator cannot count: hours it refuses, and a time it has no end for,
    /// asked from `now`.
    fn counted(&self, settings: &Settings, now: OffsetDateTime) -> Result<Counted> {
        let hours = self.hours()?;
        let calculator = self.calculator(settings)?;
        if calculator.closed_days.len() > MAX_CLOSED_DAYS {
            return rule(format!(
                "an SLA lists at most {MAX_CLOSED_DAYS} closed days"
            ));
        }
        for (priority, name) in PRIORITIES {
            let times = self.times.of(priority);
            for (which, time) in [
                ("first response", times.first_response),
                ("solution", times.solution),
            ] {
                let Some(time) = time else { continue };
                if time.amount < 1 {
                    return rule(format!(
                        "the {which} time of {name} tickets must be at least 1: leave it out for \
                         no deadline"
                    ));
                }
                if let Err(no_answer) = time.counted_from(&calculator, times.counting(), now) {
                    return rule(format!(
                        "the {which} time of {name} tickets cannot be counted: {no_answer}"
                    ));
                }
            }
        }
        Ok(Counted {
            hours,
            closed_days: calculator.closed_days,
        })
    }
}

/// The number written as exactly `count` digits.
fn digits<T: std::str::FromStr>(part: &str, count: usize) -> Option<T> {
    (part.len() == count && part.bytes().all(|b| b.is_ascii_digit()))
        .then(|| part.parse().ok())
        .flatten()
}

/// The time written as hours and minutes, `08:30`.
fn hour_and_minute(written: &str) -> Result<Time> {
    written
        .split_once(':')
        .and_then(|(hour, minute)| Time::from_hms(digits(hour, 2)?, digits(minute, 2)?, 0).ok())
        .ok_or_else(|| {
            Error::Rule(
                "the hours of a day are written as hours and minutes, such as 08:30".to_owned(),
            )
        })
}

/// The day written as year, month and day, `2027-06-29`; none for what is no day written so.
pub(crate) fn year_month_day(written: &str) -> Option<Date> {
    let mut parts = written.splitn(3, '-');
    let year = digits(parts.next()?, 4)?;
    let month = Month::try_from(digits::<u8>(parts.next()?, 2)?).ok()?;
    Date::from_calendar_date(year, month, digits(parts.next()?, 2)?).ok()
}

/// A closed day an SLA lists by hand, as [`year_month_day`] reads it.
fn closed_day(written: &str) -> Result<Date> {
    year_month_day(written).ok_or_else(|| {
        Error::Rule(
            "a closed day is written as year, month and day, such as 2027-06-29, and is a day \
             of the calendar"
                .to_owned(),
        )
    })
}

/// The day as [`year_month_day`] reads it.
pub(crate) fn written_day(day: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        day.year(),
        u8::from(day.month()),
        day.day()
    )
}

/// The time as `hour_and_minute` reads it.
fn written(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// A version of an SLA: what it said from when the version was made until the next one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = SlaVersion)]
pub struct Version {
    pub id: Uuid,
    /// From 1, in the order the versions of the SLA were made in.
    pub number: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub content: Content,
}

/// An SLA as the list shows it, as it reads now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Sla {
    pub id: Uuid,
    pub name: String,
    /// Whether it is the default: while any SLA exists, exactly one that is not retired is.
    pub is_default: bool,
    /// When it was retired; a retired SLA stays on the tickets that have it.
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
    /// How many customers have it, by name or as the default, offboarded ones left out: for an
    /// agent with a limited customer access, how many of their customers do.
    pub customers: i64,
    /// Its latest version: an edit makes a new one, and no version is ever changed.
    pub version: Version,
}

/// Every SLA, whatever the access, with its latest version and how many customers within the access
/// have it: those not retired first, then by name.
pub async fn list(db: &PgPool, access: &CustomerAccess) -> Result<Vec<Sla>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        name: String,
        is_default: bool,
        retired_at: Option<OffsetDateTime>,
        customers: i64,
        version: Uuid,
        number: i32,
        created_at: OffsetDateTime,
    }
    let mut db = db.acquire().await?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT s.id, s.name, s.is_default, s.retired_at,
                (SELECT count(*) FROM customers c
                 WHERE c.offboarded_at IS NULL AND ($1::uuid[] IS NULL OR c.id = ANY($1))
                   AND ",
        is_sla_of_customer!(),
        ") AS customers,
                v.id AS version, v.number, v.created_at
         FROM slas s
         JOIN sla_versions v ON v.sla_id = s.id
         WHERE v.number = (SELECT max(number) FROM sla_versions WHERE sla_id = s.id)
         ORDER BY s.retired_at IS NOT NULL, lower(s.name), s.id"
    ))
    .bind(access.narrowing())
    .fetch_all(&mut *db)
    .await?;
    let versions: Vec<Uuid> = rows.iter().map(|row| row.version).collect();
    let mut contents = contents(&mut db, &versions).await?;
    rows.into_iter()
        .map(|row| {
            let content = contents.remove(&row.version);
            Ok(Sla {
                id: row.id,
                name: row.name,
                is_default: row.is_default,
                retired_at: row.retired_at,
                customers: row.customers,
                version: Version {
                    id: row.version,
                    number: row.number,
                    created_at: row.created_at,
                    content: content
                        .ok_or_else(|| anyhow::anyhow!("a version of an SLA says nothing"))?,
                },
            })
        })
        .collect()
}

/// The name of the default SLA and what it says now; nothing while no SLA exists.
pub(crate) async fn default_now(db: &mut PgConnection) -> sqlx::Result<Option<(String, Content)>> {
    let default: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT s.name, v.id FROM slas s JOIN sla_versions v ON v.sla_id = s.id
         WHERE s.is_default ORDER BY v.number DESC LIMIT 1",
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((name, version)) = default else {
        return Ok(None);
    };
    let content = contents(db, &[version]).await?.remove(&version);
    Ok(content.map(|content| (name, content)))
}

/// What each of `versions` says. All of a version is written with it and never changes, so that
/// the reads here need no view of their own.
pub(crate) async fn contents(
    db: &mut PgConnection,
    versions: &[Uuid],
) -> sqlx::Result<HashMap<Uuid, Content>> {
    let holidays_and_days: Vec<(Uuid, bool, Vec<Date>)> = sqlx::query_as(
        "SELECT id, national_holidays_closed, closed_days FROM sla_versions WHERE id = ANY($1)",
    )
    .bind(versions)
    .fetch_all(&mut *db)
    .await?;
    let hours: Vec<(Uuid, Day, Time, Time)> = sqlx::query_as(
        "SELECT version_id, weekday, opens, closes FROM sla_version_hours
         WHERE version_id = ANY($1) ORDER BY weekday",
    )
    .bind(versions)
    .fetch_all(&mut *db)
    .await?;
    type TimesRow = (
        Uuid,
        Priority,
        Option<i32>,
        Option<Unit>,
        Option<i32>,
        Option<Unit>,
        bool,
    );
    let times: Vec<TimesRow> = sqlx::query_as(
        "SELECT version_id, priority, first_response_amount, first_response_unit,
                solution_amount, solution_unit, at_all_hours
         FROM sla_version_times WHERE version_id = ANY($1)",
    )
    .bind(versions)
    .fetch_all(&mut *db)
    .await?;

    let mut contents: HashMap<Uuid, Content> = holidays_and_days
        .into_iter()
        .map(|(version, national_holidays_closed, closed_days)| {
            let content = Content {
                coverage: Vec::new(),
                national_holidays_closed,
                closed_days: closed_days.into_iter().map(written_day).collect(),
                times: Times::default(),
            };
            (version, content)
        })
        .collect();
    for (version, day, opens, closes) in hours {
        if let Some(content) = contents.get_mut(&version) {
            content.coverage.push(DayOfCoverage {
                day,
                opens: written(opens),
                closes: written(closes),
            });
        }
    }
    for (version, priority, first_amount, first_unit, solution_amount, solution_unit, all) in times
    {
        if let Some(content) = contents.get_mut(&version) {
            *content.times.of_mut(priority) = PriorityTimes {
                first_response: first_amount.zip(first_unit).map(Amount::of),
                solution: solution_amount.zip(solution_unit).map(Amount::of),
                at_all_hours: all,
            };
        }
    }
    Ok(contents)
}

/// The SLA a ticket took, in the version it took.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct TicketSla {
    pub id: Uuid,
    /// Its name now.
    pub name: String,
    /// The number of the version the ticket took: what the SLA said then holds for the ticket,
    /// whatever was edited since, until its priority changes or it moves to another customer.
    pub version: i32,
}

/// The SLA of each of `tickets` that has one.
pub async fn of_tickets(db: &PgPool, tickets: &[Uuid]) -> Result<HashMap<Uuid, TicketSla>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        ticket_id: Uuid,
        #[sqlx(flatten)]
        sla: TicketSla,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT t.id AS ticket_id, s.id, s.name, v.number AS version
         FROM tickets t
         JOIN sla_versions v ON v.id = t.sla_version_id
         JOIN slas s ON s.id = v.sla_id
         WHERE t.id = ANY($1)",
    )
    .bind(tickets)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.ticket_id, row.sla))
        .collect())
}

/// The name of an SLA as it is kept: trimmed, on one line, at most 100 characters.
fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return rule("the name of an SLA cannot be empty");
    }
    if name.chars().count() > MAX_NAME {
        return rule(format!(
            "the name of an SLA is at most {MAX_NAME} characters long"
        ));
    }
    if name.chars().any(breaks_the_line) {
        return rule("the name of an SLA is on one line");
    }
    Ok(name.to_owned())
}

/// Refuses a name that an SLA that is not retired has, other than `except`, ignoring case.
async fn name_is_free(tx: &mut PgConnection, name: &str, except: Option<Uuid>) -> Result<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM slas
                        WHERE lower(name) = lower($1) AND retired_at IS NULL
                          AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(except)
    .fetch_one(tx)
    .await?;
    if taken {
        return rule(format!("there is already an SLA called {name}"));
    }
    Ok(())
}

/// The turn of the changes of the SLAs, until the transaction ends: every change of an SLA takes
/// it first, and nothing but SLAs and their versions afterwards (the order of locks is in
/// `crate::advisory_locks`, with what the turn is for).
async fn take_the_turn(tx: &mut PgConnection) -> Result<()> {
    Ok(crate::advisory_locks::take_the_turn(tx, SLAS).await?)
}

/// How an SLA stands, for a change of it.
struct Standing {
    is_default: bool,
    retired: bool,
}

/// Takes the turn of the changes of the SLAs, then reads how the SLA `id` stands; not found if
/// there is none.
async fn take(tx: &mut PgConnection, id: Uuid) -> Result<Standing> {
    take_the_turn(tx).await?;
    let standing: Option<(bool, bool)> =
        sqlx::query_as("SELECT is_default, retired_at IS NOT NULL FROM slas WHERE id = $1")
            .bind(id)
            .fetch_optional(tx)
            .await?;
    let (is_default, retired) = standing.ok_or(Error::NotFound("SLA"))?;
    Ok(Standing {
        is_default,
        retired,
    })
}

/// Shared-locks the SLA an agent chooses for a customer, refused when retired, until the choice is
/// written: retiring it waits, and a choice that waited for that reads it retired. Taken after the
/// customer.
pub(crate) async fn share_for_customer(tx: &mut PgConnection, id: Uuid) -> Result<()> {
    let retired: Option<bool> =
        sqlx::query_scalar("SELECT retired_at IS NOT NULL FROM slas WHERE id = $1 FOR SHARE")
            .bind(id)
            .fetch_optional(tx)
            .await?;
    match retired {
        None => Err(Error::NotFound("SLA")),
        Some(true) => rule("a retired SLA cannot be chosen for a customer"),
        Some(false) => Ok(()),
    }
}

/// The answer to a write of an SLA's name. The core cleans the name before it is written; should
/// the database still find one that is not a name, the agent reads what a name is rather than an
/// internal error.
fn name_written(written: sqlx::Result<PgQueryResult>) -> Result<()> {
    match written {
        Err(sqlx::Error::Database(e)) if e.constraint() == Some("slas_name_check") => {
            rule(format!(
                "the name of an SLA is on one line, trimmed and at most {MAX_NAME} characters long"
            ))
        }
        other => Ok(other.map(drop)?),
    }
}

/// Writes a version of the SLA `sla` with the next number; its id.
async fn write_version(
    tx: &mut PgConnection,
    sla: Uuid,
    content: &Content,
    counted: Counted,
    now: OffsetDateTime,
) -> Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO sla_versions
             (id, sla_id, number, created_at, national_holidays_closed, closed_days)
         SELECT $1, $2, coalesce(max(number), 0) + 1, $3, $4, $5
         FROM sla_versions WHERE sla_id = $2",
    )
    .bind(id)
    .bind(sla)
    .bind(now)
    .bind(content.national_holidays_closed)
    .bind(counted.closed_days.into_iter().collect::<Vec<Date>>())
    .execute(&mut *tx)
    .await?;
    for (day, opens, closes) in counted.hours {
        sqlx::query(
            "INSERT INTO sla_version_hours (version_id, weekday, opens, closes)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(day)
        .bind(opens)
        .bind(closes)
        .execute(&mut *tx)
        .await?;
    }
    for (priority, _) in PRIORITIES {
        let times = content.times.of(priority);
        sqlx::query(
            "INSERT INTO sla_version_times
                 (version_id, priority, first_response_amount, first_response_unit,
                  solution_amount, solution_unit, at_all_hours)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(priority)
        .bind(times.first_response.map(|time| time.amount))
        .bind(times.first_response.map(|time| time.unit))
        .bind(times.solution.map(|time| time.amount))
        .bind(times.solution.map(|time| time.unit))
        .bind(times.at_all_hours)
        .execute(&mut *tx)
        .await?;
    }
    Ok(id)
}

/// Makes an SLA with its first version, at `now`; its id. The first SLA made becomes the default.
pub async fn create(
    db: &PgPool,
    name: &str,
    content: &Content,
    now: OffsetDateTime,
) -> Result<Uuid> {
    let name = clean_name(name)?;
    let counted = content.counted(&settings(db).await?, now)?;
    let mut tx = db.begin().await?;
    take_the_turn(&mut tx).await?;
    name_is_free(&mut tx, &name, None).await?;
    let id = Uuid::new_v4();
    let made = sqlx::query(
        "INSERT INTO slas (id, name, is_default, created_at)
         VALUES ($1, $2, NOT EXISTS (SELECT 1 FROM slas WHERE is_default), $3)",
    )
    .bind(id)
    .bind(&name)
    .bind(now)
    .execute(&mut *tx)
    .await;
    name_written(made)?;
    write_version(&mut tx, id, content, counted, now).await?;
    tx.commit().await?;
    Ok(id)
}

/// Renames an SLA. Its versions stay as they are: the name is no part of what an SLA says.
pub async fn rename(db: &PgPool, id: Uuid, name: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    // The SLA before the name, as for an edit: one that does not exist is not found whatever
    // the name, and a retired one is not renamed.
    if take(&mut tx, id).await?.retired {
        return rule("a retired SLA is not renamed");
    }
    let name = clean_name(name)?;
    name_is_free(&mut tx, &name, Some(id)).await?;
    let renamed = sqlx::query("UPDATE slas SET name = $2 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .execute(&mut *tx)
        .await;
    name_written(renamed)?;
    tx.commit().await?;
    Ok(())
}

/// Edits an SLA: makes a new version of it, at `now`, and leaves every version before as it was;
/// the new version's id.
pub async fn edit(db: &PgPool, id: Uuid, content: &Content, now: OffsetDateTime) -> Result<Uuid> {
    let settings = settings(db).await?;
    let mut tx = db.begin().await?;
    // The SLA before what is asked of it: one that does not exist is not found whatever the
    // content, and a retired one is not edited.
    if take(&mut tx, id).await?.retired {
        return rule("a retired SLA is not edited");
    }
    let counted = content.counted(&settings, now)?;
    let version = write_version(&mut tx, id, content, counted, now).await?;
    tx.commit().await?;
    Ok(version)
}

/// Makes an SLA the default, taking it from the one before.
pub async fn make_default(db: &PgPool, id: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let standing = take(&mut tx, id).await?;
    if standing.retired {
        return Err(SlaRefused::RetiredAsDefault.into());
    }
    if standing.is_default {
        return Ok(());
    }
    // In two statements: one that changed both rows could find two defaults on its way.
    sqlx::query("UPDATE slas SET is_default = false WHERE is_default")
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE slas SET is_default = true WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Retires an SLA, at `now`: it stays on the tickets that have it and is chosen for no customer.
/// The default is not retired until another SLA is made the default.
pub async fn retire(db: &PgPool, id: Uuid, now: OffsetDateTime) -> Result<()> {
    let mut tx = db.begin().await?;
    let standing = take(&mut tx, id).await?;
    if standing.retired {
        return Err(SlaRefused::AlreadyRetired.into());
    }
    if standing.is_default {
        return Err(SlaRefused::RetiringDefault.into());
    }
    sqlx::query("UPDATE slas SET retired_at = $2 WHERE id = $1")
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> Content {
        Content {
            coverage: vec![DayOfCoverage {
                day: Day::Monday,
                opens: "08:30".to_owned(),
                closes: "18:00".to_owned(),
            }],
            national_holidays_closed: true,
            closed_days: vec!["2027-06-29".to_owned()],
            times: Times {
                normal: PriorityTimes {
                    solution: Some(Amount {
                        amount: 3,
                        unit: Unit::WorkingDays,
                    }),
                    ..PriorityTimes::default()
                },
                ..Times::default()
            },
        }
    }

    /// The database refuses, by whatever writes to it, the update and the deletion of a version
    /// and of the rows of its hours and times, the deletion of an SLA and emptying their tables.
    #[sqlx::test]
    async fn the_database_keeps_versions_as_they_are_and_slas_from_being_deleted(db: PgPool) {
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let id = create(&db, "Standard", &content(), now).await.unwrap();
        let before = list(&db, &CustomerAccess::All).await.unwrap();

        for change in [
            "UPDATE sla_versions SET national_holidays_closed = false",
            "UPDATE sla_version_hours SET closes = '19:00'",
            "UPDATE sla_version_times SET solution_amount = 30",
            "DELETE FROM sla_version_times",
            "DELETE FROM sla_version_hours",
            "DELETE FROM sla_versions",
            "DELETE FROM slas",
            "TRUNCATE sla_version_times",
            "TRUNCATE sla_version_hours",
            "TRUNCATE slas CASCADE",
        ] {
            let refused = sqlx::query(change).execute(&db).await.unwrap_err();
            assert_eq!(
                refused.as_database_error().unwrap().code().as_deref(),
                Some("23001"),
                "{change}: {refused}"
            );
        }
        assert_eq!(list(&db, &CustomerAccess::All).await.unwrap(), before);
        assert_eq!(before[0].id, id);
    }

    /// The database keeps the default too: no change ends with SLAs and no default among them,
    /// with two defaults, or with a default that is retired.
    #[sqlx::test]
    async fn the_database_keeps_one_default(db: PgPool) {
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        create(&db, "Standard", &content(), now).await.unwrap();
        create(&db, "Premium", &content(), now).await.unwrap();

        for (change, constraint) in [
            ("UPDATE slas SET is_default = false", "slas_have_a_default"),
            ("UPDATE slas SET is_default = true", "slas_one_default"),
            (
                "UPDATE slas SET retired_at = now() WHERE is_default",
                "slas_default_not_retired",
            ),
        ] {
            let refused = sqlx::query(change).execute(&db).await.unwrap_err();
            assert_eq!(
                refused.as_database_error().unwrap().constraint(),
                Some(constraint),
                "{change}: {refused}"
            );
        }
    }
}
