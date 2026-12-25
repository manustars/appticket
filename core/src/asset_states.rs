//! The asset state of the assets in the asset list (ADR 0015; docs/domain-rules.md, "Add-ons"):
//! each switched-on add-on that is the source of an asset about to be shown, or is linked to it,
//! is asked `GET <url>/assets` for the state of every asset it supplies or is linked to, in one
//! read signed as live details are, within [`TIMEOUT`]. What it answers, or that it did not, is
//! kept in this core's memory for [`KEPT`], shared by every agent, with at most one read of an
//! add-on under way; it is never stored in the database. The list never falls back to asking for
//! the live details of its assets one at a time. The ticket list reads the same way whether one of
//! a ticket's assets has a problem ([`tickets_with_a_problem`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::addons::{ToAsk, read_answer, send_signed};
use crate::catalog::Asset;
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::live_details::{
    DetailState, Label, LabelInput, RemoteAccess, RemoteAccessInput, addons_to_ask, clean_label,
};

/// How long the core waits for an add-on's bulk read: the whole exchange, from connecting to the
/// last byte of the answer.
pub const TIMEOUT: Duration = Duration::from_secs(5);
/// How long an add-on's answer, or its lack of one, is kept before it is asked again.
pub const KEPT: Duration = Duration::from_secs(30);
/// The most an answer may weigh.
pub const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
/// The most assets an answer may give.
pub const MAX_ASSETS: usize = 10_000;
/// The longest summary, in characters, in each language.
pub const MAX_SUMMARY: usize = 200;

/// The state of an asset: the worst its add-ons give it, or one add-on's entry for it. Declared
/// from the best to the worst, so that the worst of several is their greatest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetState {
    Ok,
    /// The add-on did not answer its bulk read in time, or left the asset out of its answer.
    NoAnswer,
    Warning,
    Problem,
}

impl From<DetailState> for AssetState {
    fn from(state: DetailState) -> AssetState {
        match state {
            DetailState::Ok => AssetState::Ok,
            DetailState::Warning => AssetState::Warning,
            DetailState::Problem => AssetState::Problem,
        }
    }
}

/// What one add-on says of an asset now in its bulk read.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct AddonAssetState {
    /// The add-on, the asset's source or linked to it.
    pub addon: String,
    /// The display name the add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// `ok`, `warning` or `problem` as the add-on says, or `no_answer`.
    pub state: AssetState,
    /// Why, in each language the add-on wrote it in; agents read theirs, else English. Left out
    /// when the add-on gives none, and with `no_answer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<Label>,
    /// The remote access the add-on offers on the asset, as in its live details; left out when it
    /// offers none, and with `no_answer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_access: Option<RemoteAccess>,
}

/// An asset of the asset list, with what its add-ons say of it now.
#[derive(Debug, Serialize, ToSchema)]
pub struct AssetWithState {
    #[serde(flatten)]
    pub asset: Asset,
    /// The entry of each add-on that answered the bulk read or did not answer it in time: its
    /// source first, then the add-ons linked to it, by name. An add-on that does not offer the
    /// read, answers it with anything but asset states or is switched off gives none; nor does
    /// any for a retired asset or one of an offboarded customer, which are not asked about.
    pub state_by_addon: Vec<AddonAssetState>,
    /// The worst of the entries, `problem` before `warning`, `no_answer` and `ok`; `null` without
    /// entries, as for an asset that no add-on supplies or is linked to.
    pub state: Option<AssetState>,
}

/// The number of assets with a problem.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProblemCount {
    /// The active assets within the agent's customer access whose asset state is `problem`.
    pub problems: usize,
}

/// The bulk read of asset states an add-on answers (sdk/README.md).
#[derive(Deserialize, ToSchema)]
pub struct AssetStatesAnswer {
    /// Every asset the add-on supplies or is linked to, each once; at most 10,000.
    assets: Vec<AssetStateAnswer>,
}

/// The state of one asset in an add-on's bulk read.
#[derive(Deserialize, ToSchema)]
pub struct AssetStateAnswer {
    /// The add-on's reference for the asset, as it supplied it or was linked by it.
    reference: String,
    /// How the asset is doing in the add-on's system, as in its live details.
    state: DetailState,
    /// Why, in a line, in each language of the agents' UI (at most 200 characters each), or a
    /// single string taken as English. Optional.
    #[serde(default)]
    #[schema(value_type = Option<BTreeMap<String, String>>)]
    summary: Option<LabelInput>,
    /// The views of remote access the add-on offers on the asset, as in its live details.
    /// Optional.
    #[serde(default)]
    #[schema(value_type = Option<RemoteAccess>)]
    remote_access: Option<RemoteAccessInput>,
}

/// What an add-on said of one of its assets.
#[derive(Debug, PartialEq)]
struct Said {
    state: DetailState,
    summary: Option<Label>,
    remote_access: Option<RemoteAccess>,
}

/// The outcome of one bulk read of an add-on.
#[derive(Debug)]
enum Read {
    /// What it said of each asset, by its reference.
    Answered(HashMap<String, Said>),
    /// It did not answer in time, or could not be reached: its assets have no answer from it.
    NoAnswer,
    /// It answered anything but a 200 with asset states: it does not offer the read now, and its
    /// assets have no entry from it.
    NotOffered,
}

/// An add-on's last read, and when it ended by the core's clock.
struct Kept {
    at: OffsetDateTime,
    read: Arc<Read>,
}

/// One add-on's place in the [`Cache`]: its last read, if any, locked while it is read again.
type Slot = Arc<tokio::sync::Mutex<Option<Kept>>>;

/// The bulk reads of every add-on, kept in this core's memory for [`KEPT`] and shared by every
/// agent. Each add-on has a slot of its own, held while it is read, so that agents asking
/// meanwhile wait for that read and share it rather than make another; a request that goes away
/// while it reads releases the slot to the next one. Each add-on's last read also stays, however
/// old, for what only orders the reads of live details, without waiting for a slot.
#[derive(Clone, Default)]
pub struct Cache {
    addons: Arc<Mutex<HashMap<String, Slot>>>,
    last: Arc<Mutex<HashMap<String, Arc<Read>>>>,
}

impl Cache {
    /// The add-on's last read, when it ended less than [`KEPT`] ago by `clock`; otherwise a new
    /// one, kept in its place. A read that `clock` says ended in the future, as after the system's
    /// clock was set back, is as old as one that ended long ago: kept on, it would be served for
    /// as long as the clock went back.
    async fn read(&self, client: &reqwest::Client, clock: &Clock, addon: &ToAsk) -> Arc<Read> {
        let slot = self
            .addons
            .lock()
            // Nothing is left half-done under this lock: a panic elsewhere spoils nothing here.
            .unwrap_or_else(PoisonError::into_inner)
            .entry(addon.addon.clone())
            .or_default()
            .clone();
        let mut kept = slot.lock().await;
        if let Some(kept) = kept.as_ref()
            && let age = clock.now() - kept.at
            && !age.is_negative()
            && age < KEPT
        {
            return kept.read.clone();
        }
        let read = Arc::new(read(client, addon).await);
        *kept = Some(Kept {
            at: clock.now(),
            read: read.clone(),
        });
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(addon.addon.clone(), read.clone());
        read
    }

    /// The asset state of each of `to_ask`'s assets, as the list would give it, by the last bulk
    /// read of each add-on this core holds, however old: no add-on is asked, nor is a read under
    /// way waited for. An add-on not read yet gives no entry, and an asset without entries is left
    /// out.
    pub fn last_states(&self, to_ask: &[ToAsk]) -> HashMap<Uuid, AssetState> {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        entries(to_ask, |addon| last.get(addon).cloned())
            .into_iter()
            .filter_map(|(asset, entries)| Some((asset, worst(&entries)?)))
            .collect()
    }
}

/// What the add-ons say now of each of `assets`, by asset: the entry of each add-on to ask for
/// it, as [`crate::live_details::addons_to_ask`] says, from that add-on's bulk read. The add-ons
/// are read all at once, each at most once, and only those of `assets`. An asset without entries
/// is left out.
async fn entries_of(
    db: &PgPool,
    client: &reqwest::Client,
    clock: &Clock,
    cache: &Cache,
    assets: &[Uuid],
) -> Result<HashMap<Uuid, Vec<AddonAssetState>>> {
    // Read first: no connection is held while the add-ons are asked.
    let to_ask: Vec<ToAsk> = addons_to_ask(db, assets).await?;
    let mut addons: BTreeMap<&str, &ToAsk> = BTreeMap::new();
    // A switched-off add-on is not asked, and gives no entry.
    for one in to_ask.iter().filter(|one| one.enabled) {
        addons.entry(&one.addon).or_insert(one);
    }
    let reads: HashMap<&str, Arc<Read>> = futures_util::future::join_all(
        addons
            .into_iter()
            .map(|(name, addon)| async move { (name, cache.read(client, clock, addon).await) }),
    )
    .await
    .into_iter()
    .collect();
    Ok(entries(&to_ask, |addon| reads.get(addon).cloned()))
}

/// The entries of `to_ask`'s assets, by asset, from each add-on's bulk read as `read_of` gives it.
/// A switched-off add-on gives none, nor does one without a read. An asset without entries is
/// left out.
fn entries(
    to_ask: &[ToAsk],
    read_of: impl Fn(&str) -> Option<Arc<Read>>,
) -> HashMap<Uuid, Vec<AddonAssetState>> {
    let mut entries: HashMap<Uuid, Vec<AddonAssetState>> = HashMap::new();
    for one in to_ask.iter().filter(|one| one.enabled) {
        let read = read_of(&one.addon);
        let entry = match read.as_deref() {
            Some(Read::Answered(said)) => match said.get(&one.reference) {
                Some(said) => AddonAssetState {
                    addon: one.addon.clone(),
                    addon_display_name: one.display_name.clone(),
                    state: said.state.into(),
                    summary: said.summary.clone(),
                    remote_access: said.remote_access.clone(),
                },
                None => no_answer(one),
            },
            Some(Read::NoAnswer) => no_answer(one),
            Some(Read::NotOffered) | None => continue,
        };
        entries.entry(one.asset_id).or_default().push(entry);
    }
    entries
}

fn no_answer(one: &ToAsk) -> AddonAssetState {
    AddonAssetState {
        addon: one.addon.clone(),
        addon_display_name: one.display_name.clone(),
        state: AssetState::NoAnswer,
        summary: None,
        remote_access: None,
    }
}

/// `assets` with what their add-ons say of them now, in their order.
pub async fn with_states(
    db: &PgPool,
    client: &reqwest::Client,
    clock: &Clock,
    cache: &Cache,
    assets: Vec<Asset>,
) -> Result<Vec<AssetWithState>> {
    let ids: Vec<Uuid> = assets.iter().map(|asset| asset.id).collect();
    let mut entries = entries_of(db, client, clock, cache, &ids).await?;
    Ok(assets
        .into_iter()
        .map(|asset| {
            let state_by_addon = entries.remove(&asset.id).unwrap_or_default();
            AssetWithState {
                state: worst(&state_by_addon),
                state_by_addon,
                asset,
            }
        })
        .collect())
}

/// The asset state of an asset with these entries.
fn worst(entries: &[AddonAssetState]) -> Option<AssetState> {
    entries.iter().map(|entry| entry.state).max()
}

/// The number of active assets within `access` whose asset state is a problem.
pub async fn problems_within(
    db: &PgPool,
    client: &reqwest::Client,
    clock: &Clock,
    cache: &Cache,
    access: &CustomerAccess,
) -> Result<usize> {
    let assets = crate::catalog::active_asset_ids_within(db, access).await?;
    let entries = entries_of(db, client, clock, cache, &assets).await?;
    Ok(entries
        .values()
        .filter(|entries| worst(entries) == Some(AssetState::Problem))
        .count())
}

/// Those of `tickets` that link an asset whose asset state is a problem, as the list of assets
/// gives it now: the add-ons of their assets are read as for that list, from the same [`Cache`]
/// and within the same [`TIMEOUT`]. An add-on that does not answer says nothing of its assets, so
/// no ticket is here for it.
///
/// Only the assets of customers within `access` are asked about. That is a second guard, which
/// changes no answer today: the ticket list gives its page already narrowed to the agent's
/// customer access, and a ticket links only assets of its own customer. It is here so that a
/// caller with tickets from elsewhere cannot have an add-on asked, or a state told, outside the
/// access.
pub async fn tickets_with_a_problem(
    db: &PgPool,
    client: &reqwest::Client,
    clock: &Clock,
    cache: &Cache,
    tickets: &[Uuid],
    access: &CustomerAccess,
) -> Result<HashSet<Uuid>> {
    let linked = crate::catalog::assets_of_tickets(db, tickets, access).await?;
    if linked.is_empty() {
        return Ok(HashSet::new());
    }
    let mut assets: Vec<Uuid> = linked.iter().map(|(_, asset)| *asset).collect();
    assets.sort_unstable();
    assets.dedup();
    let entries = entries_of(db, client, clock, cache, &assets).await?;
    let has_a_problem =
        |asset: &Uuid| entries.get(asset).and_then(|e| worst(e)) == Some(AssetState::Problem);
    Ok(linked
        .into_iter()
        .filter(|(_, asset)| has_a_problem(asset))
        .map(|(ticket, _)| ticket)
        .collect())
}

/// One bulk read of `addon`, ended within [`TIMEOUT`], with the reason in the log when it gives
/// no asset states.
async fn read(client: &reqwest::Client, addon: &ToAsk) -> Read {
    let failure = match tokio::time::timeout(TIMEOUT, ask(client, addon)).await {
        Ok(Ok(said)) => return Read::Answered(said),
        Ok(Err(failure)) => failure,
        Err(_) => Failure::NoAnswer(anyhow::anyhow!(
            "no answer within {} seconds",
            TIMEOUT.as_secs()
        )),
    };
    match failure {
        Failure::NoAnswer(why) => {
            tracing::warn!(addon = %addon.addon, why = format!("{why:#}"),
                "no answer to the bulk read of asset states: its assets show no answer in the \
                 asset list, and the ticket list says nothing of them, until it answers GET \
                 /assets within the time sdk/README.md gives");
            Read::NoAnswer
        }
        Failure::NotOffered(status) if status == reqwest::StatusCode::NOT_FOUND => {
            // Not offering the read is no fault: told once a read, every 30 seconds at most.
            tracing::info!(addon = %addon.addon,
                "the add-on does not offer the bulk read of asset states (it answered 404): its \
                 assets have no state from it in the asset list or the ticket list; sdk/README.md \
                 says how to offer it");
            Read::NotOffered
        }
        Failure::NotOffered(status) => {
            tracing::warn!(addon = %addon.addon, why = format!("the add-on answered {status}"),
                "no asset states from the bulk read: its assets have no state from it in the \
                 asset list or the ticket list until GET /assets answers 200 as sdk/README.md \
                 says");
            Read::NotOffered
        }
        Failure::BreaksTheContract(why) => {
            tracing::warn!(addon = %addon.addon, why,
                "the bulk read of asset states breaks the contract: its assets have no state from \
                 it in the asset list or the ticket list until its answer to GET /assets keeps to \
                 sdk/README.md");
            Read::NotOffered
        }
    }
}

/// Why a bulk read gave no asset states.
enum Failure {
    /// The add-on could not be reached, or its answer did not arrive whole.
    NoAnswer(anyhow::Error),
    /// It answered another status.
    NotOffered(reqwest::StatusCode),
    /// It answered 200 with something that is not asset states; says what.
    BreaksTheContract(String),
}

/// Asks `addon` for its asset states.
async fn ask(
    client: &reqwest::Client,
    addon: &ToAsk,
) -> std::result::Result<HashMap<String, Said>, Failure> {
    let response = send_signed(
        client,
        &addon.url,
        &addon.event_secret,
        reqwest::Method::GET,
        &["assets"],
        None,
    )
    .await
    .map_err(Failure::NoAnswer)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Failure::NotOffered(response.status()));
    }
    let body = read_answer(response, MAX_ANSWER_BYTES)
        .await
        .map_err(|why| {
            // A broken connection is no answer; anything else is an answer too large.
            if why.downcast_ref::<reqwest::Error>().is_some() {
                Failure::NoAnswer(why)
            } else {
                Failure::BreaksTheContract(format!("{why:#}"))
            }
        })?;
    parse(&body).map_err(Failure::BreaksTheContract)
}

/// Asset states out of an add-on's answer, by reference, or why it is not asset states: it breaks
/// the contract (sdk/README.md) as a whole, never in part.
fn parse(body: &[u8]) -> std::result::Result<HashMap<String, Said>, String> {
    let answer: AssetStatesAnswer =
        serde_json::from_slice(body).map_err(|e| format!("the answer is not asset states: {e}"))?;
    if answer.assets.len() > MAX_ASSETS {
        return Err(format!("more than {MAX_ASSETS} assets"));
    }
    let mut said = HashMap::with_capacity(answer.assets.len());
    for asset in answer.assets {
        let summary = asset
            .summary
            .map(|summary| clean_label(summary, MAX_SUMMARY))
            .transpose()?;
        let state = Said {
            state: asset.state,
            summary,
            remote_access: asset.remote_access.and_then(RemoteAccessInput::offered),
        };
        if said.insert(asset.reference, state).is_some() {
            return Err("an asset is given more than once".into());
        }
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_access::View;
    use serde_json::{Value, json};

    fn parsed(answer: Value) -> std::result::Result<HashMap<String, Said>, String> {
        parse(answer.to_string().as_bytes())
    }

    /// What an add-on answers is checked as a whole: each asset once with a reference and a state
    /// of the list, at most 10,000 of them, and summaries that are labels of at most 200
    /// characters, with language tags; views of remote access the core does not know are left
    /// out, as in live details.
    #[test]
    fn an_answer_is_asset_states_only_when_it_keeps_the_contract() {
        let one = |asset: Value| parsed(json!({ "assets": [asset] }));
        assert_eq!(
            one(json!({"reference": "h-1", "state": "warning",
                       "summary": {"en": " offline for 2 days ", "it": "offline da 2 giorni"},
                       "remote_access": {"views": ["files", "printer"], "online": false}})),
            Ok(HashMap::from([(
                "h-1".to_owned(),
                Said {
                    state: DetailState::Warning,
                    summary: Some(Label::from([
                        ("en".to_owned(), "offline for 2 days".to_owned()),
                        ("it".to_owned(), "offline da 2 giorni".to_owned()),
                    ])),
                    remote_access: Some(RemoteAccess {
                        views: vec![View::Files],
                        online: false,
                    }),
                }
            )]))
        );
        assert_eq!(
            one(json!({"reference": "h-1", "state": "ok", "summary": "x".repeat(200)}))
                .map(|said| said["h-1"].summary.clone()),
            Ok(Some(Label::from([("en".to_owned(), "x".repeat(200))])))
        );
        assert_eq!(parsed(json!({"assets": []})), Ok(HashMap::new()));
        let many = |n: usize| {
            let assets: Vec<Value> = (0..n)
                .map(|i| json!({"reference": format!("h-{i}"), "state": "ok"}))
                .collect();
            parsed(json!({ "assets": assets })).map(|said| said.len())
        };
        assert_eq!(many(10_000), Ok(10_000));

        assert!(many(10_001).is_err(), "more than 10,000 assets");
        for (why, answer) in [
            ("no assets", json!({})),
            ("a list alone", json!([{"reference": "h-1", "state": "ok"}])),
            ("no state", json!({"assets": [{"reference": "h-1"}]})),
            (
                "an unknown state",
                json!({"assets": [{"reference": "h-1", "state": "critical"}]}),
            ),
            ("no reference", json!({"assets": [{"state": "ok"}]})),
            (
                "an asset twice",
                json!({"assets": [{"reference": "h-1", "state": "ok"},
                                  {"reference": "h-1", "state": "problem"}]}),
            ),
            (
                "a long summary",
                json!({"assets": [{"reference": "h-1", "state": "ok",
                                   "summary": "x".repeat(201)}]}),
            ),
            (
                "an empty summary",
                json!({"assets": [{"reference": "h-1", "state": "ok", "summary": " "}]}),
            ),
            (
                "a bad language tag",
                json!({"assets": [{"reference": "h-1", "state": "ok",
                                   "summary": {"EN": "online"}}]}),
            ),
            (
                "remote access without online",
                json!({"assets": [{"reference": "h-1", "state": "ok",
                                   "remote_access": {"views": ["desktop"]}}]}),
            ),
        ] {
            assert!(parsed(answer).is_err(), "{why}");
        }
    }

    /// The worst entry is the asset state: problem before warning, no answer and ok; none
    /// without entries.
    #[test]
    fn the_worst_entry_is_the_asset_state() {
        let entries = |states: &[AssetState]| -> Vec<AddonAssetState> {
            states
                .iter()
                .map(|state| AddonAssetState {
                    addon: "watchtower".into(),
                    addon_display_name: None,
                    state: *state,
                    summary: None,
                    remote_access: None,
                })
                .collect()
        };
        use AssetState::{NoAnswer, Ok as Fine, Problem, Warning};
        for (states, expected) in [
            (&[Fine, Problem, Warning][..], Some(Problem)),
            (&[NoAnswer, Warning, Fine], Some(Warning)),
            (&[Fine, NoAnswer], Some(NoAnswer)),
            (&[Fine, Fine], Some(Fine)),
            (&[], None),
        ] {
            assert_eq!(worst(&entries(states)), expected, "{states:?}");
        }
    }
}
