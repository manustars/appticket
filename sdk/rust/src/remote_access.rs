//! Remote access (ADR 0014): an add-on that offers it opens one view of an asset, its desktop,
//! terminal or files, for an agent, through a link that ends after a while and is made at each
//! opening. The add-on says in the asset's live details which views it offers and whether the
//! device can be reached now ([`Offering`]), answers the core's signed request for a link,
//! `POST <url>/assets/{reference}/remote-access`, with the link ([`RemoteLink`]) or a refusal
//! ([`Refusal`]), and may say when a remote session ended with
//! [`Client::end_remote_session`](crate::Client::end_remote_session). The help desk decides who
//! may open it and records every remote session; `server::remote_access_router` (feature
//! `axum`) serves both of the core's requests.
//!
//! An add-on offers remote access only when its configuration turns it on, since its account in
//! its system then needs the rights to control devices remotely. One that does not offer it
//! keeps answering [`LiveDetails`] alone.
//!
//! Whoever holds a link reaches the device until it ends: an add-on keeps it out of its logs, and
//! out of the errors its handler returns, which the SDK logs. [`RemoteLink`]'s `Debug` leaves the
//! URL out.

use std::fmt;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::live_details::LiveDetails;

/// How long the core waits for a link, from connecting to the answer's last byte: making one
/// asks the add-on's own system.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What of a device remote access opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Desktop,
    Terminal,
    Files,
}

/// The remote access an add-on offers on an asset now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAccess {
    /// The views it opens on the asset; an empty list offers none.
    pub views: Vec<View>,
    /// Whether the device can be reached now: agents see the views of a device that is offline,
    /// but cannot open them.
    pub online: bool,
}

/// The live details of an asset with the remote access the add-on offers on it, which an add-on
/// that offers remote access answers the core's reads with. Without remote access it is the same
/// JSON as the [`LiveDetails`] alone, as for an asset the add-on reaches but offers nothing on,
/// such as a device without the agent that remote access needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offering {
    #[serde(flatten)]
    pub details: LiveDetails,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_access: Option<RemoteAccess>,
}

/// The core's request for a link to one view of an asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkRequest {
    pub view: View,
    /// The agent the link is for: label the session with it in the add-on's system, so that its
    /// log shows who it was for.
    pub agent_name: String,
}

/// A link that opens one view of one device without signing in, as the add-on answers the core.
/// The core checks it and refuses, as the add-on's failure, a URL that is not `http` or `https` or
/// is longer than 2000 characters (as written and once percent-encoded), an end not later than
/// now or more than 485 minutes from now (the longest session, 480 minutes, and five for the
/// clocks to differ), and an identifier that is empty, longer than 255 characters or given to
/// another session before. A link refused so keeps its identifier in the help desk's record,
/// unless given before, so that what the add-on made in its system is matched to the attempt.
///
/// Its `Debug` leaves the URL out.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLink {
    /// Where the agent's browser goes, in a window of its own.
    pub url: String,
    /// When the link ends, and with it the session.
    #[serde(with = "time::serde::rfc3339")]
    pub ends_at: OffsetDateTime,
    /// The add-on's identifier for the session, such as the share's id in its system, given to no
    /// other session: the help desk's record keeps it, and the add-on names the session by it when
    /// it says that the session ended.
    pub id: String,
}

impl RemoteLink {
    pub fn new(url: impl Into<String>, ends_at: OffsetDateTime, id: impl Into<String>) -> Self {
        RemoteLink {
            url: url.into(),
            ends_at,
            id: id.into(),
        }
    }
}

impl fmt::Debug for RemoteLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteLink")
            .field("url", &"<left out>")
            .field("ends_at", &self.ends_at)
            .field("id", &self.id)
            .finish()
    }
}

/// Why the add-on gives no link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// The device cannot be reached now.
    Offline,
    /// The add-on's account in its system lacks the rights to open it.
    NoRights,
    /// The add-on no longer offers that view on the asset, or does not know the asset.
    NotOffered,
}

/// What the add-on answers the core's request for a link: the link (200), or why it gives none
/// (409).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAnswer {
    Link(RemoteLink),
    Refused(Refusal),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_details::{DetailState, Field, in_english};
    use serde_json::json;
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;

    fn at_ten() -> OffsetDateTime {
        OffsetDateTime::parse("2026-12-04T10:00:00Z", &Rfc3339).unwrap()
    }

    /// What an add-on offers on an asset is said in its live details as `remote_access`, with the
    /// views by name; the live details of an asset it offers nothing on are those it answered
    /// before remote access came.
    #[test]
    fn remote_access_is_offered_in_the_live_details() {
        let details = LiveDetails {
            state: DetailState::Ok,
            fields: vec![Field::new(in_english("Uptime"), "12 days")],
            links: vec![],
        };
        let offering = Offering {
            details: details.clone(),
            remote_access: Some(RemoteAccess {
                views: vec![View::Desktop, View::Terminal, View::Files],
                online: true,
            }),
        };
        let expected = json!({
            "state": "ok",
            "fields": [{"label": {"en": "Uptime"}, "value": "12 days"}],
            "links": [],
            "remote_access": {"views": ["desktop", "terminal", "files"], "online": true}
        });
        assert_eq!(serde_json::to_value(&offering).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<Offering>(expected).unwrap(),
            offering
        );
        assert_eq!(
            serde_json::to_string(&Offering {
                details: details.clone(),
                remote_access: None
            })
            .unwrap(),
            serde_json::to_string(&details).unwrap(),
            "no remote_access at all, not null"
        );
    }

    /// The core's request names the view and the agent; the link answers with the URL, its end
    /// (RFC 3339) and the add-on's identifier, and a refusal with its reason.
    #[test]
    fn the_request_and_the_answer_have_the_core_json() {
        assert_eq!(
            serde_json::from_value::<LinkRequest>(
                json!({"view": "files", "agent_name": "Marco Bellini"})
            )
            .unwrap(),
            LinkRequest {
                view: View::Files,
                agent_name: "Marco Bellini".into()
            }
        );
        let link = RemoteLink::new(
            "https://mesh.example.com/sharing?c=a1b2",
            at_ten(),
            "share-a1b2c3",
        );
        assert_eq!(
            serde_json::to_value(&link).unwrap(),
            json!({"url": "https://mesh.example.com/sharing?c=a1b2",
                   "ends_at": "2026-12-04T10:00:00Z", "id": "share-a1b2c3"})
        );
        for (refusal, name) in [
            (Refusal::Offline, "offline"),
            (Refusal::NoRights, "no_rights"),
            (Refusal::NotOffered, "not_offered"),
        ] {
            assert_eq!(serde_json::to_value(refusal).unwrap(), json!(name));
        }
    }

    /// Whoever holds the link reaches the device until it ends, so it never reaches a log through
    /// `Debug`.
    #[test]
    fn a_link_s_debug_leaves_its_url_out() {
        let link = RemoteLink::new(
            "https://mesh.example.com/sharing?c=secret-cookie",
            at_ten(),
            "share-a1b2c3",
        );
        let shown = format!("{link:?} {:?}", LinkAnswer::Link(link.clone()));
        assert!(!shown.contains("secret-cookie"), "{shown}");
        assert!(!shown.contains("mesh.example.com"), "{shown}");
        assert!(shown.contains("share-a1b2c3"), "{shown}");
    }
}
