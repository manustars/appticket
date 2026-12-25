//! The national holidays of the installation's country, worked out here with no call to any
//! service. docs/domain-rules.md ("SLAs") lists the days with the acts they come from; a change to
//! the list here is a change to that page.

use serde::{Deserialize, Serialize};
use time::{Date, Month};
use utoipa::ToSchema;

/// A country the product knows the national holidays of: the list an installation's country is
/// chosen from. Only Italy for now, so another country cannot be asked about. Each is told by its
/// ISO 3166-1 code, in the API and where the installation's settings are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum Country {
    #[serde(rename = "IT")]
    Italy,
}

/// A national holiday: its day in a year, and the first year it counts in.
struct Holiday {
    day: Day,
    since: i32,
}

enum Day {
    Fixed(Month, u8),
    /// The Monday after Easter Sunday.
    EasterMonday,
}

/// The first year the list knows: the first whole year of the law of 1949 that it rests on. No
/// national holiday is known before it.
const FIRST_YEAR: i32 = 1950;

const fn fixed(month: Month, day: u8, since: i32) -> Holiday {
    Holiday {
        day: Day::Fixed(month, day),
        since,
    }
}

/// Italy's national holidays as the product reads them from the law in force: the days of legge
/// 27 maggio 1949, n. 260, art. 1 (2 June) and art. 2, less the seven that by legge 5 marzo 1977,
/// n. 54, art. 1, cease to be considered holidays, with the two of the seven and the one new day
/// that the acts named below at each of them bring, each from the year named there.
///
/// Five of the seven are not here: 19 March, the Ascension, Corpus Domini, 29 June and
/// 4 November. Of 4 November, the same art. 1 says that its celebration takes place on the first
/// Sunday of November; legge 1 marzo 2024, n. 27, art. 1, recognises 4 November as the day of
/// national unity and of the armed forces (comma 1) and says that the day does not bring about
/// the civil effects of the law of 1949 (comma 2).
///
/// Sundays, which art. 2 lists too, are not here: whether a Sunday counts is the coverage's to
/// say. Nor is a day that was a holiday once and is no longer, so that for a year before the
/// product had SLAs the list is not a record of the law of then: not the days taken away in 1977
/// for the years before, nor 17 March 2011, a holiday in that year only (decreto-legge 22 febbraio
/// 2011, n. 5, art. 1). Nor is a day of one municipality: 29 June, which D.P.R. 792/1985, art. 1,
/// names among the religious feasts "per il comune di Roma", is for an SLA to list among its
/// closed days.
const ITALY: &[Holiday] = &[
    fixed(Month::January, 1, FIRST_YEAR),
    // The Epiphany, one of the seven days of 1977. D.P.R. 28 dicembre 1985, n. 792, art. 1, names
    // 6 January among the religious feasts, and by art. 2 the decree is in force from the day
    // after its publication, which was in the Gazzetta Ufficiale of 31 December 1985: the list
    // has the day from 1986.
    fixed(Month::January, 6, 1986),
    Holiday {
        day: Day::EasterMonday,
        since: FIRST_YEAR,
    },
    fixed(Month::April, 25, FIRST_YEAR),
    fixed(Month::May, 1, FIRST_YEAR),
    // The national day, moved to a Sunday in 1977 and on 2 June again "a decorrere dal 2001"
    // (legge 20 novembre 2000, n. 336, art. 1).
    fixed(Month::June, 2, 2001),
    fixed(Month::August, 15, FIRST_YEAR),
    // Saint Francis of Assisi, added to art. 2 of the law of 1949 by legge 8 ottobre 2025, n. 151,
    // art. 1, comma 2, in force from 1 January 2026 (art. 3, comma 3).
    fixed(Month::October, 4, 2026),
    fixed(Month::November, 1, FIRST_YEAR),
    fixed(Month::December, 8, FIRST_YEAR),
    fixed(Month::December, 25, FIRST_YEAR),
    fixed(Month::December, 26, FIRST_YEAR),
];

impl Country {
    /// Its ISO 3166-1 code.
    pub fn code(self) -> &'static str {
        match self {
            Country::Italy => "IT",
        }
    }

    /// The country of this code, if the product knows it.
    pub fn of_code(code: &str) -> Option<Country> {
        [Country::Italy]
            .into_iter()
            .find(|country| country.code() == code)
    }

    /// Whether a day is one of the country's national holidays, in the year it falls in.
    pub fn is_national_holiday(self, date: Date) -> bool {
        let holidays = match self {
            Country::Italy => ITALY,
        };
        holidays
            .iter()
            .any(|holiday| holiday.date_in(date.year()) == Some(date))
    }
}

impl Holiday {
    /// Its date in a year, if it counts in that year.
    fn date_in(&self, year: i32) -> Option<Date> {
        if year < self.since {
            return None;
        }
        match self.day {
            Day::Fixed(month, day) => Date::from_calendar_date(year, month, day).ok(),
            Day::EasterMonday => easter_sunday(year)?.next_day(),
        }
    }
}

/// Easter Sunday of a year of the Gregorian calendar, by the computus in the form known as the
/// anonymous Gregorian algorithm (Meeus, Jones, Butcher): the first Sunday after the
/// ecclesiastical full moon that falls on or after 21 March.
fn easter_sunday(year: i32) -> Option<Date> {
    // The names say what each step stands for, loosely: the year's place in the cycle of 19 years
    // (from 0, one less than the golden number), how many days after 21 March the full moon
    // falls, and how many more days there are to the Sunday.
    let in_cycle = year.rem_euclid(19);
    let century = year.div_euclid(100);
    let in_century = year.rem_euclid(100);
    let full_moon =
        (19 * in_cycle + century - century / 4 - (century - (century + 8) / 25 + 1) / 3 + 15)
            .rem_euclid(30);
    let to_sunday =
        (32 + 2 * (century % 4) + 2 * (in_century / 4) - full_moon - in_century % 4).rem_euclid(7);
    let correction = (in_cycle + 11 * full_moon + 22 * to_sunday) / 451;
    let month_and_day = full_moon + to_sunday - 7 * correction + 114;
    let month = Month::try_from(u8::try_from(month_and_day / 31).ok()?).ok()?;
    let day = u8::try_from(month_and_day % 31 + 1).ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::from_calendar_date(year, Month::try_from(month).unwrap(), day).unwrap()
    }

    fn dates(year: i32, days: &[(u8, u8)]) -> Vec<Date> {
        days.iter()
            .map(|&(month, day)| date(year, month, day))
            .collect()
    }

    /// Every day of a year that is a national holiday, in order.
    fn national_holidays(year: i32) -> Vec<Date> {
        (1..=time::util::days_in_year(year))
            .map(|day| Date::from_ordinal_date(year, day).unwrap())
            .filter(|&day| Country::Italy.is_national_holiday(day))
            .collect()
    }

    /// Easter Monday is the day after Easter Sunday, whose dates are those of the table the
    /// United States Census Bureau publishes for its seasonal adjustment program: the earliest
    /// and latest in these decades (23 March 2008, 25 April 2038) among them.
    #[test]
    fn easter_monday_is_computed() {
        let cases = [
            (2000, (4, 24)),
            (2008, (3, 24)),
            (2011, (4, 25)),
            (2019, (4, 22)),
            (2024, (4, 1)),
            (2025, (4, 21)),
            (2026, (4, 6)),
            (2027, (3, 29)),
            (2028, (4, 17)),
            (2029, (4, 2)),
            (2030, (4, 22)),
            (2035, (3, 26)),
            (2038, (4, 26)),
        ];
        for (year, (month, day)) in cases {
            let monday = date(year, month, day);
            assert!(Country::Italy.is_national_holiday(monday), "{monday}");
            // The only holidays of March and April are that Monday and 25 April.
            let in_spring: Vec<Date> = national_holidays(year)
                .into_iter()
                .filter(|day| matches!(day.month(), Month::March | Month::April))
                .collect();
            let mut expected = vec![monday, date(year, 4, 25)];
            expected.sort_unstable();
            expected.dedup();
            assert_eq!(in_spring, expected, "{year}");
        }
    }

    /// The whole list of a year: the list in force today, read back to that year with each day
    /// from the year its act says.
    #[test]
    fn a_year_has_the_days_the_law_lists() {
        let cases: [(i32, &[(u8, u8)]); 5] = [
            // Before the national day was back on 2 June.
            (
                2000,
                &[
                    (1, 1),
                    (1, 6),
                    (4, 24),
                    (4, 25),
                    (5, 1),
                    (8, 15),
                    (11, 1),
                    (12, 8),
                    (12, 25),
                    (12, 26),
                ],
            ),
            // Easter Monday on 25 April: one day, not two. 17 March, a holiday in 2011 only, is
            // not in the list in force.
            (
                2011,
                &[
                    (1, 1),
                    (1, 6),
                    (4, 25),
                    (5, 1),
                    (6, 2),
                    (8, 15),
                    (11, 1),
                    (12, 8),
                    (12, 25),
                    (12, 26),
                ],
            ),
            // The last year without 4 October.
            (
                2025,
                &[
                    (1, 1),
                    (1, 6),
                    (4, 21),
                    (4, 25),
                    (5, 1),
                    (6, 2),
                    (8, 15),
                    (11, 1),
                    (12, 8),
                    (12, 25),
                    (12, 26),
                ],
            ),
            (
                2026,
                &[
                    (1, 1),
                    (1, 6),
                    (4, 6),
                    (4, 25),
                    (5, 1),
                    (6, 2),
                    (8, 15),
                    (10, 4),
                    (11, 1),
                    (12, 8),
                    (12, 25),
                    (12, 26),
                ],
            ),
            (
                2027,
                &[
                    (1, 1),
                    (1, 6),
                    (3, 29),
                    (4, 25),
                    (5, 1),
                    (6, 2),
                    (8, 15),
                    (10, 4),
                    (11, 1),
                    (12, 8),
                    (12, 25),
                    (12, 26),
                ],
            ),
        ];
        for (year, days) in cases {
            assert_eq!(national_holidays(year), dates(year, days), "{year}");
        }
    }

    /// A holiday that an act gave back or added counts from the year that act says, and one that
    /// the law took away, or moved to a Sunday, never does.
    #[test]
    fn a_holiday_counts_from_the_year_its_law_says() {
        let cases = [
            // The Epiphany: D.P.R. 792/1985, from 1986.
            ((1985, 1, 6), false),
            ((1986, 1, 6), true),
            // The national day: legge 336/2000, from 2001.
            ((2000, 6, 2), false),
            ((2001, 6, 2), true),
            // Saint Francis: legge 151/2025, from 2026, when it falls on a Sunday.
            ((2025, 10, 4), false),
            ((2026, 10, 4), true),
            ((2027, 10, 4), true),
            // Taken away by legge 54/1977: Saint Joseph, the Ascension (39 days after Easter),
            // Corpus Domini (60 days after it), Saints Peter and Paul, and 4 November, which
            // legge 27/2024 names a day with no civil effects.
            ((2026, 3, 19), false),
            ((2026, 5, 14), false),
            ((2026, 6, 4), false),
            ((2026, 6, 29), false),
            ((2026, 11, 4), false),
            // Easter Sunday is a Sunday like the others; a day before the law of 1949 is none.
            ((2026, 4, 5), false),
            ((1949, 12, 25), false),
            ((1950, 12, 25), true),
        ];
        for ((year, month, day), holiday) in cases {
            let day = date(year, month, day);
            assert_eq!(Country::Italy.is_national_holiday(day), holiday, "{day}");
        }
    }

    /// No year asked about makes the computus fail, the first and the last the core's dates
    /// reach included.
    #[test]
    fn every_year_has_an_answer() {
        for year in [-9999, 0, 1582, 1949, 1950, 9999] {
            assert_eq!(national_holidays(year).is_empty(), year < 1950, "{year}");
        }
    }
}
