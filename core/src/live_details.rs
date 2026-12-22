//! The live details of an asset (docs/domain-rules.md, "Add-ons"; ADR 0005): when agents look at
//! assets, the core asks the source of each and each add-on linked to it
//! `GET <url>/assets/{reference}`, with the reference that add-on knows the asset by, all at once
//! and within [`TIMEOUT`]. An add-on that
//! does not answer in time, answers anything but a 200 with live details, or is switched off,
//! has its details unavailable; nothing else waits for it.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::addons::{NotWebUrl, ToAsk, read_answer, send, web_url};
use crate::asset_states::{self, AssetState};
use crate::clock::Clock;
use crate::error::Result;
use crate::remote_access::View;

/// How long the core waits for an add-on's live details: the whole exchange, from connecting to
/// the last byte of the answer.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// A label in each language the add-on wrote it in: `{"en": "Disk", "it": "Disco"}`.
pub type Label = BTreeMap<String, String>;

/// What an add-on says of an asset now. Problems, measures and times are left out when the
/// add-on gives none, so that an answer without them reads as it did before them (ADR 0018).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct LiveDetails {
    pub state: DetailState,
    /// The open problems, worst first as the add-on orders them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(required = false)]
    pub problems: Vec<DetailProblem>,
    /// How many problems are open, when more than those listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems_total: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(required = false)]
    pub measures: Vec<DetailMeasure>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(required = false)]
    pub times: Vec<DetailTime>,
    pub fields: Vec<DetailField>,
    pub links: Vec<DetailLink>,
    /// The remote access the add-on offers on the asset; left out when it offers none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_access: Option<RemoteAccess>,
}

/// The views of the asset an add-on opens through remote access, and whether it can now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RemoteAccess {
    /// In the product's order, each once; never empty.
    pub views: Vec<View>,
    /// Whether the device can be reached now: when not, agents see the views but cannot open them.
    pub online: bool,
}

/// How the asset is doing, as the add-on sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DetailState {
    Ok,
    Warning,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct DetailField {
    /// Per language; agents read theirs, else English.
    pub label: Label,
    /// Per language, as a label; agents read theirs, else English. It may have no text.
    pub value: Label,
    /// Colours this field alone; the asset's state is the answer's `state`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<DetailState>,
    /// The standard measure the value is, as a measure's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    /// When the value was read, if not now.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

/// An open problem of the asset in the add-on's system.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct DetailProblem {
    /// In the language of the add-on's system.
    pub name: String,
    pub state: ProblemState,
    /// In the words of the add-on's system, such as `High`, per language; agents read theirs,
    /// else English, as a label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Label>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub since: Option<OffsetDateTime>,
    /// An `http` or `https` URL of the problem in the add-on's system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// How bad an open problem is: never ok, since it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProblemState {
    Warning,
    Problem,
}

/// A value with its unit, such as a disk's use, which the core formats for each agent.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct DetailMeasure {
    /// Per language; agents read theirs, else English.
    pub label: Label,
    pub value: f64,
    pub unit: MeasureUnit,
    /// The largest the value can be, which makes the measure a bar; a `percent` is a bar out of
    /// 100 without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// How the add-on's system judges the value; the core sets no thresholds of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<DetailState>,
    /// The standard measure the value is, which other add-ons of the asset may give too: `cpu`,
    /// `memory`, `volume:<name>`, `boot` or `os`, a volume's name read as one name for one volume:
    /// a drive letter as the drive in upper case, any other name in lower case without trailing
    /// `/` and `\` (`volume:C:`, `volume:/var`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    /// When the value was read, if not now.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

/// The unit of a measure: one the core formats, or a text shown as the add-on gave it.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(untagged)]
pub enum MeasureUnit {
    Known(KnownUnit),
    Text { text: String },
}

/// A unit the core formats in each agent's language: bytes in base 1024, as monitoring tools
/// show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KnownUnit {
    Percent,
    Bytes,
    BitsPerSecond,
    Celsius,
    Rpm,
}

/// An instant of the asset, such as when it started, which agents see as how long ago.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct DetailTime {
    /// Per language; agents read theirs, else English.
    pub label: Label,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// The standard measure the instant is, as a measure's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    /// When the instant was read, if not now.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct DetailLink {
    /// Per language; agents read theirs, else English.
    pub label: Label,
    /// An `http` or `https` URL in the add-on's system.
    pub url: String,
}

/// The live details one add-on gives of one asset.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct AssetLiveDetails {
    pub asset_id: Uuid,
    /// The add-on asked.
    pub addon: String,
    /// The display name the add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// `null` when they are unavailable: the add-on did not answer in time, answered with an
    /// error or with something that is not live details, or is switched off.
    pub details: Option<LiveDetails>,
}

/// The most an add-on's answer may weigh; a larger one is not live details.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// The most fields an answer may have.
pub const MAX_FIELDS: usize = 40;
/// The most problems an answer may list; `problems_total` says how many are open beyond them.
pub const MAX_PROBLEMS: usize = 20;
/// The most measures an answer may have.
pub const MAX_MEASURES: usize = 30;
/// The most times an answer may have.
pub const MAX_TIMES: usize = 10;
/// The longest name of a problem, in characters.
pub const MAX_PROBLEM_NAME: usize = 300;
/// The longest severity of a problem, in characters.
pub const MAX_SEVERITY: usize = 50;
/// The longest unit given as text, in characters.
pub const MAX_UNIT_TEXT: usize = 20;
/// The longest name of a volume in a standard measure, in characters.
pub const MAX_VOLUME_NAME: usize = 200;
/// The most links an answer may have.
pub const MAX_LINKS: usize = 10;
/// The longest label, in characters.
pub const MAX_LABEL: usize = 100;
/// The longest value, in characters.
pub const MAX_VALUE: usize = 500;
/// The longest link, in characters.
pub const MAX_URL: usize = 2000;

/// How long a value of a standard measure stays current: one read longer ago yields to a later
/// add-on's current value of the same measure (ADR 0018). Agents are told when a value was read
/// from this age on.
pub const CURRENT_FOR: time::Duration = time::Duration::minutes(15);

/// The most reads of one add-on under way at once for one request of the agents: the others wait
/// for a free one, within the same deadline.
pub const READS_PER_ADDON: usize = 8;

/// The client the core asks add-ons for live details with. It follows no redirect: the signature
/// is for the add-on's own URL, not for wherever that sends it.
pub fn http_client() -> anyhow::Result<reqwest::Client> {
    crate::http_client::http_client(reqwest::redirect::Policy::none())
}

/// The one place that says which add-ons are asked for the live details of `assets`, and with
/// which reference: for each active asset of a customer that is not offboarded, its source with
/// the reference it supplied the asset with, then each add-on linked to it, by name, with the
/// reference that add-on knows it by. A retired asset left its source's system, and an
/// offboarded customer's assets are no longer the add-ons' to report on. `assets` may be the
/// whole asset list, so they are ordered by their position joined in, not looked up in the array
/// once per row.
pub async fn addons_to_ask(db: &PgPool, assets: &[Uuid]) -> Result<Vec<ToAsk>> {
    Ok(sqlx::query_as(
        "WITH listed (id, position) AS (
             SELECT * FROM unnest($1::uuid[]) WITH ORDINALITY
         ),
         asked (asset_id, addon, reference, is_source) AS (
             SELECT id, source_addon, source_ref, true FROM assets
             WHERE id = ANY($1) AND source_addon IS NOT NULL AND source_ref IS NOT NULL
             UNION ALL
             SELECT asset_id, addon, reference, false FROM asset_linked_addons
             WHERE asset_id = ANY($1)
         )
         SELECT a.id AS asset_id, d.name AS addon, d.display_name, d.url, d.event_secret,
                d.enabled, k.reference
         FROM asked k
         JOIN (SELECT id, min(position) AS position FROM listed GROUP BY id) l
           ON l.id = k.asset_id
         JOIN assets a ON a.id = k.asset_id
         JOIN customers c ON c.id = a.customer_id
         JOIN addons d ON d.name = k.addon
         WHERE a.retired_at IS NULL AND c.offboarded_at IS NULL
         ORDER BY l.position, k.is_source DESC, d.name",
    )
    .bind(assets)
    .fetch_all(db)
    .await?)
}

/// The live details of `assets`, from every add-on to ask for each, in the order of `assets`.
/// Every add-on is asked at the same time, each for at most [`READS_PER_ADDON`] assets at once,
/// and every read ends within one deadline [`TIMEOUT`] away by `clock`, so the answer comes within
/// it however slow the add-ons are; a read not answered by then is unavailable. `clock` also says
/// how old a value is.
pub async fn of_assets(
    db: &PgPool,
    client: &reqwest::Client,
    assets: &[Uuid],
    clock: &Clock,
) -> Result<Vec<AssetLiveDetails>> {
    gather(db, client, assets, None, clock).await
}

/// The live details of `assets`, as [`of_assets`] gives them. With `first`, the add-ons' bulk
/// reads this core holds, each add-on is asked first for the assets with a problem by their asset
/// state, then those with a warning, then the rest, each group in the order of `assets`, so that
/// an add-on too slow to answer them all by the deadline answers those that need attention first.
/// No add-on is read for the order, and an asset whose state is unknown counts as the rest. The
/// answer keeps the order of `assets` all the same.
async fn gather(
    db: &PgPool,
    client: &reqwest::Client,
    assets: &[Uuid],
    first: Option<&asset_states::Cache>,
    clock: &Clock,
) -> Result<Vec<AssetLiveDetails>> {
    use futures_util::{FutureExt, StreamExt};
    // Read first: no connection is held while the add-ons are asked.
    let to_ask = addons_to_ask(db, assets).await?;
    let order = crate::addons::live_details_order(db).await?;
    let now = clock.now();
    let deadline = clock.deadline(TIMEOUT).shared();
    let states = first
        .map(|cache| cache.last_states(&to_ask))
        .unwrap_or_default();
    let rank: Vec<u8> = to_ask
        .iter()
        .map(|one| match states.get(&one.asset_id) {
            Some(AssetState::Problem) => 0,
            Some(AssetState::Warning) => 1,
            _ => 2,
        })
        .collect();
    let mut by_addon: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, one) in to_ask.iter().enumerate() {
        by_addon.entry(&one.addon).or_default().push(i);
    }
    let asked = &to_ask;
    let each_addon = by_addon.into_values().map(|mut reads| {
        // A stable sort: within each group the order of `assets`.
        reads.sort_by_key(|&i| rank[i]);
        let deadline = deadline.clone();
        futures_util::stream::iter(reads)
            .map(move |i| {
                let (one, deadline) = (&asked[i], deadline.clone());
                async move { (i, read_by(client, one, deadline).await) }
            })
            .buffer_unordered(READS_PER_ADDON)
            .collect::<Vec<_>>()
    });
    let mut details: Vec<Option<LiveDetails>> = vec![None; to_ask.len()];
    for (i, answer) in futures_util::future::join_all(each_addon)
        .await
        .into_iter()
        .flatten()
    {
        details[i] = answer;
    }
    let mut gathered: Vec<AssetLiveDetails> = to_ask
        .into_iter()
        .zip(details)
        .map(|(one, details)| AssetLiveDetails {
            asset_id: one.asset_id,
            addon: one.addon,
            addon_display_name: one.display_name,
            details,
        })
        .collect();
    one_addon_per_standard_measure(&mut gathered, &order, now);
    Ok(gathered)
}

/// Leaves each standard measure of an asset to one add-on (ADR 0018): a measure, time or field
/// naming one is kept only from the first add-on in `order` whose live details give it current,
/// every value it gives of it read at most [`CURRENT_FOR`] before `now` or not saying when, or,
/// when none does, from the first that gives it however old; the others' values of it are
/// dropped. An add-on whose details are unavailable gives none, so the next one speaks. An add-on
/// keeps every value it gives of a standard measure it speaks for, and every value naming none.
/// Then each add-on's measures read CPU, memory, volumes by name, then the rest, each group in the
/// add-on's order.
fn one_addon_per_standard_measure(
    gathered: &mut [AssetLiveDetails],
    order: &[String],
    now: OffsetDateTime,
) {
    use std::collections::HashMap;
    // A value read after `now`, as by an add-on whose clock is ahead, is current.
    let current = |as_of: &Option<OffsetDateTime>| as_of.is_none_or(|at| now - at <= CURRENT_FOR);
    // An add-on missing from the order, registered while the details were asked, goes last.
    let rank = |addon: &str| {
        order
            .iter()
            .position(|name| name == addon)
            .unwrap_or(usize::MAX)
    };
    let mut by_asset: HashMap<Uuid, Vec<usize>> = HashMap::new();
    for (i, one) in gathered.iter().enumerate() {
        by_asset.entry(one.asset_id).or_default().push(i);
    }
    for mut of_asset in by_asset.into_values() {
        of_asset.sort_by_key(|&i| rank(&gathered[i].addon));
        // Of each standard measure, the first add-on that gives it, and the first that gives it
        // current.
        let mut first_giving: BTreeMap<String, usize> = BTreeMap::new();
        let mut first_current: BTreeMap<String, usize> = BTreeMap::new();
        for &i in &of_asset {
            let Some(details) = gathered[i].details.as_ref() else {
                continue;
            };
            // Each standard measure the add-on gives, and whether every value of it is current.
            let mut given: BTreeMap<&str, bool> = BTreeMap::new();
            for (measure, as_of) in details
                .measures
                .iter()
                .map(|m| (&m.measure, &m.as_of))
                .chain(details.times.iter().map(|t| (&t.measure, &t.as_of)))
                .chain(details.fields.iter().map(|f| (&f.measure, &f.as_of)))
            {
                if let Some(measure) = measure {
                    *given.entry(measure).or_insert(true) &= current(as_of);
                }
            }
            for (measure, is_current) in given {
                first_giving.entry(measure.to_owned()).or_insert(i);
                if is_current {
                    first_current.entry(measure.to_owned()).or_insert(i);
                }
            }
        }
        for &i in &of_asset {
            let Some(details) = gathered[i].details.as_mut() else {
                continue;
            };
            let speaks = |measure: &Option<String>| {
                measure.as_ref().is_none_or(|m| {
                    first_current.get(m).or_else(|| first_giving.get(m)) == Some(&i)
                })
            };
            details.measures.retain(|m| speaks(&m.measure));
            details.times.retain(|t| speaks(&t.measure));
            details.fields.retain(|f| speaks(&f.measure));
            details
                .measures
                .sort_by(|a, b| reading_order(a).cmp(&reading_order(b)));
        }
    }
}

/// Where a measure comes among an add-on's measures: CPU, memory, volumes by name, then the rest;
/// a stable sort keeps the add-on's order within each.
fn reading_order(measure: &DetailMeasure) -> (u8, &str) {
    match measure.measure.as_deref() {
        Some("cpu") => (0, ""),
        Some("memory") => (1, ""),
        Some(other) => match other.strip_prefix("volume:") {
            Some(volume) => (2, volume),
            None => (3, ""),
        },
        None => (3, ""),
    }
}

/// The live details of a customer's active assets, by the core's `clock`.
pub async fn of_customer(
    db: &PgPool,
    client: &reqwest::Client,
    customer: Uuid,
    clock: &Clock,
) -> Result<Vec<AssetLiveDetails>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM customers WHERE id = $1)")
        .bind(customer)
        .fetch_one(db)
        .await?;
    if !exists {
        return Err(crate::error::Error::NotFound("customer"));
    }
    let assets: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM assets WHERE customer_id = $1 AND retired_at IS NULL")
            .bind(customer)
            .fetch_all(db)
            .await?;
    of_assets(db, client, &assets, clock).await
}

/// The live details of one asset, by the core's `clock`: none for a retired asset or one of an
/// offboarded customer, as [`addons_to_ask`] says.
pub async fn of_asset(
    db: &PgPool,
    client: &reqwest::Client,
    asset: Uuid,
    clock: &Clock,
) -> Result<Vec<AssetLiveDetails>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM assets WHERE id = $1)")
        .bind(asset)
        .fetch_one(db)
        .await?;
    if !exists {
        return Err(crate::error::Error::NotFound("asset"));
    }
    of_assets(db, client, &[asset], clock).await
}

/// The live details of the assets a ticket links, in the ticket's order, by the core's `clock`.
/// Each add-on is asked first for those with a problem, then those with a warning, by the asset
/// states `cache` holds from the add-ons' bulk reads, as [`gather`] says: on a ticket with more
/// assets than an add-on is asked for at once, those that need attention are the last left without
/// an answer.
pub async fn of_ticket(
    db: &PgPool,
    client: &reqwest::Client,
    cache: &asset_states::Cache,
    number: i64,
    clock: &Clock,
) -> Result<Vec<AssetLiveDetails>> {
    let ticket: Uuid = sqlx::query_scalar("SELECT id FROM tickets WHERE number = $1")
        .bind(number)
        .fetch_optional(db)
        .await?
        .ok_or(crate::error::Error::NotFound("ticket"))?;
    let assets: Vec<Uuid> = sqlx::query_scalar(
        "SELECT ta.asset_id FROM ticket_assets ta
         JOIN assets a ON a.id = ta.asset_id
         JOIN asset_kinds k ON k.id = a.kind_id
         WHERE ta.ticket_id = $1 ORDER BY lower(k.name), a.name",
    )
    .bind(ticket)
    .fetch_all(db)
    .await?;
    gather(db, client, &assets, Some(cache), clock).await
}

/// One read, ended by `deadline`: the live details, or none when they are unavailable, with the
/// reason in the log. A switched-off add-on is not asked.
pub(crate) async fn read(
    client: &reqwest::Client,
    one: &ToAsk,
    deadline: tokio::time::Instant,
) -> Option<LiveDetails> {
    read_by(client, one, tokio::time::sleep_until(deadline)).await
}

/// [`read`], ended when `deadline` passes; one that starts after it is not asked.
async fn read_by(
    client: &reqwest::Client,
    one: &ToAsk,
    deadline: impl std::future::Future<Output = ()>,
) -> Option<LiveDetails> {
    if !one.enabled {
        return None;
    }
    let why = tokio::select! {
        biased;
        () = deadline => anyhow::anyhow!("no answer within {} seconds", TIMEOUT.as_secs()),
        answer = ask(client, one) => match answer {
            Ok(details) => return Some(details),
            Err(why) => why,
        },
    };
    tracing::warn!(addon = %one.addon, asset = %one.asset_id, why = format!("{why:#}"),
        "live details unavailable");
    None
}

/// Asks one add-on; anything but a 200 with live details is an error.
async fn ask(client: &reqwest::Client, one: &ToAsk) -> anyhow::Result<LiveDetails> {
    let response = send(client, one, reqwest::Method::GET, None, None).await?;
    if response.status() != reqwest::StatusCode::OK {
        anyhow::bail!("the add-on answered {}", response.status());
    }
    parse(&read_answer(response, MAX_ANSWER_BYTES).await?).map_err(|why| {
        anyhow::anyhow!(
            "{why}: the answer breaks the contract, and its live details are unavailable until \
             it keeps to sdk/README.md"
        )
    })
}

/// A label as an add-on sends it: one per language, or a single one taken as English.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum LabelInput {
    PerLanguage(Label),
    English(String),
}

#[derive(Deserialize)]
struct FieldInput {
    label: LabelInput,
    value: LabelInput,
    state: Option<DetailState>,
    measure: Option<String>,
    as_of: Option<String>,
}

#[derive(Deserialize)]
struct ProblemInput {
    name: String,
    state: ProblemState,
    severity: Option<LabelInput>,
    since: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
struct MeasureInput {
    label: LabelInput,
    value: f64,
    /// Checked by [`unit`], which says why one is not a unit.
    unit: serde_json::Value,
    max: Option<f64>,
    state: Option<DetailState>,
    measure: Option<String>,
    as_of: Option<String>,
}

#[derive(Deserialize)]
struct TimeInput {
    label: LabelInput,
    at: String,
    measure: Option<String>,
    as_of: Option<String>,
}

#[derive(Deserialize)]
struct LinkInput {
    label: LabelInput,
    url: String,
}

/// No key is refused, here or in a value: one the core does not know, as a newer add-on may give,
/// is left out.
#[derive(Deserialize)]
struct AnswerInput {
    state: DetailState,
    #[serde(default)]
    problems: Vec<ProblemInput>,
    problems_total: Option<u32>,
    #[serde(default)]
    measures: Vec<MeasureInput>,
    #[serde(default)]
    times: Vec<TimeInput>,
    #[serde(default)]
    fields: Vec<FieldInput>,
    #[serde(default)]
    links: Vec<LinkInput>,
    #[serde(default)]
    remote_access: Option<RemoteAccessInput>,
}

/// Remote access as an add-on declares it: the views by name, those the core does not know left
/// out.
#[derive(Deserialize)]
pub(crate) struct RemoteAccessInput {
    views: Vec<String>,
    online: bool,
}

impl RemoteAccessInput {
    /// The remote access offered: the views the core knows, in the product's order, each once;
    /// none when no view is left.
    pub(crate) fn offered(self) -> Option<RemoteAccess> {
        let views: Vec<View> = View::ALL
            .into_iter()
            .filter(|view| self.views.iter().any(|name| name == view.as_str()))
            .collect();
        (!views.is_empty()).then_some(RemoteAccess {
            views,
            online: self.online,
        })
    }
}

/// Live details out of an add-on's answer, or why it is not live details: it breaks the
/// contract (sdk/README.md) as a whole, never in part.
pub fn parse(body: &[u8]) -> std::result::Result<LiveDetails, String> {
    // Serde's reason repeats what the add-on gave, as an unknown state: cut, as [`quoted`] is.
    let answer: AnswerInput = serde_json::from_slice(body).map_err(|e| {
        format!(
            "the answer is not live details: {}",
            cut(&e.to_string(), 200)
        )
    })?;
    for (given, most, what) in [
        (answer.problems.len(), MAX_PROBLEMS, "problems"),
        (answer.measures.len(), MAX_MEASURES, "measures"),
        (answer.times.len(), MAX_TIMES, "times"),
        (answer.fields.len(), MAX_FIELDS, "fields"),
        (answer.links.len(), MAX_LINKS, "links"),
    ] {
        if given > most {
            return Err(format!("more than {most} {what}"));
        }
    }
    if let Some(total) = answer.problems_total
        && (total as usize) < answer.problems.len()
    {
        return Err(format!(
            "problems_total is {total}, fewer than the {} problems listed",
            answer.problems.len()
        ));
    }
    Ok(LiveDetails {
        state: answer.state,
        problems: each(answer.problems, problem)?,
        problems_total: answer.problems_total,
        measures: each(answer.measures, measure)?,
        times: each(answer.times, detail_time)?,
        fields: each(answer.fields, field)?,
        links: each(answer.links, |link| {
            Ok(DetailLink {
                label: clean_label(link.label, MAX_LABEL)?,
                url: link_url(&link.url)?,
            })
        })?,
        remote_access: answer.remote_access.and_then(RemoteAccessInput::offered),
    })
}

/// Each of `given` through `check`, or why the first that breaks the contract breaks it.
fn each<I, T>(
    given: Vec<I>,
    check: impl Fn(I) -> std::result::Result<T, String>,
) -> std::result::Result<Vec<T>, String> {
    given.into_iter().map(check).collect()
}

fn field(field: FieldInput) -> std::result::Result<DetailField, String> {
    Ok(DetailField {
        label: clean_label(field.label, MAX_LABEL)?,
        // Read as a label is, but a value with no text is still a field, as it was before.
        value: texts(field.value, MAX_VALUE, "a value")?,
        state: field.state,
        measure: field.measure.as_deref().map(standard_measure).transpose()?,
        as_of: field.as_of.as_deref().map(instant).transpose()?,
    })
}

fn problem(problem: ProblemInput) -> std::result::Result<DetailProblem, String> {
    let name = problem.name.trim();
    if name.is_empty() {
        return Err("a problem has no name".into());
    }
    if name.chars().count() > MAX_PROBLEM_NAME {
        return Err(format!(
            "a problem's name is longer than {MAX_PROBLEM_NAME} characters"
        ));
    }
    // A severity with no text is none, as an empty label in one language is.
    let severity = problem
        .severity
        .map(|severity| texts(severity, MAX_SEVERITY, "a problem's severity"))
        .transpose()?
        .filter(|severity| !severity.is_empty());
    Ok(DetailProblem {
        name: name.to_owned(),
        state: problem.state,
        severity,
        since: problem.since.as_deref().map(instant).transpose()?,
        url: problem.url.as_deref().map(link_url).transpose()?,
    })
}

fn measure(measure: MeasureInput) -> std::result::Result<DetailMeasure, String> {
    // No bar is out of nothing; a value may be below zero, as a temperature, or above its
    // maximum, as a load.
    if measure.max.is_some_and(|max| max <= 0.0) {
        return Err("a measure's max is not above 0".into());
    }
    Ok(DetailMeasure {
        label: clean_label(measure.label, MAX_LABEL)?,
        value: measure.value,
        unit: unit(&measure.unit)?,
        max: measure.max,
        state: measure.state,
        measure: measure
            .measure
            .as_deref()
            .map(standard_measure)
            .transpose()?,
        as_of: measure.as_of.as_deref().map(instant).transpose()?,
    })
}

fn detail_time(time: TimeInput) -> std::result::Result<DetailTime, String> {
    Ok(DetailTime {
        label: clean_label(time.label, MAX_LABEL)?,
        at: instant(&time.at)?,
        measure: time.measure.as_deref().map(standard_measure).transpose()?,
        as_of: time.as_of.as_deref().map(instant).transpose()?,
    })
}

/// A link agents open, kept as the add-on wrote it but trimmed.
fn link_url(given: &str) -> std::result::Result<String, String> {
    let url = given.trim();
    match web_url(url, MAX_URL) {
        Ok(_) => Ok(url.to_owned()),
        Err(NotWebUrl::TooLong) => Err(format!("a link is longer than {MAX_URL} characters")),
        Err(NotWebUrl::NotUrl) => Err(format!("{} is not a URL", quoted(url))),
        Err(NotWebUrl::NotHttp) => Err(format!("the link {} is not http or https", quoted(url))),
    }
}

/// A measure's unit: the name of one the core formats, or `{"text": ...}` for any other.
fn unit(given: &serde_json::Value) -> std::result::Result<MeasureUnit, String> {
    use serde_json::Value;
    match given {
        Value::String(name) => serde_json::from_value(given.clone())
            .map(MeasureUnit::Known)
            .map_err(|_| {
                format!(
                    "{} is not a unit: one of those sdk/README.md names, or {{\"text\": ...}}",
                    quoted(name)
                )
            }),
        Value::Object(unit) => match unit.get("text") {
            Some(Value::String(text)) => {
                let text = text.trim();
                if text.is_empty() {
                    Err("a unit's text is empty".into())
                } else if text.chars().count() > MAX_UNIT_TEXT {
                    Err(format!(
                        "a unit's text is longer than {MAX_UNIT_TEXT} characters"
                    ))
                } else {
                    Ok(MeasureUnit::Text {
                        text: text.to_owned(),
                    })
                }
            }
            _ => Err("a unit given as an object has no text".into()),
        },
        _ => Err(format!("{} is not a unit", quoted(&given.to_string()))),
    }
}

/// An RFC 3339 instant, with its offset.
fn instant(given: &str) -> std::result::Result<OffsetDateTime, String> {
    OffsetDateTime::parse(given, &time::format_description::well_known::Rfc3339)
        .map_err(|_| format!("{} is not an RFC 3339 instant", quoted(given)))
}

/// `given` as a standard measure (ADR 0018), a volume's name read as one name for one volume:
/// without the spaces around it and its trailing `/` and `\`, unless those are all of it, read
/// until neither is left (`/Var /` is `/var`, `/` and `//` are `/`); then a drive letter as the
/// drive in upper case (`c:\` and `C: \` are `C:`), any other name in lower case. Reading a name
/// read before gives it again, so that two add-ons spelling a volume apart name the same one.
fn standard_measure(given: &str) -> std::result::Result<String, String> {
    if ["cpu", "memory", "boot", "os"].contains(&given) {
        return Ok(given.to_owned());
    }
    let Some(name) = given.strip_prefix("volume:") else {
        return Err(format!(
            "{} is not a standard measure: cpu, memory, volume:<name>, boot or os",
            quoted(given)
        ));
    };
    let name = name.trim();
    if name.is_empty() {
        return Err("a volume has no name".into());
    }
    if name.chars().count() > MAX_VOLUME_NAME {
        return Err(format!(
            "a volume's name is longer than {MAX_VOLUME_NAME} characters"
        ));
    }
    let bare = name.trim_end_matches(|c: char| matches!(c, '/' | '\\') || c.is_whitespace());
    if bare.is_empty() {
        // Separators alone are the root: the first of them, as `//` is `/`.
        return Ok(format!("volume:{}", &name[..1]));
    }
    let bytes = bare.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Ok(format!(
            "volume:{}:",
            char::from(bytes[0].to_ascii_uppercase())
        ));
    }
    Ok(format!("volume:{}", bare.to_lowercase()))
}

/// The most characters of what an add-on or a request gave that a reason in the log or a refusal
/// repeats.
const SHOWN: usize = 40;

/// `given` as a reason in the log or a refusal repeats it: quoted, and cut after [`SHOWN`]
/// characters, since an add-on's answer or a request may carry a lot of it.
pub(crate) fn quoted(given: &str) -> String {
    format!("{:?}", cut(given, SHOWN))
}

/// `text` cut after `max` characters, with an ellipsis when it is.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A label with language tags of 2 to 8 lowercase letters, each text trimmed and not longer
/// than `max` characters ([`MAX_LABEL`] for fields and links), empty ones dropped, and at least
/// one left.
pub(crate) fn clean_label(label: LabelInput, max: usize) -> std::result::Result<Label, String> {
    let clean = texts(label, max, "a label")?;
    if clean.is_empty() {
        return Err("a label is empty".into());
    }
    Ok(clean)
}

/// The texts of `given` by language, a single one taken as English: language tags of 2 to 8
/// lowercase letters, each text trimmed and not longer than `max` characters, empty ones dropped,
/// so that none may be left. `what` names what they are in a refusal.
fn texts(given: LabelInput, max: usize, what: &str) -> std::result::Result<Label, String> {
    let given = match given {
        LabelInput::PerLanguage(given) => given,
        LabelInput::English(text) => Label::from([("en".to_owned(), text)]),
    };
    let mut clean = Label::new();
    for (language, text) in given {
        let valid_tag =
            (2..=8).contains(&language.len()) && language.chars().all(|c| c.is_ascii_lowercase());
        if !valid_tag {
            return Err(format!("{} is not a language tag", quoted(&language)));
        }
        let text = text.trim();
        if text.chars().count() > max {
            return Err(format!("{what} is longer than {max} characters"));
        }
        if !text.is_empty() {
            clean.insert(language, text.to_owned());
        }
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{
        self, Answer, addon_at, fake_addon, live_details_answer as healthy,
        supplied_asset as supplied,
    };
    use axum::http::StatusCode;
    use serde_json::{Value, json};

    fn label(pairs: &[(&str, &str)]) -> Label {
        pairs
            .iter()
            .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
            .collect()
    }

    /// A field with a label and a value in English alone.
    fn text(label: Label, value: &str) -> DetailField {
        DetailField {
            label,
            value: Label::from([("en".to_owned(), value.to_owned())]),
            state: None,
            measure: None,
            as_of: None,
        }
    }

    /// Live details with a state, fields and links alone, without remote access.
    fn plain(state: DetailState, fields: Vec<DetailField>, links: Vec<DetailLink>) -> LiveDetails {
        LiveDetails {
            state,
            problems: vec![],
            problems_total: None,
            measures: vec![],
            times: vec![],
            fields,
            links,
            remote_access: None,
        }
    }

    /// The core asks an asset's source with the reference it knows the asset by, signed with
    /// the add-on's event secret, and gives its fields, state and links, a single label taken as
    /// English.
    #[sqlx::test]
    async fn the_source_gives_the_live_details_of_its_asset(db: PgPool) {
        let (url, asked) = fake_addon(|_| Answer::Json(healthy())).await;
        let watchtower = addon_at(&db, "watchtower", &url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let srv = supplied(&db, brightfield, "SRV-01", "watchtower", "host 10/42").await;

        let client = http_client().unwrap();
        let details = of_assets(&db, &client, &[srv], &Clock::system())
            .await
            .unwrap();
        assert_eq!(
            details,
            [AssetLiveDetails {
                asset_id: srv,
                addon: "watchtower".into(),
                addon_display_name: None,
                details: Some(plain(
                    DetailState::Warning,
                    vec![
                        text(
                            label(&[("en", "Disk /var"), ("it", "Disco /var")]),
                            "91% full"
                        ),
                        text(label(&[("en", "Uptime")]), "12 days"),
                    ],
                    vec![DetailLink {
                        label: label(&[("en", "Open in Watchtower")]),
                        url: "https://watchtower.example.com/hosts/1042".into(),
                    }],
                )),
            }]
        );

        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        let (reference, headers) = &asked[0];
        assert_eq!(
            reference, "host 10/42",
            "one path segment, decoded by the add-on"
        );
        let timestamp: u64 = headers[crate::addons::HEADER_TIMESTAMP]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            headers[crate::addons::HEADER_SIGNATURE].to_str().unwrap(),
            crate::addons::signature(
                &watchtower.event_secret,
                timestamp,
                b"GET /assets/host 10/42"
            )
        );
    }

    /// An add-on built on the Rust SDK serves the core's read: the SDK's router verifies the
    /// core's signature with the event secret, hands its handler the reference as the add-on
    /// gave it, and its live details and its 404 reach the agents as the core gives them.
    #[sqlx::test]
    async fn an_addon_built_on_the_sdk_serves_the_core_s_read(db: PgPool) {
        use hd_addon_sdk::live_details::{self as sdk, in_english};
        let watchtower = crate::addons::register(
            &db,
            "watchtower",
            "http://127.0.0.1:9",
            &[],
            &[crate::addons::CATALOG_WRITE.into()],
        )
        .await
        .unwrap();
        let app = hd_addon_sdk::server::live_details_router(
            hd_addon_sdk::Verifier::new(watchtower.event_secret),
            |reference: String| async move {
                Ok((reference == "host 10/42").then(|| sdk::LiveDetails {
                    state: sdk::DetailState::Problem,
                    fields: vec![sdk::Field::new(in_english("Disk /var"), "100% full")],
                    links: vec![sdk::Link::new(
                        in_english("Open"),
                        "https://watchtower.example.com/hosts/1042",
                    )],
                }))
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // Behind a path of its own, as an add-on may be.
        let url = format!("http://{}/watchtower", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, axum::Router::new().nest("/watchtower", app)).await
        });
        sqlx::query("UPDATE addons SET url = $1")
            .bind(&url)
            .execute(&db)
            .await
            .unwrap();
        let brightfield = testing::customer(&db, "Brightfield").await;
        let srv = supplied(&db, brightfield, "SRV-01", "watchtower", "host 10/42").await;
        let unknown = supplied(&db, brightfield, "SRV-02", "watchtower", "host-7").await;

        let client = http_client().unwrap();
        let details = of_assets(&db, &client, &[srv, unknown], &Clock::system())
            .await
            .unwrap();
        assert_eq!(
            details,
            [
                AssetLiveDetails {
                    asset_id: srv,
                    addon: "watchtower".into(),
                    addon_display_name: None,
                    details: Some(plain(
                        DetailState::Problem,
                        vec![text(label(&[("en", "Disk /var")]), "100% full")],
                        vec![DetailLink {
                            label: label(&[("en", "Open")]),
                            url: "https://watchtower.example.com/hosts/1042".into(),
                        }],
                    )),
                },
                AssetLiveDetails {
                    asset_id: unknown,
                    addon: "watchtower".into(),
                    addon_display_name: None,
                    details: None,
                },
            ],
            "the add-on answers 404 for host-7, which agents see as unavailable"
        );
    }

    /// The core waits 2 seconds for an add-on: an answer after 1.5 seconds is shown, one after
    /// 2.5 seconds is not, and the whole read takes no longer than the bound.
    #[sqlx::test]
    async fn the_core_waits_two_seconds_for_an_answer(db: PgPool) {
        let (url, _) = fake_addon(|reference| match reference {
            "in-time" => Answer::Late(Duration::from_millis(1500), healthy()),
            _ => Answer::Late(Duration::from_millis(2500), healthy()),
        })
        .await;
        addon_at(&db, "watchtower", &url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let in_time = supplied(&db, brightfield, "SRV-01", "watchtower", "in-time").await;
        let too_late = supplied(&db, brightfield, "SRV-02", "watchtower", "too-late").await;

        let started = std::time::Instant::now();
        let details = of_assets(
            &db,
            &http_client().unwrap(),
            &[in_time, too_late],
            &Clock::system(),
        )
        .await
        .unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "took {took:?}");
        let shown: Vec<(Uuid, bool)> = details
            .iter()
            .map(|d| (d.asset_id, d.details.is_some()))
            .collect();
        assert_eq!(shown, [(in_time, true), (too_late, false)]);
    }

    /// The core asks one add-on for at most 8 assets at a time, all within one 2-second deadline:
    /// with 24 assets answered in 0.7 seconds each, the first 16 are shown and the last 8, not
    /// answered by the deadline, are unavailable.
    #[sqlx::test]
    async fn an_addon_is_asked_a_few_assets_at_a_time_within_one_deadline(db: PgPool) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Counts the reads it is answering at once, and the most it answered at once.
        let in_flight = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let app = axum::Router::new().route(
            "/assets/{reference}",
            axum::routing::get({
                let (in_flight, most) = (in_flight.clone(), most.clone());
                move || async move {
                    let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    axum::Json(healthy())
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        addon_at(&db, "watchtower", &url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let mut assets = Vec::new();
        for n in 0..24 {
            let name = format!("SRV-{n:02}");
            assets.push(supplied(&db, brightfield, &name, "watchtower", &name).await);
        }

        let started = std::time::Instant::now();
        let details = of_assets(&db, &http_client().unwrap(), &assets, &Clock::system())
            .await
            .unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "took {took:?}");
        assert_eq!(details.len(), 24);
        assert_eq!(details.iter().filter(|d| d.details.is_some()).count(), 16);
        assert_eq!(most.load(Ordering::SeqCst), READS_PER_ADDON);
    }

    /// The core does not follow an add-on's redirect: the signature is for that add-on only.
    #[sqlx::test]
    async fn a_redirect_is_not_followed(db: PgPool) {
        let (elsewhere, elsewhere_asked) = fake_addon(|_| Answer::Json(healthy())).await;
        let (url, _) = fake_addon(move |reference| {
            Answer::Redirect(format!("{elsewhere}/assets/{reference}"))
        })
        .await;
        addon_at(&db, "watchtower", &url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let srv = supplied(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

        let details = of_assets(&db, &http_client().unwrap(), &[srv], &Clock::system())
            .await
            .unwrap();
        assert_eq!(details[0].details, None);
        assert!(elsewhere_asked.lock().unwrap().is_empty());
    }

    /// An add-on that answers late, with an error status (404 too), with something that is not
    /// live details or more than 64 KiB, or that nothing answers for, has its details
    /// unavailable, and a switched-off one is not even asked; the add-ons are asked all at once,
    /// so one slow add-on does not hold up the others, and the answer comes within the timeout.
    #[sqlx::test]
    async fn an_addon_that_does_not_answer_in_time_or_well_has_its_details_unavailable(db: PgPool) {
        let (url, asked) = fake_addon(|reference| match reference {
            "late" => Answer::Late(Duration::from_secs(5), healthy()),
            "late-too" => Answer::Late(Duration::from_secs(5), healthy()),
            "failing" => Answer::Status(StatusCode::INTERNAL_SERVER_ERROR),
            "garbage" => Answer::Garbage,
            "wrong-shape" => Answer::Json(json!({"state": "fine", "fields": []})),
            "unknown" => Answer::Status(StatusCode::NOT_FOUND),
            "too-large" => Answer::Json(json!({"state": "ok", "padding": "x".repeat(70_000)})),
            _ => Answer::Json(healthy()),
        })
        .await;
        addon_at(&db, "watchtower", &url).await;
        let (off_url, off_asked) = fake_addon(|_| Answer::Json(healthy())).await;
        addon_at(&db, "inventory", &off_url).await;
        crate::addons::set_enabled(&db, "inventory", false)
            .await
            .unwrap();
        let brightfield = testing::customer(&db, "Brightfield").await;
        let mut assets = Vec::new();
        for reference in [
            "late",
            "late-too",
            "failing",
            "garbage",
            "wrong-shape",
            "unknown",
            "fine",
        ] {
            assets.push(supplied(&db, brightfield, reference, "watchtower", reference).await);
        }
        let off = supplied(&db, brightfield, "PC-0042", "inventory", "pc-42").await;
        assets.push(off);
        // More than 64 KiB, though live details otherwise.
        let too_large = supplied(&db, brightfield, "too-large", "watchtower", "too-large").await;
        assets.push(too_large);
        // Nothing listens where this add-on is.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let down_url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        addon_at(&db, "printers", &down_url).await;
        let down = supplied(&db, brightfield, "PRN-01", "printers", "prn-1").await;
        assets.push(down);

        let client = http_client().unwrap();
        let started = std::time::Instant::now();
        let details = of_assets(&db, &client, &assets, &Clock::system())
            .await
            .unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(4), "took {took:?}");

        let got: Vec<(Uuid, &str, bool)> = details
            .iter()
            .map(|d| (d.asset_id, d.addon.as_str(), d.details.is_some()))
            .collect();
        let expected: Vec<(Uuid, &str, bool)> = vec![
            (assets[0], "watchtower", false),
            (assets[1], "watchtower", false),
            (assets[2], "watchtower", false),
            (assets[3], "watchtower", false),
            (assets[4], "watchtower", false),
            (assets[5], "watchtower", false),
            (assets[6], "watchtower", true),
            (off, "inventory", false),
            (too_large, "watchtower", false),
            (down, "printers", false),
        ];
        assert_eq!(got, expected);
        assert_eq!(asked.lock().unwrap().len(), 8);
        assert!(
            off_asked.lock().unwrap().is_empty(),
            "a switched-off add-on is not asked"
        );
    }

    /// The source of an asset and each add-on linked to it are asked, each with its own
    /// reference, the source first and the linked ones by name; an add-on that is neither is not
    /// asked, and a switched-off linked add-on is unavailable without being asked.
    #[sqlx::test]
    async fn the_source_and_each_linked_addon_are_asked_with_their_own_reference(db: PgPool) {
        let (source_url, source_asked) = fake_addon(|_| Answer::Json(healthy())).await;
        addon_at(&db, "watchtower", &source_url).await;
        let (linked_url, linked_asked) =
            fake_addon(|_| Answer::Json(json!({"state": "problem"}))).await;
        addon_at(&db, "inventory", &linked_url).await;
        let (off_url, off_asked) = fake_addon(|_| Answer::Json(healthy())).await;
        addon_at(&db, "alarms", &off_url).await;
        let (other_url, other_asked) = fake_addon(|_| Answer::Json(healthy())).await;
        addon_at(&db, "printers", &other_url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let srv = supplied(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
        testing::link_addon(&db, srv, "inventory", "inv-77").await;
        testing::link_addon(&db, srv, "alarms", "alarm-5").await;
        crate::addons::set_enabled(&db, "alarms", false)
            .await
            .unwrap();
        // The printers add-on supplies an asset of its own, but is neither the source of SRV-01
        // nor linked to it.
        supplied(&db, brightfield, "PRN-01", "printers", "prn-1").await;

        let details = of_assets(&db, &http_client().unwrap(), &[srv], &Clock::system())
            .await
            .unwrap();
        let got: Vec<(&str, Option<DetailState>)> = details
            .iter()
            .map(|d| (d.addon.as_str(), d.details.as_ref().map(|l| l.state)))
            .collect();
        assert_eq!(
            got,
            [
                ("watchtower", Some(DetailState::Warning)),
                ("alarms", None),
                ("inventory", Some(DetailState::Problem)),
            ]
        );
        let references = |asked: &testing::Asked| -> Vec<String> {
            asked
                .lock()
                .unwrap()
                .iter()
                .map(|(r, _)| r.clone())
                .collect()
        };
        assert_eq!(references(&source_asked), ["host-1042"]);
        assert_eq!(references(&linked_asked), ["inv-77"]);
        assert!(references(&off_asked).is_empty(), "switched off");
        assert!(
            references(&other_asked).is_empty(),
            "neither source nor linked"
        );
    }

    /// Only active assets of customers that are not offboarded are asked about, and only of
    /// their add-ons: a hand-made asset no add-on is linked to has none to ask.
    #[sqlx::test]
    async fn only_the_source_of_an_active_asset_is_asked(db: PgPool) {
        let (url, asked) = fake_addon(|_| Answer::Json(healthy())).await;
        addon_at(&db, "watchtower", &url).await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Freight Lines").await;
        let by_hand = testing::asset(&db, brightfield, "Laptop", "PC-0001").await;
        let retired = supplied(&db, brightfield, "SRV-02", "watchtower", "host-2").await;
        sqlx::query("UPDATE assets SET retired_at = now() WHERE id = $1")
            .bind(retired)
            .execute(&db)
            .await
            .unwrap();
        let gone = supplied(&db, harbor, "SRV-03", "watchtower", "host-3").await;
        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(harbor)
            .execute(&db)
            .await
            .unwrap();
        let active = supplied(&db, brightfield, "SRV-01", "watchtower", "host-1").await;

        let client = http_client().unwrap();
        let details = of_assets(
            &db,
            &client,
            &[by_hand, retired, gone, active],
            &Clock::system(),
        )
        .await
        .unwrap();
        assert_eq!(details.len(), 1);
        assert_eq!(details[0].asset_id, active);
        let asked: Vec<String> = asked
            .lock()
            .unwrap()
            .iter()
            .map(|(r, _)| r.clone())
            .collect();
        assert_eq!(asked, ["host-1"]);
    }

    /// An add-on that offers remote access on an asset says in its live details which views and
    /// whether the device can be reached now. The views come in the product's order, each once;
    /// one the core does not know is left out, so that a newer add-on keeps its details, and an
    /// add-on that names none, or says nothing of remote access, offers none.
    #[test]
    fn live_details_say_which_views_of_remote_access_the_addon_offers() {
        use crate::remote_access::View;
        let offered = |remote_access: Value| {
            parse(
                json!({"state": "ok", "remote_access": remote_access})
                    .to_string()
                    .as_bytes(),
            )
            .map(|d| d.remote_access)
        };
        assert_eq!(
            offered(json!({"views": ["files", "desktop", "printer", "desktop"], "online": false})),
            Ok(Some(RemoteAccess {
                views: vec![View::Desktop, View::Files],
                online: false
            }))
        );
        assert_eq!(
            offered(json!({"views": ["terminal"], "online": true})),
            Ok(Some(RemoteAccess {
                views: vec![View::Terminal],
                online: true
            }))
        );
        assert_eq!(offered(json!({"views": [], "online": true})), Ok(None));
        assert_eq!(offered(Value::Null), Ok(None));
        assert_eq!(
            parse(br#"{"state": "ok"}"#).map(|d| d.remote_access),
            Ok(None)
        );
        for (why, remote_access) in [
            ("no views", json!({"online": true})),
            (
                "views that are no list",
                json!({"views": "desktop", "online": true}),
            ),
            ("no online", json!({"views": ["desktop"]})),
            (
                "online that is no boolean",
                json!({"views": ["desktop"], "online": "yes"}),
            ),
        ] {
            assert!(offered(remote_access).is_err(), "{why}");
        }
    }

    /// What an add-on answers is checked as a whole: a state of the list, at most 40 fields and
    /// 10 links, labels with language tags, values and links within their length, and links to
    /// http or https only, since agents open them.
    #[test]
    fn an_answer_is_live_details_only_when_it_keeps_the_contract() {
        let parsed = |v: Value| parse(v.to_string().as_bytes());
        let minimal = parsed(json!({"state": "ok"})).unwrap();
        assert_eq!(minimal, plain(DetailState::Ok, vec![], vec![]));
        let trimmed = parsed(json!({"state": "problem", "fields": [
            {"label": {"en": " Disk ", "it": " "}, "value": " full "}]}))
        .unwrap();
        assert_eq!(trimmed.fields[0].label, label(&[("en", "Disk")]));
        assert_eq!(trimmed.fields[0].value, label(&[("en", "full")]));

        let field = json!({"label": "Disk", "value": "full"});
        let link = json!({"label": "Open", "url": "https://watchtower.example.com/h/1"});
        for (why, answer) in [
            ("no state", json!({"fields": []})),
            ("unknown state", json!({"state": "critical"})),
            (
                "too many fields",
                json!({"state": "ok", "fields": vec![field.clone(); 41]}),
            ),
            (
                "too many links",
                json!({"state": "ok", "links": vec![link.clone(); 11]}),
            ),
            (
                "a number as value",
                json!({"state": "ok", "fields": [{"label": "Disk", "value": 91}]}),
            ),
            (
                "an empty label",
                json!({"state": "ok", "fields": [{"label": " ", "value": "x"}]}),
            ),
            (
                "a bad language tag",
                json!({"state": "ok", "fields": [{"label": {"EN": "Disk"}, "value": "x"}]}),
            ),
            (
                "a long label",
                json!({"state": "ok", "fields": [{"label": "x".repeat(101), "value": "x"}]}),
            ),
            (
                "a long value",
                json!({"state": "ok", "fields": [{"label": "Disk", "value": "x".repeat(501)}]}),
            ),
            (
                "a script link",
                json!({"state": "ok", "links": [{"label": "Open", "url": "javascript:alert(1)"}]}),
            ),
            (
                "not a URL",
                json!({"state": "ok", "links": [{"label": "Open", "url": "/hosts/1"}]}),
            ),
            (
                "a long link",
                json!({"state": "ok", "links": [{"label": "Open",
                "url": format!("https://watchtower.example.com/{}", "x".repeat(2000))}]}),
            ),
        ] {
            assert!(parsed(answer).is_err(), "{why}");
        }
        assert_eq!(
            parsed(json!({"state": "ok", "fields": vec![field; 40], "links": vec![link; 10]}))
                .map(|d| (d.fields.len(), d.links.len())),
            Ok((40, 10))
        );
    }
}
