//! The live details of a device's asset, which the core asks for as `GET <url>/assets/{reference}`
//! whenever agents look at the asset, and the links to reach the device remotely; and the bulk
//! read of the states of all of them at once, `GET <url>/assets`, for the asset list (ADR 0015).
//!
//! Both are answered from a cache of each device's live state, never by asking MeshCentral within
//! the core's 2 or 5 seconds: the add-on's persistent session ([`crate::watch`]) fills it when it
//! connects and after each round, and keeps it up to date between rounds with MeshCentral's
//! `nodeconnect` and `changenode` events. While that session is down the details are unavailable
//! and the bulk read gives no state, rather than a state that may be stale.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use hd_addon_sdk::asset_states::Entry;
use hd_addon_sdk::live_details::Label;
use hd_addon_sdk::remote_access::{Offering, Refusal, RemoteAccess, View};
use hd_addon_sdk::{DetailState, Field, Link, LiveDetails, Verifier};
use serde_json::Value;
use tokio::sync::Notify;

use crate::meshcentral::group_type;
use crate::rights::GroupViews;

/// What the add-on knows of a device now, as the cache keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceState {
    /// It has a MeshAgent, which a local device, one of Intel AMT only or an IP-KVM port does not.
    pub with_agent: bool,
    /// MeshCentral has a connection to it, of its agent or of Intel AMT.
    pub online: bool,
    /// Since when it is online or offline, in milliseconds since the Unix epoch, when known.
    pub since: Option<i64>,
    /// The address its agent last connected from (`ip`), without the port.
    pub address: Option<String>,
    /// What its agent says of its OS (`osdesc`).
    pub os: Option<String>,
    /// Its agent's version, when the agent gives one.
    pub agent_version: Option<String>,
    /// The id of its device group, which says whether remote access is offered on it.
    pub group: Option<String>,
}

impl DeviceState {
    /// The state of a device as `nodes` lists it: its record, and the live state MeshCentral
    /// adds to it, `conn` (a bitmask of its connections, none when it has none) and the time
    /// its agent connected (`agct`) or, of Intel AMT only, its CIRA connection (`cict`)
    /// (`docs/research/meshcentral.md`, section 3). When it is offline `nodes` does not say
    /// since when: the last connections do.
    pub fn of_node(node: &Value) -> DeviceState {
        let mut state = DeviceState::default();
        state.record(node);
        state.online = node["conn"].as_u64().is_some_and(|conn| conn != 0);
        if state.online {
            state.since = millis(&node["agct"]).or_else(|| millis(&node["cict"]));
        }
        state
    }

    /// Takes what a device's record says, as `nodes` lists it and `changenode` carries it
    /// without any live state: whether it has an agent, its address, OS and agent's version, and
    /// its group when the record names it (`meshid`).
    fn record(&mut self, node: &Value) {
        if let Some(group) = node["meshid"].as_str() {
            self.group = Some(group.to_owned());
        }
        let text = |value: &Value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let version = &node["agent"]["ver"];
        self.with_agent = match node["mtype"].as_u64() {
            // A local device has an agent of its own too, with the type of its OS but no
            // version.
            Some(mtype) => mtype == group_type::AGENTS,
            None => !version.is_null(),
        };
        self.address = text(&node["ip"]);
        self.os = text(&node["osdesc"]);
        // MeshCentral's page shows no version 0, which agents built from source report.
        self.agent_version = match version {
            Value::Number(n) if n.as_f64() != Some(0.0) => Some(n.to_string()),
            Value::String(_) => text(version),
            _ => None,
        }
        .filter(|_| self.with_agent);
    }
}

/// A time in milliseconds since the Unix epoch, as MeshCentral writes them.
fn millis(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f as i64))
        .filter(|ms| *ms > 0)
}

/// The devices of MeshCentral's `reply` to `nodes`, `{"nodes": {<group id>: [device, …]}}`, by id,
/// each with its state and the group it is listed under; an answer without that list, or with a
/// refusal in `result`, is an error.
pub fn states_of(reply: &Value) -> Result<HashMap<String, DeviceState>, String> {
    if let Some(result) = reply["result"].as_str() {
        return Err(format!("the devices: {result}"));
    }
    let by_group = reply["nodes"]
        .as_object()
        .ok_or_else(|| format!("the devices: nodes without a list: {reply}"))?;
    Ok(by_group
        .iter()
        .filter_map(|(group, nodes)| Some((group, nodes.as_array()?)))
        .flat_map(|(group, nodes)| nodes.iter().map(move |node| (group, node)))
        .filter_map(|(group, node)| {
            let mut state = DeviceState::of_node(node);
            state.group = Some(group.clone());
            Some((node["_id"].as_str()?.to_owned(), state))
        })
        .collect())
}

/// A time as the live details show it, such as `2026-11-27 17:45:16 UTC`.
pub fn utc(ms: i64) -> String {
    let format =
        time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC");
    time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .ok()
        .and_then(|t| t.format(format).ok())
        .unwrap_or_else(|| format!("{ms} milliseconds after 1970-01-01 00:00:00 UTC"))
}

/// The live details of the device `node` in `state`, with the links on `public_url`. The state is
/// ok when the device is online and warning when it is offline, never problem: MeshCentral is not
/// monitoring. The values are since when it is online or offline, or only whether it is when
/// MeshCentral gives no time, as for a local device; then the address of its agent's last
/// connection, its OS and its agent's version, each when known.
pub fn describe(public_url: &str, node: &str, state: &DeviceState) -> LiveDetails {
    let mut fields = vec![match (state.since, state.online) {
        (Some(since), true) => Field::new(label("Online since", "Online da"), utc(since)),
        (Some(since), false) => Field::new(label("Offline since", "Offline da"), utc(since)),
        // Italian says online and offline too.
        (None, true) => Field::new(label("Connection", "Connessione"), "Online"),
        (None, false) => Field::new(label("Connection", "Connessione"), "Offline"),
    }];
    if let Some(address) = &state.address {
        fields.push(Field::new(
            label(
                "Address of the last connection",
                "Indirizzo dell'ultima connessione",
            ),
            address,
        ));
    }
    if let Some(os) = &state.os {
        fields.push(Field::new(label("OS", "Sistema operativo"), os));
    }
    if let Some(version) = &state.agent_version {
        fields.push(Field::new(
            label("Agent version", "Versione dell'agente"),
            version,
        ));
    }
    LiveDetails {
        state: detail_state(state),
        fields,
        links: links(public_url, node, state.with_agent),
    }
}

/// How a device in `state` is doing, in its live details and in the bulk read alike: ok when it
/// is online, a warning when it is offline, never a problem, since MeshCentral is not monitoring.
fn detail_state(state: &DeviceState) -> DetailState {
    if state.online {
        DetailState::Ok
    } else {
        DetailState::Warning
    }
}

/// The summary of a device in `state` in the bulk read, at `now` (milliseconds since the Unix
/// epoch): `online for 3 days` or `offline for 2 hours`, in English and Italian; `Online` or
/// `Offline` alone when MeshCentral gives no time, as for a local device, or a time after `now`,
/// as when its clock is ahead of the add-on's, which says nothing of how long. It names no device,
/// so it stays far within the 200 characters a summary may have.
fn summary(state: &DeviceState, now: i64) -> Label {
    let (en, it) = if state.online {
        ("online for", "online da")
    } else {
        ("offline for", "offline da")
    };
    match state.since.filter(|since| *since <= now) {
        Some(since) => {
            let (en_how_long, it_how_long) = how_long(now.saturating_sub(since));
            label(
                &format!("{en} {en_how_long}"),
                &format!("{it} {it_how_long}"),
            )
        }
        // Italian says online and offline too.
        None if state.online => label("Online", "Online"),
        None => label("Offline", "Offline"),
    }
}

/// `ms` milliseconds in English and Italian, in the largest whole unit of minutes, hours and days
/// it holds, rounded down, as people say it: less than a minute, `1 minute`, `59 minutes`,
/// `23 hours`, `1 day`, `400 days`.
fn how_long(ms: i64) -> (String, String) {
    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let (unit, en, it) = match ms {
        DAY.. => (DAY, ("day", "days"), ("giorno", "giorni")),
        HOUR.. => (HOUR, ("hour", "hours"), ("ora", "ore")),
        MINUTE.. => (MINUTE, ("minute", "minutes"), ("minuto", "minuti")),
        _ => return ("less than a minute".into(), "meno di un minuto".into()),
    };
    let n = ms / unit;
    let one_or_more = |(one, more): (&'static str, &'static str)| if n == 1 { one } else { more };
    (
        format!("{n} {}", one_or_more(en)),
        format!("{n} {}", one_or_more(it)),
    )
}

/// What a device's id is in links: the 96-character hex form of the 48 bytes of its base64 id,
/// the last segment of `node/<domain>/<id>` with `@` for `+` and `$` for `/`, which MeshCentral's
/// page turns back into the id (`docs/research/meshcentral.md`, section 5). Never the base64 id
/// percent-encoded, which the page drops. `None` for an id that is not 48 bytes of base64.
pub fn hex_id(node: &str) -> Option<String> {
    use base64::Engine;
    let id = node.rsplit('/').next()?;
    let standard = id.replace('@', "+").replace('$', "/");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(standard)
        .ok()?;
    if bytes.len() != 48 {
        return None;
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn label(en: &str, it: &str) -> Label {
    Label::from([
        ("en".to_owned(), en.to_owned()),
        ("it".to_owned(), it.to_owned()),
    ])
}

/// The links to the device `node` on MeshCentral's domain at `public_url`, the address agents
/// use, ending in `/`: Desktop, Terminal and Files for a device with an agent (`viewmode` 11, 12
/// and 13), whether it is online or not, and for any other device its page, "Open in
/// MeshCentral" (`viewmode` 10, the General tab, as MeshCentral's own links open a device). They
/// carry no credential: they open with the agent's own MeshCentral session. None for an id
/// [`hex_id`] cannot read.
pub fn links(public_url: &str, node: &str, with_agent: bool) -> Vec<Link> {
    let Some(id) = hex_id(node) else {
        return vec![];
    };
    let link = |label: Label, viewmode: u8| {
        Link::new(
            label,
            format!("{public_url}?gotonode={id}&viewmode={viewmode}"),
        )
    };
    if with_agent {
        vec![
            link(label("Desktop", "Desktop"), 11),
            link(label("Terminal", "Terminale"), 12),
            link(label("Files", "File"), 13),
        ]
    } else {
        vec![link(
            label("Open in MeshCentral", "Apri in MeshCentral"),
            10,
        )]
    }
}

/// The live state of the devices whose assets the add-on supplies, and what it answers the
/// core's reads of live details from. Its lock is never held across a wait.
#[derive(Debug)]
pub struct Cache {
    /// MeshCentral's domain address as agents use it, ending in `/`, for the links.
    public_url: String,
    /// The add-on offers remote access.
    remote_access: bool,
    inner: Mutex<Inner>,
    /// Told when a round has read MeshCentral, so that the persistent session reads the
    /// devices' states again.
    pub(crate) round_done: Notify,
}

#[derive(Debug, Default)]
struct Inner {
    /// What the latest round knows, none before the first.
    known: Option<Known>,
    /// The persistent session is up, and has read the states since it connected.
    up: bool,
    /// Each device's state, by node id.
    states: HashMap<String, DeviceState>,
    /// With remote access, the views it opens on the devices of each group, by the group's id,
    /// as the latest round read them; none before the first.
    views: GroupViews,
}

/// The assets whose live details the add-on gives, as the latest round read them.
#[derive(Debug, Default)]
struct Known {
    /// The references of the assets it supplies.
    supplied: HashSet<String>,
    /// The devices of groups that share a name, whose assets of whichever customer it leaves as
    /// they are.
    left_alone: HashSet<String>,
}

impl Cache {
    /// An empty cache, with links on `public_url`, the domain's address agents use, ending in
    /// `/`.
    pub fn new(public_url: impl Into<String>) -> Cache {
        Cache {
            public_url: public_url.into(),
            remote_access: false,
            inner: Mutex::default(),
            round_done: Notify::new(),
        }
    }

    /// The cache of an add-on that offers remote access, on the devices with an agent of the
    /// groups each round reads views on ([`Cache::remote_views`]).
    pub fn with_remote_access(self) -> Cache {
        Cache {
            remote_access: true,
            ..self
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves nothing half-written that a read could trust
        // less than what it already does.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What a round read: the references of the assets it supplies and the devices whose assets
    /// it leaves as they are. The persistent session then reads the devices' states again.
    pub fn round(
        &self,
        supplied: impl IntoIterator<Item = String>,
        left_alone: impl IntoIterator<Item = String>,
    ) {
        self.inner().known = Some(Known {
            supplied: supplied.into_iter().collect(),
            left_alone: left_alone.into_iter().collect(),
        });
        self.round_done.notify_one();
    }

    /// The states of every device the persistent session read with `nodes`, in place of those
    /// the cache had. A device offline before and still offline keeps since when it is, which
    /// `nodes` does not say, until the last connections are read.
    pub fn states(&self, mut states: HashMap<String, DeviceState>) {
        let mut inner = self.inner();
        for (node, state) in &mut states {
            if let Some(before) = inner.states.get(node)
                && !state.online
                && !before.online
                && state.since.is_none()
            {
                state.since = before.since;
            }
        }
        inner.states = states;
    }

    /// MeshCentral's answer to `lastconnects`, `{"lastconnects": {<node id>: <time>}}`: the time
    /// of each device's last connection or disconnection, which for a device offline is since
    /// when it is (`docs/research/meshcentral.md`, section 3). It is taken only for the devices
    /// offline without a time, so as to keep the one a `nodeconnect` gave since the states were
    /// read.
    pub fn last_connections(&self, reply: &Value) {
        let Some(times) = reply["lastconnects"].as_object() else {
            return;
        };
        let mut inner = self.inner();
        for (node, time) in times {
            if let Some(state) = inner.states.get_mut(node)
                && !state.online
                && state.since.is_none()
            {
                state.since = millis(time);
            }
        }
    }

    /// The views remote access opens on the devices of each group, by the group's id, as a round
    /// read them from the rights of the add-on's account, in place of those before.
    pub fn remote_views(&self, views: GroupViews) {
        self.inner().views = views;
    }

    /// The persistent session is up and has read the states.
    pub fn up(&self) {
        self.inner().up = true;
    }

    /// The persistent session is down: the details are unavailable until it is up again, and
    /// the states, which events no longer keep, are gone.
    pub fn down(&self) {
        let mut inner = self.inner();
        inner.up = false;
        inner.states.clear();
    }

    /// Takes a MeshCentral event, the `event` of `{"action": "event", "event": {…}}`, received at
    /// `now` (milliseconds since the Unix epoch):
    ///
    /// - `nodeconnect` (`nodeid`, `conn`, and `ct` when a connection opens) tells that a device
    ///   is online, since `ct` or now when it was offline, or offline since now when its last
    ///   connection closed;
    /// - `changenode` (`nodeid`, `node`) carries the device's record, without its live state:
    ///   its address, OS and agent's version.
    ///
    /// Other events, and those of devices the cache does not have, change nothing.
    pub fn event(&self, event: &Value, now: i64) {
        let Some(node) = event["nodeid"].as_str() else {
            return;
        };
        let mut inner = self.inner();
        let Some(state) = inner.states.get_mut(node) else {
            return;
        };
        match event["action"].as_str() {
            Some("nodeconnect") => {
                let online = event["conn"].as_u64().is_some_and(|conn| conn != 0);
                if online && !state.online {
                    state.since = millis(&event["ct"]).or(Some(now));
                } else if !online && state.online {
                    state.since = Some(now);
                }
                state.online = online;
            }
            Some("changenode") if event["node"].is_object() => state.record(&event["node"]),
            _ => {}
        }
    }

    /// The live details of the asset of the add-on's `reference`: `None` for a reference the
    /// latest round does not know, an error while they cannot be given, before the first round
    /// or the first read of the states, or while the persistent session is down.
    pub fn details(&self, reference: &str) -> Result<Option<LiveDetails>, String> {
        let inner = self.inner();
        Ok(state_of(&inner, reference)?
            .map(|(node, state)| describe(&self.public_url, node, state)))
    }

    /// The live details of the asset of `reference` as [`Cache::details`] gives them, with the
    /// remote access offered on its device: the views the latest round read on its group, for a
    /// device with an agent, and whether it is online; none without remote access, for a device
    /// without an agent, or on a group the round read no view on. Where it offers remote access,
    /// the details have no links: MeshCentral's own Desktop, Terminal and Files would open the
    /// device around the help desk's permission and its record of remote sessions (ADR 0014).
    pub fn offering(&self, reference: &str) -> Result<Option<Offering>, String> {
        let inner = self.inner();
        Ok(state_of(&inner, reference)?.map(|(node, state)| {
            let mut details = describe(&self.public_url, node, state);
            let remote_access = self.remote_access_on(&inner, state);
            if remote_access.is_some() {
                details.links.clear();
            }
            Offering {
                details,
                remote_access,
            }
        }))
    }

    /// The bulk read of the states of the assets the add-on supplies or is linked to, at `now`
    /// (milliseconds since the Unix epoch): for each of the latest round's, an entry with the
    /// state of its device, its summary and the remote access offered on it, as
    /// [`Cache::offering`] gives them. A device whose state the persistent session has not read is left out, and so are the devices of
    /// groups that share a name, whose assets the round leaves to whichever customer has them: the
    /// add-on cannot tell their references. None at all until the add-on knows the states, before
    /// the first round or the first read of the states, or while the persistent session is down,
    /// which the core shows as no answer from the add-on, rather than an error, which would leave
    /// the assets with no state from it at all.
    pub fn asset_states(&self, now: i64) -> Vec<Entry> {
        let inner = self.inner();
        let Some(known) = inner.known.as_ref().filter(|_| inner.up) else {
            return vec![];
        };
        known
            .supplied
            .iter()
            .filter_map(|reference| {
                let state = inner.states.get(crate::sync::node_of(reference))?;
                Some(Entry {
                    reference: reference.clone(),
                    state: detail_state(state),
                    summary: Some(summary(state, now)),
                    remote_access: self.remote_access_on(&inner, state),
                })
            })
            .collect()
    }

    /// The device to make a link to `view` of for the asset of `reference`: refused as not offered
    /// when [`Cache::offering`] does not offer that view on it, or offers nothing, as for a
    /// reference the add-on does not know, and as offline when the device is offline; an error
    /// while its state is unavailable.
    pub fn link_target(
        &self,
        reference: &str,
        view: View,
    ) -> Result<Result<String, Refusal>, String> {
        let inner = self.inner();
        let Some((node, state)) = state_of(&inner, reference)? else {
            return Ok(Err(Refusal::NotOffered));
        };
        Ok(match self.remote_access_on(&inner, state) {
            Some(offered) if offered.views.contains(&view) => {
                if offered.online {
                    Ok(node.to_owned())
                } else {
                    Err(Refusal::Offline)
                }
            }
            _ => Err(Refusal::NotOffered),
        })
    }

    /// The remote access offered on a device in `state`, as [`Cache::offering`] says.
    fn remote_access_on(&self, inner: &Inner, state: &DeviceState) -> Option<RemoteAccess> {
        if !self.remote_access || !state.with_agent {
            return None;
        }
        let views = inner.views.get(state.group.as_ref()?)?;
        (!views.is_empty()).then(|| RemoteAccess {
            views: views.clone(),
            online: state.online,
        })
    }
}

/// The device of the asset of `reference` and its state: `None` for a reference the latest round
/// does not know, an error while they cannot be given, as [`Cache::details`] says.
fn state_of<'a>(
    inner: &'a Inner,
    reference: &'a str,
) -> Result<Option<(&'a str, &'a DeviceState)>, String> {
    let Some(known) = &inner.known else {
        return Err("the add-on has not read MeshCentral's devices yet".into());
    };
    let node = crate::sync::node_of(reference);
    if !known.supplied.contains(reference) && !known.left_alone.contains(node) {
        return Ok(None);
    }
    if !inner.up {
        return Err(
            "the add-on's connection to MeshCentral is down, so the device's state is not known"
                .into(),
        );
    }
    let state = inner.states.get(node).ok_or_else(|| {
        "the add-on has not read the device's state from MeshCentral yet".to_owned()
    })?;
    Ok(Some((node, state)))
}

/// `GET /assets/{reference}`, answering the core's signed reads from `cache` alone: 404 for a
/// reference it does not know, 503 while the details are unavailable; and the bulk read,
/// `GET /assets`, from [`Cache::asset_states`]. The router of an add-on that offers no remote
/// access, as by default ([`crate::remote`] has the other).
pub fn router(cache: Arc<Cache>, verifier: Verifier) -> axum::Router {
    hd_addon_sdk::server::live_details_router(verifier.clone(), {
        let cache = cache.clone();
        move |reference: String| {
            let answer = cache.details(&reference).map_err(Into::into);
            async move { answer }
        }
    })
    .merge(asset_states_router(cache, verifier))
}

/// `GET /assets`, the bulk read of the states of every asset the add-on supplies (ADR 0015),
/// answering the core's signed reads from `cache` alone ([`Cache::asset_states`]), never by asking
/// MeshCentral.
pub(crate) fn asset_states_router(cache: Arc<Cache>, verifier: Verifier) -> axum::Router {
    hd_addon_sdk::server::asset_states_router(verifier, move || {
        let entries = cache.asset_states(crate::watch::now());
        async move { Ok(entries) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 48 bytes, 200 to 247, whose base64 holds both `/` and `+`; its hex form computed apart.
    const NODE: &str = "node//yMnKy8zNzs$Q0dLT1NXW19jZ2tvc3d7f4OHi4@Tl5ufo6err7O3u7$Dx8vP09fb3";
    const HEX: &str = "c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7";
    const PUBLIC: &str = "https://remote.example.com/";

    fn shown(links: &[Link]) -> Vec<(&str, &str, &str)> {
        links
            .iter()
            .map(|l| {
                (
                    l.label["en"].as_str(),
                    l.label["it"].as_str(),
                    l.url.as_str(),
                )
            })
            .collect()
    }

    #[test]
    fn a_device_id_in_links_is_its_hex_form() {
        assert_eq!(hex_id(NODE).as_deref(), Some(HEX));
        // Of another domain, the same.
        let other = NODE.replace("node//", "node/branch/");
        assert_eq!(hex_id(&other).as_deref(), Some(HEX));
        for unreadable in ["node//", "node//not base64!", "node//AAAA"] {
            assert_eq!(hex_id(unreadable), None, "{unreadable}");
        }
    }

    #[test]
    fn a_device_with_an_agent_has_desktop_terminal_and_files() {
        let url = |mode: u8| format!("{PUBLIC}?gotonode={HEX}&viewmode={mode}");
        let (desktop, terminal, files) = (url(11), url(12), url(13));
        assert_eq!(
            shown(&links(PUBLIC, NODE, true)),
            [
                ("Desktop", "Desktop", desktop.as_str()),
                ("Terminal", "Terminale", terminal.as_str()),
                ("Files", "File", files.as_str()),
            ]
        );
    }

    #[test]
    fn another_device_has_one_link_to_open_it_in_meshcentral() {
        let page = format!("https://remote.example.com/branch/?gotonode={HEX}&viewmode=10");
        assert_eq!(
            shown(&links("https://remote.example.com/branch/", NODE, false)),
            [("Open in MeshCentral", "Apri in MeshCentral", page.as_str())]
        );
        assert_eq!(links(PUBLIC, "node//AAAA", true), []);
    }

    /// 2026-11-27 17:45:16 UTC, and an hour later.
    const CONNECTED: i64 = 1_795_801_516_000;
    const LATER: i64 = CONNECTED + 3_600_000;

    /// A `nodes` answer shaped as MeshCentral 1.3.2 gives it: an agent online, an agent offline
    /// of version 0, and a local device, which has an agent of its OS's type without a version.
    fn nodes() -> Value {
        json!({"action": "nodes", "responseid": "hd", "nodes": {
            "mesh//GroupOne": [
                {"_id": NODE, "name": "web-01", "mtype": 2, "ip": "192.0.2.10",
                 "osdesc": "Debian GNU/Linux 12 (bookworm)",
                 "agent": {"ver": 2.5, "id": 6, "caps": 15}, "conn": 1, "pwr": 1,
                 "agct": CONNECTED},
                {"_id": "node//offline", "name": "web-02", "mtype": 2, "ip": "192.0.2.11",
                 "osdesc": "Microsoft Windows 11 Pro", "agent": {"ver": 0, "id": 4, "caps": 15}}
            ],
            "mesh//GroupTwo": [
                {"_id": "node//local", "name": "nas-01", "mtype": 3, "icon": 1,
                 "host": "192.0.2.20", "agent": {"id": 6, "caps": 0}}
            ]
        }})
    }

    type Shown = (
        DetailState,
        Vec<(String, String, String)>,
        Vec<(String, String)>,
    );

    fn seen(details: &LiveDetails) -> Shown {
        (
            details.state,
            details
                .fields
                .iter()
                .map(|f| {
                    (
                        f.label["en"].clone(),
                        f.label["it"].clone(),
                        f.value.clone(),
                    )
                })
                .collect(),
            details
                .links
                .iter()
                .map(|l| (l.label["en"].clone(), l.url.clone()))
                .collect(),
        )
    }

    fn field(en: &str, it: &str, value: &str) -> (String, String, String) {
        (en.into(), it.into(), value.into())
    }

    fn agent_links() -> Vec<(String, String)> {
        [("Desktop", 11), ("Terminal", 12), ("Files", 13)]
            .iter()
            .map(|(name, mode)| {
                (
                    name.to_string(),
                    format!("{PUBLIC}?gotonode={HEX}&viewmode={mode}"),
                )
            })
            .collect()
    }

    #[test]
    fn an_online_device_is_ok_with_its_connection_address_os_and_agent_version() {
        let states = states_of(&nodes()).unwrap();
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &states[NODE])),
            (
                DetailState::Ok,
                vec![
                    field("Online since", "Online da", "2026-11-27 17:45:16 UTC"),
                    field(
                        "Address of the last connection",
                        "Indirizzo dell'ultima connessione",
                        "192.0.2.10"
                    ),
                    field("OS", "Sistema operativo", "Debian GNU/Linux 12 (bookworm)"),
                    field("Agent version", "Versione dell'agente", "2.5"),
                ],
                agent_links(),
            )
        );
    }

    #[test]
    fn an_offline_device_is_a_warning_never_a_problem_and_keeps_its_links() {
        let mut state = states_of(&nodes()).unwrap()["node//offline"].clone();
        assert!(!state.online && state.with_agent);
        // Since when only its last connection says; its agent of version 0 shows none.
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &state)),
            (
                DetailState::Warning,
                vec![
                    field("Connection", "Connessione", "Offline"),
                    field(
                        "Address of the last connection",
                        "Indirizzo dell'ultima connessione",
                        "192.0.2.11"
                    ),
                    field("OS", "Sistema operativo", "Microsoft Windows 11 Pro"),
                ],
                agent_links(),
            )
        );
        state.since = Some(LATER);
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &state)).1[0],
            field("Offline since", "Offline da", "2026-11-27 18:45:16 UTC")
        );
    }

    #[test]
    fn a_local_device_is_a_warning_offline_with_only_a_link_to_open_it() {
        let state = states_of(&nodes()).unwrap()["node//local"].clone();
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &state)),
            (
                DetailState::Warning,
                vec![field("Connection", "Connessione", "Offline")],
                vec![(
                    "Open in MeshCentral".to_owned(),
                    format!("{PUBLIC}?gotonode={HEX}&viewmode=10")
                )],
            )
        );
    }

    #[test]
    fn a_device_online_without_a_time_says_so() {
        let mut state = states_of(&nodes()).unwrap()[NODE].clone();
        state.since = None;
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &state)).1[0],
            field("Connection", "Connessione", "Online")
        );
    }

    #[test]
    fn a_nodes_answer_without_its_list_is_an_error() {
        for answer in [
            json!({"action": "nodes"}),
            json!({"action": "nodes", "nodes": []}),
            json!({"action": "nodes", "nodes": {}, "result": "Invalid group id"}),
        ] {
            assert!(states_of(&answer).is_err(), "{answer}");
        }
        assert!(states_of(&json!({"nodes": {}})).unwrap().is_empty());
    }

    const CUSTOMER: &str = "0b4a6c2e-1f3d-4a5b-8c7d-9e0f1a2b3c4d";
    const OTHER: &str = "5d6e7f80-9a1b-4c2d-8e3f-a0b1c2d3e4f5";

    fn reference(node: &str) -> String {
        crate::sync::reference(node, CUSTOMER.parse().unwrap())
    }

    /// The cache after a round that supplies the assets of the three devices of [`nodes`], and
    /// a read of their states over the persistent session, which is up.
    fn cache() -> Cache {
        let cache = Cache::new(PUBLIC);
        cache.round([NODE, "node//offline", "node//local"].map(reference), []);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        cache
    }

    fn details(cache: &Cache, node: &str) -> Shown {
        seen(&cache.details(&reference(node)).unwrap().unwrap())
    }

    #[test]
    fn the_details_of_a_supplied_asset_come_from_the_cache() {
        let cache = cache();
        let states = states_of(&nodes()).unwrap();
        for node in [NODE, "node//offline", "node//local"] {
            assert_eq!(
                details(&cache, node),
                seen(&describe(PUBLIC, node, &states[node])),
                "{node}"
            );
        }
    }

    #[test]
    fn a_reference_the_add_on_does_not_know_has_no_details() {
        let cache = cache();
        let other_customer = crate::sync::reference(NODE, OTHER.parse().unwrap());
        for unknown in [other_customer.as_str(), "node//gone@x", NODE, "", "host-7"] {
            assert_eq!(cache.details(unknown), Ok(None), "{unknown}");
        }
        // Also while the session is down.
        cache.down();
        assert_eq!(cache.details("node//gone@x"), Ok(None));
    }

    #[test]
    fn the_device_of_a_group_that_shares_its_name_keeps_its_details_whoever_has_it() {
        let cache = Cache::new(PUBLIC);
        cache.round([], [NODE.to_owned()]);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        for customer in [CUSTOMER, OTHER] {
            let reference = crate::sync::reference(NODE, customer.parse().unwrap());
            assert!(cache.details(&reference).unwrap().is_some(), "{reference}");
        }
        assert_eq!(cache.details(&reference("node//local")), Ok(None));
    }

    #[test]
    fn while_the_session_is_down_the_details_are_unavailable_not_stale() {
        let cache = cache();
        cache.down();
        let down = cache.details(&reference(NODE)).unwrap_err();
        assert!(down.contains("MeshCentral"), "{down}");
        // Up again, they are back once the states are read again.
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert!(cache.details(&reference(NODE)).unwrap().is_some());
    }

    #[test]
    fn before_a_round_or_a_read_of_the_states_the_details_are_unavailable() {
        let cache = Cache::new(PUBLIC);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert!(cache.details(&reference(NODE)).is_err());
        let cache = Cache::new(PUBLIC);
        cache.round([reference(NODE)], []);
        cache.up();
        assert!(cache.details(&reference(NODE)).is_err());
    }

    #[test]
    fn a_device_going_offline_or_online_is_told_by_nodeconnect() {
        let cache = cache();
        // As MeshCentral dispatches it when the device's last connection closes: no `ct`.
        cache.event(
            &json!({"action": "nodeconnect", "meshid": "mesh//GroupOne", "nodeid": NODE,
                    "domain": "", "conn": 0, "pwr": 0, "nolog": 1, "nopeers": 1}),
            LATER,
        );
        let (state, fields, links) = details(&cache, NODE);
        assert_eq!(state, DetailState::Warning);
        assert_eq!(
            fields[0],
            field("Offline since", "Offline da", "2026-11-27 18:45:16 UTC")
        );
        assert_eq!(links, agent_links());
        // When it connects, with the connection's time.
        cache.event(
            &json!({"action": "nodeconnect", "meshid": "mesh//GroupOne", "nodeid": NODE,
                    "domain": "", "conn": 1, "pwr": 1, "ct": LATER + 60_000}),
            LATER + 61_000,
        );
        let (state, fields, _) = details(&cache, NODE);
        assert_eq!(state, DetailState::Ok);
        assert_eq!(
            fields[0],
            field("Online since", "Online da", "2026-11-27 18:46:16 UTC")
        );
        // A change of power state alone keeps since when it is online.
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": NODE, "conn": 1, "pwr": 2}),
            LATER + 120_000,
        );
        assert_eq!(
            details(&cache, NODE).1[0],
            field("Online since", "Online da", "2026-11-27 18:46:16 UTC")
        );
    }

    #[test]
    fn a_changed_device_record_is_told_by_changenode_and_keeps_its_connection() {
        let cache = cache();
        cache.event(
            &json!({"action": "changenode", "nodeid": NODE, "domain": "", "node": {
                "_id": NODE, "name": "web-01", "mtype": 2, "ip": "198.51.100.7",
                "osdesc": "Debian GNU/Linux 13 (trixie)",
                "agent": {"ver": 2.6, "id": 6, "caps": 15}}}),
            LATER,
        );
        assert_eq!(
            details(&cache, NODE).1,
            [
                field("Online since", "Online da", "2026-11-27 17:45:16 UTC"),
                field(
                    "Address of the last connection",
                    "Indirizzo dell'ultima connessione",
                    "198.51.100.7"
                ),
                field("OS", "Sistema operativo", "Debian GNU/Linux 13 (trixie)"),
                field("Agent version", "Versione dell'agente", "2.6"),
            ]
        );
        // Events of devices the cache does not have, and of other kinds, change nothing.
        let before = details(&cache, NODE);
        for event in [
            json!({"action": "nodeconnect", "nodeid": "node//unknown", "conn": 1, "ct": LATER}),
            json!({"action": "changenode", "nodeid": "node//unknown", "node": {"_id": "x"}}),
            json!({"action": "changenode", "nodeid": NODE}),
            json!({"action": "removenode", "nodeid": NODE}),
        ] {
            cache.event(&event, LATER);
        }
        assert_eq!(details(&cache, NODE), before);
    }

    #[test]
    fn an_offline_device_is_offline_since_its_last_connection() {
        let cache = cache();
        cache.last_connections(&json!({"action": "lastconnects", "lastconnects": {
            "node//offline": CONNECTED, NODE: LATER, "node//unknown": LATER}}));
        assert_eq!(
            details(&cache, "node//offline").1[0],
            field("Offline since", "Offline da", "2026-11-27 17:45:16 UTC")
        );
        // The online device keeps the time of its agent's connection.
        assert_eq!(
            details(&cache, NODE).1[0],
            field("Online since", "Online da", "2026-11-27 17:45:16 UTC")
        );
        // A device that went offline after the states were read keeps the time it did.
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": NODE, "conn": 0, "pwr": 0}),
            LATER,
        );
        cache.last_connections(&json!({"lastconnects": {NODE: CONNECTED}}));
        assert_eq!(
            details(&cache, NODE).1[0],
            field("Offline since", "Offline da", "2026-11-27 18:45:16 UTC")
        );
    }

    use hd_addon_sdk::remote_access::{Refusal, RemoteAccess, View};

    const EVERY_VIEW: [View; 3] = [View::Desktop, View::Terminal, View::Files];

    /// The cache of [`cache`], of an add-on that offers remote access, after a round that read
    /// every view on GroupOne and none on GroupTwo.
    fn offering_cache() -> Cache {
        let cache = Cache::new(PUBLIC).with_remote_access();
        cache.round([NODE, "node//offline", "node//local"].map(reference), []);
        cache.remote_views(HashMap::from([(
            "mesh//GroupOne".to_owned(),
            EVERY_VIEW.to_vec(),
        )]));
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        cache
    }

    fn offered(cache: &Cache, node: &str) -> Option<RemoteAccess> {
        cache
            .offering(&reference(node))
            .unwrap()
            .unwrap()
            .remote_access
    }

    #[test]
    fn remote_access_is_offered_on_the_devices_with_an_agent_of_a_group_it_opens_views_on() {
        let cache = offering_cache();
        let states = states_of(&nodes()).unwrap();
        let online = cache.offering(&reference(NODE)).unwrap().unwrap();
        // The views take the place of the links to MeshCentral's own Desktop, Terminal and
        // Files, which would go around the help desk's permission and its record.
        let mut without_links = describe(PUBLIC, NODE, &states[NODE]);
        without_links.links.clear();
        assert_eq!(online.details, without_links);
        assert_eq!(
            online.remote_access,
            Some(RemoteAccess {
                views: EVERY_VIEW.to_vec(),
                online: true
            })
        );
        // Offline, shown but not open.
        assert_eq!(
            offered(&cache, "node//offline"),
            Some(RemoteAccess {
                views: EVERY_VIEW.to_vec(),
                online: false
            })
        );
        let offline = cache
            .offering(&reference("node//offline"))
            .unwrap()
            .unwrap();
        assert_eq!(offline.details.links, []);
        // A local device has no agent, and keeps its details as they were.
        assert_eq!(offered(&cache, "node//local"), None);
        let local = cache.offering(&reference("node//local")).unwrap().unwrap();
        assert_eq!(
            local.details,
            describe(PUBLIC, "node//local", &states["node//local"])
        );
        // On a group the round opened no view on, none.
        let other_group = Cache::new(PUBLIC).with_remote_access();
        other_group.round([reference(NODE)], []);
        other_group.remote_views(HashMap::from([(
            "mesh//GroupTwo".to_owned(),
            EVERY_VIEW.to_vec(),
        )]));
        other_group.states(states_of(&nodes()).unwrap());
        other_group.up();
        assert_eq!(offered(&other_group, NODE), None);
        // Where none is offered, the device keeps its links, as before remote access came.
        assert_eq!(
            other_group
                .offering(&reference(NODE))
                .unwrap()
                .unwrap()
                .details,
            describe(PUBLIC, NODE, &states[NODE])
        );
    }

    #[test]
    fn without_remote_access_the_details_offer_none() {
        let cache = cache();
        cache.remote_views(HashMap::from([(
            "mesh//GroupOne".to_owned(),
            EVERY_VIEW.to_vec(),
        )]));
        assert_eq!(offered(&cache, NODE), None);
        let states = states_of(&nodes()).unwrap();
        assert_eq!(
            cache.offering(&reference(NODE)).unwrap().unwrap().details,
            describe(PUBLIC, NODE, &states[NODE])
        );
        assert_eq!(cache.offering("node//gone@x"), Ok(None));
    }

    #[test]
    fn a_device_s_group_comes_with_its_state_and_its_record() {
        let cache = offering_cache();
        // Moved to a group without remote access, as changenode carries it.
        cache.event(
            &json!({"action": "changenode", "nodeid": NODE, "node": {"_id": NODE,
                    "meshid": "mesh//GroupTwo", "mtype": 2, "agent": {"ver": 2.5, "id": 6}}}),
            LATER,
        );
        assert_eq!(offered(&cache, NODE), None);
    }

    #[test]
    fn a_link_is_made_for_a_view_offered_on_a_device_online() {
        let cache = offering_cache();
        assert_eq!(
            cache.link_target(&reference(NODE), View::Files),
            Ok(Ok(NODE.to_owned()))
        );
        assert_eq!(
            cache.link_target(&reference("node//offline"), View::Desktop),
            Ok(Err(Refusal::Offline))
        );
        for (unknown, view) in [
            (reference("node//local"), View::Desktop),
            ("node//gone@x".to_owned(), View::Desktop),
            (
                crate::sync::reference(NODE, OTHER.parse().unwrap()),
                View::Desktop,
            ),
        ] {
            assert_eq!(
                cache.link_target(&unknown, view),
                Ok(Err(Refusal::NotOffered)),
                "{unknown}"
            );
        }
        let no_terminal = offering_cache();
        no_terminal.remote_views(HashMap::from([(
            "mesh//GroupOne".to_owned(),
            vec![View::Desktop],
        )]));
        assert_eq!(
            no_terminal.link_target(&reference(NODE), View::Terminal),
            Ok(Err(Refusal::NotOffered))
        );
        cache.down();
        assert!(cache.link_target(&reference(NODE), View::Desktop).is_err());
    }

    /// The summary of a device online or not since `ago` milliseconds before [`LATER`], in
    /// English and Italian.
    fn summarised(online: bool, ago: i64) -> (String, String) {
        let state = DeviceState {
            online,
            since: Some(LATER - ago),
            ..DeviceState::default()
        };
        let summary = summary(&state, LATER);
        (summary["en"].clone(), summary["it"].clone())
    }

    fn en_it(en: &str, it: &str) -> (String, String) {
        (en.to_owned(), it.to_owned())
    }

    const SECOND: i64 = 1000;
    const MINUTE: i64 = 60 * SECOND;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn a_device_s_summary_says_for_how_long_it_is_online_or_offline() {
        for (ago, en, it) in [
            (
                0,
                "online for less than a minute",
                "online da meno di un minuto",
            ),
            (
                59 * SECOND,
                "online for less than a minute",
                "online da meno di un minuto",
            ),
            (MINUTE, "online for 1 minute", "online da 1 minuto"),
            (
                2 * MINUTE + 30 * SECOND,
                "online for 2 minutes",
                "online da 2 minuti",
            ),
            (
                HOUR - SECOND,
                "online for 59 minutes",
                "online da 59 minuti",
            ),
            (HOUR, "online for 1 hour", "online da 1 ora"),
            (
                5 * HOUR + 40 * MINUTE,
                "online for 5 hours",
                "online da 5 ore",
            ),
            (DAY - SECOND, "online for 23 hours", "online da 23 ore"),
            (DAY, "online for 1 day", "online da 1 giorno"),
            (
                3 * DAY + 12 * HOUR,
                "online for 3 days",
                "online da 3 giorni",
            ),
            (1200 * DAY, "online for 1200 days", "online da 1200 giorni"),
        ] {
            assert_eq!(summarised(true, ago), en_it(en, it), "{ago} ms");
        }
        assert_eq!(
            summarised(false, 2 * DAY + HOUR),
            en_it("offline for 2 days", "offline da 2 giorni")
        );
        assert_eq!(
            summarised(false, 45 * MINUTE),
            en_it("offline for 45 minutes", "offline da 45 minuti")
        );
    }

    #[test]
    fn without_a_time_or_with_one_still_to_come_the_summary_says_online_or_offline_alone() {
        for online in [true, false] {
            let without = DeviceState {
                online,
                ..DeviceState::default()
            };
            let said = if online { "Online" } else { "Offline" };
            // Italian says online and offline too.
            assert_eq!(
                summary(&without, LATER),
                label(said, said),
                "online: {online}"
            );
            // A time after now, as when MeshCentral's clock is ahead of the add-on's, says
            // nothing of how long.
            assert_eq!(summarised(online, -SECOND), en_it(said, said));
            assert_eq!(summarised(online, -400 * DAY), en_it(said, said));
        }
        // The most far apart times MeshCentral could give read as days, without overflowing.
        let oldest = DeviceState {
            online: true,
            since: Some(1),
            ..DeviceState::default()
        };
        let summary = summary(&oldest, i64::MAX);
        assert_eq!(summary["en"], "online for 106751991167 days");
        assert_eq!(summary["it"], "online da 106751991167 giorni");
    }

    /// The entries of the bulk read at [`LATER`], by reference.
    fn entries(cache: &Cache) -> HashMap<String, Entry> {
        cache
            .asset_states(LATER)
            .into_iter()
            .map(|entry| (entry.reference.clone(), entry))
            .collect()
    }

    #[test]
    fn the_bulk_read_gives_every_supplied_device_its_state_summary_and_remote_access_as_in_live_details()
     {
        let offering = offering_cache();
        offering.last_connections(&json!({"lastconnects": {"node//offline": CONNECTED}}));
        let read = entries(&offering);
        assert_eq!(read.len(), 3, "{read:?}");
        assert_eq!(
            read[&reference(NODE)],
            Entry {
                reference: reference(NODE),
                state: DetailState::Ok,
                summary: Some(label("online for 1 hour", "online da 1 ora")),
                remote_access: Some(RemoteAccess {
                    views: EVERY_VIEW.to_vec(),
                    online: true
                }),
            }
        );
        assert_eq!(
            read[&reference("node//offline")],
            Entry {
                reference: reference("node//offline"),
                state: DetailState::Warning,
                summary: Some(label("offline for 1 hour", "offline da 1 ora")),
                remote_access: Some(RemoteAccess {
                    views: EVERY_VIEW.to_vec(),
                    online: false
                }),
            }
        );
        // A local device, which MeshCentral never connects to: no time, no remote access.
        assert_eq!(
            read[&reference("node//local")],
            Entry {
                reference: reference("node//local"),
                state: DetailState::Warning,
                summary: Some(label("Offline", "Offline")),
                remote_access: None,
            }
        );
        // Each as its live details say.
        for (reference, entry) in &read {
            let details = offering.offering(reference).unwrap().unwrap();
            assert_eq!(entry.state, details.details.state, "{reference}");
            assert_eq!(entry.remote_access, details.remote_access, "{reference}");
        }
        // Without remote access, none.
        assert!(
            entries(&cache())
                .values()
                .all(|entry| entry.remote_access.is_none())
        );
    }

    #[test]
    fn the_bulk_read_follows_meshcentral_s_events_from_the_cache_alone() {
        let cache = cache();
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": NODE, "conn": 0, "pwr": 0}),
            LATER - 3 * DAY - 2 * HOUR,
        );
        let entry = &entries(&cache)[&reference(NODE)];
        assert_eq!(entry.state, DetailState::Warning);
        assert_eq!(
            entry.summary,
            Some(label("offline for 3 days", "offline da 3 giorni"))
        );
    }

    #[test]
    fn until_the_add_on_knows_its_devices_states_the_bulk_read_gives_none() {
        // Before the first round.
        let before_a_round = Cache::new(PUBLIC);
        before_a_round.states(states_of(&nodes()).unwrap());
        before_a_round.up();
        assert_eq!(before_a_round.asset_states(LATER), []);
        // Before the persistent session has read the states.
        let unread = Cache::new(PUBLIC);
        unread.round([reference(NODE)], []);
        assert_eq!(unread.asset_states(LATER), []);
        // While the session is down: not states that may be stale, nor an error, which would
        // leave the assets with no state from the add-on at all.
        let cache = cache();
        cache.down();
        assert_eq!(cache.asset_states(LATER), []);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert_eq!(cache.asset_states(LATER).len(), 3);
    }

    #[test]
    fn the_bulk_read_leaves_out_the_devices_whose_customer_the_add_on_does_not_know() {
        // A device of a group that shares its name, NODE: its asset, of whichever customer, keeps
        // its live details, but the add-on cannot tell its reference. And a supplied device
        // MeshCentral did not list among the states, as one removed since the round.
        let cache = Cache::new(PUBLIC);
        cache.round(
            [reference("node//offline"), reference("node//gone")],
            [NODE.to_owned()],
        );
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        let read = entries(&cache);
        assert_eq!(
            read.keys().collect::<Vec<_>>(),
            [&reference("node//offline")]
        );
    }

    #[test]
    fn an_offline_device_keeps_since_when_while_the_states_are_read_again() {
        let cache = cache();
        cache.last_connections(&json!({"lastconnects": {"node//offline": CONNECTED}}));
        // After a round, before MeshCentral says again since when.
        cache.states(states_of(&nodes()).unwrap());
        assert_eq!(
            details(&cache, "node//offline").1[0],
            field("Offline since", "Offline da", "2026-11-27 17:45:16 UTC")
        );
        // Not across a session that went down, whose states are gone with it.
        cache.down();
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert_eq!(
            details(&cache, "node//offline").1[0],
            field("Connection", "Connessione", "Offline")
        );
    }
}
