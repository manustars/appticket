//! The calculator of working time: the one place where the time of an SLA is counted, with no
//! database behind it. Given a coverage, the closed days, whether national holidays are closed,
//! the country and the time zone, it answers how much working time lies between two instants and
//! at which instant a working time is used up from a start. Rules are in docs/domain-rules.md
//! ("SLAs") and ADR 0019.
//!
//! The hours of a coverage are hours of the installation's time zone: working time passes while
//! the clock of that zone reads a time inside the day's hours, on a day that is not closed. So the
//! hour the clock skips when it goes forward is no working time, and the hour it reads twice when
//! it goes back is working time twice, for whatever part of either the day's hours take.

mod holidays;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fmt;
use std::ops::ControlFlow;

use time::{Date, Duration, OffsetDateTime, Time, UtcOffset, Weekday};

pub use holidays::Country;

/// How far the calculator looks in coverage: it refuses to count the working time between two
/// instants further apart, and to look for the end of a working time further from its start. A
/// century is more than any SLA's time comes to, and keeps what a question costs within bounds,
/// whatever is asked.
const HORIZON: Duration = Duration::days(36_525);

const SECOND: i128 = 1_000_000_000;
const DAY: i128 = 86_400 * SECOND;
/// The Julian day of 1 January 1970, the day that instants are counted from.
const EPOCH: i128 = 2_440_588;

/// The hours of one day of a coverage: from when it opens to when it closes, by the clock of the
/// installation's time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayHours {
    /// From the day's midnight, in nanoseconds.
    opens: i128,
    /// As `opens`, and after it; a whole day at most.
    closes: i128,
}

impl DayHours {
    /// The hours from `opens` to `closes`. Closing at 00:00 is closing at the end of the day, so
    /// that a day can be covered up to midnight, or whole (from 00:00 to 00:00). Hours that close
    /// when they open, or before, are refused.
    pub fn new(opens: Time, closes: Time) -> Result<DayHours, InvalidCoverage> {
        let since_midnight = |time: Time| (time - Time::MIDNIGHT).whole_nanoseconds();
        let opens = since_midnight(opens);
        let closes = if closes == Time::MIDNIGHT {
            DAY
        } else {
            since_midnight(closes)
        };
        if closes <= opens {
            return Err(InvalidCoverage::ClosesBeforeItOpens);
        }
        Ok(DayHours { opens, closes })
    }
}

/// The coverage of an SLA: for each day of the week its hours, one interval at most, or none.
/// With no day at all (`Coverage::default()`) no working time ever passes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    /// From Monday.
    days: [Option<DayHours>; 7],
}

impl Coverage {
    /// The coverage with these hours on these days, and none on the others. A day given twice is
    /// refused: a day has one interval at most.
    pub fn new(
        days: impl IntoIterator<Item = (Weekday, DayHours)>,
    ) -> Result<Coverage, InvalidCoverage> {
        let mut coverage = Coverage::default();
        for (weekday, hours) in days {
            let day = &mut coverage.days[usize::from(weekday.number_days_from_monday())];
            if day.is_some() {
                return Err(InvalidCoverage::TwoIntervals(weekday));
            }
            *day = Some(hours);
        }
        Ok(coverage)
    }

    /// What a working day is worth, for a time given in working days: the hours of the longest
    /// day of the coverage, as the clock counts them on a day it does not change, and 24 hours
    /// for a priority that counts at all hours. A coverage with no hours on any day has no working
    /// day in coverage: it has no answer, rather than no time, which would be used up at once.
    pub fn working_day(&self, counting: Counting) -> Result<Duration, NoAnswer> {
        match counting {
            Counting::AtAllHours => Ok(Duration::DAY),
            Counting::InCoverage => self
                .days
                .iter()
                .flatten()
                .map(|hours| hours.closes - hours.opens)
                .max()
                .map(duration)
                .ok_or(NoAnswer::NoCoverage),
        }
    }

    fn is_empty(&self) -> bool {
        self.days.iter().all(Option::is_none)
    }
}

/// Why hours or a coverage were refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidCoverage {
    ClosesBeforeItOpens,
    TwoIntervals(Weekday),
}

impl fmt::Display for InvalidCoverage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidCoverage::ClosesBeforeItOpens => {
                write!(f, "the hours of a day must close after they open")
            }
            InvalidCoverage::TwoIntervals(weekday) => {
                write!(
                    f,
                    "a day has one interval of hours at most, and {weekday} has two"
                )
            }
        }
    }
}

impl std::error::Error for InvalidCoverage {}

/// A time zone of the IANA time-zone database, which is the one built into the core (the crate
/// jiff-tzdb) on every platform, never the host's: the same hours everywhere the core runs, and
/// new rules only with a new version of that crate (docs/development.md, "The time-zone
/// database").
#[derive(Clone, Debug)]
pub struct TimeZone(jiff::tz::TimeZone);

impl TimeZone {
    /// The time zone of this name, such as `Europe/Rome`; none if the database has no such name.
    /// The name is the database's own, letter for letter, so that a time zone has one name.
    pub fn named(name: &str) -> Option<TimeZone> {
        let (its_name, data) = jiff_tzdb::get(name)?;
        // The database finds a name in whatever case it is written.
        if its_name != name {
            return None;
        }
        jiff::tz::TimeZone::tzif(its_name, data).ok().map(TimeZone)
    }

    /// The day of the calendar it is at `instant` by the zone's clock.
    pub fn day_at(&self, instant: OffsetDateTime) -> Result<Date, NoAnswer> {
        let there = i64::try_from(self.offset_at(instant.unix_timestamp_nanos())? / SECOND)
            .map_err(|_| NoAnswer::TooFar)?;
        instant
            .to_offset(UtcOffset::UTC)
            .checked_add(Duration::seconds(there))
            .map(OffsetDateTime::date)
            .ok_or(NoAnswer::TooFar)
    }

    /// `instant` as the zone's clock reads it, with what that is ahead of UTC by.
    pub fn local(&self, instant: OffsetDateTime) -> Result<OffsetDateTime, NoAnswer> {
        let ahead = i32::try_from(self.offset_at(instant.unix_timestamp_nanos())? / SECOND)
            .map_err(|_| NoAnswer::TooFar)?;
        let ahead = UtcOffset::from_whole_seconds(ahead).map_err(|_| NoAnswer::TooFar)?;
        instant.checked_to_offset(ahead).ok_or(NoAnswer::TooFar)
    }

    /// The first instant of a day in the zone: its midnight, or, where the clock skips midnight,
    /// the instant it goes on from. So the days follow one another with nothing between them,
    /// whatever the clock does.
    pub fn start_of(&self, day: Date) -> Result<OffsetDateTime, NoAnswer> {
        let civil = |part: u8| i8::try_from(part).map_err(|_| NoAnswer::TooFar);
        let year = i16::try_from(day.year()).map_err(|_| NoAnswer::TooFar)?;
        let start = jiff::civil::Date::new(year, civil(day.month().into())?, civil(day.day())?)
            .and_then(|day| self.0.to_timestamp(day.at(0, 0, 0, 0)))
            .map_err(|_| NoAnswer::TooFar)?;
        OffsetDateTime::from_unix_timestamp_nanos(start.as_nanosecond())
            .map_err(|_| NoAnswer::TooFar)
    }

    /// What the zone's clock is ahead of UTC by from `from` to `until`, in whole seconds, behind if
    /// negative: each with the instant it holds from, in order, the first `from` itself.
    pub fn offsets(
        &self,
        from: OffsetDateTime,
        until: OffsetDateTime,
    ) -> Result<Vec<(OffsetDateTime, i32)>, NoAnswer> {
        let mut offsets = Vec::new();
        let mut next = Some(from.unix_timestamp_nanos());
        while let Some(start) = next.filter(|start| *start < until.unix_timestamp_nanos()) {
            let instant = OffsetDateTime::from_unix_timestamp_nanos(start);
            let seconds = i32::try_from(self.offset_at(start)? / SECOND);
            offsets.push((
                instant.map_err(|_| NoAnswer::TooFar)?,
                seconds.map_err(|_| NoAnswer::TooFar)?,
            ));
            next = self.next_change(start)?;
        }
        Ok(offsets)
    }
}

/// Which hours a time is counted in: an SLA says it for each priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counting {
    /// In the hours of the coverage, on days that are not closed.
    InCoverage,
    /// At all hours of every day, closed days included: by the clock.
    AtAllHours,
}

/// Why a question has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    /// The coverage has no hours on any day, so that no working time is ever used up.
    NoCoverage,
    /// In coverage, the answer lies further than the calculator looks, a century; counted either
    /// way, it lies outside the dates the core can hold.
    TooFar,
}

impl fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoAnswer::NoCoverage => write!(f, "the coverage has no hours on any day"),
            NoAnswer::TooFar => write!(f, "the working time reaches too far to be counted"),
        }
    }
}

impl std::error::Error for NoAnswer {}

/// What working time is counted by: what a version of an SLA says of its hours and closed days,
/// with the installation's country and time zone.
#[derive(Clone, Debug)]
pub struct Calculator {
    pub coverage: Coverage,
    /// The closed days the SLA lists by hand.
    pub closed_days: BTreeSet<Date>,
    /// Whether the national holidays of `country` are closed days too.
    pub national_holidays_closed: bool,
    pub country: Country,
    pub time_zone: TimeZone,
}

impl Calculator {
    /// How much working time lies between two instants; none when the second is not after the
    /// first. In coverage, it is refused as too far for two instants further apart than a
    /// century; at all hours it is the time by the clock between any two instants.
    pub fn between(
        &self,
        counting: Counting,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Result<Duration, NoAnswer> {
        if to <= from {
            return Ok(Duration::ZERO);
        }
        if counting == Counting::AtAllHours {
            return Ok(to - from);
        }
        if to - from > HORIZON {
            return Err(NoAnswer::TooFar);
        }
        let mut time = 0;
        self.stretches(
            from.unix_timestamp_nanos(),
            to.unix_timestamp_nanos(),
            |opens, closes| {
                time += closes - opens;
                ControlFlow::<()>::Continue(())
            },
        )?;
        Ok(duration(time))
    }

    /// The instant at which a working time is used up from a start: the earliest one with that
    /// much working time between the start and it. So a time that ends with a day's hours ends at
    /// their closing, not at the next opening, and no time at all, or less, ends at the start.
    ///
    /// The answer is told as the start is, in the start's offset from UTC, whichever way the time
    /// is counted.
    ///
    /// In coverage it has no answer when the coverage has no hours on any day, and is refused as
    /// too far when the time is not used up within a century of the start. At all hours it is the
    /// start and the time added, refused as too far only outside the dates the core can hold.
    pub fn ends_at(
        &self,
        counting: Counting,
        start: OffsetDateTime,
        working_time: Duration,
    ) -> Result<OffsetDateTime, NoAnswer> {
        if working_time <= Duration::ZERO {
            return Ok(start);
        }
        if counting == Counting::AtAllHours {
            return start.checked_add(working_time).ok_or(NoAnswer::TooFar);
        }
        if self.coverage.is_empty() {
            return Err(NoAnswer::NoCoverage);
        }
        let from = start.unix_timestamp_nanos();
        let mut left = working_time.whole_nanoseconds();
        let end = self.stretches(from, from + HORIZON.whole_nanoseconds(), |opens, closes| {
            if left <= closes - opens {
                return ControlFlow::Break(opens + left);
            }
            left -= closes - opens;
            ControlFlow::Continue(())
        })?;
        end.and_then(|end| OffsetDateTime::from_unix_timestamp_nanos(end).ok())
            .and_then(|end| end.checked_to_offset(start.offset()))
            .ok_or(NoAnswer::TooFar)
    }

    /// The instant the coverage of `day` starts at: the first with working time on that day of the
    /// time zone, which is later than the hour the day opens at when the clock skips that hour; none
    /// on a day that is closed or has no coverage.
    pub fn coverage_starts(&self, day: Date) -> Result<Option<OffsetDateTime>, NoAnswer> {
        let next = day.next_day().ok_or(NoAnswer::TooFar)?;
        let starts = self.stretches(
            self.time_zone.start_of(day)?.unix_timestamp_nanos(),
            self.time_zone.start_of(next)?.unix_timestamp_nanos(),
            |opens, _| ControlFlow::Break(opens),
        )?;
        starts
            .map(OffsetDateTime::from_unix_timestamp_nanos)
            .transpose()
            .map_err(|_| NoAnswer::TooFar)
    }

    /// Calls `each` with every stretch of working time between two instants, in order, each as
    /// the instants it opens and closes at, until `each` breaks; what it broke with, if it did.
    ///
    /// Between two changes of the clock the zone's offset is one, so that a day's hours are one
    /// stretch there: the walk goes from change to change, and within each over the days whose
    /// clock time falls there. A day's hours cut by a change come out as the stretch before it
    /// and the stretch after it, which is what makes a skipped hour count nothing and a repeated
    /// one twice, with no case of its own. The days walked are those between the two instants,
    /// which the callers keep within `HORIZON`.
    fn stretches<T>(
        &self,
        from: i128,
        until: i128,
        mut each: impl FnMut(i128, i128) -> ControlFlow<T>,
    ) -> Result<Option<T>, NoAnswer> {
        let mut start = from;
        while start < until {
            let offset = self.time_zone.offset_at(start)?;
            let end = match self.time_zone.next_change(start)? {
                Some(change) => change.min(until),
                None => until,
            };
            let days = (start + offset).div_euclid(DAY)..=(end - 1 + offset).div_euclid(DAY);
            for day in days {
                let Some(hours) = self.hours_on(day)? else {
                    continue;
                };
                let opens = (day * DAY + hours.opens - offset).max(start);
                let closes = (day * DAY + hours.closes - offset).min(end);
                if opens < closes
                    && let ControlFlow::Break(found) = each(opens, closes)
                {
                    return Ok(Some(found));
                }
            }
            start = end;
        }
        Ok(None)
    }

    /// The hours of a day, counted from 1 January 1970, if it has coverage and is not closed.
    fn hours_on(&self, day: i128) -> Result<Option<DayHours>, NoAnswer> {
        // The day of the week is worked out without the date, so that a day past the dates the
        // core can hold is passed over as any other when it has no coverage. 1 January 1970 was a
        // Thursday.
        let since_thursday = u8::try_from(day.rem_euclid(7)).map_err(|_| NoAnswer::TooFar)?;
        let weekday = Weekday::Thursday.nth_next(since_thursday);
        let Some(hours) = self.coverage.days[usize::from(weekday.number_days_from_monday())] else {
            return Ok(None);
        };
        let date = i32::try_from(EPOCH + day)
            .ok()
            .and_then(|day| Date::from_julian_day(day).ok())
            .ok_or(NoAnswer::TooFar)?;
        let closed = self.closed_days.contains(&date)
            || (self.national_holidays_closed && self.country.is_national_holiday(date));
        Ok((!closed).then_some(hours))
    }
}

impl TimeZone {
    /// What the zone's clock is ahead of UTC by at an instant, in nanoseconds; behind, if
    /// negative.
    fn offset_at(&self, instant: i128) -> Result<i128, NoAnswer> {
        let instant = jiff::Timestamp::from_nanosecond(instant).map_err(|_| NoAnswer::TooFar)?;
        Ok(i128::from(self.0.to_offset(instant).seconds()) * SECOND)
    }

    /// The first instant after this one at which the zone's clock changes, if it ever does.
    fn next_change(&self, instant: i128) -> Result<Option<i128>, NoAnswer> {
        let after = jiff::Timestamp::from_nanosecond(instant).map_err(|_| NoAnswer::TooFar)?;
        Ok(self
            .0
            .following(after)
            .map(|change| change.timestamp().as_nanosecond())
            // Never one that would leave the walk where it is.
            .find(|&change| change > instant))
    }
}

fn duration(nanoseconds: i128) -> Duration {
    // Whole seconds of any span this module counts fit: it counts within the core's dates.
    Duration::new(
        i64::try_from(nanoseconds.div_euclid(SECOND)).unwrap_or(i64::MAX),
        i32::try_from(nanoseconds.rem_euclid(SECOND)).unwrap_or(0),
    )
}
