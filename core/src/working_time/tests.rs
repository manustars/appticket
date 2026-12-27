//! The calculator by tables of cases. The dates are of 2026 and 2027 in Europe/Rome, where the
//! clocks go forward on 29 March 2026 and back on 25 October 2026, both at 01:00 UTC; 2 March 2026
//! is a Monday.

use std::collections::BTreeSet;

use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, Weekday};

use super::Counting::{AtAllHours, InCoverage};
use super::*;

const MONDAY_TO_FRIDAY: [Weekday; 5] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
];

const EVERY_DAY: [Weekday; 7] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
    Weekday::Saturday,
    Weekday::Sunday,
];

fn at(instant: &str) -> OffsetDateTime {
    OffsetDateTime::parse(instant, &Rfc3339).unwrap()
}

fn date(year: i32, month: u8, day: u8) -> Date {
    Date::from_calendar_date(year, Month::try_from(month).unwrap(), day).unwrap()
}

fn hm(hours: i64, minutes: i64) -> Duration {
    Duration::hours(hours) + Duration::minutes(minutes)
}

/// The hours of a day, each end as hours and minutes; closing at (0, 0) is the end of the day.
fn hours(opens: (u8, u8), closes: (u8, u8)) -> DayHours {
    DayHours::new(
        Time::from_hms(opens.0, opens.1, 0).unwrap(),
        Time::from_hms(closes.0, closes.1, 0).unwrap(),
    )
    .unwrap()
}

fn coverage<const N: usize>(days: [Weekday; N], opens: (u8, u8), closes: (u8, u8)) -> Coverage {
    Coverage::new(days.map(|day| (day, hours(opens, closes)))).unwrap()
}

/// Monday to Friday from 08:30 to 18:00.
fn office_hours() -> Coverage {
    coverage(MONDAY_TO_FRIDAY, (8, 30), (18, 0))
}

/// The office's hours with a short Friday and a Saturday morning.
fn office_with_own_days() -> Coverage {
    Coverage::new([
        (Weekday::Monday, hours((8, 30), (18, 0))),
        (Weekday::Tuesday, hours((8, 30), (18, 0))),
        (Weekday::Wednesday, hours((8, 30), (18, 0))),
        (Weekday::Thursday, hours((8, 30), (18, 0))),
        (Weekday::Friday, hours((8, 30), (13, 0))),
        (Weekday::Saturday, hours((9, 0), (12, 0))),
    ])
    .unwrap()
}

/// A coverage in Europe/Rome with Italy's national holidays closed and no other closed day.
fn rome(coverage: Coverage) -> Calculator {
    Calculator {
        coverage,
        closed_days: BTreeSet::new(),
        national_holidays_closed: true,
        country: Country::Italy,
        time_zone: TimeZone::named("Europe/Rome").unwrap(),
    }
}

fn closed_on(mut calculator: Calculator, days: &[Date]) -> Calculator {
    calculator.closed_days.extend(days);
    calculator
}

fn holidays_open(mut calculator: Calculator) -> Calculator {
    calculator.national_holidays_closed = false;
    calculator
}

fn in_zone(mut calculator: Calculator, name: &str) -> Calculator {
    calculator.time_zone = TimeZone::named(name).unwrap();
    calculator
}

/// Both questions on one case: the working time between the two instants is `time`, and from the
/// first it is used up at the second and not a moment earlier.
#[track_caller]
fn both(calculator: &Calculator, counting: Counting, from: &str, to: &str, time: Duration) {
    let (start, end) = (at(from), at(to));
    assert_eq!(
        calculator.between(counting, start, end),
        Ok(time),
        "between {from} and {to}"
    );
    assert_eq!(
        calculator.ends_at(counting, start, time),
        Ok(end),
        "{time} from {from}"
    );
    let just_before = calculator.between(counting, start, end - Duration::NANOSECOND);
    assert_eq!(
        just_before,
        Ok(time - Duration::NANOSECOND),
        "{time} from {from} is not used up before {to}"
    );
}

#[test]
fn inside_a_day_across_a_night_a_weekend_and_a_closed_day() {
    let office = rome(office_hours());
    let wednesday_closed = closed_on(rome(office_hours()), &[date(2026, 3, 4)]);
    // The first two hours of every day, with the same Wednesday closed.
    let small_hours_wednesday_closed = closed_on(
        rome(coverage(EVERY_DAY, (0, 0), (2, 0))),
        &[date(2026, 3, 4)],
    );
    let cases = [
        // Inside one day.
        (
            &office,
            "2026-03-02T09:00:00+01:00",
            "2026-03-02T11:30:00+01:00",
            hm(2, 30),
        ),
        // The same two instants, written as UTC.
        (
            &office,
            "2026-03-02T08:00:00Z",
            "2026-03-02T10:30:00Z",
            hm(2, 30),
        ),
        // Across a night: an hour on Monday, an hour on Tuesday.
        (
            &office,
            "2026-03-02T17:00:00+01:00",
            "2026-03-03T09:30:00+01:00",
            hm(2, 0),
        ),
        // Across a weekend: an hour on Friday, half an hour on Monday.
        (
            &office,
            "2026-03-06T17:00:00+01:00",
            "2026-03-09T09:00:00+01:00",
            hm(1, 30),
        ),
        // Three whole days.
        (
            &office,
            "2026-03-02T08:30:00+01:00",
            "2026-03-04T18:00:00+01:00",
            hm(28, 30),
        ),
        // A whole week.
        (
            &office,
            "2026-03-02T08:30:00+01:00",
            "2026-03-06T18:00:00+01:00",
            hm(47, 30),
        ),
        // Across a closed day, the Wednesday: an hour on Tuesday, an hour on Thursday.
        (
            &wednesday_closed,
            "2026-03-03T17:00:00+01:00",
            "2026-03-05T09:30:00+01:00",
            hm(2, 0),
        ),
        // The day after the closed one is a day like the others.
        (
            &wednesday_closed,
            "2026-03-03T08:30:00+01:00",
            "2026-03-05T18:00:00+01:00",
            hm(19, 0),
        ),
        // A start on the closed day waits for the opening of the day after.
        (
            &wednesday_closed,
            "2026-03-04T10:00:00+01:00",
            "2026-03-05T09:30:00+01:00",
            hm(1, 0),
        ),
        // A day is closed by its date in the installation's time zone. The closed Wednesday's
        // first hour is still Tuesday in UTC and is closed; Thursday's first hour is still
        // Wednesday in UTC and is not.
        (
            &small_hours_wednesday_closed,
            "2026-03-03T23:00:00Z",
            "2026-03-05T00:00:00Z",
            hm(1, 0),
        ),
    ];
    for (calculator, from, to, time) in cases {
        both(calculator, InCoverage, from, to, time);
    }
}

#[test]
fn a_day_with_its_own_hours() {
    let own_days = rome(office_with_own_days());
    let cases = [
        // The short Friday closes at 13:00, and Saturday morning counts.
        (
            "2026-03-06T12:00:00+01:00",
            "2026-03-07T09:30:00+01:00",
            hm(1, 30),
        ),
        // Saturday closes at 12:00; the rest is Monday's.
        (
            "2026-03-07T11:00:00+01:00",
            "2026-03-09T09:00:00+01:00",
            hm(1, 30),
        ),
        // The whole week: four days of nine hours and a half, four and a half, three.
        (
            "2026-03-02T08:30:00+01:00",
            "2026-03-07T12:00:00+01:00",
            hm(45, 30),
        ),
    ];
    for (from, to, time) in cases {
        both(&own_days, InCoverage, from, to, time);
    }
}

/// A day that closes at midnight runs into the next one that opens then.
#[test]
fn hours_up_to_midnight() {
    let nights = rome(
        Coverage::new([
            (Weekday::Monday, hours((20, 0), (0, 0))),
            (Weekday::Tuesday, hours((0, 0), (6, 0))),
        ])
        .unwrap(),
    );
    both(
        &nights,
        InCoverage,
        "2026-03-02T22:00:00+01:00",
        "2026-03-03T03:00:00+01:00",
        hm(5, 0),
    );
    both(
        &nights,
        InCoverage,
        "2026-03-02T12:00:00+01:00",
        "2026-03-03T06:00:00+01:00",
        hm(10, 0),
    );
}

#[test]
fn a_start_outside_coverage_waits_for_the_opening() {
    let office = rome(office_hours());
    let cases = [
        // On a Saturday: the time starts on Monday at 08:30.
        (
            "2026-03-07T10:00:00+01:00",
            "2026-03-09T10:30:00+01:00",
            hm(2, 0),
        ),
        // Before the opening.
        (
            "2026-03-02T06:00:00+01:00",
            "2026-03-02T09:30:00+01:00",
            hm(1, 0),
        ),
        // After the closing.
        (
            "2026-03-02T19:00:00+01:00",
            "2026-03-03T09:30:00+01:00",
            hm(1, 0),
        ),
    ];
    for (from, to, time) in cases {
        both(&office, InCoverage, from, to, time);
    }

    // No working time lies outside coverage.
    let outside = [
        ("2026-03-07T10:00:00+01:00", "2026-03-08T20:00:00+01:00"),
        ("2026-03-02T06:00:00+01:00", "2026-03-02T08:30:00+01:00"),
        ("2026-03-02T18:00:00+01:00", "2026-03-03T08:30:00+01:00"),
    ];
    for (from, to) in outside {
        assert_eq!(
            office.between(InCoverage, at(from), at(to)),
            Ok(Duration::ZERO),
            "between {from} and {to}"
        );
    }
}

#[test]
fn the_opening_and_closing_instants() {
    let office = rome(office_hours());
    let cases = [
        // From the opening, a day's hours are used up at its closing, not at the next opening.
        (
            "2026-03-02T08:30:00+01:00",
            "2026-03-02T18:00:00+01:00",
            hm(9, 30),
        ),
        // Used up exactly at the end of a day from the middle of it.
        (
            "2026-03-02T12:00:00+01:00",
            "2026-03-02T18:00:00+01:00",
            hm(6, 0),
        ),
        // From the closing instant, the time starts at the next opening.
        (
            "2026-03-02T18:00:00+01:00",
            "2026-03-03T09:30:00+01:00",
            hm(1, 0),
        ),
        (
            "2026-03-02T18:00:00+01:00",
            "2026-03-03T18:00:00+01:00",
            hm(9, 30),
        ),
    ];
    for (from, to, time) in cases {
        both(&office, InCoverage, from, to, time);
    }

    // A moment more than a day's hours ends a moment after the next opening.
    assert_eq!(
        office.ends_at(
            InCoverage,
            at("2026-03-02T08:30:00+01:00"),
            hm(9, 30) + Duration::NANOSECOND
        ),
        Ok(at("2026-03-03T08:30:00.000000001+01:00"))
    );
}

#[test]
fn no_working_time_ends_at_the_start() {
    let office = rome(office_hours());
    // In coverage, outside it, and at all hours; less than none is none.
    let cases = [
        (InCoverage, "2026-03-02T09:00:00+01:00", Duration::ZERO),
        (InCoverage, "2026-03-07T10:00:00+01:00", Duration::ZERO),
        (AtAllHours, "2026-03-07T10:00:00+01:00", Duration::ZERO),
        (InCoverage, "2026-03-02T09:00:00+01:00", hm(-1, 0)),
        (AtAllHours, "2026-03-02T09:00:00+01:00", hm(-1, 0)),
    ];
    for (counting, start, time) in cases {
        assert_eq!(
            office.ends_at(counting, at(start), time),
            Ok(at(start)),
            "{time} from {start}"
        );
        assert_eq!(
            office.between(counting, at(start), at(start)),
            Ok(Duration::ZERO),
            "between {start} and itself"
        );
    }
    // No working days, or fewer, where a working day is worth hours, are no time: they end at the
    // start.
    let monday = at("2026-03-02T09:00:00+01:00");
    for days in [0, -1] {
        let time = office
            .coverage
            .working_day(InCoverage)
            .map(|day| day * days);
        assert_eq!(
            time.and_then(|time| office.ends_at(InCoverage, monday, time)),
            Ok(monday),
            "{days} working days"
        );
    }
}

#[test]
fn an_end_before_the_start_has_no_working_time() {
    let office = rome(office_hours());
    for counting in [InCoverage, AtAllHours] {
        assert_eq!(
            office.between(
                counting,
                at("2026-03-03T09:30:00+01:00"),
                at("2026-03-02T17:00:00+01:00")
            ),
            Ok(Duration::ZERO)
        );
    }
}

/// A priority that counts at all hours goes by the clock: coverage, closed days, national
/// holidays and the change of the clocks make no difference.
#[test]
fn at_all_hours_coverage_and_closed_days_are_ignored() {
    let office = closed_on(rome(office_hours()), &[date(2026, 3, 9)]);
    let none = rome(Coverage::default());
    let cases = [
        // A weekend.
        (
            &office,
            "2026-03-07T10:00:00+01:00",
            "2026-03-08T10:00:00+01:00",
            hm(24, 0),
        ),
        // From inside the office's hours, through two nights.
        (
            &office,
            "2026-03-05T17:00:00+01:00",
            "2026-03-07T17:00:00+01:00",
            hm(48, 0),
        ),
        // A closed day.
        (
            &office,
            "2026-03-09T00:00:00+01:00",
            "2026-03-10T00:00:00+01:00",
            hm(24, 0),
        ),
        // A national holiday, Easter Monday.
        (
            &office,
            "2026-04-06T00:00:00+02:00",
            "2026-04-07T00:00:00+02:00",
            hm(24, 0),
        ),
        // The night the clocks go forward: 24 hours later the clock reads an hour more.
        (
            &office,
            "2026-03-28T12:00:00+01:00",
            "2026-03-29T13:00:00+02:00",
            hm(24, 0),
        ),
        // The night they go back.
        (
            &office,
            "2026-10-24T12:00:00+02:00",
            "2026-10-25T11:00:00+01:00",
            hm(24, 0),
        ),
        // An SLA with no coverage at all.
        (
            &none,
            "2026-03-02T09:00:00+01:00",
            "2026-03-02T09:30:00+01:00",
            hm(0, 30),
        ),
    ];
    for (calculator, from, to, time) in cases {
        both(calculator, AtAllHours, from, to, time);
    }
}

/// The night of 29 March 2026 the clock goes from 02:00 to 03:00: what it never reads is no
/// working time, whichever part of a day's hours it takes.
#[test]
fn the_skipped_hour_does_not_count() {
    let sunday = |opens, closes| holidays_open(rome(coverage([Weekday::Sunday], opens, closes)));
    let cases = [
        // A whole day of 23 hours.
        (
            sunday((0, 0), (0, 0)),
            "2026-03-29T00:00:00+01:00",
            "2026-03-30T00:00:00+02:00",
            hm(23, 0),
        ),
        // Hours that span it: from 01:00 to 04:00 are two hours.
        (
            sunday((1, 0), (4, 0)),
            "2026-03-29T00:00:00+01:00",
            "2026-03-29T04:00:00+02:00",
            hm(2, 0),
        ),
        // Hours that open inside it open at 03:00.
        (
            sunday((2, 30), (5, 0)),
            "2026-03-29T00:00:00+01:00",
            "2026-03-29T05:00:00+02:00",
            hm(2, 0),
        ),
        // Hours that close inside it close when it starts, at what would be 02:00.
        (
            sunday((1, 0), (2, 30)),
            "2026-03-29T00:00:00+01:00",
            "2026-03-29T03:00:00+02:00",
            hm(1, 0),
        ),
        // Hours wholly inside it do not exist that day: the next ones are a week later.
        (
            sunday((2, 15), (2, 45)),
            "2026-03-29T00:00:00+01:00",
            "2026-04-05T02:45:00+02:00",
            hm(0, 30),
        ),
        // A start before it and an end after it, inside a day's hours.
        (
            sunday((0, 0), (0, 0)),
            "2026-03-29T01:30:00+01:00",
            "2026-03-29T03:30:00+02:00",
            hm(1, 0),
        ),
    ];
    for (calculator, from, to, time) in cases {
        both(&calculator, InCoverage, from, to, time);
    }

    // Hours that open inside it: an hour from midnight ends at 04:00, an hour after 03:00.
    assert_eq!(
        sunday((2, 30), (5, 0)).ends_at(InCoverage, at("2026-03-29T00:00:00+01:00"), hm(1, 0)),
        Ok(at("2026-03-29T04:00:00+02:00"))
    );
    // The office's hours on the days around it are what they always are.
    both(
        &rome(office_hours()),
        InCoverage,
        "2026-03-27T17:00:00+01:00",
        "2026-03-30T09:00:00+02:00",
        hm(1, 30),
    );
}

/// The night of 25 October 2026 the clock goes from 03:00 back to 02:00: what it reads twice is
/// working time twice, for the part of it that a day's hours take.
#[test]
fn the_repeated_hour_counts_twice() {
    let sunday = |opens, closes| holidays_open(rome(coverage([Weekday::Sunday], opens, closes)));
    let cases = [
        // A whole day of 25 hours.
        (
            sunday((0, 0), (0, 0)),
            "2026-10-25T00:00:00+02:00",
            "2026-10-26T00:00:00+01:00",
            hm(25, 0),
        ),
        // Hours that span it: from 01:00 to 04:00 are four hours.
        (
            sunday((1, 0), (4, 0)),
            "2026-10-25T00:00:00+02:00",
            "2026-10-25T04:00:00+01:00",
            hm(4, 0),
        ),
        // Hours that open inside it, at 02:30: its second half the first time, then from 02:30
        // the second time on.
        (
            sunday((2, 30), (5, 0)),
            "2026-10-25T00:00:00+02:00",
            "2026-10-25T05:00:00+01:00",
            hm(3, 0),
        ),
        // Hours that close inside it, at 02:30: up to 02:30 the first time, and its first half
        // again the second time.
        (
            sunday((1, 0), (2, 30)),
            "2026-10-25T00:00:00+02:00",
            "2026-10-25T02:30:00+01:00",
            hm(2, 0),
        ),
        // Hours wholly inside it come twice.
        (
            sunday((2, 15), (2, 45)),
            "2026-10-25T00:00:00+02:00",
            "2026-10-25T02:45:00+01:00",
            hm(1, 0),
        ),
        // The same reading of the clock, the first time and the second, is an hour apart.
        (
            sunday((0, 0), (0, 0)),
            "2026-10-25T02:10:00+02:00",
            "2026-10-25T02:10:00+01:00",
            hm(1, 0),
        ),
    ];
    for (calculator, from, to, time) in cases {
        both(&calculator, InCoverage, from, to, time);
    }

    let ends = [
        // Hours that open at 02:30: half an hour ends when the clock goes back, a minute more a
        // minute after 02:30 the second time.
        (
            sunday((2, 30), (5, 0)),
            hm(0, 30),
            "2026-10-25T03:00:00+02:00",
        ),
        (
            sunday((2, 30), (5, 0)),
            hm(0, 31),
            "2026-10-25T02:31:00+01:00",
        ),
        // Hours that close at 02:30: an hour and a half ends at 02:30 the first time, a quarter
        // more at 02:15 the second time.
        (
            sunday((1, 0), (2, 30)),
            hm(1, 30),
            "2026-10-25T02:30:00+02:00",
        ),
        (
            sunday((1, 0), (2, 30)),
            hm(1, 45),
            "2026-10-25T02:15:00+01:00",
        ),
    ];
    for (calculator, time, end) in ends {
        assert_eq!(
            calculator.ends_at(InCoverage, at("2026-10-25T00:00:00+02:00"), time),
            Ok(at(end)),
            "{time}"
        );
    }
    // The office's hours on the days around it are what they always are.
    both(
        &rome(office_hours()),
        InCoverage,
        "2026-10-23T17:00:00+02:00",
        "2026-10-26T09:00:00+01:00",
        hm(1, 30),
    );
}

#[test]
fn national_holidays_are_closed_days_when_the_sla_says_so() {
    let office = rome(office_hours());
    let served_on_holidays = holidays_open(rome(office_hours()));
    let every_hour = rome(coverage(EVERY_DAY, (0, 0), (0, 0)));
    let cases = [
        // Easter Monday, 6 April 2026: an hour on Friday, an hour on Tuesday.
        (
            &office,
            "2026-04-03T17:00:00+02:00",
            "2026-04-07T09:30:00+02:00",
            hm(2, 0),
        ),
        // An SLA that does not close on national holidays counts it as any Monday.
        (
            &served_on_holidays,
            "2026-04-03T17:00:00+02:00",
            "2026-04-06T09:30:00+02:00",
            hm(2, 0),
        ),
        // Christmas on a Friday, then the weekend.
        (
            &office,
            "2026-12-24T17:00:00+01:00",
            "2026-12-28T09:30:00+01:00",
            hm(2, 0),
        ),
        // 4 October 2027, a Monday, the holiday added from 2026.
        (
            &office,
            "2027-10-01T17:00:00+02:00",
            "2027-10-05T09:30:00+02:00",
            hm(2, 0),
        ),
        // A start on a national holiday, 2 June 2026, a Tuesday, waits for Wednesday's opening.
        (
            &office,
            "2026-06-02T10:00:00+02:00",
            "2026-06-03T09:30:00+02:00",
            hm(1, 0),
        ),
        // A national holiday is one by its date in the installation's time zone: 2 June there
        // runs from 22:00 of 1 June to 22:00 of 2 June in UTC, and only the half hour before it
        // and the half hour after it count.
        (
            &every_hour,
            "2026-06-01T21:30:00Z",
            "2026-06-02T22:30:00Z",
            hm(1, 0),
        ),
        // A national holiday on a day without coverage changes nothing: 25 April 2026 is a
        // Saturday.
        (
            &office,
            "2026-04-24T17:00:00+02:00",
            "2026-04-27T09:00:00+02:00",
            hm(1, 30),
        ),
    ];
    for (calculator, from, to, time) in cases {
        both(calculator, InCoverage, from, to, time);
    }

    // 4 October was no holiday before 2026: with every morning covered, it counts in 2025 and
    // does not in 2027.
    let mornings = rome(coverage(EVERY_DAY, (9, 0), (13, 0)));
    let fourth_of_october = [(2025, hm(4, 0)), (2027, Duration::ZERO)];
    for (year, time) in fourth_of_october {
        assert_eq!(
            mornings.between(
                InCoverage,
                at(&format!("{year}-10-04T00:00:00+02:00")),
                at(&format!("{year}-10-05T00:00:00+02:00"))
            ),
            Ok(time),
            "{year}"
        );
    }
}

#[test]
fn a_closed_day_on_a_day_without_coverage_changes_nothing() {
    let saturday_closed = closed_on(rome(office_hours()), &[date(2026, 3, 7)]);
    both(
        &saturday_closed,
        InCoverage,
        "2026-03-06T17:00:00+01:00",
        "2026-03-09T09:00:00+01:00",
        hm(1, 30),
    );
}

/// A whole year: 2027 has 261 days from Monday to Friday, seven of them national holidays (1 and
/// 6 January, Easter Monday on 29 March, 2 June, 4 October, 1 November, 8 December; the other
/// five fall on a weekend), and the clocks change twice.
#[test]
fn a_year_of_working_time() {
    let office = rome(office_hours());
    both(
        &office,
        InCoverage,
        "2027-01-01T00:00:00+01:00",
        "2027-12-31T18:00:00+01:00",
        hm(254 * 9, 254 * 30),
    );
    assert_eq!(
        holidays_open(office).between(
            InCoverage,
            at("2027-01-01T00:00:00+01:00"),
            at("2028-01-01T00:00:00+01:00")
        ),
        Ok(hm(261 * 9, 261 * 30))
    );
}

/// The hours are those of the installation's time zone: the same two instants are other hours of
/// the day elsewhere, and the clocks change on other nights.
#[test]
fn the_time_zone_says_which_hours_they_are() {
    // 08:00 to 10:00 in Rome, 02:00 to 04:00 in New York.
    let (from, to) = (at("2026-03-02T07:00:00Z"), at("2026-03-02T09:00:00Z"));
    let cases = [
        ("Europe/Rome", hm(1, 30)),
        ("America/New_York", Duration::ZERO),
    ];
    for (zone, time) in cases {
        assert_eq!(
            in_zone(rome(office_hours()), zone).between(InCoverage, from, to),
            Ok(time),
            "{zone}"
        );
    }

    // Sunday 8 March 2026 has 23 hours in New York, where the clocks go forward that night; 18 of
    // those hours are Sunday in Rome. Sunday 29 March has 24 hours where the clocks never change.
    let sundays = holidays_open(rome(coverage([Weekday::Sunday], (0, 0), (0, 0))));
    let cases = [
        (
            "America/New_York",
            "2026-03-08T00:00:00-05:00",
            "2026-03-09T00:00:00-04:00",
            hm(23, 0),
        ),
        (
            "Europe/Rome",
            "2026-03-08T00:00:00-05:00",
            "2026-03-09T00:00:00-04:00",
            hm(18, 0),
        ),
        (
            "UTC",
            "2026-03-29T00:00:00Z",
            "2026-03-30T00:00:00Z",
            hm(24, 0),
        ),
    ];
    for (zone, from, to, time) in cases {
        assert_eq!(
            in_zone(sundays.clone(), zone).between(InCoverage, at(from), at(to)),
            Ok(time),
            "{zone}"
        );
    }
}

#[test]
fn a_working_day_is_the_longest_day_of_the_coverage() {
    let cases = [
        (office_hours(), InCoverage, Ok(hm(9, 30))),
        // The short Friday and the Saturday morning do not make it shorter.
        (office_with_own_days(), InCoverage, Ok(hm(9, 30))),
        (
            coverage(EVERY_DAY, (0, 0), (0, 0)),
            InCoverage,
            Ok(hm(24, 0)),
        ),
        (
            coverage([Weekday::Saturday], (9, 0), (12, 0)),
            InCoverage,
            Ok(hm(3, 0)),
        ),
        // Without coverage it is worth no time that can be said, rather than none.
        (Coverage::default(), InCoverage, Err(NoAnswer::NoCoverage)),
        // At all hours it is 24 hours, whatever the coverage.
        (office_hours(), AtAllHours, Ok(hm(24, 0))),
        (Coverage::default(), AtAllHours, Ok(hm(24, 0))),
    ];
    for (days, counting, time) in cases {
        assert_eq!(days.working_day(counting), time, "{days:?}");
    }
}

/// With no coverage no working time ever passes: none lies between two instants, and none is
/// ever used up, whether it is given in hours or in working days.
#[test]
fn without_coverage_a_working_time_never_ends() {
    let none = rome(Coverage::default());
    let (from, to) = (
        at("2026-03-02T09:00:00+01:00"),
        at("2026-03-09T09:00:00+01:00"),
    );
    assert_eq!(none.between(InCoverage, from, to), Ok(Duration::ZERO));
    assert_eq!(
        none.ends_at(InCoverage, from, hm(2, 0)),
        Err(NoAnswer::NoCoverage)
    );
    // Two working days are not no time at all, which would be used up at the start.
    let two_working_days = none.coverage.working_day(InCoverage).map(|day| day * 2);
    assert_eq!(
        two_working_days.and_then(|time| none.ends_at(InCoverage, from, time)),
        Err(NoAnswer::NoCoverage)
    );
    // At all hours they are 48 hours by the clock, with no coverage as with any.
    let two_days = none.coverage.working_day(AtAllHours).map(|day| day * 2);
    assert_eq!(
        two_days.and_then(|time| none.ends_at(AtAllHours, from, time)),
        Ok(at("2026-03-04T09:00:00+01:00"))
    );
}

/// A question that reaches further than the calculator looks is refused, at once: it neither
/// walks through centuries nor leaves the dates the core can hold.
#[test]
fn a_question_too_far_is_refused() {
    let office = rome(office_hours());
    let monday = at("2026-03-02T09:00:00+01:00");
    let ends = [
        // More working time than a century holds.
        (InCoverage, monday, Duration::hours(1_000_000_000)),
        (InCoverage, monday, Duration::MAX),
        (AtAllHours, monday, Duration::MAX),
        // An end after the last date the core can hold.
        (InCoverage, at("9999-12-30T09:00:00Z"), hm(100, 0)),
        (AtAllHours, at("9999-12-30T09:00:00Z"), hm(100, 0)),
    ];
    for (counting, start, time) in ends {
        assert_eq!(
            office.ends_at(counting, start, time),
            Err(NoAnswer::TooFar),
            "{time} from {start}"
        );
    }

    let (from, to) = (at("2000-01-01T00:00:00Z"), at("2200-01-01T00:00:00Z"));
    assert_eq!(office.between(InCoverage, from, to), Err(NoAnswer::TooFar));
    // At all hours it is a subtraction, however far.
    assert_eq!(
        office.between(AtAllHours, from, to),
        Ok(Duration::days(73_049))
    );
    // A day past the last date the core can hold is passed over as any other when it has no
    // coverage: the last day of 9999 runs into a Saturday in Rome, after a Friday's hours.
    assert_eq!(
        office.between(
            InCoverage,
            at("9999-12-30T21:00:00Z"),
            at("9999-12-31T23:30:00Z")
        ),
        Ok(hm(9, 30))
    );
    // The first and the last instants the core can hold are answered or refused, never a panic.
    let first = PrimitiveDateTime::MIN.assume_utc();
    let last = PrimitiveDateTime::MAX.assume_utc();
    let answers = [
        office.ends_at(InCoverage, first, hm(1, 0)).map(|_| ()),
        office.ends_at(InCoverage, last, hm(1, 0)).map(|_| ()),
        office
            .between(InCoverage, first, first + hm(48, 0))
            .map(|_| ()),
        office
            .between(InCoverage, last - hm(48, 0), last)
            .map(|_| ()),
    ];
    for answer in answers {
        assert!(
            matches!(answer, Ok(()) | Err(NoAnswer::TooFar)),
            "{answer:?}"
        );
    }
}

#[test]
fn hours_that_close_before_they_open_are_no_hours() {
    let time = |hour, minute| Time::from_hms(hour, minute, 0).unwrap();
    let cases = [
        (time(18, 0), time(8, 30), false),
        (time(9, 0), time(9, 0), false),
        (time(8, 30), time(18, 0), true),
        // Closing at 00:00 is closing at the end of the day.
        (time(0, 0), time(0, 0), true),
        (time(23, 59), time(0, 0), true),
    ];
    for (opens, closes, valid) in cases {
        let hours = DayHours::new(opens, closes);
        assert_eq!(hours.is_ok(), valid, "{opens} to {closes}");
        if !valid {
            assert_eq!(hours, Err(InvalidCoverage::ClosesBeforeItOpens));
        }
    }
}

#[test]
fn a_day_has_one_interval_at_most() {
    let twice = Coverage::new([
        (Weekday::Monday, hours((8, 30), (12, 30))),
        (Weekday::Tuesday, hours((8, 30), (12, 30))),
        (Weekday::Monday, hours((14, 0), (18, 0))),
    ]);
    assert_eq!(twice, Err(InvalidCoverage::TwoIntervals(Weekday::Monday)));
}

#[test]
fn a_time_zone_is_one_of_the_database() {
    let cases = [
        ("Europe/Rome", true),
        ("America/New_York", true),
        ("UTC", true),
        // Only as the database spells it.
        ("europe/rome", false),
        ("Europe/Atlantis", false),
        ("+01:00", false),
        ("", false),
    ];
    for (name, known) in cases {
        assert_eq!(TimeZone::named(name).is_some(), known, "{name}");
    }
}

/// The end of a working time is told as the start is, in the start's offset from UTC, in coverage
/// and at all hours alike, also when the clocks of the time zone changed in between.
#[test]
fn the_end_is_told_in_the_offset_of_the_start() {
    let office = rome(office_hours());
    let starts = [
        "2026-03-02T09:00:00+01:00",
        "2026-03-02T08:00:00Z",
        "2026-03-02T03:00:00-05:00",
        // The clocks go forward before the end.
        "2026-03-27T17:00:00+01:00",
    ];
    for start in starts {
        let start = at(start);
        for counting in [InCoverage, AtAllHours] {
            let end = office.ends_at(counting, start, hm(2, 0)).unwrap();
            assert_eq!(end.offset(), start.offset(), "{counting:?} from {start}");
        }
    }
}

/// A day's coverage starts at the hour it opens, by the clock of the time zone; on a day that is
/// closed, or that has no hours, it has no start.
#[test]
fn the_coverage_of_a_day_starts_as_it_opens() {
    let office = rome(office_hours());
    let with_holidays = closed_on(office.clone(), &[date(2026, 6, 29)]);
    let without_holidays = Calculator {
        national_holidays_closed: false,
        ..office.clone()
    };
    let late_on_friday = rome(
        Coverage::new([
            (Weekday::Thursday, hours((8, 30), (18, 0))),
            (Weekday::Friday, hours((10, 0), (13, 0))),
        ])
        .unwrap(),
    );
    let all_day = rome(coverage(EVERY_DAY, (0, 0), (0, 0)));
    // On 29 March the clock goes from 02:00 to 03:00; on 25 October it reads 02:00 to 03:00 twice.
    let by_night = rome(coverage(EVERY_DAY, (2, 30), (4, 0)));
    let skipped = rome(coverage(EVERY_DAY, (2, 0), (3, 0)));
    let cases = [
        (&office, date(2026, 3, 2), Some("2026-03-02T07:30:00Z")),
        (&office, date(2026, 3, 30), Some("2026-03-30T06:30:00Z")),
        (&office, date(2026, 10, 26), Some("2026-10-26T07:30:00Z")),
        (&office, date(2026, 3, 7), None),
        (
            &without_holidays,
            date(2026, 4, 6),
            Some("2026-04-06T06:30:00Z"),
        ),
        (&with_holidays, date(2026, 4, 6), None),
        (&with_holidays, date(2026, 6, 29), None),
        (
            &with_holidays,
            date(2026, 6, 30),
            Some("2026-06-30T06:30:00Z"),
        ),
        (
            &late_on_friday,
            date(2026, 3, 6),
            Some("2026-03-06T09:00:00Z"),
        ),
        (&all_day, date(2026, 3, 29), Some("2026-03-28T23:00:00Z")),
        (&by_night, date(2026, 3, 29), Some("2026-03-29T01:00:00Z")),
        (&by_night, date(2026, 10, 25), Some("2026-10-25T00:30:00Z")),
        (&skipped, date(2026, 3, 29), None),
        (&skipped, date(2026, 3, 30), Some("2026-03-30T00:00:00Z")),
        (&rome(Coverage::default()), date(2026, 3, 2), None),
    ];
    for (calculator, day, starts) in cases {
        assert_eq!(calculator.coverage_starts(day), Ok(starts.map(at)), "{day}");
    }
    assert_eq!(office.coverage_starts(Date::MAX), Err(NoAnswer::TooFar));
}
