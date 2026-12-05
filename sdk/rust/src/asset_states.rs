//! The bulk read of asset states (ADR 0015): so that agents see the assets of all their customers
//! in one list, grouped by asset state, the core may ask an add-on, in one read, the state of every
//! asset it supplies or is linked to, `GET <url>/assets`, and waits 5 seconds for it. The add-on
//! answers an [`Entry`] for each, from what it already knows, as for live details. The read is
//! optional: an add-on that does not offer it answers 404, and its assets have no state from it in
//! the list. `server::asset_states_router` (feature `axum`) serves it.
//!
//! The core takes the answer only as a whole: at most [`MAX_ASSETS`] entries, each asset once, and
//! [`MAX_ANSWER_BYTES`], each summary a label as those of live details are, of at most
//! [`MAX_SUMMARY`] characters in each language. Anything else gives none of the add-on's assets a
//! state, so the router does not send it: it answers 500 and logs why.

use serde::Serialize;

use crate::live_details::{DetailState, Label};
use crate::remote_access::RemoteAccess;

/// How long the core waits for the answer, from connecting to its last byte.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// The most assets an answer may give.
pub const MAX_ASSETS: usize = 10_000;
/// The most an answer may weigh, in bytes.
pub const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
/// The longest summary, in characters, in each language, once trimmed.
pub const MAX_SUMMARY: usize = 200;

/// The add-on's entry for one of its assets in the bulk read: what it says of the asset now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The add-on's reference for the asset: the one it supplied the asset with, or was linked
    /// by.
    pub reference: String,
    /// How the asset is doing, as in its live details.
    pub state: DetailState,
    /// Why, in a line, written as a label of live details is, in each language of the agents' UI;
    /// agents read it as the add-on wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<Label>,
    /// The remote access the add-on offers on the asset, as in its live details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_access: Option<RemoteAccess>,
}

/// The answer's JSON, `{"assets": [...]}`, or why the core would refuse it as a whole.
///
/// Live details are sent unchecked, as they were before this read came, so that existing add-ons
/// behave the same; this read is new, and one entry out of the contract costs every asset of the
/// add-on its state in the list, so it is checked here, where the add-on's own log says why.
#[cfg(feature = "axum")]
pub(crate) fn answer(assets: Vec<Entry>) -> Result<Vec<u8>, String> {
    #[derive(Serialize)]
    struct Answer {
        assets: Vec<Entry>,
    }

    if assets.len() > MAX_ASSETS {
        return Err(format!("{} assets, more than {MAX_ASSETS}", assets.len()));
    }
    let mut given = std::collections::HashSet::with_capacity(assets.len());
    for entry in &assets {
        if !given.insert(entry.reference.as_str()) {
            return Err(format!("{:?} is given more than once", entry.reference));
        }
        if let Some(summary) = &entry.summary {
            check_summary(summary)
                .map_err(|why| format!("the summary of {:?}: {why}", entry.reference))?;
        }
    }
    let body = serde_json::to_vec(&Answer { assets })
        .map_err(|error| format!("the answer is not JSON: {error}"))?;
    if body.len() > MAX_ANSWER_BYTES {
        return Err(format!(
            "{} bytes, more than {MAX_ANSWER_BYTES}",
            body.len()
        ));
    }
    Ok(body)
}

/// Whether `summary` keeps the rules the core gives a label of live details, with texts of at
/// most [`MAX_SUMMARY`] characters: language tags of 2 to 8 lowercase letters, each text trimmed,
/// and at least one not empty. The core trims the texts and drops the empty ones itself.
#[cfg(feature = "axum")]
fn check_summary(summary: &Label) -> Result<(), String> {
    let mut any_text = false;
    for (language, text) in summary {
        let tag =
            (2..=8).contains(&language.len()) && language.chars().all(|c| c.is_ascii_lowercase());
        if !tag {
            return Err(format!("{language:?} is not a language tag"));
        }
        let text = text.trim();
        if text.chars().count() > MAX_SUMMARY {
            return Err(format!(
                "the text in {language:?} is longer than {MAX_SUMMARY} characters"
            ));
        }
        any_text |= !text.is_empty();
    }
    if !any_text {
        return Err("it has no text".into());
    }
    Ok(())
}
