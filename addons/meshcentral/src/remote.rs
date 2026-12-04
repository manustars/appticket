//! Remote access (ADR 0014), when `remote_access.enabled` turns it on: the add-on offers the
//! desktop, terminal and files of the devices with an agent whose group's rights allow it, in
//! their live details, and answers the core's request for a link to one of those views with a
//! MeshCentral device share link (`docs/research/meshcentral.md`, section 9.5) for that device and
//! that view, made at each request as the add-on's account, labelled with the agent's name, and
//! ending after `remote_access.lifetime_minutes`.
//!
//! MeshCentral refuses the link from its end and closes a session through it then. It says when
//! a session through a share ends (`relaylog`, *Ended desktop session*), but not which share, and
//! a share's page connects again within the same link (its *Disconnect* and *Connect*), so an
//! ended session is not an ended remote session: the add-on does not tell the core, whose record
//! ends each session at its link's end, and removes each share at its end ([`Shares`]), which
//! MeshCentral otherwise leaves in its database until it next lists the device's shares.
//!
//! The link reaches the device until its end: the add-on neither logs nor keeps it.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hd_addon_sdk::Verifier;
use hd_addon_sdk::remote_access::{self, LinkAnswer, LinkRequest};
use time::OffsetDateTime;

use crate::details::Cache;
use crate::meshcentral::{Error, MeshCentral};

/// How long making a link may take, from signing in to MeshCentral to its answer: less than the
/// core waits ([`remote_access::TIMEOUT`]), so that the core gets the add-on's own error.
pub const LINK_DEADLINE: Duration = Duration::from_secs(remote_access::TIMEOUT.as_secs() - 2);

/// How often the add-on looks for shares that have ended.
const SWEEP: Duration = Duration::from_secs(30);

/// What a share's guest name, its label in MeshCentral, ends with, after the agent's name.
const GUEST_SUFFIX: &str = " (help desk)";

/// The longest guest name MeshCentral takes, in UTF-16 code units as JavaScript counts them.
const GUEST_NAME_LENGTH: usize = 128;

/// The guest name of a share made for the agent `agent`: their name and " (help desk)", without
/// control characters, the name shortened so that the whole fits MeshCentral's 128 characters.
pub fn guest_name(agent: &str) -> String {
    let room = GUEST_NAME_LENGTH - GUEST_SUFFIX.len();
    let mut name = String::new();
    let mut length = 0;
    for c in agent.trim().chars().filter(|c| !c.is_control()) {
        length += c.len_utf16();
        if length > room {
            break;
        }
        name.push(c);
    }
    format!("{}{GUEST_SUFFIX}", name.trim_end())
        .trim_start()
        .to_owned()
}

/// A share the add-on made, by MeshCentral's ids, with its end; never its link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenShare {
    pub node: String,
    pub publicid: String,
    pub ends_at: OffsetDateTime,
}

/// The shares the add-on made and has not removed yet, kept in memory: after a restart those made
/// before are not removed by the add-on, but MeshCentral refuses them from their end all the same.
#[derive(Debug, Default)]
pub struct Shares {
    open: Mutex<Vec<OpenShare>>,
}

impl Shares {
    fn open(&self) -> std::sync::MutexGuard<'_, Vec<OpenShare>> {
        // A panic while holding the lock leaves at worst a share the add-on does not remove,
        // which MeshCentral refuses from its end all the same.
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The add-on made `share`.
    pub fn opened(&self, share: OpenShare) {
        self.open().push(share);
    }

    /// The shares that have ended by `now`, still to remove.
    pub fn due(&self, now: OffsetDateTime) -> Vec<OpenShare> {
        self.open()
            .iter()
            .filter(|share| share.ends_at <= now)
            .cloned()
            .collect()
    }

    fn forget(&self, publicid: &str) {
        self.open().retain(|share| share.publicid != publicid);
    }

    /// Removes from MeshCentral the shares that have ended by `now`, in a session of their own;
    /// answers how many MeshCentral still had. A share MeshCentral no longer has, or refuses to
    /// remove, is forgotten; one the session could not reach is kept for the next time.
    pub async fn remove_due(
        &self,
        meshcentral: &MeshCentral,
        now: OffsetDateTime,
    ) -> Result<usize, Error> {
        let due = self.due(now);
        if due.is_empty() {
            return Ok(0);
        }
        let mut session = meshcentral.connect().await?;
        let mut removed = 0;
        let mut failed = None;
        for share in due {
            match session.remove_share(&share.node, &share.publicid).await {
                Ok(had_it) => {
                    self.forget(&share.publicid);
                    removed += usize::from(had_it);
                    tracing::info!(node = %share.node, share = %share.publicid,
                        "removed a device share link at its end");
                }
                Err(Error::Answer(why)) => {
                    self.forget(&share.publicid);
                    tracing::warn!(node = %share.node, share = %share.publicid, why,
                        "MeshCentral did not remove a device share link at its end, which it \
                         refuses all the same from then on");
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        session.close().await;
        match failed {
            Some(error) => Err(error),
            None => Ok(removed),
        }
    }
}

/// Removes the shares as they end, looking every 30 seconds, until `shutdown` comes.
pub async fn remove_at_their_end(
    meshcentral: MeshCentral,
    shares: Arc<Shares>,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(SWEEP) => {}
            _ = &mut shutdown => return,
        }
        if let Err(error) = shares
            .remove_due(&meshcentral, OffsetDateTime::now_utc())
            .await
        {
            tracing::warn!(
                error = format!("{error:#}"),
                "could not remove the device share links that have ended, which MeshCentral \
                 refuses all the same; the add-on tries again"
            );
        }
    }
}

/// What makes the links: the add-on's MeshCentral, the cache that says what is offered, and the
/// shares made.
#[derive(Debug)]
pub struct Links {
    meshcentral: MeshCentral,
    cache: Arc<Cache>,
    shares: Arc<Shares>,
    /// MeshCentral's domain address as agents' browsers reach it, ending in `/`.
    public_url: String,
    lifetime_minutes: u32,
}

impl Links {
    /// Links made in `meshcentral` on `public_url`, the domain's address as agents' browsers
    /// reach it, for what `cache` offers, each ending after `lifetime_minutes` and kept in `shares`
    /// until removed.
    pub fn new(
        meshcentral: MeshCentral,
        cache: Arc<Cache>,
        shares: Arc<Shares>,
        public_url: impl Into<String>,
        lifetime_minutes: u32,
    ) -> Links {
        Links {
            meshcentral,
            cache,
            shares,
            public_url: public_url.into(),
            lifetime_minutes,
        }
    }

    /// The answer to the core's request for a link to a view of the asset of `reference`: a
    /// device share link for that device and view, labelled with [`guest_name`]; refused as not
    /// offered or offline from the cache alone ([`Cache::link_target`]), or as MeshCentral refuses
    /// it. An error says why there is neither, never quoting the link.
    pub async fn link(&self, reference: &str, request: LinkRequest) -> Result<LinkAnswer, String> {
        let node = match self.cache.link_target(reference, request.view)? {
            Ok(node) => node,
            Err(refusal) => return Ok(LinkAnswer::Refused(refusal)),
        };
        let guest = guest_name(&request.agent_name);
        let made = tokio::time::timeout(LINK_DEADLINE, async {
            let mut session = self.meshcentral.connect().await?;
            let made = session
                .share(
                    &node,
                    request.view,
                    &guest,
                    self.lifetime_minutes,
                    &self.public_url,
                )
                .await;
            // Closed apart: the answer does not wait for it.
            tokio::spawn(session.close());
            made
        })
        .await
        .map_err(|_| {
            format!(
                "MeshCentral did not make a device share link within {} seconds. It answers \
                 nothing when its domain sets guestDeviceSharing to false",
                LINK_DEADLINE.as_secs()
            )
        })?
        .map_err(|error| format!("making a device share link in MeshCentral: {error:#}"))?;
        match made {
            Ok(link) => {
                tracing::info!(%reference, %node, view = ?request.view, guest,
                    share = %link.id, ends_at = %link.ends_at, "made a device share link");
                self.shares.opened(OpenShare {
                    node,
                    publicid: link.id.clone(),
                    ends_at: link.ends_at,
                });
                Ok(LinkAnswer::Link(link))
            }
            Err(refusal) => {
                tracing::warn!(%reference, %node, view = ?request.view, ?refusal,
                    "MeshCentral refused a device share link");
                Ok(LinkAnswer::Refused(refusal))
            }
        }
    }
}

/// `GET /assets/{reference}`, the live details with the remote access offered, answered from the
/// cache alone as [`crate::details::router`] answers them, and `POST
/// /assets/{reference}/remote-access`, each signed by the core: the router of an add-on that
/// offers remote access.
pub fn router(links: Arc<Links>, verifier: Verifier) -> axum::Router {
    let cache = links.cache.clone();
    hd_addon_sdk::server::remote_access_router(
        verifier,
        move |reference: String| {
            let answer = cache.offering(&reference).map_err(Into::into);
            async move { answer }
        },
        move |reference: String, request: LinkRequest| {
            let links = links.clone();
            async move { links.link(&reference, request).await.map_err(Into::into) }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_is_labelled_with_the_agent_s_name_and_help_desk() {
        assert_eq!(guest_name("Ada Admin"), "Ada Admin (help desk)");
        assert_eq!(guest_name("  Ada\tAdmin\n"), "AdaAdmin (help desk)");
        assert_eq!(guest_name(""), "(help desk)");
        // Shortened to MeshCentral's 128, counted as JavaScript counts: an emoji is two.
        let long = "é".repeat(200);
        let named = guest_name(&long);
        assert_eq!(named.encode_utf16().count(), 128);
        assert!(named.ends_with("é (help desk)"), "{named}");
        let emoji = format!("{}\u{1F600}", "a".repeat(115));
        assert_eq!(
            guest_name(&emoji),
            format!("{} (help desk)", "a".repeat(115))
        );
    }

    fn at(minute: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_796_385_600 + minute * 60).unwrap()
    }

    fn share(publicid: &str, ends_at: OffsetDateTime) -> OpenShare {
        OpenShare {
            node: "node//n1".into(),
            publicid: publicid.into(),
            ends_at,
        }
    }

    #[test]
    fn a_share_is_due_for_removal_from_its_end() {
        let shares = Shares::default();
        shares.opened(share("first", at(60)));
        shares.opened(share("second", at(90)));
        assert_eq!(shares.due(at(59)), []);
        assert_eq!(shares.due(at(60)), [share("first", at(60))]);
        assert_eq!(shares.due(at(120)).len(), 2);
        shares.forget("first");
        assert_eq!(shares.due(at(120)), [share("second", at(90))]);
    }
}
