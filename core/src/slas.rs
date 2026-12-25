//! The SLAs the help desk makes, and what the installation says for all of them: its country, its
//! time zone and the two standard values (ADR 0019). Rules are in docs/domain-rules.md ("SLAs");
//! the database keeps them too (migration 0073).
//!
//! What an SLA says, its coverage, closed days and times, is kept as versions that never change:
//! an edit makes a new version, and the one made last is the SLA as it reads now. What is refused
//! of a version is what the calculator of working time refuses or cannot count
//! (`crate::working_time`), asked with the version's own coverage and closed days: no second set
//! of rules stands beside it.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::{Date, Duration, Month, OffsetDateTime, Time, Weekday};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::advisory_locks::{SLAS, take_turn};
use crate::error::{Error, Result, rule};
use crate::tickets::Priority;
use crate::working_time::{Calculator, Counting, Country, Coverage, DayHours, NoAnswer, TimeZone};

/// The longest name of an SLA, in characters.
const MAX_NAME: usize = 100;

/// The most closed days a version lists by hand: more than the days of two years, and a bound on
/// what one request makes the core keep.
const MAX_CLOSED_DAYS: usize = 1000;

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
    /// from 0, with which no ticket is, to 100.
    pub at_risk_below_percent: i16,
}

/// The installation's country, time zone and standard values.
pub async fn settings(db: &PgPool) -> Result<Settings> {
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
    let country = Country::of_code(&country)
        .ok_or_else(|| anyhow::anyhow!("the installation's country, {country}, is not known"))?;
    Ok(Settings {
        country,
        time_zone,
        deadlines_to_respect_percent,
        at_risk_below_percent,
    })
}

/// Changes the installation's country, time zone and standard values. What was worked out before
/// stays as it was: nothing is counted again.
pub async fn change_settings(db: &PgPool, settings: &Settings) -> Result<()> {
    if TimeZone::named(&settings.time_zone).is_none() {
        return rule(
            "the time zone is not one the product knows: give its name in the IANA time-zone \
             database, letter for letter, such as Europe/Rome",
        );
    }
    if !(1..=100).contains(&settings.deadlines_to_respect_percent) {
        return rule("the share of deadlines to respect goes from 1 to 100 percent");
    }
    if !(0..=100).contains(&settings.at_risk_below_percent) {
        return rule("the threshold for at risk goes from 0 to 100 percent");
    }
    sqlx::query(
        "UPDATE installation_settings
         SET country = $1, time_zone = $2, deadlines_to_respect_percent = $3,
             at_risk_below_percent = $4",
    )
    .bind(settings.country.code())
    .bind(&settings.time_zone)
    .bind(settings.deadlines_to_respect_percent)
    .bind(settings.at_risk_below_percent)
    .execute(db)
    .await?;
    Ok(())
}

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = Weekday)]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    const ALL: [Day; 7] = [
        Day::Monday,
        Day::Tuesday,
        Day::Wednesday,
        Day::Thursday,
        Day::Friday,
        Day::Saturday,
        Day::Sunday,
    ];

    fn weekday(self) -> Weekday {
        Weekday::Monday.nth_next(self.number() - 1)
    }

    /// From 1, Monday, to 7, Sunday: as the database keeps it.
    fn number(self) -> u8 {
        match self {
            Day::Monday => 1,
            Day::Tuesday => 2,
            Day::Wednesday => 3,
            Day::Thursday => 4,
            Day::Friday => 5,
            Day::Saturday => 6,
            Day::Sunday => 7,
        }
    }

    fn numbered(number: i16) -> Option<Day> {
        Day::ALL
            .into_iter()
            .find(|day| i16::from(day.number()) == number)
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = SlaTimeUnit)]
pub enum Unit {
    /// Minutes of coverage, or of the clock for a priority that counts at all hours.
    Minutes,
    /// Hours of coverage, or of the clock for a priority that counts at all hours.
    Hours,
    /// Each worth the hours of the longest day of the coverage, and 24 hours for a priority that
    /// counts at all hours.
    WorkingDays,
}

impl Unit {
    fn as_str(self) -> &'static str {
        match self {
            Unit::Minutes => "minutes",
            Unit::Hours => "hours",
            Unit::WorkingDays => "working_days",
        }
    }

    fn parse(name: &str) -> Option<Unit> {
        [Unit::Minutes, Unit::Hours, Unit::WorkingDays]
            .into_iter()
            .find(|unit| unit.as_str() == name)
    }
}

/// A time an SLA gives: a number with its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = SlaTime)]
pub struct Amount {
    /// At least 1.
    pub amount: i32,
    pub unit: Unit,
}

impl Amount {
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
        hours.sort_by_key(|(day, ..)| day.number());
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
        let Some(time_zone) = TimeZone::named(&settings.time_zone) else {
            return rule(
                "the installation's time zone is not one the product knows: set it again, where \
                 the SLAs are administered",
            );
        };
        Ok(Calculator {
            coverage: self.coverage()?,
            closed_days: self
                .closed_days
                .iter()
                .map(|day| year_month_day(day))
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
        if self.closed_days.len() > MAX_CLOSED_DAYS {
            return rule(format!(
                "an SLA lists at most {MAX_CLOSED_DAYS} closed days"
            ));
        }
        let calculator = self.calculator(settings)?;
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
                let counting = times.counting();
                let ends = time
                    .working_time(&calculator.coverage, counting)
                    .and_then(|working_time| calculator.ends_at(counting, now, working_time));
                if let Err(no_answer) = ends {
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

/// The day written as year, month and day, `2027-06-29`.
fn year_month_day(written: &str) -> Result<Date> {
    let mut parts = written.splitn(3, '-');
    let mut day = || {
        let year = digits(parts.next()?, 4)?;
        let month = Month::try_from(digits::<u8>(parts.next()?, 2)?).ok()?;
        Date::from_calendar_date(year, month, digits(parts.next()?, 2)?).ok()
    };
    day().ok_or_else(|| {
        Error::Rule(
            "a closed day is written as year, month and day, such as 2027-06-29, and is a day \
             of the calendar"
                .to_owned(),
        )
    })
}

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
    /// Its latest version: an edit makes a new one, and no version is ever changed.
    pub version: Version,
}

/// Every SLA with its latest version: those not retired first, then by name.
pub async fn list(db: &PgPool) -> Result<Vec<Sla>> {
    type Row = (
        Uuid,
        String,
        bool,
        Option<OffsetDateTime>,
        Uuid,
        i32,
        OffsetDateTime,
        bool,
        Vec<Date>,
    );
    let mut tx = db.begin().await?;
    // One view of the SLAs for the three reads, so that a version made between them is not read
    // without its hours.
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT s.id, s.name, s.is_default, s.retired_at,
                v.id, v.number, v.created_at, v.national_holidays_closed, v.closed_days
         FROM slas s
         JOIN sla_versions v ON v.sla_id = s.id
         WHERE v.number = (SELECT max(number) FROM sla_versions WHERE sla_id = s.id)
         ORDER BY s.retired_at IS NOT NULL, lower(s.name), s.id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let versions: Vec<Uuid> = rows.iter().map(|row| row.4).collect();
    let hours: Vec<(Uuid, i16, Time, Time)> = sqlx::query_as(
        "SELECT version_id, weekday, opens, closes FROM sla_version_hours
         WHERE version_id = ANY($1) ORDER BY weekday",
    )
    .bind(&versions)
    .fetch_all(&mut *tx)
    .await?;
    type TimesRow = (
        Uuid,
        Priority,
        Option<i32>,
        Option<String>,
        Option<i32>,
        Option<String>,
        bool,
    );
    let times: Vec<TimesRow> = sqlx::query_as(
        "SELECT version_id, priority, first_response_amount, first_response_unit,
                solution_amount, solution_unit, at_all_hours
         FROM sla_version_times WHERE version_id = ANY($1)",
    )
    .bind(&versions)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut coverage_of: HashMap<Uuid, Vec<DayOfCoverage>> = HashMap::new();
    for (version, weekday, opens, closes) in hours {
        let day = Day::numbered(weekday)
            .ok_or_else(|| anyhow::anyhow!("a coverage has a day numbered {weekday}"))?;
        coverage_of.entry(version).or_default().push(DayOfCoverage {
            day,
            opens: written(opens),
            closes: written(closes),
        });
    }
    let mut times_of: HashMap<Uuid, Times> = HashMap::new();
    for (version, priority, first_amount, first_unit, solution_amount, solution_unit, all) in times
    {
        *times_of.entry(version).or_default().of_mut(priority) = PriorityTimes {
            first_response: amount(first_amount, first_unit)?,
            solution: amount(solution_amount, solution_unit)?,
            at_all_hours: all,
        };
    }
    Ok(rows
        .into_iter()
        .map(
            |(id, name, is_default, retired_at, version, number, created_at, holidays, days)| Sla {
                id,
                name,
                is_default,
                retired_at,
                version: Version {
                    id: version,
                    number,
                    created_at,
                    content: Content {
                        coverage: coverage_of.remove(&version).unwrap_or_default(),
                        national_holidays_closed: holidays,
                        closed_days: days.iter().map(Date::to_string).collect(),
                        times: times_of.remove(&version).unwrap_or_default(),
                    },
                },
            },
        )
        .collect())
}

/// A time as it is kept: its number and its unit, or neither.
fn amount(amount: Option<i32>, unit: Option<String>) -> Result<Option<Amount>> {
    match (amount, unit) {
        (Some(amount), Some(unit)) => {
            let unit = Unit::parse(&unit)
                .ok_or_else(|| anyhow::anyhow!("a time of an SLA is in {unit}"))?;
            Ok(Some(Amount { amount, unit }))
        }
        _ => Ok(None),
    }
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
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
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

/// What a change needs to know of the SLA it changes.
struct Kept {
    is_default: bool,
    retired: bool,
}

/// Takes the turn of the changes of the SLAs, then the SLA `id` as it is; not found if there is
/// none. Every change of the SLAs starts here or with `take_turn`, and takes nothing but SLAs and
/// their versions afterwards (the order of locks is in `crate::advisory_locks`).
async fn take(tx: &mut PgConnection, id: Uuid) -> Result<Kept> {
    take_turn(tx, SLAS, "").await?;
    let kept: Option<(bool, bool)> =
        sqlx::query_as("SELECT is_default, retired_at IS NOT NULL FROM slas WHERE id = $1")
            .bind(id)
            .fetch_optional(tx)
            .await?;
    let (is_default, retired) = kept.ok_or(Error::NotFound("SLA"))?;
    Ok(Kept {
        is_default,
        retired,
    })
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
        .bind(i16::from(day.number()))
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
        .bind(times.first_response.map(|time| time.unit.as_str()))
        .bind(times.solution.map(|time| time.amount))
        .bind(times.solution.map(|time| time.unit.as_str()))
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
    take_turn(&mut tx, SLAS, "").await?;
    name_is_free(&mut tx, &name, None).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO slas (id, name, is_default, created_at)
         VALUES ($1, $2, NOT EXISTS (SELECT 1 FROM slas WHERE is_default), $3)",
    )
    .bind(id)
    .bind(&name)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    write_version(&mut tx, id, content, counted, now).await?;
    tx.commit().await?;
    Ok(id)
}

/// Renames an SLA. Its versions stay as they are: the name is no part of what an SLA says.
pub async fn rename(db: &PgPool, id: Uuid, name: &str) -> Result<()> {
    let name = clean_name(name)?;
    let mut tx = db.begin().await?;
    if take(&mut tx, id).await?.retired {
        return rule("a retired SLA is not renamed");
    }
    name_is_free(&mut tx, &name, Some(id)).await?;
    sqlx::query("UPDATE slas SET name = $2 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Edits an SLA: makes a new version of it, at `now`, and leaves every version before as it was;
/// the new version's id.
pub async fn edit(db: &PgPool, id: Uuid, content: &Content, now: OffsetDateTime) -> Result<Uuid> {
    let counted = content.counted(&settings(db).await?, now)?;
    let mut tx = db.begin().await?;
    if take(&mut tx, id).await?.retired {
        return rule("a retired SLA is not edited");
    }
    let version = write_version(&mut tx, id, content, counted, now).await?;
    tx.commit().await?;
    Ok(version)
}

/// Makes an SLA the default, taking it from the one before.
pub async fn make_default(db: &PgPool, id: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let kept = take(&mut tx, id).await?;
    if kept.retired {
        return rule("a retired SLA cannot be the default");
    }
    if kept.is_default {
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
    let kept = take(&mut tx, id).await?;
    if kept.retired {
        return rule("the SLA is already retired");
    }
    if kept.is_default {
        return rule("the default SLA cannot be retired: make another SLA the default first");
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

    /// The database keeps what the core says of versions and of retiring: nothing of a version
    /// is changed or deleted, by whatever writes to it, and no SLA is deleted.
    #[sqlx::test]
    async fn the_database_keeps_versions_as_they_are_and_slas_from_being_deleted(db: PgPool) {
        let now = OffsetDateTime::now_utc();
        let id = create(&db, "Standard", &content(), now).await.unwrap();
        let before = list(&db).await.unwrap();

        for change in [
            "UPDATE sla_versions SET national_holidays_closed = false",
            "UPDATE sla_version_hours SET closes = '19:00'",
            "UPDATE sla_version_times SET solution_amount = 30",
            "DELETE FROM sla_version_times",
            "DELETE FROM sla_version_hours",
            "DELETE FROM sla_versions",
            "DELETE FROM slas",
        ] {
            let refused = sqlx::query(change).execute(&db).await.unwrap_err();
            assert_eq!(
                refused.as_database_error().unwrap().code().as_deref(),
                Some("23001"),
                "{change}: {refused}"
            );
        }
        assert_eq!(list(&db).await.unwrap(), before);
        assert_eq!(before[0].id, id);
    }

    /// The database keeps the default too: no change ends with SLAs and no default among them,
    /// with two defaults, or with a default that is retired.
    #[sqlx::test]
    async fn the_database_keeps_one_default(db: PgPool) {
        let now = OffsetDateTime::now_utc();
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
