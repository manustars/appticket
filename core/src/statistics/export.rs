//! The tickets opened in the period as a CSV file (docs/domain-rules.md, "Statistics"; ADR 0021): one
//! row for each, under the same rules as the page it comes from. Each time and each outcome is what the
//! page counts of the ticket. No file names a ticket's assignee beside its times.

use std::collections::HashMap;

use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use tokio::task::coop::consume_budget;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use utoipa::ToSchema;
use uuid::Uuid;

use super::times::{Change, Counters, Hours, TicketRow, counting_in, to_solution};
use super::{Asked, CountedFrom, Filters, Reader, begin_read};
use crate::error::{Result, rule};
use crate::migrations;
use crate::parents::ticket_is_parent;
use crate::spreadsheet::{BYTE_ORDER_MARK, as_text};
use crate::tickets::{Priority, TicketState, is_a_reply};
// `ticket_counts!` expands to the last.
use crate::topics::{self, TicketTopic, topic_or_under};
use crate::waiting::WaitingReason;
use crate::working_time::TimeZone;

/// The largest file, in bytes: over a hundred thousand tickets. It is made in memory, so that the
/// connection to the database goes back before the agent's browser reads any of it, however slowly.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// How the database says that it gave up a query over its time limit.
pub(super) const GIVEN_UP: &str = "57014";

/// The columns, the assignee's apart. They are named, as the values with a name of their own are, with
/// the words of the API whatever the agent's language, as the columns of an import are, so that what is
/// made out of one file in a spreadsheet holds for the next.
const COLUMNS: [&str; 22] = [
    "number",
    "title",
    "opened_at",
    "customer",
    "topic",
    "priority",
    "origin",
    "asset",
    "state",
    "first_response_at",
    "first_response_hours",
    "first_response_sla_hours",
    "first_response_outcome",
    "solution_at",
    "solution_hours",
    "solution_hours_without_waiting",
    "solution_sla_hours",
    "solution_due_at",
    "solution_outcome",
    "replies",
    "reopened",
    "priority_changed",
];

/// The last column, where there is one: only in a file filtered on an agent. Elsewhere it is left out
/// rather than empty, which would read as no ticket being assigned.
const ASSIGNEE: &str = "assignee";

/// The most characters of a customer's name in the name of a file.
const MAX_NAMED: usize = 60;

/// A language of the agents' UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = StatisticsLanguage)]
pub enum Language {
    En,
    It,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::En, Language::It];

    pub fn named(tag: &str) -> Option<Language> {
        Language::ALL
            .into_iter()
            .find(|language| language.tag() == tag)
    }

    pub fn tag(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::It => "it",
        }
    }

    fn decimal_separator(self) -> char {
        match self {
            Language::En => '.',
            Language::It => ',',
        }
    }
}

/// A file to save.
pub struct TicketsFile {
    /// Of letters, digits and `-_.` alone.
    pub name: String,
    pub content: Vec<u8>,
}

/// A ticket of the file.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    number: i64,
    title: String,
    created_at: OffsetDateTime,
    customer_id: Uuid,
    customer: String,
    topic_id: Option<Uuid>,
    priority: Priority,
    origin: String,
    asset: Option<String>,
    state: String,
    version: Option<Uuid>,
    /// None on a ticket whose requester awaits no first response.
    replied_at: Option<OffsetDateTime>,
    first_response_given: Option<i64>,
    first_response_outcome: Option<String>,
    solved_at: Option<OffsetDateTime>,
    solution_given: Option<i64>,
    solution_due_at: Option<OffsetDateTime>,
    solution_outcome: Option<String>,
    replies: i64,
    reopened: bool,
    priority_changed: bool,
    /// None also when the file is not to say it.
    assignee: Option<String>,
}

impl Row {
    /// The ticket as it is told where times and deadlines are not. Every field is here, so that a new one
    /// does not compile until it is said which it is.
    fn without_times(self) -> Row {
        Row {
            id: self.id,
            number: self.number,
            title: self.title,
            created_at: self.created_at,
            customer_id: self.customer_id,
            customer: self.customer,
            topic_id: self.topic_id,
            priority: self.priority,
            origin: self.origin,
            asset: self.asset,
            state: self.state,
            version: self.version,
            replied_at: None,
            first_response_given: None,
            first_response_outcome: None,
            solved_at: None,
            solution_given: None,
            solution_due_at: None,
            solution_outcome: None,
            replies: self.replies,
            reopened: self.reopened,
            priority_changed: self.priority_changed,
            assignee: self.assignee,
        }
    }
}

/// A ticket with one of the changes of its state or waiting reason before its solution, if any.
#[derive(sqlx::FromRow)]
struct ChangeRow {
    #[sqlx(flatten)]
    ticket: Row,
    changed_at: Option<OffsetDateTime>,
    new_state: Option<TicketState>,
    new_waiting_reason: Option<WaitingReason>,
}

/// The SQL of the deadline of `$kind` that the ticket `t` is told with, `$9` being now: the last that did
/// not end as neither met nor missed, or else the last. It gives its time, its due instant and how it
/// ended, one past due and not ended counting as missed. Of one that had ended when the ticket last moved
/// to another customer it says what the ticket itself tells the agents of the customer it has now
/// ([`crate::ticket_deadlines::of_tickets`]): not the time, which the other customer's SLA gave, and
/// nothing at all when it ended as neither. Expands to a literal, to put into `concat!`.
macro_rules! last_deadline {
    ($kind:literal) => {
        concat!(
            "SELECT CASE WHEN since_the_move.it_ran THEN d.working_seconds END AS working_seconds,
                    d.due_at,
                    coalesce(d.outcome, CASE WHEN d.due_at < $9 THEN 'missed' END) AS outcome
             FROM ticket_deadlines d
             CROSS JOIN LATERAL (
                 SELECT d.ended_at IS NULL OR NOT EXISTS (
                     SELECT 1 FROM ticket_history h
                     WHERE h.ticket_id = t.id AND h.new_customer_id IS NOT NULL
                       AND h.changed_at >= d.ended_at) AS it_ran) since_the_move
             WHERE d.ticket_id = t.id
               AND (since_the_move.it_ran OR d.outcome IS DISTINCT FROM 'neither')
               AND d.kind = '",
            $kind,
            "' ORDER BY d.outcome IS NOT DISTINCT FROM 'neither', d.id DESC LIMIT 1"
        )
    };
}

/// How a file is made.
pub struct Making {
    /// The hours its times are counted in.
    pub hours: Hours,
    /// The language of who reads it.
    pub language: Language,
    /// Whether it goes to the customer it is filtered on: it then names no agent, and leaves empty the
    /// title of a parent ticket, which requesters never see and can name other customers, and the due
    /// instant of a deadline that has no outcome yet or that another customer's SLA gave.
    pub for_customer: bool,
    /// How long the database may take over the tickets before it gives the query up.
    pub for_the_database: std::time::Duration,
}

/// How long the database may take over each query of the transaction from here on.
pub(super) async fn limit_each_query(
    tx: &mut PgConnection,
    limit: std::time::Duration,
) -> sqlx::Result<()> {
    // As SET LOCAL, which takes no parameter.
    sqlx::query("SELECT set_config('statement_timeout', $1, true)")
        .bind(limit.as_millis().to_string())
        .execute(tx)
        .await?;
    Ok(())
}

/// The refusal of a file that is given up as it takes too long.
pub fn took_too_long<T>() -> Result<T> {
    rule(
        "the file took longer to make than the help desk waits for one: try again, with a shorter \
         period or a filter",
    )
}

/// The file of the tickets opened in the period that the customer access and the filters leave.
pub async fn tickets_file(
    db: &PgPool,
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    making: Making,
    now: OffsetDateTime,
) -> Result<TicketsFile> {
    let (mut tx, span) =
        begin_read(db, reader, asked, filters, CountedFrom::AlwaysKept, now).await?;
    let times_told = span.covered.times_told;
    // Never beside the times, from which those of each agent could be added up. They are left out only
    // of a file filtered on an agent, which `begin_read` refuses while figures per agent are off.
    let with_assignee = !times_told && reader.sees_others() && !making.for_customer;
    limit_each_query(&mut tx, making.for_the_database).await?;
    // A ticket of the period can be replied to and resolved after it.
    let (hours, counters) = counting_in(&mut tx, making.hours, span.end.max(now)).await?;
    let mut file = File {
        topics: topics::by_id(&mut *tx).await?,
        states_since: migrations::state_changes_kept_since(&mut *tx).await?,
        priorities_since: migrations::priority_changes_kept_since(&mut *tx).await?,
        zone: span.zone,
        language: making.language,
        counters,
        times_told,
        with_assignee,
        csv: csv::WriterBuilder::new()
            .delimiter(b';')
            .terminator(csv::Terminator::CRLF)
            .from_writer(BYTE_ORDER_MARK.to_vec()),
    };
    let assignee = with_assignee.then_some(ASSIGNEE);
    file.csv.write_record(COLUMNS.into_iter().chain(assignee))?;
    let query = sqlx::query_as(concat!(
        "SELECT s.*, e.changed_at, e.new_state, e.new_waiting_reason
         FROM (
             SELECT t.id, t.number,
                    CASE WHEN $11 AND ",
        ticket_is_parent!(),
        " THEN '' ELSE t.title END AS title, t.created_at, t.customer_id, c.name AS customer,
                    t.topic_id, t.priority, t.origin, t.state,
                    t.sla_version_id AS version,
                    -- The first as the ticket lists them.
                    (SELECT a.name FROM ticket_assets l JOIN assets a ON a.id = l.asset_id
                     JOIN asset_kinds k ON k.id = a.kind_id
                     WHERE l.ticket_id = t.id ORDER BY lower(k.name), a.name, a.id LIMIT 1) AS asset,
                    CASE WHEN t.origin IN ('mail', 'portal') THEN
                        (SELECT min(m.created_at) FROM messages m WHERE m.ticket_id = t.id AND ",
        is_a_reply!("m"),
        ") END AS replied_at,
                    first.working_seconds AS first_response_given,
                    first.outcome AS first_response_outcome,
                    solved.id AS solution, solved.changed_at AS solved_at,
                    due.working_seconds AS solution_given,
                    -- Without its time, it is of another customer's SLA.
                    CASE WHEN NOT $11 OR (due.outcome IS NOT NULL AND due.working_seconds IS NOT NULL)
                         THEN due.due_at END AS solution_due_at,
                    due.outcome AS solution_outcome,
                    -- A reply to several key requesters is one, in a message each of the same instant.
                    (SELECT count(DISTINCT m.created_at) FROM messages m
                     WHERE m.ticket_id = t.id
                       AND (solved.id IS NULL OR m.created_at <= solved.changed_at) AND ",
        is_a_reply!("m"),
        ") AS replies,
                    EXISTS (SELECT 1 FROM ticket_history h
                            WHERE h.ticket_id = t.id AND h.old_state = 'resolved' AND ",
        still_open!("h.new_state"),
        ") AS reopened,
                    EXISTS (SELECT 1 FROM ticket_history h
                            WHERE h.ticket_id = t.id AND h.new_priority IS NOT NULL) AS priority_changed,
                    g.name AS assignee
             FROM tickets t JOIN customers c ON c.id = t.customer_id
             LEFT JOIN agents g ON $10 AND g.id = t.assignee_id
             LEFT JOIN LATERAL (",
        last_deadline!("first_response"),
        ") first ON true
             LEFT JOIN LATERAL (",
        last_deadline!("solution"),
        ") due ON true
             LEFT JOIN LATERAL (SELECT h.id, h.changed_at FROM ticket_history h
                                WHERE h.ticket_id = t.id AND ",
        solution_stands!(),
        ") solved ON true
             WHERE t.created_at >= $7 AND t.created_at < $8 AND ",
        ticket_counts!(),
        ") s LEFT JOIN ticket_history e
             ON e.ticket_id = s.id AND e.id < s.solution
                AND (e.new_state IS NOT NULL OR e.new_waiting_reason IS NOT NULL)
         ORDER BY s.number, e.id"
    ));
    let mut rows = counting!(query, reader.access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .bind(now)
        .bind(with_assignee)
        .bind(making.for_customer)
        .fetch(&mut *tx);
    let mut ticket: Option<(Row, Vec<Change>)> = None;
    loop {
        let row = match rows.try_next().await {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some(GIVEN_UP) => {
                return took_too_long();
            }
            Err(e) => return Err(e.into()),
        };
        // Rows that are there already do not make the task wait: it lets others run every so many.
        consume_budget().await;
        let row: ChangeRow = row;
        let change = row.changed_at.map(|changed_at| Change {
            changed_at,
            new_state: row.new_state,
            new_waiting_reason: row.new_waiting_reason,
        });
        match &mut ticket {
            Some((ticket, changes)) if ticket.id == row.ticket.id => changes.extend(change),
            _ => {
                let next = (row.ticket, change.into_iter().collect());
                if let Some((before, changes)) = ticket.replace(next) {
                    file.write(before, &changes)?;
                }
            }
        }
    }
    drop(rows);
    if let Some((last, changes)) = ticket {
        file.write(last, &changes)?;
    }
    // A customer outside the access is not named, as one that does not exist.
    let customer = filters.customer.filter(|_| making.for_customer);
    let customer: Option<String> = match customer.filter(|id| reader.access.includes(*id)) {
        Some(id) => {
            sqlx::query_scalar("SELECT name FROM customers WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
        }
        None => None,
    };
    tx.commit().await?;
    let days = span.covered.period;
    // Two files of one period differ by the hours their times are counted in. One without times says so,
    // as its empty columns would read as tickets that took none and had no deadline.
    let of_times = match hours.counted {
        _ if !times_told => "_without-times-and-deadlines",
        Hours::Sla => "",
        Hours::Clock => "_clock-hours",
    };
    // The one for a customer says whose it is, and is told from the agents' own.
    let for_customer = if making.for_customer {
        format!("_for-{}", in_a_file_name(customer.as_deref().unwrap_or("")))
    } else {
        String::new()
    };
    Ok(TicketsFile {
        name: format!(
            "tickets_{}_{}{of_times}{for_customer}.csv",
            days.from, days.to
        ),
        content: file.content()?,
    })
}

/// A customer's name as the name of a file has it, where every program takes it: its ASCII letters and
/// digits, without accents, and a hyphen for what stands between them. `the-customer` for a name of none.
fn in_a_file_name(name: &str) -> String {
    let plain: String = name.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let mut named = words.join("-");
    named.truncate(MAX_NAMED);
    match named.trim_end_matches('-') {
        "" => "the-customer".into(),
        named => named.into(),
    }
}

/// The file as it is written.
struct File {
    topics: HashMap<Uuid, TicketTopic>,
    /// Since when the core keeps every change of a ticket's state, and of its priority.
    states_since: Option<OffsetDateTime>,
    priorities_since: Option<OffsetDateTime>,
    zone: TimeZone,
    language: Language,
    counters: Counters,
    /// Whether it says how long the tickets took and how their deadlines went: else those columns are
    /// empty, and so are the instants of its first response and of its solution, which beside that of
    /// its opening tell how long they took.
    times_told: bool,
    /// Never together with the times.
    with_assignee: bool,
    csv: csv::Writer<Vec<u8>>,
}

impl File {
    /// Writes the row of `ticket`, whose state and waiting reason went through `changes` before its
    /// solution.
    fn write(&mut self, mut ticket: Row, changes: &[Change]) -> Result<()> {
        if !self.times_told {
            ticket = ticket.without_times();
        }
        let older_than =
            |since: Option<OffsetDateTime>| since.is_some_and(|since| ticket.created_at < since);
        // Its times are in no figure, though its instants are told where there are any.
        let before_history = older_than(self.states_since);
        let counted = |at: Option<OffsetDateTime>| {
            at.filter(|_| !before_history).map(|at| TicketRow {
                id: ticket.id,
                in_period: true,
                before_history,
                customer_id: ticket.customer_id,
                priority: ticket.priority,
                topic_id: ticket.topic_id,
                version: ticket.version,
                created_at: ticket.created_at,
                at,
            })
        };
        let wait = counted(ticket.replied_at).and_then(|ticket| self.counters.wait(&ticket));
        let solution = counted(ticket.solved_at)
            .and_then(|ticket| to_solution(ticket, changes, &mut self.counters));
        let instant = |at: Option<OffsetDateTime>| self.instant(at);
        let time = |time: Option<Duration>| self.hours(time.map(Duration::whole_seconds));
        let topic = ticket.topic_id.and_then(|id| self.topics.get(&id));
        let topic = topic.and_then(|topic| topic.path.get(self.language.tag()));
        let mut cells = vec![
            ticket.number.to_string(),
            as_text(&ticket.title),
            instant(Some(ticket.created_at))?,
            as_text(&ticket.customer),
            as_text(topic.map_or("", String::as_str)),
            word_of(ticket.priority).to_owned(),
            ticket.origin,
            as_text(ticket.asset.as_deref().unwrap_or("")),
            ticket.state,
            instant(ticket.replied_at)?,
            time(wait),
            self.hours(ticket.first_response_given),
            ticket.first_response_outcome.unwrap_or_default(),
            instant(ticket.solved_at)?,
            time(solution.as_ref().map(|solution| solution.whole)),
            time(solution.as_ref().map(|solution| solution.worked_on)),
            self.hours(ticket.solution_given),
            instant(ticket.solution_due_at)?,
            ticket.solution_outcome.unwrap_or_default(),
            ticket.replies.to_string(),
            happened(ticket.reopened, before_history),
            happened(ticket.priority_changed, older_than(self.priorities_since)),
        ];
        if self.with_assignee {
            cells.push(as_text(ticket.assignee.as_deref().unwrap_or("")));
        }
        self.csv.write_record(&cells)?;
        if self.csv.get_ref().len() > MAX_BYTES {
            return rule(format!(
                "the file would be larger than {} MB, the most the help desk makes: choose a shorter \
                 period, or filter the tickets",
                MAX_BYTES / (1024 * 1024)
            ));
        }
        Ok(())
    }

    /// An instant by the installation's clock, with what that is ahead of UTC by, to the second.
    fn instant(&self, at: Option<OffsetDateTime>) -> Result<String> {
        let Some(at) = at else {
            return Ok(String::new());
        };
        Ok(self
            .zone
            .local(at)?
            .replace_nanosecond(0)?
            .format(&Rfc3339)?)
    }

    /// Seconds in hours, with the decimals that tell each second from the next.
    fn hours(&self, seconds: Option<i64>) -> String {
        let Some(seconds) = seconds else {
            return String::new();
        };
        let ten_thousandths = (seconds * 10_000 + 1_800) / 3_600;
        format!(
            "{}{}{:04}",
            ten_thousandths / 10_000,
            self.language.decimal_separator(),
            ten_thousandths % 10_000
        )
    }

    fn content(self) -> Result<Vec<u8>> {
        Ok(self
            .csv
            .into_inner()
            .map_err(csv::IntoInnerError::into_error)?)
    }
}

/// The API's word for `priority`.
fn word_of(priority: Priority) -> &'static str {
    match priority {
        Priority::Low => "low",
        Priority::Normal => "normal",
        Priority::High => "high",
        Priority::Urgent => "urgent",
    }
}

/// `yes`, or `no`, or nothing where a ticket is older than the record of such changes and has none in it:
/// it may have had one.
fn happened(recorded: bool, older_than_the_record: bool) -> String {
    match (recorded, older_than_the_record) {
        (true, _) => "yes",
        (false, false) => "no",
        (false, true) => "",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proposals::UI_LANGUAGES;

    /// A language the UI speaks is one the file can be asked for in, so that a new one gets its separator
    /// of decimals.
    #[test]
    fn every_language_of_the_ui_is_known() {
        for tag in UI_LANGUAGES {
            assert_eq!(Language::named(tag).unwrap().tag(), *tag);
        }
        assert_eq!(Language::named("xx"), None);
    }

    #[test]
    fn a_customer_is_named_in_a_file_name_by_plain_letters_and_digits() {
        for (name, named) in [
            ("Brightfield", "Brightfield"),
            ("  Città & Co. / Nord 2 ", "Citta-Co-Nord-2"),
            ("..\\\"x\"; y=1\r\n", "x-y-1"),
            ("Δέλτα", "the-customer"),
            ("", "the-customer"),
        ] {
            assert_eq!(in_a_file_name(name), named, "{name:?}");
        }
        assert_eq!(in_a_file_name(&"a".repeat(200)).len(), MAX_NAMED);
        assert_eq!(
            in_a_file_name(&format!("{} b", "a".repeat(59))),
            "a".repeat(59)
        );
    }
}
