//! The live details of a device's asset, which the core asks for as `GET <url>/assets/{reference}`
//! whenever agents look at the asset, and the links to reach the device remotely; and the bulk
//! read of the states of all of them at once, `GET <url>/assets`, for the asset list (ADR 0015).
//!
//! Both are answered from a cache of each device's live state, never by asking MeshCentral within
//! the core's 2 or 5 seconds: the add-on's persistent session ([`crate::watch`]) fills it when it
//! connects and after each round, and keeps it up to date between rounds with MeshCentral's
//! `nodeconnect` and `changenode` events. It also keeps what each device's agent reported of its
//! system and network, which that session reads when the agent connects, when MeshCentral says
//! it changed and, for the devices it has none of, after each round: never when agents look at an
//! asset. While that session is down the details are unavailable and the bulk read gives no
//! state, rather than a state that may be stale.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use hd_addon_sdk::asset_states::Entry;
use hd_addon_sdk::live_details::{
    Label, MAX_ANSWER_BYTES, MAX_LABEL, MAX_MEASURES, MAX_VALUE, MAX_VOLUME_NAME, Measure,
    StandardMeasure, Time, TypedDetails, Unit, in_english,
};
use hd_addon_sdk::remote_access::{Refusal, RemoteAccess, View};
use hd_addon_sdk::{DetailState, Field, Link, Verifier};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Notify;

use crate::meshcentral::group_type;
use crate::rights::GroupViews;
use crate::system_info::{NetworkInfo, SystemInfo, Volume};

/// What the add-on knows of a device now, as the cache keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceState {
    /// It has a MeshAgent, which a local device, one of Intel AMT only or an IP-KVM port does not.
    pub with_agent: bool,
    /// MeshCentral has a connection to it, of its agent or of Intel AMT.
    pub online: bool,
    /// MeshCentral has a connection to its agent, which alone reports when it started, who is
    /// signed in and what its security center says: a device online through Intel AMT only is
    /// not.
    pub agent_connected: bool,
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
    /// When it last started, as its agent says (`lastbootuptime`), in milliseconds since the
    /// Unix epoch.
    pub booted: Option<i64>,
    /// Who is signed in to it, as its agent last said (`users`), such as `OAK-PC-014\ada`.
    pub users: Vec<String>,
    /// What Windows Security Center says of its antivirus (`wsc.antiVirus`), in MeshCentral's
    /// words: `OK`, `WARNING`, `PROBLEM` or `UNKNOWN`.
    pub antivirus: Option<String>,
    /// The antivirus products Windows lists for it (`av`), but those it says are disabled.
    pub antivirus_products: Vec<String>,
    /// What Windows Security Center (`wsc.firewall`) or, on Linux, the agent (`lsc.firewall`)
    /// says of its firewall, in MeshCentral's words.
    pub firewall: Option<String>,
    /// What Windows Security Center says of its automatic updates (`wsc.autoUpdate`).
    pub automatic_updates: Option<String>,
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
        (state.online, state.agent_connected) = connections(&node["conn"]);
        if state.online {
            state.since = millis(&node["agct"]).or_else(|| millis(&node["cict"]));
        }
        state
    }

    /// Takes what a device's record says, as `nodes` lists it and `changenode` carries it, whole,
    /// without any live state: whether it has an agent, its address, OS and agent's version, when
    /// it started, who is signed in to it and what its security center says, and its group when
    /// the record names it (`meshid`). A value the record does not have, or not of its type, is
    /// none.
    fn record(&mut self, node: &Value) {
        if let Some(group) = node["meshid"].as_str() {
            self.group = Some(group.to_owned());
        }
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
        self.booted = millis(&node["lastbootuptime"]);
        let listed = |key: &str| node[key].as_array().into_iter().flatten();
        self.users = texts(listed("users"));
        let wsc = &node["wsc"];
        self.antivirus = text(&wsc["antiVirus"]);
        self.automatic_updates = text(&wsc["autoUpdate"]);
        self.firewall = text(&wsc["firewall"]).or_else(|| text(&node["lsc"]["firewall"]));
        let enabled = listed("av").filter(|product| product["enabled"] != false);
        self.antivirus_products = texts(enabled.map(|product| &product["product"]));
    }
}

/// What a device's agent reported of its system and network, as the add-on keeps it: none of
/// either until the persistent session has read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reported {
    pub system: Option<SystemInfo>,
    pub network: Option<NetworkInfo>,
}

/// What the persistent session reads of a device, on its own: never on a page view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Info {
    /// Its system information, `getsysinfo`.
    System,
    /// Its network information, `getnetworkinfo`.
    Network,
}

impl Info {
    /// The action of the command that reads it, and of MeshCentral's reply.
    pub fn action(self) -> &'static str {
        match self {
            Info::System => "getsysinfo",
            Info::Network => "getnetworkinfo",
        }
    }

    /// Which it is that a reply with `action` carries; none for any other action.
    pub fn of_action(action: &str) -> Option<Info> {
        [Info::System, Info::Network]
            .into_iter()
            .find(|info| info.action() == action)
    }

    /// The command that reads it of the device `node`.
    pub fn command(self, node: &str) -> Value {
        serde_json::json!({"action": self.action(), "nodeid": node})
    }
}

/// A read of [`Info`] of the device `node`, which the persistent session makes on its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InfoRead {
    pub node: String,
    pub info: Info,
}

impl InfoRead {
    pub fn new(node: &str, info: Info) -> InfoRead {
        InfoRead {
            node: node.to_owned(),
            info,
        }
    }

    /// The command that makes it.
    pub fn command(&self) -> Value {
        self.info.command(&self.node)
    }
}

/// Of a device whose agent has reported nothing of its system and network, or not yet.
const NOTHING_REPORTED: Reported = Reported {
    system: None,
    network: None,
};

/// Whether a device whose connections MeshCentral gives as `conn`, a bitmask, none when it has
/// none, is online, and whether its agent is connected (bit 1), as against Intel AMT
/// (`docs/research/meshcentral.md`, section 3).
fn connections(conn: &Value) -> (bool, bool) {
    let conn = conn.as_u64().unwrap_or(0);
    (conn != 0, conn & 1 != 0)
}

/// `value` as a text, trimmed; none when it is not a string or is blank.
pub(crate) fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The [`text`]s of `values`, once each, in their order.
pub(crate) fn texts<'a>(values: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    let mut texts: Vec<String> = vec![];
    for each in values.into_iter().filter_map(text) {
        if !texts.contains(&each) {
            texts.push(each);
        }
    }
    texts
}

/// A time in milliseconds since the Unix epoch, as MeshCentral writes them.
pub(crate) fn millis(value: &Value) -> Option<i64> {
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

/// The value of a time: as `2026-11-27 17:45:16 UTC`, a single text that reads the same in every
/// language, or in words, in English and Italian, when it is no date `time` can write, as after
/// the year 9999.
fn utc(ms: i64) -> Label {
    let format =
        time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC");
    match OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .ok()
        .and_then(|t| t.format(format).ok())
    {
        Some(at) => in_english(at),
        None => label(
            &format!("{ms} milliseconds after 1970-01-01 00:00:00 UTC"),
            &format!("{ms} millisecondi dopo il 1970-01-01 00:00:00 UTC"),
        ),
    }
}

/// The live details of the device `node` in `state`, with what its agent `reported` of its system
/// and network, and the links on `public_url`. The state is ok when the device is online and
/// warning when it is offline, never problem: MeshCentral is not monitoring. The values are since
/// when it is online or offline, or only whether it is when MeshCentral gives no time, as for a
/// local device; when it started; then the address of its agent's last connection, its OS, its
/// agent's version, its CPU and the memory installed, its local IPv4 addresses, who is signed in
/// to it, what its security center says of its antivirus, firewall and automatic updates, and why
/// it waits for a reboot, each when known; and its local volumes as bars of the bytes used.
///
/// The values the add-on words itself are in English and Italian, as every label is. What
/// MeshCentral or the device says, and figures, are a single text.
///
/// When it started, its addresses, who is signed in and its security center are what its agent
/// reports, current only while the agent is connected. Of a device offline, its addresses and
/// security center are what its agent said last, as of when it went offline and no later than
/// `now` (milliseconds since the Unix epoch), and left out when MeshCentral does not say when;
/// when it started and who is signed in are left out, so that another add-on's boot is shown in
/// place of one no longer current. A device online through Intel AMT alone shows none of them.
/// Its pending reboot and volumes are as of when MeshCentral stored its system information, no
/// later than `now`, whether it is online or not, and left out when that is not known; its CPU
/// and memory, which do not change with it, are shown as they are.
pub fn describe(
    public_url: &str,
    node: &str,
    state: &DeviceState,
    reported: &Reported,
    now: i64,
) -> TypedDetails {
    let mut fields = vec![match (state.since, state.online) {
        (Some(since), true) => Field::new_in(label("Online since", "Online da"), utc(since)),
        (Some(since), false) => Field::new_in(label("Offline since", "Offline da"), utc(since)),
        (None, online) => Field::new_in(
            label("Connection", "Connessione"),
            online_or_offline(online),
        ),
    }];
    if let Some(address) = &state.address {
        fields.push(Field::new(
            label(
                "Address of the last connection",
                "Indirizzo dell'ultima connessione",
            ),
            at_most(address, MAX_VALUE),
        ));
    }
    if let Some(os) = &state.os {
        fields.push(
            Field::new(label("OS", "Sistema operativo"), at_most(os, MAX_VALUE))
                .standard_measure(StandardMeasure::os()),
        );
    }
    if let Some(version) = &state.agent_version {
        fields.push(Field::new(
            label("Agent version", "Versione dell'agente"),
            at_most(version, MAX_VALUE),
        ));
    }
    let system = reported.system.as_ref();
    // Neither is a standard measure: other add-ons give the CPU's and the memory's use, which
    // these would hide, or be hidden by.
    if let Some(cpu) = system.and_then(|s| s.cpu.as_ref()) {
        fields.push(Field::new(
            label("Processor", "Processore"),
            at_most(cpu, MAX_VALUE),
        ));
    }
    if let Some(memory) = system.and_then(|s| s.memory) {
        fields.push(Field::new(
            label("Installed memory", "Memoria installata"),
            whole_size(memory),
        ));
    }
    let addresses = reported
        .network
        .as_ref()
        .filter(|network| !network.addresses.is_empty())
        .map(|network| {
            let listed: Vec<String> = network.addresses.iter().map(ToString::to_string).collect();
            Field::new(
                label("Local IPv4 addresses", "Indirizzi IPv4 locali"),
                at_most(&listed.join(", "), MAX_VALUE),
            )
        });
    let mut details = TypedDetails::new(detail_state(state));
    if state.agent_connected {
        fields.extend(addresses);
        if !state.users.is_empty() {
            fields.push(Field::new(
                label("Logged-in users", "Utenti collegati"),
                at_most(&state.users.join(", "), MAX_VALUE),
            ));
        }
        fields.extend(security_center(state, None));
        if let Some(booted) = state.booted.and_then(instant) {
            details = details.time(
                Time::new(label("Started", "Avviato"), booted)
                    .standard_measure(StandardMeasure::boot()),
            );
        }
    } else if !state.online
        && let Some(as_of) = state.since.map(|since| since.min(now)).and_then(instant)
    {
        fields.extend(addresses.map(|field| field.as_of(as_of)));
        fields.extend(security_center(state, Some(as_of)));
    }
    if let Some(system) = system
        && let Some(as_of) = system.time.map(|time| time.min(now)).and_then(instant)
    {
        if !system.pending_reboot.is_empty() {
            fields.push(
                Field::new(
                    label("Pending reboot", "Riavvio in sospeso"),
                    at_most(&system.pending_reboot.join(", "), MAX_VALUE),
                )
                .state(DetailState::Warning)
                .as_of(as_of),
            );
        }
        details.measures = volumes(system, as_of);
    }
    details.fields = fields;
    details.links = links(public_url, node, state.with_agent);
    within_the_answer(details)
}

/// The local volumes of `system`, as of `as_of`: each a bar of the bytes used out of its size,
/// the standard measure of its name, in the order of those names, once each. A name the contract
/// does not take, longer than 200 characters, is left out, and so are the volumes beyond the 30
/// measures an answer may have.
fn volumes(system: &SystemInfo, as_of: OffsetDateTime) -> Vec<Measure> {
    let mut named: Vec<(StandardMeasure, &Volume)> = system
        .volumes
        .iter()
        .map(|volume| (StandardMeasure::volume(&volume.name), volume))
        .filter(|(measure, _)| {
            let name = measure.as_str().trim_start_matches("volume:");
            !name.is_empty() && name.chars().count() <= MAX_VOLUME_NAME
        })
        .collect();
    named.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
    named.dedup_by(|(a, _), (b, _)| a == b);
    named
        .into_iter()
        .take(MAX_MEASURES)
        .map(|(measure, volume)| {
            let named = at_most(&format!("Volume {}", volume.name.trim()), MAX_LABEL);
            // Sizes up to 8 PiB are exact as the contract's numbers.
            Measure::new(label(&named, &named), volume.used as f64, Unit::Bytes)
                .max(volume.size as f64)
                .standard_measure(measure)
                .as_of(as_of)
        })
        .collect()
}

/// `details` within the contract's 64 KiB. Its other limits count characters, so that the names
/// of 30 volumes at their longest, in characters JSON escapes, may not fit together with the
/// rest: volumes are left out, from the last, until they do.
fn within_the_answer(mut details: TypedDetails) -> TypedDetails {
    // Live details are always JSON; were they not, the SDK would refuse them whatever is left out.
    while let Ok(json) = serde_json::to_vec(&details)
        && json.len() > MAX_ANSWER_BYTES
        && details.measures.pop().is_some()
    {}
    details
}

/// `bytes` in the largest unit of base 1024 that holds them whole, as memory is sold: `16 GB`,
/// `1536 MB`; never with a fraction, which each language writes differently.
fn whole_size(bytes: u64) -> String {
    for (unit, size) in [
        ("TB", 1u64 << 40),
        ("GB", 1 << 30),
        ("MB", 1 << 20),
        ("KB", 1 << 10),
    ] {
        if bytes >= size && bytes.is_multiple_of(size) {
            return format!("{} {unit}", bytes / size);
        }
    }
    format!("{bytes} B")
}

/// What the security center of a device in `state` says, as of `as_of` when given: its
/// antivirus, with the products enabled, its firewall and its automatic updates, each ok when
/// MeshCentral says `OK` and a warning otherwise, `UNKNOWN` included. Products Windows lists
/// without a word of its security center are shown without a state.
fn security_center(state: &DeviceState, as_of: Option<OffsetDateTime>) -> Vec<Field> {
    let antivirus = antivirus(&state.antivirus_products, state.antivirus.as_deref());
    [
        (label("Antivirus", "Antivirus"), antivirus, &state.antivirus),
        (
            label("Firewall", "Firewall"),
            state.firewall.clone(),
            &state.firewall,
        ),
        (
            label("Automatic updates", "Aggiornamenti automatici"),
            state.automatic_updates.clone(),
            &state.automatic_updates,
        ),
    ]
    .into_iter()
    .filter_map(|(label, value, said)| {
        let mut field = Field::new(label, at_most(&value?, MAX_VALUE));
        if let Some(said) = said {
            field = field.state(if said == "OK" {
                DetailState::Ok
            } else {
                DetailState::Warning
            });
        }
        if let Some(as_of) = as_of {
            field = field.as_of(as_of);
        }
        Some(field)
    })
    .collect()
}

/// The antivirus line of `products` and of what the security center `said` of them, as
/// `Larchwood Antivirus (OK)`, within the contract's 500 characters: a list too long is cut before
/// what the security center said, which is never lost. None without either.
fn antivirus(products: &[String], said: Option<&str>) -> Option<String> {
    let products = products.join(", ");
    match said {
        None => Some(at_most(&products, MAX_VALUE)).filter(|products| !products.is_empty()),
        Some(said) if products.is_empty() => Some(at_most(said, MAX_VALUE)),
        Some(said) => {
            let said = format!(" ({said})");
            Some(match MAX_VALUE.checked_sub(said.chars().count()) {
                Some(room) if room > 0 => format!("{}{said}", at_most(&products, room)),
                // What it said is too long to leave room for any product.
                _ => at_most(&format!("{products}{said}"), MAX_VALUE),
            })
        }
    }
}

/// The instant `ms` milliseconds after the Unix epoch, none when RFC 3339 cannot write it, as
/// after the year 9999, which the contract would refuse with the whole answer.
fn instant(ms: i64) -> Option<OffsetDateTime> {
    let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
    at.format(&Rfc3339).is_ok().then_some(at)
}

/// `value`, cut to `most` characters, at least 1, with an ellipsis when it is longer, as the users
/// of a terminal server may be beyond the contract's 500 characters of a value.
fn at_most(value: &str, most: usize) -> String {
    if value.chars().count() <= most {
        return value.to_owned();
    }
    let mut cut: String = value.chars().take(most.saturating_sub(1)).collect();
    cut.push('…');
    cut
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
        None => online_or_offline(state.online),
    }
}

/// Whether a device is online, alone; Italian says online and offline too.
fn online_or_offline(online: bool) -> Label {
    if online {
        label("Online", "Online")
    } else {
        label("Offline", "Offline")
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
    /// What the agents of the devices reported of their system and network, by node id, as the
    /// persistent session read it.
    reported: HashMap<String, Reported>,
    /// What the persistent session is to read of which device, in turn, each once.
    to_read: VecDeque<InfoRead>,
    /// The same, to tell at once whether one is there already.
    to_read_once: HashSet<InfoRead>,
    /// The reads MeshCentral did not answer in time, to make again at the next round.
    unanswered: HashSet<InfoRead>,
    /// The reads MeshCentral answered it has nothing of, as for a device whose agent has not sent
    /// it yet or when the account lacks Device Details: not made again at a round, only when the
    /// device's agent connects or MeshCentral says it changed.
    found_nothing: HashSet<InfoRead>,
}

/// The assets whose live details the add-on gives, as the latest round read them.
#[derive(Debug, Default)]
struct Known {
    /// The references of the assets it supplies.
    supplied: HashSet<String>,
    /// The devices of groups that share a name, whose assets of whichever customer it leaves as
    /// they are.
    left_alone: HashSet<String>,
    /// The devices of both, whose live details the add-on gives.
    nodes: HashSet<String>,
}

impl Inner {
    /// Asks the persistent session to read `info` of the device `node`, unless it is already
    /// to: only of a device with an agent, which alone reports it, whose live details the add-on
    /// gives.
    fn read(&mut self, node: &str, info: Info) {
        let gives_details = self.known.as_ref().is_some_and(|k| k.nodes.contains(node));
        let with_agent = self.states.get(node).is_some_and(|s| s.with_agent);
        let read = InfoRead::new(node, info);
        if gives_details && with_agent && self.to_read_once.insert(read.clone()) {
            self.to_read.push_back(read);
        }
    }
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
        let supplied: HashSet<String> = supplied.into_iter().collect();
        let left_alone: HashSet<String> = left_alone.into_iter().collect();
        let nodes = supplied
            .iter()
            .map(|reference| crate::sync::node_of(reference).to_owned())
            .chain(left_alone.iter().cloned())
            .collect();
        self.inner().known = Some(Known {
            supplied,
            left_alone,
            nodes,
        });
        self.round_done.notify_one();
    }

    /// The states of every device the persistent session read with `nodes`, in place of those
    /// the cache had. A device offline before and still offline keeps since when it is, which
    /// `nodes` does not say, until the last connections are read. What the agents reported of
    /// the devices no longer listed is forgotten, and the persistent session is asked to read the
    /// system and network information of those whose live details the add-on gives and that it
    /// has none of, in the order of their ids: this is the round of reads for them. It is not
    /// asked again for what MeshCentral answered it has nothing of, and is asked again for what
    /// MeshCentral did not answer in time.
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
        inner.reported.retain(|node, _| states.contains_key(node));
        let listed = |read: &InfoRead| states.contains_key(&read.node);
        inner.to_read.retain(listed);
        inner.to_read_once.retain(listed);
        inner.found_nothing.retain(listed);
        let mut nodes: Vec<String> = states.keys().cloned().collect();
        nodes.sort();
        inner.states = states;
        let unanswered = std::mem::take(&mut inner.unanswered);
        for node in nodes {
            for info in [Info::System, Info::Network] {
                let read = InfoRead::new(&node, info);
                let reported = inner.reported.get(&node).unwrap_or(&NOTHING_REPORTED);
                let has = match info {
                    Info::System => reported.system.is_some(),
                    Info::Network => reported.network.is_some(),
                };
                let none_to_read = !has && !inner.found_nothing.contains(&read);
                if none_to_read || unanswered.contains(&read) {
                    inner.read(&node, info);
                }
            }
        }
    }

    /// MeshCentral did not answer `read` in time: what the cache has of it stays, and the next
    /// round reads it again.
    pub fn unanswered(&self, read: InfoRead) {
        self.inner().unanswered.insert(read);
    }

    /// Takes MeshCentral's `reply` to the command of `info` ([`Info::command`]) for the device it
    /// names (`nodeid`), in place of what the cache had of it, also when it comes late: none when
    /// MeshCentral has none, as [`SystemInfo::of`] and [`NetworkInfo::of`] say. Only what the live
    /// details show is kept. A reply about a device the cache does not have changes nothing.
    pub fn reported(&self, info: Info, reply: &Value) {
        let Some(node) = reply["nodeid"].as_str() else {
            return;
        };
        let mut inner = self.inner();
        if !inner.states.contains_key(node) {
            return;
        }
        let read = InfoRead::new(node, info);
        inner.unanswered.remove(&read);
        let reported = inner.reported.entry(node.to_owned()).or_default();
        let found = match info {
            Info::System => {
                reported.system = SystemInfo::of(reply);
                reported.system.is_some()
            }
            Info::Network => {
                reported.network = NetworkInfo::of(reply);
                reported.network.is_some()
            }
        };
        if found {
            inner.found_nothing.remove(&read);
        } else {
            inner.found_nothing.insert(read);
        }
    }

    /// The next device whose system or network information the persistent session is to read,
    /// and which, but those `held_back`, which stay to be read after it; none when there is none.
    /// A read under way is held back, so that one asked for meanwhile is made once it has ended,
    /// as its reply may be of what the device sent before.
    pub fn next_read(&self, held_back: impl Fn(&InfoRead) -> bool) -> Option<InfoRead> {
        let mut inner = self.inner();
        let at = inner.to_read.iter().position(|read| !held_back(read))?;
        let next = inner.to_read.remove(at)?;
        inner.to_read_once.remove(&next);
        Some(next)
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
    /// the states and what the agents reported, which events no longer keep, are gone, with what
    /// was left to read of them.
    pub fn down(&self) {
        let mut inner = self.inner();
        inner.up = false;
        inner.states.clear();
        inner.reported.clear();
        inner.to_read.clear();
        inner.to_read_once.clear();
        inner.unanswered.clear();
        inner.found_nothing.clear();
    }

    /// Takes a MeshCentral event, the `event` of `{"action": "event", "event": {…}}`, received at
    /// `now` (milliseconds since the Unix epoch):
    ///
    /// - `nodeconnect` (`nodeid`, `conn`, and `ct` when a connection opens) tells that a device
    ///   is online, since `ct` or now when it was offline, or offline since now when its last
    ///   connection closed, and whether its agent is connected;
    /// - `changenode` (`nodeid`, `node`) carries the device's whole record, without its live
    ///   state: its address, OS and agent's version, when it started, who is signed in to it and
    ///   what its security center says, which its agent sends MeshCentral when they change;
    /// - `sysinfohash` (`nodeid`, `hash`) tells that its agent sent new system information, and
    ///   `ifchange` (`nodeid`) new network information (`docs/research/meshcentral.md`, section
    ///   4): the persistent session is then asked to read both, or the network information, as it
    ///   is both when the device's agent connects.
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
                let (online, agent_connected) = connections(&event["conn"]);
                if online && !state.online {
                    state.since = millis(&event["ct"]).or(Some(now));
                } else if !online && state.online {
                    state.since = Some(now);
                }
                state.online = online;
                let connects = agent_connected && !state.agent_connected;
                state.agent_connected = agent_connected;
                if connects {
                    inner.read(node, Info::System);
                    inner.read(node, Info::Network);
                }
            }
            Some("changenode") if event["node"].is_object() => state.record(&event["node"]),
            Some("sysinfohash") => {
                inner.read(node, Info::System);
                inner.read(node, Info::Network);
            }
            Some("ifchange") => inner.read(node, Info::Network),
            _ => {}
        }
    }

    /// The live details of the asset of the add-on's `reference` at `now` (milliseconds since
    /// the Unix epoch): `None` for a reference the latest round does not know, an error while they
    /// cannot be given, before the first round or the first read of the states, or while the
    /// persistent session is down.
    pub fn details(&self, reference: &str, now: i64) -> Result<Option<TypedDetails>, String> {
        let inner = self.inner();
        Ok(state_of(&inner, reference)?
            .map(|(node, state)| self.describe(&inner, node, state, now)))
    }

    /// The live details of the device `node` in `state`, with what its agent reported.
    fn describe(&self, inner: &Inner, node: &str, state: &DeviceState, now: i64) -> TypedDetails {
        let reported = inner.reported.get(node).unwrap_or(&NOTHING_REPORTED);
        describe(&self.public_url, node, state, reported, now)
    }

    /// The live details of the asset of `reference` as [`Cache::details`] gives them, with the
    /// remote access offered on its device: the views the latest round read on its group, for a
    /// device with an agent, and whether it is online; none without remote access, for a device
    /// without an agent, or on a group the round read no view on. Where it offers remote access,
    /// the details have no links: MeshCentral's own Desktop, Terminal and Files would open the
    /// device around the help desk's permission and its record of remote sessions (ADR 0014).
    pub fn offering(&self, reference: &str, now: i64) -> Result<Option<TypedDetails>, String> {
        let inner = self.inner();
        Ok(state_of(&inner, reference)?.map(|(node, state)| {
            let details = self.describe(&inner, node, state, now);
            match self.remote_access_on(&inner, state) {
                Some(remote_access) => {
                    let mut offered = details.remote_access(remote_access);
                    offered.links.clear();
                    offered
                }
                None => details,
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
    hd_addon_sdk::server::typed_live_details_router(verifier.clone(), {
        let cache = cache.clone();
        move |reference: String| {
            let answer = cache
                .details(&reference, crate::watch::now())
                .map_err(Into::into);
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
        Vec<(String, String, Label)>,
        Vec<(String, String)>,
    );

    fn seen(details: &TypedDetails) -> Shown {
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

    /// A field whose value is a single text, which the contract takes as English.
    fn field(en: &str, it: &str, value: &str) -> (String, String, Label) {
        (en.into(), it.into(), in_english(value))
    }

    /// Whether a device without a time is online, in the add-on's `word`, the same in Italian.
    fn connection(word: &str) -> (String, String, Label) {
        ("Connection".into(), "Connessione".into(), label(word, word))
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
            seen(&describe(
                PUBLIC,
                NODE,
                &states[NODE],
                &NOTHING_REPORTED,
                LATER
            )),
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
            seen(&describe(PUBLIC, NODE, &state, &NOTHING_REPORTED, LATER)),
            (
                DetailState::Warning,
                vec![
                    connection("Offline"),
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
            seen(&describe(PUBLIC, NODE, &state, &NOTHING_REPORTED, LATER)).1[0],
            field("Offline since", "Offline da", "2026-11-27 18:45:16 UTC")
        );
    }

    #[test]
    fn a_local_device_is_a_warning_offline_with_only_a_link_to_open_it() {
        let state = states_of(&nodes()).unwrap()["node//local"].clone();
        assert_eq!(
            seen(&describe(PUBLIC, NODE, &state, &NOTHING_REPORTED, LATER)),
            (
                DetailState::Warning,
                vec![connection("Offline")],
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
            seen(&describe(PUBLIC, NODE, &state, &NOTHING_REPORTED, LATER)).1[0],
            connection("Online")
        );
    }

    /// The value of each field of `node` in `state` as the core reads it, by its English label.
    fn values_answered(node: &str, state: &DeviceState, reported: &Reported) -> Value {
        let details = describe(PUBLIC, node, state, reported, LATER);
        let read: Value = serde_json::from_slice(&details.answer().unwrap()).unwrap();
        let fields = read["fields"].as_array().unwrap().iter();
        fields
            .map(|f| {
                let label = f["label"]["en"].as_str().unwrap();
                (label.to_owned(), f["value"].clone())
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    #[test]
    fn what_the_add_on_words_itself_is_answered_in_english_and_italian() {
        let state = |online, since| DeviceState {
            online,
            since,
            ..DeviceState::default()
        };
        // The first instant of the year 10000, which the add-on cannot write as a date.
        let beyond = Some(253_402_300_800_000);
        let after = json!({
            "en": "253402300800000 milliseconds after 1970-01-01 00:00:00 UTC",
            "it": "253402300800000 millisecondi dopo il 1970-01-01 00:00:00 UTC",
        });
        for (state, expected) in [
            (
                state(true, None),
                json!({"Connection": {"en": "Online", "it": "Online"}}),
            ),
            (
                state(false, None),
                json!({"Connection": {"en": "Offline", "it": "Offline"}}),
            ),
            (state(true, beyond), json!({"Online since": after})),
            (state(false, beyond), json!({"Offline since": after})),
        ] {
            assert_eq!(values_answered(NODE, &state, &NOTHING_REPORTED), expected);
        }
    }

    #[test]
    fn names_versions_addresses_and_what_the_device_says_stay_a_single_text() {
        let state = DeviceState {
            agent_version: Some("2.5".into()),
            ..recorded()[WINDOWS].clone()
        };
        let reported = Reported {
            system: SystemInfo::of(&fixture(WINDOWS_SYSTEM)),
            network: NetworkInfo::of(&fixture(WINDOWS_NETWORK)),
        };
        assert_eq!(
            values_answered(WINDOWS, &state, &reported),
            json!({
                "Online since": "2026-11-27 17:45:16 UTC",
                "Address of the last connection": "198.51.100.84",
                "OS": "Microsoft Windows 11 Pro - 23H2/22631",
                "Agent version": "2.5",
                "Processor": "Kestrel K5-1145 @ 2.60GHz",
                "Installed memory": "16 GB",
                "Local IPv4 addresses": "192.0.2.114, 192.0.2.129",
                "Logged-in users": "OAK-PC-014\\ada.lindqvist",
                "Antivirus": "Larchwood Antivirus (OK)",
                "Firewall": "OK",
                "Automatic updates": "WARNING",
                "Pending reboot": "File Rename",
            })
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
        seen(&cache.details(&reference(node), LATER).unwrap().unwrap())
    }

    #[test]
    fn the_details_of_a_supplied_asset_come_from_the_cache() {
        let cache = cache();
        let states = states_of(&nodes()).unwrap();
        for node in [NODE, "node//offline", "node//local"] {
            assert_eq!(
                details(&cache, node),
                seen(&describe(
                    PUBLIC,
                    node,
                    &states[node],
                    &NOTHING_REPORTED,
                    LATER
                )),
                "{node}"
            );
        }
    }

    #[test]
    fn a_reference_the_add_on_does_not_know_has_no_details() {
        let cache = cache();
        let other_customer = crate::sync::reference(NODE, OTHER.parse().unwrap());
        for unknown in [other_customer.as_str(), "node//gone@x", NODE, "", "host-7"] {
            assert_eq!(cache.details(unknown, LATER), Ok(None), "{unknown}");
        }
        // Also while the session is down.
        cache.down();
        assert_eq!(cache.details("node//gone@x", LATER), Ok(None));
    }

    #[test]
    fn the_device_of_a_group_that_shares_its_name_keeps_its_details_whoever_has_it() {
        let cache = Cache::new(PUBLIC);
        cache.round([], [NODE.to_owned()]);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        for customer in [CUSTOMER, OTHER] {
            let reference = crate::sync::reference(NODE, customer.parse().unwrap());
            assert!(
                cache.details(&reference, LATER).unwrap().is_some(),
                "{reference}"
            );
        }
        assert_eq!(cache.details(&reference("node//local"), LATER), Ok(None));
    }

    #[test]
    fn while_the_session_is_down_the_details_are_unavailable_not_stale() {
        let cache = cache();
        cache.down();
        let down = cache.details(&reference(NODE), LATER).unwrap_err();
        assert!(down.contains("MeshCentral"), "{down}");
        // Up again, they are back once the states are read again.
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert!(cache.details(&reference(NODE), LATER).unwrap().is_some());
    }

    #[test]
    fn before_a_round_or_a_read_of_the_states_the_details_are_unavailable() {
        let cache = Cache::new(PUBLIC);
        cache.states(states_of(&nodes()).unwrap());
        cache.up();
        assert!(cache.details(&reference(NODE), LATER).is_err());
        let cache = Cache::new(PUBLIC);
        cache.round([reference(NODE)], []);
        cache.up();
        assert!(cache.details(&reference(NODE), LATER).is_err());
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

    /// An answer to `nodes` in `tests/fixtures/nodes.json`, invented, never read from a real
    /// server: its values are made up, in the shape of MeshCentral 1.3.2's answers. A Windows PC
    /// whose agent reports when it started, who is signed in and what Windows Security Center
    /// says, its automatic updates not OK; a Linux server whose firewall is not OK; and a Windows
    /// PC of an older agent, which reports none of them. All three are online.
    const RECORDED: &str = include_str!("../tests/fixtures/nodes.json");
    const WINDOWS: &str = "node//dESliZxD6cLYDn1okMq7JwIraQ7v5$VwmeG2KDm9$l$OoWl7ChtwV2awsZiXJIaJ";
    const LINUX: &str = "node//1g3zx9mVSMzM@fWDx2KfQIeFAMFbgXaWpMdXU8UEvHgjq1VxY0L2AAO6p5mZ@59J";
    const OLDER: &str = "node//W14UBTJ0eptRuNqwpzJEgHKQ$cO8vjaBVHngRxj7gYSOIBEocdZSSyWQl4znC72z";

    fn recorded() -> HashMap<String, DeviceState> {
        states_of(&serde_json::from_str(RECORDED).unwrap()).unwrap()
    }

    /// The live details of `node` in `state` as the core reads them, after the SDK checked them
    /// against the contract.
    fn answered(node: &str, state: &DeviceState) -> Value {
        let details = describe(PUBLIC, node, state, &NOTHING_REPORTED, LATER);
        serde_json::from_slice(&details.answer().unwrap()).unwrap()
    }

    fn json_label(en: &str, it: &str) -> Value {
        json!({"en": en, "it": it})
    }

    /// The links of a device with an agent, as the core reads them.
    fn agent_links_of(node: &str) -> Value {
        let id = hex_id(node).unwrap();
        json!([
            {"label": json_label("Desktop", "Desktop"),
             "url": format!("{PUBLIC}?gotonode={id}&viewmode=11")},
            {"label": json_label("Terminal", "Terminale"),
             "url": format!("{PUBLIC}?gotonode={id}&viewmode=12")},
            {"label": json_label("Files", "File"),
             "url": format!("{PUBLIC}?gotonode={id}&viewmode=13")},
        ])
    }

    #[test]
    fn a_windows_device_answers_when_it_started_its_os_users_and_security_center() {
        assert_eq!(
            answered(WINDOWS, &recorded()[WINDOWS]),
            json!({
                "state": "ok",
                "times": [{"label": json_label("Started", "Avviato"),
                           "at": "2026-11-27T17:43:02Z", "measure": "boot"}],
                "fields": [
                    {"label": json_label("Online since", "Online da"),
                     "value": "2026-11-27 17:45:16 UTC"},
                    {"label": json_label("Address of the last connection",
                                         "Indirizzo dell'ultima connessione"),
                     "value": "198.51.100.84"},
                    {"label": json_label("OS", "Sistema operativo"),
                     "value": "Microsoft Windows 11 Pro - 23H2/22631", "measure": "os"},
                    {"label": json_label("Logged-in users", "Utenti collegati"),
                     "value": "OAK-PC-014\\ada.lindqvist"},
                    // The product enabled, not the one Windows lists as disabled.
                    {"label": json_label("Antivirus", "Antivirus"),
                     "value": "Larchwood Antivirus (OK)", "state": "ok"},
                    {"label": json_label("Firewall", "Firewall"), "value": "OK", "state": "ok"},
                    {"label": json_label("Automatic updates", "Aggiornamenti automatici"),
                     "value": "WARNING", "state": "warning"},
                ],
                "links": agent_links_of(WINDOWS),
            })
        );
    }

    #[test]
    fn a_linux_device_answers_its_firewall() {
        assert_eq!(
            answered(LINUX, &recorded()[LINUX]),
            json!({
                "state": "ok",
                "times": [{"label": json_label("Started", "Avviato"),
                           "at": "2026-11-11T06:40:00Z", "measure": "boot"}],
                "fields": [
                    {"label": json_label("Online since", "Online da"),
                     "value": "2026-11-27 17:45:16 UTC"},
                    {"label": json_label("Address of the last connection",
                                         "Indirizzo dell'ultima connessione"),
                     "value": "203.0.113.40"},
                    {"label": json_label("OS", "Sistema operativo"),
                     "value": "Ubuntu 24.04.3 LTS", "measure": "os"},
                    {"label": json_label("Logged-in users", "Utenti collegati"),
                     "value": "ada, root"},
                    // A firewall not OK colours its field, never the device's state.
                    {"label": json_label("Firewall", "Firewall"), "value": "BAD",
                     "state": "warning"},
                ],
                "links": agent_links_of(LINUX),
            })
        );
    }

    #[test]
    fn a_device_whose_agent_reports_none_of_them_answers_as_before() {
        assert_eq!(
            answered(OLDER, &recorded()[OLDER]),
            json!({
                "state": "ok",
                "fields": [
                    {"label": json_label("Online since", "Online da"),
                     "value": "2026-11-27 17:45:16 UTC"},
                    {"label": json_label("Address of the last connection",
                                         "Indirizzo dell'ultima connessione"),
                     "value": "198.51.100.85"},
                    // Only named as the standard measure, which an older core leaves out.
                    {"label": json_label("OS", "Sistema operativo"),
                     "value": "Microsoft Windows 10 Pro - 22H2/19045", "measure": "os"},
                ],
                "links": agent_links_of(OLDER),
            })
        );
    }

    /// The cache after a round that supplies the assets of the devices of [`RECORDED`], and a
    /// read of their states over the persistent session, which is up.
    fn recorded_cache() -> Cache {
        let cache = Cache::new(PUBLIC);
        cache.round([WINDOWS, LINUX, OLDER].map(reference), []);
        cache.states(recorded());
        cache.up();
        cache
    }

    /// The live details of `node`'s asset in `cache` as the core reads them.
    fn read_details(cache: &Cache, node: &str) -> Value {
        let details = cache.details(&reference(node), LATER).unwrap().unwrap();
        serde_json::from_slice(&details.answer().unwrap()).unwrap()
    }

    #[test]
    fn of_a_device_offline_only_its_security_center_shows_as_of_when_it_went_offline() {
        let cache = recorded_cache();
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 0, "pwr": 0}),
            LATER,
        );
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read["state"], "warning");
        // When it last started is no longer current: another add-on's boot, if any, is shown.
        assert_eq!(read.get("times"), None, "{read}");
        let offline = "2026-11-27T18:45:16Z";
        let fields = read["fields"].as_array().unwrap();
        let labels: Vec<&str> = fields
            .iter()
            .map(|f| f["label"]["en"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            [
                "Offline since",
                "Address of the last connection",
                "OS",
                "Antivirus",
                "Firewall",
                "Automatic updates"
            ]
        );
        for security in &fields[3..] {
            assert_eq!(security["as_of"], offline, "{security}");
        }
        // Online again, as it is now.
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 1, "pwr": 1,
                    "ct": LATER + 60_000}),
            LATER + 61_000,
        );
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read["fields"][3]["label"]["en"], "Logged-in users");
        assert!(!read.to_string().contains("as_of"), "{read}");
    }

    /// The English labels of the fields of `read`, and whether it has times.
    fn labels_and_times(read: &Value) -> (Vec<String>, bool) {
        let labels = read["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["label"]["en"].as_str().unwrap().to_owned())
            .collect();
        (labels, read.get("times").is_some())
    }

    #[test]
    fn a_device_online_through_intel_amt_alone_shows_nothing_its_agent_said() {
        // Its agent is not connected: what it said of users, boot and security is not current.
        let mut node: Value = serde_json::from_str::<Value>(RECORDED).unwrap()["nodes"]
            ["mesh//Q2VkYXJGcm9udE9mZmljZQ"][0]
            .clone();
        node["conn"] = json!(2);
        node.as_object_mut().unwrap().remove("agct");
        node["cict"] = json!(CONNECTED);
        let read = answered(WINDOWS, &DeviceState::of_node(&node));
        assert_eq!(read["state"], "ok");
        assert_eq!(
            labels_and_times(&read),
            (
                vec![
                    "Online since".to_owned(),
                    "Address of the last connection".to_owned(),
                    "OS".to_owned()
                ],
                false
            )
        );
        // Told by nodeconnect, as when its agent disconnects while Intel AMT stays connected.
        let cache = recorded_cache();
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 2, "pwr": 1}),
            LATER,
        );
        assert_eq!(
            labels_and_times(&read_details(&cache, WINDOWS)),
            labels_and_times(&read)
        );
    }

    #[test]
    fn of_a_device_offline_since_when_unknown_its_security_center_is_left_out() {
        let mut state = recorded()[WINDOWS].clone();
        (state.online, state.agent_connected, state.since) = (false, false, None);
        assert_eq!(
            labels_and_times(&answered(WINDOWS, &state)),
            (
                vec![
                    "Connection".to_owned(),
                    "Address of the last connection".to_owned(),
                    "OS".to_owned()
                ],
                false
            )
        );
        // Offline since after now, as when MeshCentral's clock is ahead: as of now.
        state.since = Some(LATER + DAY);
        let read = answered(WINDOWS, &state);
        assert_eq!(read["fields"][3]["label"]["en"], "Antivirus");
        assert_eq!(read["fields"][3]["as_of"], "2026-11-27T18:45:16Z");
    }

    #[test]
    fn a_long_list_of_antivirus_products_is_cut_before_what_the_security_center_says() {
        let products: Vec<Value> = (1..=60)
            .map(|n| json!({"product": format!("Larchwood Antivirus {n:02}"), "enabled": true}))
            .collect();
        let (fields, _) = extra_fields(json!({"av": products,
                                             "wsc": {"antiVirus": "WARNING"}}));
        let (label, value, state) = &fields[0];
        assert_eq!(
            (label.as_str(), state.as_deref()),
            ("Antivirus", Some("warning"))
        );
        assert_eq!(value.chars().count(), 500);
        assert!(
            value.starts_with("Larchwood Antivirus 01, Larchwood Antivirus 02")
                && value.ends_with("… (WARNING)"),
            "{value}"
        );
    }

    #[test]
    fn when_it_started_who_is_signed_in_and_its_security_center_follow_changenode() {
        let cache = recorded_cache();
        let mut record: Value = serde_json::from_str::<Value>(RECORDED).unwrap()["nodes"]
            ["mesh//Q2VkYXJGcm9udE9mZmljZQ"][0]
            .clone();
        for live in ["conn", "pwr", "agct"] {
            record.as_object_mut().unwrap().remove(live);
        }
        // Restarted for its updates, with someone else signed in, as the agent tells MeshCentral.
        record["lastbootuptime"] = json!(LATER);
        record["users"] = json!(["OAK-PC-014\\bo.eklund", "OAK-PC-014\\ada.lindqvist"]);
        record["wsc"] = json!({"antiVirus": "OK", "autoUpdate": "OK", "firewall": "PROBLEM"});
        cache.event(
            &json!({"action": "changenode", "nodeid": WINDOWS, "domain": "", "node": record}),
            LATER,
        );
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read["times"][0]["at"], "2026-11-27T18:45:16Z");
        let fields = &read["fields"];
        assert_eq!(
            fields[3]["value"],
            "OAK-PC-014\\bo.eklund, OAK-PC-014\\ada.lindqvist"
        );
        assert_eq!(
            (&fields[5]["value"], &fields[5]["state"]),
            (&json!("PROBLEM"), &json!("warning"))
        );
        assert_eq!(
            (&fields[6]["value"], &fields[6]["state"]),
            (&json!("OK"), &json!("ok"))
        );
        // The record is whole: what it no longer has is gone.
        for key in ["lastbootuptime", "wsc", "av"] {
            record.as_object_mut().unwrap().remove(key);
        }
        record["users"] = json!([]);
        cache.event(
            &json!({"action": "changenode", "nodeid": WINDOWS, "domain": "", "node": record}),
            LATER,
        );
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read.get("times"), None);
        assert_eq!(read["fields"].as_array().unwrap().len(), 3, "{read}");
    }

    /// The fields after the OS of an online device with an agent whose record has `extra`, as
    /// `(English label, value, state)`, and its times.
    fn extra_fields(extra: Value) -> (Vec<(String, String, Option<String>)>, Value) {
        let mut node = json!({"_id": NODE, "mtype": 2, "osdesc": "Debian GNU/Linux 12 (bookworm)",
                              "agent": {"ver": 0, "id": 6}, "conn": 1});
        for (key, value) in extra.as_object().unwrap() {
            node[key] = value.clone();
        }
        let read = answered(NODE, &DeviceState::of_node(&node));
        let fields = read["fields"].as_array().unwrap()[2..]
            .iter()
            .map(|f| {
                (
                    f["label"]["en"].as_str().unwrap().to_owned(),
                    f["value"].as_str().unwrap().to_owned(),
                    f["state"].as_str().map(str::to_owned),
                )
            })
            .collect();
        (fields, read.get("times").cloned().unwrap_or(Value::Null))
    }

    fn shown_field(en: &str, value: &str, state: Option<&str>) -> (String, String, Option<String>) {
        (en.into(), value.into(), state.map(str::to_owned))
    }

    #[test]
    fn a_boot_time_that_is_no_instant_is_none() {
        for odd in [
            json!(0),
            json!(-1),
            json!(null),
            json!("1795801382000"),
            json!({}),
            // After the year 9999, which RFC 3339 cannot write.
            json!(253_402_300_800_000_i64),
        ] {
            let (_, times) = extra_fields(json!({"lastbootuptime": odd}));
            assert_eq!(times, Value::Null, "{odd}");
        }
        // As a number with a fraction, as JavaScript may write it, to the millisecond.
        let (_, times) = extra_fields(json!({"lastbootuptime": 1_795_801_382_000.4}));
        assert_eq!(times[0]["at"], "2026-11-27T17:43:02Z");
    }

    #[test]
    fn users_are_the_texts_of_the_list_once_each() {
        for (users, shown) in [
            (
                json!(["  OAK-PC-014\\ada  ", "", 7, null, "OAK-PC-014\\ada", "bo"]),
                Some("OAK-PC-014\\ada, bo"),
            ),
            (json!([]), None),
            (json!("OAK-PC-014\\ada"), None),
            (json!({"0": "ada"}), None),
        ] {
            let (fields, _) = extra_fields(json!({"users": users}));
            let expected: Vec<_> = shown
                .map(|value| shown_field("Logged-in users", value, None))
                .into_iter()
                .collect();
            assert_eq!(fields, expected, "{users}");
        }
    }

    #[test]
    fn each_word_of_the_security_center_but_ok_is_a_warning() {
        let (fields, _) = extra_fields(json!({"wsc": {
            "antiVirus": "UNKNOWN", "autoUpdate": "SNOOZE", "firewall": "ok"}}));
        assert_eq!(
            fields,
            [
                shown_field("Antivirus", "UNKNOWN", Some("warning")),
                shown_field("Firewall", "ok", Some("warning")),
                shown_field("Automatic updates", "SNOOZE", Some("warning")),
            ]
        );
        // What is not a word is no line, and a security center that is not an object none.
        for odd in [
            json!({"antiVirus": 0, "autoUpdate": null, "firewall": "  "}),
            json!("OK"),
            json!([]),
        ] {
            assert_eq!(extra_fields(json!({"wsc": odd})).0, [], "{odd}");
        }
        // Windows says it of its firewall before Linux would.
        let (fields, _) = extra_fields(json!({"wsc": {"firewall": "OK"},
                                             "lsc": {"firewall": "BAD"}}));
        assert_eq!(fields, [shown_field("Firewall", "OK", Some("ok"))]);
    }

    #[test]
    fn the_antivirus_names_the_products_not_disabled() {
        let products = json!([
            {"product": "Larchwood Antivirus", "updated": false, "enabled": true},
            {"product": "Built-in Guard", "updated": true, "enabled": false},
            {"product": "Quillmoor Endpoint"},
            {"product": "Larchwood Antivirus", "enabled": true},
            {"product": 4, "enabled": true},
            {"enabled": true},
            "Loose Text",
        ]);
        let (fields, _) = extra_fields(json!({"av": products,
                                             "wsc": {"antiVirus": "WARNING"}}));
        assert_eq!(
            fields,
            [shown_field(
                "Antivirus",
                "Larchwood Antivirus, Quillmoor Endpoint (WARNING)",
                Some("warning")
            )]
        );
        // Without a word of the security center, the products alone, without a state.
        let (fields, _) = extra_fields(json!({"av": products}));
        assert_eq!(
            fields,
            [shown_field(
                "Antivirus",
                "Larchwood Antivirus, Quillmoor Endpoint",
                None
            )]
        );
        // All of them disabled, or none listed: what the security center says alone.
        for none in [
            json!([{"product": "Built-in Guard", "enabled": false}]),
            json!({}),
        ] {
            let (fields, _) = extra_fields(json!({"av": none, "wsc": {"antiVirus": "PROBLEM"}}));
            assert_eq!(
                fields,
                [shown_field("Antivirus", "PROBLEM", Some("warning"))],
                "{none}"
            );
        }
    }

    #[test]
    fn a_terminal_server_s_users_and_the_longest_texts_keep_to_the_contract() {
        let users: Vec<String> = (1..=400).map(|n| format!("TS-01\\user-{n:03}")).collect();
        let (fields, _) = extra_fields(json!({"users": users}));
        let value = &fields[0].1;
        assert_eq!(value.chars().count(), 500);
        assert!(
            value.starts_with("TS-01\\user-001, TS-01\\user-002") && value.ends_with('…'),
            "{value}"
        );
        // Every text at its longest, in characters JSON writes in 6 bytes each.
        let long = "\u{1}".repeat(2000);
        let node = json!({"_id": NODE, "mtype": 2, "ip": long, "osdesc": long,
                          "agent": {"ver": long, "id": 4}, "conn": 1, "agct": CONNECTED,
                          "lastbootuptime": CONNECTED, "users": [long],
                          "av": [{"product": long, "enabled": true}],
                          "wsc": {"antiVirus": long, "autoUpdate": long, "firewall": long}});
        let details = describe(
            PUBLIC,
            NODE,
            &DeviceState::of_node(&node),
            &NOTHING_REPORTED,
            LATER,
        );
        assert_eq!(details.fields.len(), 8);
        let answer = details.answer().unwrap();
        assert!(answer.len() <= hd_addon_sdk::live_details::MAX_ANSWER_BYTES);
    }

    #[test]
    fn no_hardware_identifier_or_bitlocker_data_leaves_the_add_on() {
        // A record with what MeshCentral may keep of a device's hardware and volumes beside
        // what the live details show.
        let node = json!({"_id": NODE, "mtype": 2, "osdesc": "Microsoft Windows 11 Pro",
            "agent": {"ver": 0, "id": 4}, "conn": 1, "lastbootuptime": CONNECTED,
            "users": ["OAK-PC-014\\ada"], "wsc": {"antiVirus": "OK", "firewall": "OK"},
            "av": [{"product": "Larchwood Antivirus", "enabled": true,
                    "serial": "LEAKED-SERIAL-1"}],
            "intelamt": {"uuid": "LEAKED-UUID-1", "mac": "LEAKED-MAC-1"},
            "volumes": {"C:": {"protectionStatus": "On",
                               "recoveryPassword": "LEAKED-BITLOCKER-1"}},
            "hardware": {"identifiers": {"bios_serial": "LEAKED-SERIAL-2",
                                         "product_uuid": "LEAKED-UUID-2"}},
            "macs": ["LEAKED-MAC-2"]});
        let answer = String::from_utf8(
            describe(
                PUBLIC,
                NODE,
                &DeviceState::of_node(&node),
                &NOTHING_REPORTED,
                LATER,
            )
            .answer()
            .unwrap(),
        )
        .unwrap();
        assert!(answer.contains("Larchwood Antivirus (OK)"), "{answer}");
        assert!(!answer.contains("LEAKED"), "{answer}");
    }

    /// MeshCentral's answers to `getsysinfo` and `getnetworkinfo` for the Windows and Linux
    /// devices of [`RECORDED`]: invented, in the shape of MeshCentral 1.3.2's, with what an
    /// account with Full Rights would also get, as BitLocker's recovery passwords.
    const WINDOWS_SYSTEM: &str = include_str!("../tests/fixtures/getsysinfo-windows.json");
    const WINDOWS_NETWORK: &str = include_str!("../tests/fixtures/getnetworkinfo-windows.json");
    const LINUX_SYSTEM: &str = include_str!("../tests/fixtures/getsysinfo-linux.json");
    const LINUX_NETWORK: &str = include_str!("../tests/fixtures/getnetworkinfo-linux.json");

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// Everything [`Cache::next_read`] gives, in turn.
    fn reads(cache: &Cache) -> Vec<InfoRead> {
        std::iter::from_fn(|| cache.next_read(|_| false)).collect()
    }

    fn both(node: &str) -> [InfoRead; 2] {
        [
            InfoRead::new(node, Info::System),
            InfoRead::new(node, Info::Network),
        ]
    }

    /// The cache of [`recorded_cache`] once the persistent session has read the system and
    /// network information of the Windows and Linux devices, which their agents sent when they
    /// connected.
    fn reported_cache() -> Cache {
        let cache = recorded_cache();
        reads(&cache);
        cache.reported(Info::System, &fixture(WINDOWS_SYSTEM));
        cache.reported(Info::Network, &fixture(WINDOWS_NETWORK));
        cache.reported(Info::System, &fixture(LINUX_SYSTEM));
        cache.reported(Info::Network, &fixture(LINUX_NETWORK));
        cache
    }

    /// When the agents sent their system information, as `as_of`.
    const SENT: &str = "2026-11-27T17:45:16Z";

    fn volume(name: &str, used: u64, size: u64, as_of: &str) -> Value {
        let label = format!("Volume {name}");
        json!({"label": json_label(&label, &label), "value": used, "unit": "bytes",
               "max": size, "measure": format!("volume:{name}"), "as_of": as_of})
    }

    #[test]
    fn a_windows_device_answers_its_local_volumes_cpu_memory_and_ipv4_addresses() {
        let read = read_details(&reported_cache(), WINDOWS);
        assert_eq!(
            read,
            json!({
                "state": "ok",
                // E:, the CD drive, is not a volume.
                "measures": [
                    volume("C:", 322_068_017_152, 509_722_226_688, SENT),
                    volume("D:", 187_856_360_448, 1_000_202_039_296, SENT),
                ],
                "times": [{"label": json_label("Started", "Avviato"),
                           "at": "2026-11-27T17:43:02Z", "measure": "boot"}],
                "fields": [
                    {"label": json_label("Online since", "Online da"),
                     "value": "2026-11-27 17:45:16 UTC"},
                    {"label": json_label("Address of the last connection",
                                         "Indirizzo dell'ultima connessione"),
                     "value": "198.51.100.84"},
                    {"label": json_label("OS", "Sistema operativo"),
                     "value": "Microsoft Windows 11 Pro - 23H2/22631", "measure": "os"},
                    {"label": json_label("Processor", "Processore"),
                     "value": "Kestrel K5-1145 @ 2.60GHz"},
                    {"label": json_label("Installed memory", "Memoria installata"),
                     "value": "16 GB"},
                    // Of the interfaces up, without the loopback's.
                    {"label": json_label("Local IPv4 addresses", "Indirizzi IPv4 locali"),
                     "value": "192.0.2.114, 192.0.2.129"},
                    {"label": json_label("Logged-in users", "Utenti collegati"),
                     "value": "OAK-PC-014\\ada.lindqvist"},
                    {"label": json_label("Antivirus", "Antivirus"),
                     "value": "Larchwood Antivirus (OK)", "state": "ok"},
                    {"label": json_label("Firewall", "Firewall"), "value": "OK", "state": "ok"},
                    {"label": json_label("Automatic updates", "Aggiornamenti automatici"),
                     "value": "WARNING", "state": "warning"},
                    {"label": json_label("Pending reboot", "Riavvio in sospeso"),
                     "value": "File Rename", "state": "warning", "as_of": SENT},
                ],
                "links": agent_links_of(WINDOWS),
            })
        );
        // A core older than typed live details reads at most 20 fields.
        assert!(read["fields"].as_array().unwrap().len() <= 20);
    }

    #[test]
    fn a_linux_device_answers_its_volumes_by_mount_point_with_sizes_in_bytes() {
        let read = read_details(&reported_cache(), LINUX);
        // Not the snap's image, the container's layers nor the share over NFS; from KiB.
        assert_eq!(
            read["measures"],
            json!([
                volume("/", 42_194_624_512, 105_089_261_568, SENT),
                volume("/boot/efi", 6_369_280, 1_071_628_288, SENT),
                volume("/srv/data", 308_463_796_224, 502_921_428_992, SENT),
            ])
        );
        let (labels, _) = labels_and_times(&read);
        assert_eq!(
            labels,
            [
                "Online since",
                "Address of the last connection",
                "OS",
                "Processor",
                "Installed memory",
                "Local IPv4 addresses",
                "Logged-in users",
                "Firewall",
            ]
        );
        // 16 GB and 16384 MB in two slots, the other two empty; eth1 has IPv6 alone.
        assert_eq!(read["fields"][4]["value"], "32 GB");
        assert_eq!(read["fields"][5]["value"], "203.0.113.40");
    }

    #[test]
    fn as_of_is_the_system_information_s_time_and_a_change_event_refreshes_it() {
        let cache = reported_cache();
        cache.event(
            &json!({"action": "sysinfohash", "nodeid": WINDOWS, "hash": "0ac9"}),
            LATER,
        );
        let read = cache.next_read(|_| false).unwrap();
        assert_eq!(read, InfoRead::new(WINDOWS, Info::System));
        let info = read.info;
        // Half an hour after it connected, its agent sent C: fuller, and no reboot pending.
        let mut newer = fixture(WINDOWS_SYSTEM);
        newer["time"] = json!(CONNECTED + 1_800_000);
        newer["hardware"]["windows"]["volumes"]["C"]["sizeremaining"] = json!(87_654_209_536_u64);
        newer.as_object_mut().unwrap().remove("pendingReboot");
        cache.reported(info, &newer);
        let read = read_details(&cache, WINDOWS);
        let half_an_hour_later = "2026-11-27T18:15:16Z";
        assert_eq!(
            read["measures"][0],
            volume(
                "C:",
                509_722_226_688 - 87_654_209_536,
                509_722_226_688,
                half_an_hour_later
            )
        );
        assert_eq!(read["measures"][1]["as_of"], half_an_hour_later);
        let (labels, _) = labels_and_times(&read);
        assert!(!labels.contains(&"Pending reboot".to_owned()), "{labels:?}");
        // A time after now, as of a server whose clock is ahead of the add-on's, is now.
        newer["time"] = json!(LATER + 3_600_000);
        cache.reported(Info::System, &newer);
        assert_eq!(
            read_details(&cache, WINDOWS)["measures"][0]["as_of"],
            "2026-11-27T18:45:16Z"
        );
    }

    #[test]
    fn without_the_time_of_its_system_information_a_device_shows_no_volume_nor_pending_reboot() {
        let cache = reported_cache();
        let mut undated = fixture(WINDOWS_SYSTEM);
        undated.as_object_mut().unwrap().remove("time");
        cache.reported(Info::System, &undated);
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read.get("measures"), None, "{read}");
        let (labels, _) = labels_and_times(&read);
        assert!(labels.contains(&"Processor".to_owned()), "{labels:?}");
        assert!(!labels.contains(&"Pending reboot".to_owned()), "{labels:?}");
    }

    /// Every text of `value` under a key that names a hardware identifier, a serial number, a MAC
    /// address or BitLocker data, at any depth.
    fn sensitive(value: &Value, under_sensitive_key: bool, found: &mut Vec<String>) {
        match value {
            Value::String(text) if under_sensitive_key && !text.trim().is_empty() => {
                found.push(text.clone());
            }
            Value::Array(items) => {
                for item in items {
                    sensitive(item, under_sensitive_key, found);
                }
            }
            Value::Object(map) => {
                for (key, item) in map {
                    let key = key.to_lowercase();
                    // `identifiers` holds the CPU's model too, which the live details show.
                    let named = ["serial", "uuid", "mac", "recovery", "bitlocker"]
                        .iter()
                        .any(|word| key.contains(word))
                        || ["identifier", "rp", "chassis_assettag"].contains(&key.as_str());
                    sensitive(item, under_sensitive_key || named, found);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn no_bitlocker_data_serial_or_mac_appears_in_any_answer() {
        let mut found = vec![];
        for text in [WINDOWS_SYSTEM, WINDOWS_NETWORK, LINUX_SYSTEM, LINUX_NETWORK] {
            sensitive(&fixture(text), false, &mut found);
        }
        // The fixtures hold them, so that the test proves they are left out.
        for held in [
            "OKM-7Q2K9X4",
            "/OKM7Q2K9X4/CNWS20050A1/",
            "BRF-ASSET-0142",
            "4C4C4544-0051-3210-8039-B7C04F4B3958",
            "9b2e4c71-3f8a-4d56-b0e1-7c2a5d8f3e94",
            "FV-MEM-3A1F22C4",
            "HD-INVENTED-OS-PRODUCT-0142",
            "604560-151283-412357-028930-487123-650221-372845-190823",
            "{2D3F7A41-9C6B-4E85-A1D0-5B7E3C9F8A12}",
            "00:00:5e:00:53:14",
            "OKM-CH-5H8L2M7",
            "FV-MEM-7D2E91B0",
            "00:00:5e:00:53:40",
        ] {
            assert!(found.iter().any(|f| f == held), "{held} in {found:?}");
        }
        let cache = reported_cache();
        let mut answers: Vec<String> = [WINDOWS, LINUX]
            .iter()
            .map(|node| read_details(&cache, node).to_string())
            .collect();
        answers.push(serde_json::to_string(&cache.asset_states(LATER)).unwrap());
        // Nor what the add-on keeps of them.
        answers.push(format!("{cache:?}"));
        for answer in &answers {
            for held in &found {
                // The MAC of a loopback, all zeros, says nothing of the device.
                if held != "00:00:00:00:00:00" {
                    assert!(!answer.contains(held.as_str()), "{held} in {answer}");
                }
            }
        }
        assert!(answers[0].contains("Volume C:"), "{}", answers[0]);
    }

    #[test]
    fn a_round_reads_the_devices_with_an_agent_it_has_none_of_never_a_page_view() {
        let cache = recorded_cache();
        // Each device's system then network information, in the order of their ids.
        let mut expected = vec![];
        for node in [LINUX, OLDER, WINDOWS] {
            expected.extend(both(node));
        }
        assert_eq!(reads(&cache), expected);
        cache.reported(Info::System, &fixture(WINDOWS_SYSTEM));
        cache.reported(Info::Network, &fixture(WINDOWS_NETWORK));
        // MeshCentral has none of the older device's network information.
        cache.reported(
            Info::Network,
            &json!({"action": "getnetworkinfo", "nodeid": OLDER, "netif": null, "netif2": null}),
        );
        // Agents look at the assets: nothing is read for them.
        for node in [WINDOWS, LINUX, OLDER] {
            read_details(&cache, node);
        }
        cache.asset_states(LATER);
        assert_eq!(reads(&cache), []);
        // The next round reads again only what the add-on has none of and was not answered
        // about: not the older device's network information, which MeshCentral has none of.
        cache.round([WINDOWS, LINUX, OLDER].map(reference), []);
        cache.states(recorded());
        let mut expected = vec![];
        expected.extend(both(LINUX));
        expected.push(InfoRead::new(OLDER, Info::System));
        assert_eq!(reads(&cache), expected);
    }

    #[test]
    fn what_meshcentral_has_nothing_of_is_read_again_only_on_a_connection_or_a_change() {
        let cache = reported_cache();
        // The account lost Device Details on the group: MeshCentral answers it has nothing.
        for info in [Info::System, Info::Network] {
            cache.reported(
                info,
                &json!({"action": info.action(), "nodeid": WINDOWS, "noinfo": true,
                        "result": "Invalid device id"}),
            );
        }
        let rounds = || {
            cache.states(recorded());
            reads(&cache)
        };
        // Not at each round, but for the older device, which was never answered.
        assert_eq!(rounds(), both(OLDER));
        assert_eq!(rounds(), both(OLDER));
        // Its agent connects again: both are read once, not again at the rounds after; and a
        // change of its network information reads that alone.
        let event = |event: Value| cache.event(&event, LATER);
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 0}));
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 1}));
        assert_eq!(reads(&cache), both(WINDOWS));
        event(json!({"action": "ifchange", "nodeid": WINDOWS}));
        assert_eq!(reads(&cache), [InfoRead::new(WINDOWS, Info::Network)]);
        // Answered with something, it is kept, and a later answer of nothing is again not read
        // at each round.
        cache.reported(Info::Network, &fixture(WINDOWS_NETWORK));
        assert_eq!(rounds(), both(OLDER));
        let (labels, _) = labels_and_times(&read_details(&cache, WINDOWS));
        assert!(
            labels.contains(&"Local IPv4 addresses".to_owned()),
            "{labels:?}"
        );
    }

    #[test]
    fn only_the_devices_with_an_agent_whose_details_the_add_on_gives_are_read() {
        // Of the devices of `nodes`: web-01, online, and web-02, offline, whose system
        // information MeshCentral keeps; not the local device, which has no agent.
        let cache = cache();
        let mut expected = vec![];
        for node in ["node//offline", NODE] {
            expected.extend(both(node));
        }
        assert_eq!(reads(&cache), expected);
        // A device the round does not supply is never read.
        let cache = Cache::new(PUBLIC);
        cache.round([reference(WINDOWS)], []);
        cache.states(recorded());
        cache.up();
        assert_eq!(reads(&cache), both(WINDOWS));
        cache.event(&json!({"action": "sysinfohash", "nodeid": LINUX}), LATER);
        assert_eq!(reads(&cache), []);
        // The devices of a group that shares its name keep their live details, so are read.
        let cache = Cache::new(PUBLIC);
        cache.round([], [LINUX.to_owned()]);
        cache.states(recorded());
        assert_eq!(reads(&cache), both(LINUX));
    }

    #[test]
    fn an_agent_connecting_or_meshcentral_saying_it_changed_is_read_again_once() {
        let cache = reported_cache();
        let event = |event: Value| cache.event(&event, LATER);
        event(json!({"action": "sysinfohash", "nodeid": WINDOWS, "hash": "0ac9"}));
        event(json!({"action": "sysinfohash", "nodeid": WINDOWS, "hash": "0ac9"}));
        event(json!({"action": "ifchange", "nodeid": WINDOWS}));
        assert_eq!(reads(&cache), both(WINDOWS));
        // Still connected, or gone: nothing to read.
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 1, "pwr": 1}));
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 0, "pwr": 0}));
        // Through Intel AMT alone, its agent does not report.
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 2, "pwr": 1}));
        assert_eq!(reads(&cache), []);
        // Its agent connects again.
        event(json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 3, "pwr": 1}));
        assert_eq!(reads(&cache), both(WINDOWS));
        // New network information alone.
        event(json!({"action": "ifchange", "nodeid": LINUX}));
        assert_eq!(reads(&cache), [InfoRead::new(LINUX, Info::Network)]);
    }

    #[test]
    fn a_read_meshcentral_did_not_answer_is_made_again_at_the_next_round() {
        let cache = reported_cache();
        cache.event(&json!({"action": "sysinfohash", "nodeid": WINDOWS}), LATER);
        assert_eq!(reads(&cache), both(WINDOWS));
        cache.unanswered(InfoRead::new(WINDOWS, Info::System));
        // What was read before stays meanwhile.
        let (labels, _) = labels_and_times(&read_details(&cache, WINDOWS));
        assert!(labels.contains(&"Processor".to_owned()), "{labels:?}");
        cache.states(recorded());
        let mut expected = vec![InfoRead::new(WINDOWS, Info::System)];
        expected.extend(both(OLDER));
        expected.sort_by(|a, b| a.node.cmp(&b.node));
        assert_eq!(reads(&cache), expected);
        // Answered, it is not read again at the round after.
        cache.reported(Info::System, &fixture(WINDOWS_SYSTEM));
        cache.states(recorded());
        assert_eq!(reads(&cache), both(OLDER));
    }

    #[test]
    fn a_read_under_way_holds_the_same_back_and_a_device_gone_is_not_read() {
        let cache = reported_cache();
        cache.event(&json!({"action": "sysinfohash", "nodeid": WINDOWS}), LATER);
        cache.event(&json!({"action": "ifchange", "nodeid": LINUX}), LATER);
        let under_way = InfoRead::new(WINDOWS, Info::System);
        // The system information of WINDOWS is being read: the others come first, and it stays.
        let held_back = |read: &InfoRead| *read == under_way;
        assert_eq!(
            cache.next_read(held_back),
            Some(InfoRead::new(WINDOWS, Info::Network))
        );
        assert_eq!(
            cache.next_read(held_back),
            Some(InfoRead::new(LINUX, Info::Network))
        );
        assert_eq!(cache.next_read(held_back), None);
        assert_eq!(reads(&cache), std::slice::from_ref(&under_way));
        // A device no longer listed is not read, nor kept.
        cache.event(&json!({"action": "sysinfohash", "nodeid": LINUX}), LATER);
        let mut without_linux = recorded();
        without_linux.remove(LINUX);
        cache.states(without_linux);
        // The round reads only the older device, which the add-on has nothing of.
        assert_eq!(reads(&cache), both(OLDER));
        cache.reported(Info::System, &fixture(LINUX_SYSTEM));
        assert!(!format!("{cache:?}").contains("K9-7300"));
    }

    #[test]
    fn a_read_that_finds_nothing_leaves_the_device_without_it() {
        let cache = reported_cache();
        // The account lost Device Details on the device's group.
        cache.reported(
            Info::System,
            &json!({"action": "getsysinfo", "nodeid": WINDOWS, "noinfo": true,
                    "result": "Invalid device id"}),
        );
        let read = read_details(&cache, WINDOWS);
        assert_eq!(read.get("measures"), None, "{read}");
        let (labels, _) = labels_and_times(&read);
        assert!(!labels.contains(&"Processor".to_owned()), "{labels:?}");
        assert!(
            labels.contains(&"Local IPv4 addresses".to_owned()),
            "{labels:?}"
        );
        // Replies about a device the cache does not have, or about none, change nothing.
        let mut other = fixture(LINUX_SYSTEM);
        other["nodeid"] = json!("node//unknown");
        cache.reported(Info::System, &other);
        other.as_object_mut().unwrap().remove("nodeid");
        cache.reported(Info::System, &other);
        assert_eq!(read_details(&cache, WINDOWS), read);
    }

    #[test]
    fn of_a_device_offline_its_addresses_are_as_of_when_it_went_offline() {
        let cache = reported_cache();
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 0, "pwr": 0}),
            LATER,
        );
        let read = read_details(&cache, WINDOWS);
        let offline = "2026-11-27T18:45:16Z";
        let fields = read["fields"].as_array().unwrap();
        let addresses = fields
            .iter()
            .find(|f| f["label"]["en"] == "Local IPv4 addresses")
            .unwrap();
        assert_eq!(addresses["as_of"], offline);
        // What it sent of its system stays as of when it did.
        assert_eq!(read["measures"][0]["as_of"], SENT);
        assert_eq!(fields.last().unwrap()["as_of"], SENT);
        // Online through Intel AMT alone, its agent said nothing current of its addresses.
        cache.event(
            &json!({"action": "nodeconnect", "nodeid": WINDOWS, "conn": 2, "pwr": 1}),
            LATER,
        );
        let (labels, _) = labels_and_times(&read_details(&cache, WINDOWS));
        assert!(
            !labels.contains(&"Local IPv4 addresses".to_owned()),
            "{labels:?}"
        );
        assert!(labels.contains(&"Processor".to_owned()), "{labels:?}");
    }

    #[test]
    fn while_the_session_is_down_what_the_agents_reported_is_forgotten() {
        let cache = reported_cache();
        cache.event(&json!({"action": "ifchange", "nodeid": WINDOWS}), LATER);
        cache.down();
        assert_eq!(reads(&cache), []);
        cache.states(recorded());
        cache.up();
        let (labels, _) = labels_and_times(&read_details(&cache, WINDOWS));
        assert!(!labels.contains(&"Processor".to_owned()), "{labels:?}");
        // Read again, as events it missed may have changed them.
        assert_eq!(reads(&cache).len(), 6);
    }

    /// The live details of a Linux device of [`NODE`] whose agent reported `volumes`, as `df`
    /// lists them, in KiB.
    fn with_volumes(volumes: Value) -> TypedDetails {
        let node = json!({"_id": NODE, "mtype": 2, "agent": {"ver": 0, "id": 6}, "conn": 1});
        let reply = json!({"nodeid": NODE, "time": CONNECTED,
                           "hardware": {"linux": {"volumes": volumes}}});
        let reported = Reported {
            system: SystemInfo::of(&reply),
            network: None,
        };
        describe(PUBLIC, NODE, &DeviceState::of_node(&node), &reported, LATER)
    }

    fn mounted(mount_point: &str) -> Value {
        json!({"size": "1024", "used": "512", "available": "512", "mount_point": mount_point,
               "type": "ext4"})
    }

    #[test]
    fn many_volumes_keep_to_the_contract() {
        // 40 volumes, two of them one, ignoring case and a trailing `/`, and one whose name is
        // longer than the contract's 200 characters.
        let mut listed: Vec<Value> = (0..38).map(|n| mounted(&format!("/srv/{n:02}"))).collect();
        listed.push(mounted("/SRV/00/"));
        listed.push(mounted(&format!("/{}", "a".repeat(200))));
        let details = with_volumes(json!(listed));
        assert_eq!(details.measures.len(), 30);
        let names: Vec<&str> = details
            .measures
            .iter()
            .map(|m| m.standard_measure.as_ref().unwrap().as_str())
            .collect();
        assert_eq!(names[..2], ["volume:/srv/00", "volume:/srv/01"]);
        assert_eq!(names[29], "volume:/srv/29");
        assert!(details.answer().is_ok());
        // 30 names at their longest, in characters JSON writes in 6 bytes each, do not fit in
        // 64 KiB: the last are left out.
        let long = "\u{1}".repeat(195);
        let listed: Vec<Value> = (0..30)
            .map(|n| mounted(&format!("/{long}{n:02}")))
            .collect();
        let details = with_volumes(json!(listed));
        assert!(
            (1..30).contains(&details.measures.len()),
            "{}",
            details.measures.len()
        );
        let answer = details.answer().unwrap();
        assert!(answer.len() <= MAX_ANSWER_BYTES);
    }

    #[test]
    fn memory_is_in_the_largest_unit_that_holds_it_whole() {
        for (bytes, shown) in [
            (16u64 << 30, "16 GB"),
            (1536 << 20, "1536 MB"),
            (2 << 40, "2 TB"),
            (640 << 10, "640 KB"),
            (1000, "1000 B"),
        ] {
            assert_eq!(whole_size(bytes), shown, "{bytes}");
        }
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
            .offering(&reference(node), LATER)
            .unwrap()
            .unwrap()
            .remote_access
    }

    #[test]
    fn remote_access_is_offered_on_the_devices_with_an_agent_of_a_group_it_opens_views_on() {
        let cache = offering_cache();
        let states = states_of(&nodes()).unwrap();
        let online = cache.offering(&reference(NODE), LATER).unwrap().unwrap();
        // The views take the place of the links to MeshCentral's own Desktop, Terminal and
        // Files, which would go around the help desk's permission and its record.
        let mut without_links = describe(PUBLIC, NODE, &states[NODE], &NOTHING_REPORTED, LATER)
            .remote_access(RemoteAccess {
                views: EVERY_VIEW.to_vec(),
                online: true,
            });
        without_links.links.clear();
        assert_eq!(online, without_links);
        // Offline, shown but not open.
        assert_eq!(
            offered(&cache, "node//offline"),
            Some(RemoteAccess {
                views: EVERY_VIEW.to_vec(),
                online: false
            })
        );
        let offline = cache
            .offering(&reference("node//offline"), LATER)
            .unwrap()
            .unwrap();
        assert_eq!(offline.links, []);
        // A local device has no agent, and keeps its details as they were.
        assert_eq!(offered(&cache, "node//local"), None);
        let local = cache
            .offering(&reference("node//local"), LATER)
            .unwrap()
            .unwrap();
        assert_eq!(
            local,
            describe(
                PUBLIC,
                "node//local",
                &states["node//local"],
                &NOTHING_REPORTED,
                LATER
            )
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
                .offering(&reference(NODE), LATER)
                .unwrap()
                .unwrap(),
            describe(PUBLIC, NODE, &states[NODE], &NOTHING_REPORTED, LATER)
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
            cache.offering(&reference(NODE), LATER).unwrap().unwrap(),
            describe(PUBLIC, NODE, &states[NODE], &NOTHING_REPORTED, LATER)
        );
        assert_eq!(cache.offering("node//gone@x", LATER), Ok(None));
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
            let details = offering.offering(reference, LATER).unwrap().unwrap();
            assert_eq!(entry.state, details.state, "{reference}");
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
        assert_eq!(details(&cache, "node//offline").1[0], connection("Offline"));
    }
}
