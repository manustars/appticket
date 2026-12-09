//! The live details of a host, which the core asks for as `GET <url>/assets/{reference}` whenever
//! agents look at the asset of the host: its availability, its open problems, its standard
//! measures (ADR 0018), its main interface and the inventory its items fill, with a state and
//! links to the host and its problems in Zabbix's frontend; and the bulk read of the states of
//! all of them at once, `GET <url>/assets`, for the asset list (ADR 0015).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use hd_addon_sdk::asset_states::Entry;
use hd_addon_sdk::live_details::{
    Label, MAX_ANSWER_BYTES, MAX_PROBLEM_NAME, MAX_PROBLEMS, Problem, ProblemState,
    StandardMeasure, TypedDetails,
};
use hd_addon_sdk::{DetailState, Field, Link, Verifier};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::inventory;
use crate::item_table::ItemTable;
use crate::measures::{self, RawMeasureItem};
use crate::rules::Severity;
use crate::sync::host_of;
use crate::zabbix::{Refused, Zabbix};

/// How long the add-on takes at most to answer a read: Zabbix's answers or an error, within the
/// 2 seconds the core waits ([`TIMEOUT`](hd_addon_sdk::live_details::TIMEOUT)), less a margin
/// for the reads the core makes of the add-on before and for the answer's way back.
pub const DEADLINE: Duration =
    hd_addon_sdk::live_details::TIMEOUT.saturating_sub(Duration::from_millis(500));
const _: () = assert!(
    !DEADLINE.is_zero(),
    "the core's wait leaves the add-on no time"
);

/// How long the add-on takes at most to answer the bulk read of asset states, within the 5 seconds
/// the core waits for it ([`TIMEOUT`](hd_addon_sdk::asset_states::TIMEOUT)), less the same margin.
pub const STATES_DEADLINE: Duration =
    hd_addon_sdk::asset_states::TIMEOUT.saturating_sub(Duration::from_millis(500));
const _: () = assert!(
    !STATES_DEADLINE.is_zero(),
    "the core's wait leaves the add-on no time"
);

/// The live details of the hosts of one Zabbix, read from it on each of the core's reads, and the
/// states of all the hosts of the latest round, read from it at once.
#[derive(Debug)]
pub struct Details {
    zabbix: Zabbix,
    /// The frontend's base URL, for the links.
    frontend: String,
    /// The references of the assets the latest round supplied, linked ones included; none before
    /// the first round that read Zabbix's hosts.
    supplied: Mutex<Option<Vec<String>>>,
    /// What the items of other templates than Zabbix's official ones mean.
    table: ItemTable,
}

impl Details {
    /// The details from `zabbix`, whose calls should take at most [`DEADLINE`] (those of the bulk
    /// read are given [`STATES_DEADLINE`] each), with links into the frontend at `frontend_url`,
    /// given without a final `/`.
    pub fn new(zabbix: Zabbix, frontend_url: &str) -> Details {
        Details {
            zabbix,
            frontend: frontend_url.to_owned(),
            supplied: Mutex::default(),
            table: ItemTable::default(),
        }
    }

    /// Reads the items of other templates as the rows of `table` say, before the standard keys.
    pub fn with_items(mut self, table: ItemTable) -> Self {
        self.table = table;
        self
    }

    /// Replaces the references whose states the bulk read gives with those a round read of
    /// Zabbix: the references of the assets it supplies, those of the hosts linked to an asset the
    /// customer had included.
    pub fn set_references(&self, supplied: impl IntoIterator<Item = String>) {
        *self.references() = Some(supplied.into_iter().collect());
    }

    fn references(&self) -> std::sync::MutexGuard<'_, Option<Vec<String>>> {
        // A panic while holding the lock leaves the references whole: they are replaced at once.
        self.supplied.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The bulk read of the states of the assets of the latest round (ADR 0015): an entry for each
    /// whose host Zabbix still has, with the state of its live details and their summary, from
    /// one read of all the hosts at once ([`STATES_DEADLINE`]), never one per host. None before
    /// the first round, and none, logging why, when Zabbix does not answer that read in time or
    /// as it should, which the core shows as no answer from the add-on: an error would leave the
    /// assets with no state from it at all, as if they were fine.
    pub async fn asset_states(&self) -> Vec<Entry> {
        let Some(supplied) = self.references().clone() else {
            return vec![];
        };
        let hosts: Vec<&str> = supplied
            .iter()
            .map(|reference| host_of(reference))
            .filter(|host| !host.is_empty() && host.bytes().all(|b| b.is_ascii_digit()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if hosts.is_empty() {
            return vec![];
        }
        let read = match tokio::time::timeout(STATES_DEADLINE, self.read_all(&hosts)).await {
            Ok(Ok(read)) => read,
            Ok(Err(e)) => {
                tracing::warn!(
                    error = format!("{e:#}"),
                    hosts = hosts.len(),
                    "could not read the states of the hosts from Zabbix: the asset list shows no \
                     answer from Zabbix for their assets until it can"
                );
                return vec![];
            }
            Err(_) => {
                tracing::warn!(hosts = hosts.len(), deadline = ?STATES_DEADLINE,
                    "Zabbix did not answer the read of the states of the hosts in time: the \
                     asset list shows no answer from Zabbix for their assets until it does");
                return vec![];
            }
        };
        supplied
            .into_iter()
            .filter_map(|reference| {
                let host = read.get(host_of(&reference))?;
                Some(entry(reference, host))
            })
            .collect()
    }

    /// The hosts with these ids that Zabbix has, each with its enabled items and open problems,
    /// asked at once, by host id; a problem of a trigger on several hosts is each one's, as when
    /// one host is asked.
    async fn read_all(&self, hosts: &[&str]) -> anyhow::Result<HashMap<String, HostRead>> {
        let zabbix = &self.zabbix;
        let (found, items, problems) = tokio::try_join!(
            zabbix.call_within::<Vec<RawHost>>("host.get", host_params(hosts), STATES_DEADLINE),
            zabbix.call_within::<Vec<RawItem>>("item.get", item_params(hosts), STATES_DEADLINE),
            zabbix.call_within::<Vec<RawProblem>>(
                "problem.get",
                problem_params(hosts),
                STATES_DEADLINE
            ),
        )
        .map_err(asset_states_unread)?;
        // Without eventids, event.get answers every event.
        let events: Vec<RawEventHosts> = if problems.is_empty() {
            vec![]
        } else {
            self.zabbix
                .call_within(
                    "event.get",
                    json!({
                        "output": ["eventid"],
                        "eventids": problems.iter().map(|p| &p.eventid).collect::<Vec<_>>(),
                        "selectHosts": ["hostid"],
                    }),
                    STATES_DEADLINE,
                )
                .await
                .map_err(asset_states_unread)?
        };
        let mut read: HashMap<String, HostRead> = found
            .into_iter()
            .map(|host| {
                let read = HostRead {
                    host,
                    items: vec![],
                    problems: vec![],
                };
                (read.host.hostid.clone(), read)
            })
            .collect();
        for item in items {
            if let Some(host) = read.get_mut(&item.hostid) {
                host.items.push(item);
            }
        }
        let problems: HashMap<&str, &RawProblem> =
            problems.iter().map(|p| (p.eventid.as_str(), p)).collect();
        for event in events {
            let Some(problem) = problems.get(event.eventid.as_str()) else {
                continue;
            };
            for trigger_host in event.hosts {
                if let Some(host) = read.get_mut(&trigger_host.hostid) {
                    host.problems.push((*problem).clone());
                }
            }
        }
        Ok(read)
    }

    /// The live details of the host of the add-on's `reference`, `None` for a host Zabbix does
    /// not have (or the token's user cannot read); an error when Zabbix does not answer them
    /// within [`DEADLINE`].
    pub async fn of(&self, reference: &str) -> anyhow::Result<Option<TypedDetails>> {
        let host = host_of(reference);
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        tokio::time::timeout(DEADLINE, self.read(host))
            .await
            .with_context(|| format!("Zabbix did not answer within {DEADLINE:?}"))?
    }

    /// The host with its inventory, its enabled items, its open problems, the inventory fields
    /// its enabled items fill and the items of its standard measures, asked at once.
    async fn read(&self, host: &str) -> anyhow::Result<Option<TypedDetails>> {
        let ids = [host];
        let (hosts, items, problems, filling, measured) = tokio::try_join!(
            self.zabbix
                .call::<Vec<RawHost>>("host.get", details_host_params(host)),
            self.zabbix
                .call::<Vec<RawItem>>("item.get", item_params(&ids)),
            self.zabbix
                .call::<Vec<RawProblem>>("problem.get", details_problem_params(host)),
            self.zabbix
                .call::<Vec<RawInventoryItem>>("item.get", inventory_item_params(host)),
            self.zabbix
                .call::<Vec<RawMeasureItem>>("item.get", measures::item_params(host, &self.table)),
        )?;
        let links: Vec<u8> = filling
            .iter()
            .filter_map(|item| item.inventory_link.parse().ok())
            .collect();
        Ok(hosts.first().map(|h| {
            describe(
                &self.frontend,
                h,
                &items,
                &problems,
                &links,
                &measured,
                &self.table,
            )
        }))
    }
}

/// `host.get` of the hosts with these ids, with what their availability and state need.
fn host_params(hosts: &[&str]) -> Value {
    json!({
        "output": ["hostid", "status", "active_available"],
        "hostids": hosts,
        "selectInterfaces": ["interfaceid", "type", "main", "useip", "ip", "dns", "available"],
    })
}

/// `host.get` of the host with this id with what its live details need: [`host_params`], and its
/// inventory's mode and the fields of it that live details may show.
fn details_host_params(host: &str) -> Value {
    let mut params = host_params(&[host]);
    params["output"] = json!(["hostid", "status", "active_available", "inventory_mode"]);
    params["selectInventory"] = json!(inventory::FIELDS.map(|field| field.name).to_vec());
    params
}

/// `item.get` of the enabled items of the host with this id that fill a field of its inventory
/// that live details may show, whatever their type.
fn inventory_item_params(host: &str) -> Value {
    json!({
        "output": ["inventory_link"],
        "hostids": [host],
        "filter": {
            "status": item::ENABLED,
            "inventory_link": inventory::FIELDS.map(|field| field.link.to_string()).to_vec(),
        },
    })
}

/// `item.get` of the enabled items of the hosts with these ids that count for availability,
/// however many items the hosts have.
fn item_params(hosts: &[&str]) -> Value {
    json!({
        "output": ["hostid", "interfaceid", "type"],
        "hostids": hosts,
        "filter": {
            "status": item::ENABLED,
            "type": item::POLLING.iter().chain([&item::ACTIVE_CHECK]).collect::<Vec<_>>(),
        },
    })
}

/// `problem.get` of the open problems of the hosts with these ids, as Zabbix's problem view shows
/// them by default: neither suppressed nor symptoms.
fn problem_params(hosts: &[&str]) -> Value {
    json!({
        "output": ["eventid", "severity"],
        "hostids": hosts,
        "suppressed": false,
        "symptom": false,
    })
}

/// `problem.get` of the open problems of the host with this id as [`problem_params`] asks for
/// them, with what the live details show of each and the trigger it is of.
fn details_problem_params(host: &str) -> Value {
    let mut params = problem_params(&[host]);
    params["output"] = json!(["eventid", "objectid", "clock", "name", "severity"]);
    params
}

/// The error of a bulk read whose calls failed: when Zabbix refused one, it says what to do, since
/// a role that does not allow the method refuses it at every read.
fn asset_states_unread(error: anyhow::Error) -> anyhow::Error {
    if error.downcast_ref::<Refused>().is_some() {
        error.context(
            "the role of the add-on's Zabbix user must allow host.get, item.get, problem.get and \
             event.get",
        )
    } else {
        error
    }
}

/// A host as the bulk read reads it, with its enabled items and open problems.
struct HostRead {
    host: RawHost,
    items: Vec<RawItem>,
    problems: Vec<RawProblem>,
}

/// An event as `event.get` answers it with the hosts of its trigger.
#[derive(Debug, Deserialize)]
struct RawEventHosts {
    eventid: String,
    #[serde(default)]
    hosts: Vec<RawEventHost>,
}

#[derive(Debug, Deserialize)]
struct RawEventHost {
    hostid: String,
}

/// `GET /assets/{reference}`, answering the core's signed reads with [`Details::of`]: 404 for a
/// host Zabbix does not have, 503 when Zabbix does not answer in time; and the bulk read,
/// `GET /assets`, with [`Details::asset_states`].
pub fn router(details: Arc<Details>, verifier: Verifier) -> axum::Router {
    let states = {
        let details = details.clone();
        hd_addon_sdk::server::asset_states_router(verifier.clone(), move || {
            let details = details.clone();
            async move { Ok(details.asset_states().await) }
        })
    };
    hd_addon_sdk::server::typed_live_details_router(verifier, move |reference: String| {
        let details = details.clone();
        async move {
            details
                .of(&reference)
                .await
                .map_err(|e| format!("{e:#}").into())
        }
    })
    .merge(states)
}

/// Zabbix's codes of item types and states (`item.type`, `item.status`), as its API writes them.
pub(crate) mod item {
    /// An enabled item.
    pub const ENABLED: &str = "0";
    pub const AGENT: &str = "0";
    /// An active agent check, which uses no interface.
    pub const ACTIVE_CHECK: &str = "7";
    pub const IPMI: &str = "12";
    pub const JMX: &str = "16";
    pub const SNMP: &str = "20";
    /// An item whose values the server gives itself, of its own state.
    pub const INTERNAL: &str = "5";
    /// An item whose values the server calculates from other items' values.
    pub const CALCULATED: &str = "15";
    /// The types that poll through an interface.
    pub const POLLING: [&str; 4] = [AGENT, IPMI, JMX, SNMP];
}

/// `host.status` of a host Zabbix monitors; `1` is disabled.
const MONITORED: &str = "0";

/// The availability of an interface or of the active checks (`0`, `1` and `2` in Zabbix's API).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
enum Reach {
    #[serde(rename = "1")]
    Available,
    #[serde(rename = "2")]
    NotAvailable,
    /// `0`: not polled yet, or its result unknown.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The type of an interface (`1` to `4` in Zabbix's API).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum InterfaceType {
    #[serde(rename = "1")]
    Agent,
    #[serde(rename = "2")]
    Snmp,
    #[serde(rename = "3")]
    Ipmi,
    #[serde(rename = "4")]
    Jmx,
    #[serde(other)]
    Other,
}

/// A yes-or-no field, which Zabbix's API writes `1` or `0`.
fn flag<'de, D: serde::Deserializer<'de>>(value: D) -> Result<bool, D::Error> {
    Ok(String::deserialize(value)? == "1")
}

/// A host as `host.get` answers it with the fields the live details need.
#[derive(Debug, Deserialize)]
struct RawHost {
    hostid: String,
    /// [`MONITORED`], or disabled.
    status: String,
    /// The availability of the agent's active checks.
    #[serde(default)]
    active_available: Reach,
    #[serde(default)]
    interfaces: Vec<RawInterface>,
    /// `-1` off, `0` manual, [`AUTOMATIC`](inventory::AUTOMATIC); not asked by the bulk read.
    #[serde(default)]
    inventory_mode: String,
    /// An object with the fields asked for, or an empty array when the inventory is off; not
    /// asked by the bulk read.
    #[serde(default)]
    inventory: Value,
}

#[derive(Debug, Deserialize)]
struct RawInterface {
    interfaceid: String,
    #[serde(rename = "type")]
    kind: InterfaceType,
    /// The default interface of its type.
    #[serde(deserialize_with = "flag")]
    main: bool,
    /// Zabbix connects through the IP, else through the DNS name.
    #[serde(deserialize_with = "flag")]
    useip: bool,
    ip: String,
    dns: String,
    available: Reach,
}

/// An enabled item of the host, as `item.get` answers it.
#[derive(Debug, Default, Deserialize)]
struct RawItem {
    /// The host the item is of.
    #[serde(default)]
    hostid: String,
    /// `0` for items that use no interface.
    #[serde(default)]
    interfaceid: String,
    /// One of the codes in [`item`].
    #[serde(rename = "type")]
    kind: String,
}

/// An enabled item that fills a field of the host's inventory, as `item.get` answers it.
#[derive(Debug, Deserialize)]
struct RawInventoryItem {
    /// The field's number in [`inventory::FIELDS`].
    inventory_link: String,
}

/// An open problem of the host, as `problem.get` answers it.
#[derive(Debug, Default, Clone, Deserialize)]
struct RawProblem {
    /// Its event's id, by which the bulk read finds its hosts: required, since problems without
    /// one could not be told apart, and their hosts would be counted wrong.
    #[serde(deserialize_with = "event_id")]
    eventid: String,
    /// 0 not classified to 5 disaster.
    severity: String,
    /// The trigger it is of; not asked by the bulk read.
    #[serde(default)]
    objectid: String,
    /// When it started, as a Unix time; not asked by the bulk read.
    #[serde(default)]
    clock: String,
    /// Its event's name, with the macros resolved when it started; not asked by the bulk read.
    #[serde(default)]
    name: String,
}

/// An event id, which is never empty.
fn event_id<'de, D: serde::Deserializer<'de>>(value: D) -> Result<String, D::Error> {
    let id = String::deserialize(value)?;
    if id.trim().is_empty() {
        return Err(serde::de::Error::custom("a problem without an event id"));
    }
    Ok(id)
}

pub(crate) fn label(en: &str, it: &str) -> Label {
    Label::from([
        ("en".to_owned(), en.to_owned()),
        ("it".to_owned(), it.to_owned()),
    ])
}

/// The availability of a host as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Some of what counts is not available, the rest is or is unknown.
    PartlyAvailable,
    NotAvailable,
    Unknown,
    /// Not monitored: Zabbix does not poll it.
    Disabled,
}

impl Availability {
    /// In English and in Italian, as Zabbix's frontend words it in each (7.0), which has no words
    /// of its own for a host partly available.
    fn value(self) -> Label {
        let (en, it) = match self {
            Availability::Available => ("Available", "Disponibile"),
            Availability::PartlyAvailable => ("Partly available", "Parzialmente disponibile"),
            Availability::NotAvailable => ("Not available", "Non disponibile"),
            Availability::Unknown => ("Unknown", "Sconosciuto"),
            Availability::Disabled => ("Disabled", "Disabilitato"),
        };
        label(en, it)
    }
}

/// The availability of `host`, whose enabled items are `items`. Zabbix 7.0 keeps it per
/// interface, and the availability of active agent checks on the host; its frontend colours each
/// interface type by the interfaces of that type an enabled item uses (all of them when none is
/// used), the active checks counting with the agent's when the host has an enabled one. The same
/// rule is applied here to all of them together: all available is available, all not available
/// is not available, some not available is partly available, and otherwise any unknown is
/// unknown. A host with none of them is unknown, and a disabled host is disabled.
fn availability(host: &RawHost, items: &[RawItem]) -> Availability {
    if host.status != MONITORED {
        return Availability::Disabled;
    }
    let used: std::collections::HashSet<&str> = items
        .iter()
        .filter(|i| item::POLLING.contains(&i.kind.as_str()))
        .map(|i| i.interfaceid.as_str())
        .collect();
    let mut counted: Vec<Reach> = host
        .interfaces
        .iter()
        .filter(|i| used.contains(i.interfaceid.as_str()))
        .map(|i| i.available)
        .collect();
    if items.iter().any(|i| i.kind == item::ACTIVE_CHECK) {
        counted.push(host.active_available);
    }
    if counted.is_empty() {
        counted = host.interfaces.iter().map(|i| i.available).collect();
    }
    let not_available = counted
        .iter()
        .filter(|a| **a == Reach::NotAvailable)
        .count();
    if counted.is_empty() {
        Availability::Unknown
    } else if not_available == counted.len() {
        Availability::NotAvailable
    } else if not_available > 0 {
        Availability::PartlyAvailable
    } else if counted.iter().all(|a| *a == Reach::Available) {
        Availability::Available
    } else {
        Availability::Unknown
    }
}

/// A severity as Zabbix's frontend names it by default, in English and in Italian: the words of
/// its Italian translation, as its problem view shows them (7.0).
fn severity_names(severity: Severity) -> (&'static str, &'static str) {
    match severity {
        Severity::NotClassified => ("Not classified", "Non classificato"),
        Severity::Information => ("Information", "Informazioni"),
        Severity::Warning => ("Warning", "Bassa"),
        Severity::Average => ("Average", "Media"),
        Severity::High => ("High", "Alta"),
        Severity::Disaster => ("Disaster", "Disastro"),
    }
}

/// A severity as live details give it, in each language Zabbix's frontend names it in.
fn severity_label(severity: Severity) -> Label {
    let (en, it) = severity_names(severity);
    Label::from([
        ("en".to_owned(), en.to_owned()),
        ("it".to_owned(), it.to_owned()),
    ])
}

/// A severity as Zabbix's English frontend names it by default.
pub(crate) fn severity_name(severity: Severity) -> &'static str {
    severity_names(severity).0
}

/// Interface types in the order Zabbix's frontend picks the one it shows.
const INTERFACE_PRIORITY: [InterfaceType; 4] = [
    InterfaceType::Agent,
    InterfaceType::Snmp,
    InterfaceType::Jmx,
    InterfaceType::Ipmi,
];

/// The address of the host's main interface: the default one of the first type in
/// [`INTERFACE_PRIORITY`] it has, as its IP or DNS name, whichever Zabbix connects through.
fn main_interface(host: &RawHost) -> Option<&str> {
    let interface = INTERFACE_PRIORITY.iter().find_map(|kind| {
        let of_kind = || host.interfaces.iter().filter(move |i| i.kind == *kind);
        of_kind().find(|i| i.main).or_else(|| of_kind().next())
    })?;
    let address = if interface.useip {
        &interface.ip
    } else {
        &interface.dns
    };
    Some(address.trim()).filter(|a| !a.is_empty())
}

/// How a host is doing, from which its live details and its entry in the bulk read both take
/// their state, so that the two never disagree.
#[derive(Debug, Clone, Copy)]
struct Health {
    availability: Availability,
    /// Its open problems.
    open: usize,
    /// The highest severity of those, none without problems or when none has a severity Zabbix
    /// has.
    highest: Option<Severity>,
}

impl Health {
    /// The health of `host`, whose enabled items are `items` and open problems `problems`.
    fn of(host: &RawHost, items: &[RawItem], problems: &[RawProblem]) -> Health {
        Health {
            availability: availability(host, items),
            open: problems.len(),
            highest: problems.iter().filter_map(severity_of).max(),
        }
    }

    /// A problem when the host is not available or has a High or Disaster problem open, a
    /// warning when it has other problems open or is anything but available, else ok.
    fn state(self) -> DetailState {
        if self.availability == Availability::NotAvailable
            || problem_state(self.highest) == ProblemState::Problem
        {
            DetailState::Problem
        } else if self.availability != Availability::Available || self.open > 0 {
            DetailState::Warning
        } else {
            DetailState::Ok
        }
    }

    /// Why, in a line, in English and Italian: `not available` for a host that is not, else
    /// `2 problems, severity High` with problems open, else `no problems` for an available host,
    /// and its availability for one partly available, unknown or disabled, which is why its state
    /// is a warning.
    fn summary(self) -> Label {
        let n = match (self.availability, self.open) {
            (Availability::NotAvailable, _) => return label("not available", "non disponibile"),
            (Availability::Available, 0) => return label("no problems", "nessun problema"),
            (Availability::PartlyAvailable, 0) => {
                return label("partly available", "parzialmente disponibile");
            }
            (Availability::Unknown, 0) => {
                return label("availability unknown", "disponibilità sconosciuta");
            }
            (Availability::Disabled, 0) => return label("disabled", "disabilitato"),
            (_, open) => open,
        };
        let (en, it) = if n == 1 {
            ("problem", "problema")
        } else {
            ("problems", "problemi")
        };
        match self.highest.map(severity_names) {
            Some((highest_en, highest_it)) => label(
                &format!("{n} {en}, severity {highest_en}"),
                &format!("{n} {it}, gravità {highest_it}"),
            ),
            None => label(&format!("{n} {en}"), &format!("{n} {it}")),
        }
    }
}

/// The bulk read's entry for the asset of `reference`, whose host, with its enabled items and
/// open problems, is `read`: the state of its live details and their summary.
fn entry(reference: String, read: &HostRead) -> Entry {
    let health = Health::of(&read.host, &read.items, &read.problems);
    Entry {
        reference,
        state: health.state(),
        summary: Some(health.summary()),
        remote_access: None,
    }
}

/// The most fields the live details have, though the contract allows 40: a core older than typed
/// values takes an answer with more than 20 as no answer. Whether they fit in the answer's 64 KiB
/// beside the problems and measures is [`within_the_answer`]'s to see.
const MOST_FIELDS: usize = 20;
/// The longest value of a field, in characters, that the contract allows.
const LONGEST_VALUE: usize = hd_addon_sdk::live_details::MAX_VALUE;

/// `value`, cut to `most` characters with an ellipsis when it is longer, as an inventory field
/// written by a software list, a problem's name or a label with a volume's name may be.
pub(crate) fn at_most(value: &str, most: usize) -> String {
    if value.chars().count() <= most {
        return value.to_owned();
    }
    let mut cut: String = value.chars().take(most - 1).collect();
    cut.push('…');
    cut
}

/// The live details of `host`, whose enabled items are `items`, open problems `problems`,
/// enabled items filling its inventory those with the `inventory_link` numbers `links` and items
/// of standard measures and of `table`'s rows `measured`, with links into the frontend at
/// `frontend`. The text fields of the rows come after the host's availability and main
/// interface, then the inventory's fields that items fill, in Zabbix's order, as many as
/// [`MOST_FIELDS`] leaves room for, its OS as the standard measure `os` unless a row gives it.
fn describe(
    frontend: &str,
    host: &RawHost,
    items: &[RawItem],
    problems: &[RawProblem],
    links: &[u8],
    measured: &[RawMeasureItem],
    table: &ItemTable,
) -> TypedDetails {
    let health = Health::of(host, items, problems);
    let mut details = TypedDetails::new(health.state()).field(Field::new_in(
        label("Availability", "Disponibilità"),
        health.availability.value(),
    ));
    if let Some(address) = main_interface(host) {
        details = details.field(Field::new(
            label("Main interface", "Interfaccia principale"),
            address,
        ));
    }
    let rows_from = details.fields.len();
    let (measures, times, fields) = measures::of(measured, &trigger_severities(problems), table);
    let os_given = fields
        .iter()
        .any(|field| field.standard_measure == Some(StandardMeasure::os()));
    details.fields.extend(
        fields
            .into_iter()
            .take(MOST_FIELDS.saturating_sub(rows_from)),
    );
    let room = MOST_FIELDS.saturating_sub(details.fields.len());
    for (field, value) in inventory::filled_by_items(&host.inventory_mode, &host.inventory, links)
        .into_iter()
        .filter(|(field, _)| !(os_given && *field == inventory::OS))
        .take(room)
    {
        let shown = Field::new(label(field.en, field.it), at_most(value, LONGEST_VALUE));
        details = details.field(if field == inventory::OS {
            shown.standard_measure(StandardMeasure::os())
        } else {
            shown
        });
    }

    (details.problems, details.problems_total) = listed_problems(frontend, problems);
    (details.measures, details.times) = (measures, times);

    let host_id = &host.hostid;
    let details = details
        .link(Link::new(
            label("Host in Zabbix", "Host in Zabbix"),
            format!("{frontend}/hostinventories.php?hostid={host_id}"),
        ))
        .link(Link::new(
            label("Problems in Zabbix", "Problemi in Zabbix"),
            format!(
                "{frontend}/zabbix.php?action=problem.view&filter_set=1&hostids%5B%5D={host_id}"
            ),
        ));
    within_the_answer(details, rows_from)
}

/// `details` within the contract's 64 KiB, whose fields from `rows_from` on are the table's rows'
/// then the inventory's. The contract's other limits count characters, so that texts at their
/// longest in characters of several bytes, or that JSON escapes, may not fit together: the least
/// useful are left out until they do, those fields first, from the last, then the measures
/// other than the CPU and the memory, as [`measures::of`] leaves them out, then the problems,
/// from the least bad, with how many are open. The host's availability and main interface, its
/// CPU and memory, the times, at most 10 of 100 characters, and the links stay.
fn within_the_answer(mut details: TypedDetails, rows_from: usize) -> TypedDetails {
    // Live details are always JSON; were they not, the SDK would refuse them whatever is left out.
    while let Ok(json) = serde_json::to_vec(&details)
        && json.len() > MAX_ANSWER_BYTES
    {
        if details.fields.len() > rows_from {
            details.fields.pop();
        } else if let Some(least) = measures::least_worth_measure(&details.measures) {
            details.measures.remove(least);
        } else if !details.problems.is_empty() {
            let listed = u32::try_from(details.problems.len()).unwrap_or(u32::MAX);
            details.problems_total.get_or_insert(listed);
            details.problems.pop();
        } else {
            break;
        }
    }
    details
}

/// The severity of `problem`, none for a number Zabbix does not have.
fn severity_of(problem: &RawProblem) -> Option<Severity> {
    problem
        .severity
        .parse()
        .ok()
        .and_then(Severity::from_number)
}

/// A problem when High or Disaster, else a warning: of a problem listed, of the host it is open
/// on and of a measure its trigger uses.
fn problem_state(severity: Option<Severity>) -> ProblemState {
    if severity.is_some_and(|s| s >= Severity::High) {
        ProblemState::Problem
    } else {
        ProblemState::Warning
    }
}

/// The open problems as the live details list them, worst first and, of one severity, the latest
/// first, as many as the contract allows, with how many are open when that is more: each by its
/// name, cut to the contract's length, with its severity by Zabbix's default names in English and
/// Italian (none for one Zabbix does not have), when it started and a link to its event in the
/// frontend at `frontend`, without the labels and serial numbers of Windows's volumes. A problem
/// without a name, which agents could not tell from another, is counted but not listed.
fn listed_problems(frontend: &str, problems: &[RawProblem]) -> (Vec<Problem>, Option<u32>) {
    let number = |text: &str| text.trim().parse::<i64>().ok();
    let mut sorted: Vec<&RawProblem> = problems.iter().collect();
    sorted
        .sort_by_key(|p| std::cmp::Reverse((severity_of(p), number(&p.clock), number(&p.eventid))));
    let listed: Vec<Problem> = sorted
        .into_iter()
        // Zabbix writes a file system's name into its problems' names, with Windows's volume
        // label and serial number.
        .filter_map(|p| {
            let name = measures::without_volume_labels(&p.name);
            let name = name.trim();
            (!name.is_empty()).then(|| (p, at_most(name, MAX_PROBLEM_NAME)))
        })
        .take(MAX_PROBLEMS)
        .map(|(p, name)| {
            let severity = severity_of(p);
            let mut listed = Problem::new(name, problem_state(severity));
            if let Some(severity) = severity {
                listed = listed.severity_in(severity_label(severity));
            }
            if let Some(since) = number(&p.clock)
                .and_then(|clock| OffsetDateTime::from_unix_timestamp(clock).ok())
                .and_then(measures::instant)
            {
                listed = listed.since(since);
            }
            // Ids are numbers: anything else would make a link to another page.
            let ids = [&p.objectid, &p.eventid];
            if ids
                .iter()
                .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            {
                listed = listed.url(format!(
                    "{frontend}/tr_events.php?triggerid={}&eventid={}",
                    p.objectid, p.eventid
                ));
            }
            listed
        })
        .collect();
    let total =
        (problems.len() > listed.len()).then(|| u32::try_from(problems.len()).unwrap_or(u32::MAX));
    (listed, total)
}

/// The state an open problem of `severity` gives a measure whose item its trigger uses, as it
/// gives the problem itself.
pub(crate) fn measure_state(severity: Severity) -> DetailState {
    match problem_state(Some(severity)) {
        ProblemState::Problem => DetailState::Problem,
        _ => DetailState::Warning,
    }
}

/// The severity of the worst open problem of each trigger, by its id. A severity Zabbix does not
/// have counts as the lowest, so that the items the trigger uses still have a warning.
fn trigger_severities(problems: &[RawProblem]) -> HashMap<String, Severity> {
    let mut worst: HashMap<String, Severity> = HashMap::new();
    for problem in problems.iter().filter(|p| !p.objectid.is_empty()) {
        let severity = severity_of(problem).unwrap_or(Severity::NotClassified);
        worst
            .entry(problem.objectid.clone())
            .and_modify(|w| *w = (*w).max(severity))
            .or_insert(severity);
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host(value: Value) -> RawHost {
        serde_json::from_value(value).unwrap()
    }

    /// The live details of a host with no item of a standard measure.
    fn describe(
        frontend: &str,
        host: &RawHost,
        items: &[RawItem],
        problems: &[RawProblem],
        links: &[u8],
    ) -> TypedDetails {
        super::describe(
            frontend,
            host,
            items,
            problems,
            links,
            &[],
            &ItemTable::default(),
        )
    }

    fn items(value: Value) -> Vec<RawItem> {
        serde_json::from_value(value).unwrap()
    }

    fn problems(value: Value) -> Vec<RawProblem> {
        serde_json::from_value(value).unwrap()
    }

    fn fields(details: &TypedDetails) -> Vec<(String, String, String)> {
        details
            .fields
            .iter()
            .map(|f| {
                (
                    f.label["en"].clone(),
                    f.label["it"].clone(),
                    f.value["en"].clone(),
                )
            })
            .collect()
    }

    /// A host as Zabbix 7.0 answers `host.get` with an agent interface (the main one, through its
    /// IP) and an SNMP one, the inventory's OS that an item fills, items using the agent
    /// interface and two open problems, which are listed rather than counted in fields.
    #[test]
    fn a_host_s_details_have_its_availability_problems_interface_os_and_links() {
        let srv = host(json!({
            "hostid": "10683", "status": "0", "active_available": "0", "inventory_mode": "1",
            "interfaces": [
                {"interfaceid": "31", "type": "2", "main": "1", "useip": "0",
                 "ip": "", "dns": "switch.brightfield.example.com", "available": "0"},
                {"interfaceid": "30", "type": "1", "main": "1", "useip": "1",
                 "ip": "192.0.2.10", "dns": "srv-01.brightfield.example.com", "available": "1"}
            ],
            "inventory": {"os": " Linux 6.1 "}
        }));
        let details = describe(
            "https://zabbix.example.com",
            &srv,
            &items(json!([{"itemid": "5", "interfaceid": "30", "type": "0"}])),
            &problems(json!([
                {"eventid": "901", "objectid": "401", "clock": "1796340000", "severity": "2",
                 "name": "Linux: Number of installed packages has been changed"},
                {"eventid": "902", "objectid": "402", "clock": "1796330000", "severity": "3",
                 "name": "Linux: Zabbix agent is not available (for 3m)"}
            ])),
            &[inventory::OS.link],
        );
        assert_eq!(details.state, DetailState::Warning, "an Average problem");
        assert_eq!(
            fields(&details),
            [
                (
                    "Availability".into(),
                    "Disponibilità".into(),
                    "Available".into()
                ),
                (
                    "Main interface".into(),
                    "Interfaccia principale".into(),
                    "192.0.2.10".into()
                ),
                ("OS".into(), "OS".into(), "Linux 6.1".into()),
            ]
        );
        // The OS, which another add-on may give too, as the standard measure.
        assert_eq!(
            details.fields[2].standard_measure,
            Some(StandardMeasure::os())
        );
        assert_eq!(
            details
                .problems
                .iter()
                .map(|p| (
                    p.name.as_str(),
                    p.severity
                        .as_ref()
                        .map(|s| (s["en"].as_str(), s["it"].as_str()))
                ))
                .collect::<Vec<_>>(),
            [
                (
                    "Linux: Zabbix agent is not available (for 3m)",
                    Some(("Average", "Media"))
                ),
                (
                    "Linux: Number of installed packages has been changed",
                    Some(("Warning", "Bassa"))
                ),
            ]
        );
        assert_eq!(
            details
                .links
                .iter()
                .map(|l| (
                    l.label["en"].as_str(),
                    l.label["it"].as_str(),
                    l.url.as_str()
                ))
                .collect::<Vec<_>>(),
            [
                (
                    "Host in Zabbix",
                    "Host in Zabbix",
                    "https://zabbix.example.com/hostinventories.php?hostid=10683"
                ),
                (
                    "Problems in Zabbix",
                    "Problemi in Zabbix",
                    "https://zabbix.example.com/zabbix.php?action=problem.view&filter_set=1&hostids%5B%5D=10683"
                ),
            ]
        );
    }

    fn interface(id: &str, kind: &str, available: &str) -> Value {
        json!({"interfaceid": id, "type": kind, "main": "1", "useip": "1",
               "ip": format!("198.51.100.{id}"), "dns": "", "available": available})
    }

    /// The availability, and the state with no problem, of a monitored host with these
    /// interfaces, active checks availability and enabled items `(interface, type)`.
    fn availability_of(
        interfaces: &[Value],
        active: &str,
        enabled: &[(&str, &str)],
    ) -> (Label, DetailState) {
        let host = host(
            json!({"hostid": "1", "status": "0", "active_available": active,
                               "interfaces": interfaces, "inventory": []}),
        );
        let items: Vec<RawItem> = enabled
            .iter()
            .map(|(interface, kind)| RawItem {
                interfaceid: interface.to_string(),
                kind: kind.to_string(),
                ..RawItem::default()
            })
            .collect();
        let details = describe("https://zabbix.example.com", &host, &items, &[], &[]);
        // The bulk read's entry agrees with the live details.
        let read = HostRead {
            host,
            items,
            problems: vec![],
        };
        assert_eq!(entry("1@x".into(), &read).state, details.state);
        (details.fields[0].value.clone(), details.state)
    }

    /// A monitored host's interfaces, the availability of its active checks and its enabled
    /// items, with the availability and state it should have.
    struct Case {
        what: &'static str,
        interfaces: Vec<Value>,
        active: &'static str,
        /// `(interface, item type)`.
        enabled: Vec<(&'static str, &'static str)>,
        /// In English and in Italian.
        availability: (&'static str, &'static str),
        state: DetailState,
    }

    #[test]
    fn the_availability_counts_the_interfaces_enabled_items_use_and_the_active_checks() {
        use DetailState::*;
        let cases = [
            Case {
                what: "no interface",
                interfaces: vec![],
                active: "0",
                enabled: vec![],
                availability: ("Unknown", "Sconosciuto"),
                state: Warning,
            },
            Case {
                what: "polled and answering",
                interfaces: vec![interface("1", "1", "1")],
                active: "0",
                enabled: vec![("1", "0")],
                availability: ("Available", "Disponibile"),
                state: Ok,
            },
            Case {
                what: "an SNMP interface no item uses is left out",
                interfaces: vec![interface("1", "1", "1"), interface("2", "2", "0")],
                active: "0",
                enabled: vec![("1", "0")],
                availability: ("Available", "Disponibile"),
                state: Ok,
            },
            Case {
                what: "the only polled interface does not answer",
                interfaces: vec![interface("1", "1", "2"), interface("2", "2", "0")],
                active: "0",
                enabled: vec![("1", "0")],
                availability: ("Not available", "Non disponibile"),
                state: Problem,
            },
            Case {
                what: "one of two polled interfaces does not answer",
                interfaces: vec![interface("1", "1", "1"), interface("2", "2", "2")],
                active: "0",
                enabled: vec![("1", "0"), ("2", "20")],
                availability: ("Partly available", "Parzialmente disponibile"),
                state: Warning,
            },
            Case {
                what: "one polled interface does not answer, the other is unknown",
                interfaces: vec![interface("1", "1", "2"), interface("2", "2", "0")],
                active: "0",
                enabled: vec![("1", "0"), ("2", "20")],
                availability: ("Partly available", "Parzialmente disponibile"),
                state: Warning,
            },
            Case {
                what: "no enabled item: every interface counts",
                interfaces: vec![interface("1", "1", "1"), interface("2", "4", "0")],
                active: "0",
                enabled: vec![],
                availability: ("Unknown", "Sconosciuto"),
                state: Warning,
            },
            Case {
                what: "not polled yet",
                interfaces: vec![interface("1", "1", "0")],
                active: "0",
                enabled: vec![("1", "0")],
                availability: ("Unknown", "Sconosciuto"),
                state: Warning,
            },
            Case {
                what: "active checks only, whose heartbeat stopped",
                interfaces: vec![],
                active: "2",
                enabled: vec![("0", "7")],
                availability: ("Not available", "Non disponibile"),
                state: Problem,
            },
            Case {
                what: "active checks answering beside an agent interface no item uses",
                interfaces: vec![interface("1", "1", "0")],
                active: "1",
                enabled: vec![("0", "7")],
                availability: ("Available", "Disponibile"),
                state: Ok,
            },
            Case {
                what: "the active checks' availability without an active check is left out",
                interfaces: vec![interface("1", "1", "1")],
                active: "2",
                enabled: vec![("1", "0"), ("0", "2")],
                availability: ("Available", "Disponibile"),
                state: Ok,
            },
        ];
        for case in cases {
            let (en, it) = case.availability;
            assert_eq!(
                availability_of(&case.interfaces, case.active, &case.enabled),
                (label(en, it), case.state),
                "{}",
                case.what
            );
        }
    }

    #[test]
    fn a_disabled_host_is_a_warning_and_a_high_or_disaster_problem_a_problem() {
        let disabled = host(
            json!({"hostid": "7", "status": "1", "active_available": "0",
                                   "interfaces": [interface("1", "1", "0")], "inventory": []}),
        );
        let details = describe("https://zabbix.example.com", &disabled, &[], &[], &[]);
        assert_eq!(
            (details.state, &details.fields[0].value),
            (DetailState::Warning, &label("Disabled", "Disabilitato"))
        );

        let answering = host(
            json!({"hostid": "7", "status": "0", "active_available": "0",
                                    "interfaces": [interface("1", "1", "1")], "inventory": []}),
        );
        let polled = items(json!([{"interfaceid": "1", "type": "0"}]));
        use ProblemState::{Problem as Bad, Warning as Poor};
        for (severities, state, worst) in [
            (vec!["0"], DetailState::Warning, (Poor, "Not classified")),
            (vec!["1", "3"], DetailState::Warning, (Poor, "Average")),
            (vec!["2", "4"], DetailState::Problem, (Bad, "High")),
            (vec!["5", "1"], DetailState::Problem, (Bad, "Disaster")),
        ] {
            let open: Vec<RawProblem> = severities
                .iter()
                .map(|s| RawProblem {
                    severity: s.to_string(),
                    name: format!("A problem of severity {s}"),
                    ..RawProblem::default()
                })
                .collect();
            let details = describe(
                "https://zabbix.example.com",
                &answering,
                &polled,
                &open,
                &[],
            );
            assert_eq!(details.state, state, "{severities:?}");
            // The worst problem first, a problem when High or Disaster, else a warning.
            let first = &details.problems[0];
            assert_eq!(
                (
                    first.state,
                    first.severity.as_ref().map(|s| s["en"].as_str())
                ),
                (worst.0, Some(worst.1)),
                "{severities:?}"
            );
            assert_eq!(details.problems.len(), open.len());
        }
    }

    /// A problem's severity is given in English and in Italian, each of Zabbix's six built-in
    /// severities as its frontend words it in each language; one Zabbix does not have is
    /// given as none, as it was before.
    #[test]
    fn a_problem_s_severity_is_given_in_english_and_italian() {
        let answering = host(
            json!({"hostid": "7", "status": "0", "active_available": "0",
                    "interfaces": [interface("1", "1", "1")], "inventory": []}),
        );
        let polled = items(json!([{"interfaceid": "1", "type": "0"}]));
        for (number, given) in [
            (
                "0",
                json!({"en": "Not classified", "it": "Non classificato"}),
            ),
            ("1", json!({"en": "Information", "it": "Informazioni"})),
            ("2", json!({"en": "Warning", "it": "Bassa"})),
            ("3", json!({"en": "Average", "it": "Media"})),
            ("4", json!({"en": "High", "it": "Alta"})),
            ("5", json!({"en": "Disaster", "it": "Disastro"})),
            ("6", Value::Null),
            ("high", Value::Null),
        ] {
            let open = [RawProblem {
                severity: number.to_owned(),
                name: "Disk full".to_owned(),
                ..RawProblem::default()
            }];
            let details = describe(
                "https://zabbix.example.com",
                &answering,
                &polled,
                &open,
                &[],
            );
            let answered = details.answer().expect("within the contract");
            let answered: Value = serde_json::from_slice(&answered).unwrap();
            assert_eq!(answered["problems"][0]["severity"], given, "{number}");
        }
    }

    /// The live details of the recorded host with this id, read as the core reads them, as
    /// English label and value, with the calls made to Zabbix.
    async fn recorded_details(id: &str) -> (Vec<(String, String)>, Vec<(String, Value)>) {
        use crate::zabbix::recorded;
        let (zabbix, calls) =
            crate::zabbix::stub(|method, params| recorded::answer(&recorded::ALL, method, params))
                .await;
        let read = details(zabbix)
            .of(&format!("{id}@brightfield"))
            .await
            .unwrap()
            .expect("a recorded host");
        let shown = fields(&read)
            .into_iter()
            .map(|(en, _, value)| (en, value))
            .collect();
        let calls = calls.lock().unwrap().clone();
        (shown, calls)
    }

    /// The live details of the recorded host with this id as the add-on answers them to the core,
    /// once the SDK has checked them against the contract.
    async fn recorded_answer(id: &str) -> Value {
        recorded_answer_with(id, ItemTable::default()).await
    }

    /// The same, read with the rows of `table`.
    async fn recorded_answer_with(id: &str, table: ItemTable) -> Value {
        use crate::zabbix::recorded;
        let (zabbix, _) =
            crate::zabbix::stub(|method, params| recorded::answer(&recorded::ALL, method, params))
                .await;
        let read = details(zabbix)
            .with_items(table)
            .of(&format!("{id}@oakmont"))
            .await
            .unwrap()
            .expect("a recorded host");
        serde_json::from_slice(&read.answer().expect("within the contract")).unwrap()
    }

    /// The table of items of `toml`, a configuration file or the part of one with the table.
    fn table(toml: &str) -> ItemTable {
        ItemTable::from_toml(toml).unwrap()
    }

    /// The table of `zabbix.example.toml`, for a NAS with a community template, read as the
    /// add-on reads its configuration at start.
    fn example_table() -> ItemTable {
        let secret = |name: &str| (!name.ends_with("_FILE")).then(|| "secret".to_owned());
        crate::config::Config::parse(
            std::path::Path::new("zabbix.example.toml"),
            include_str!("../zabbix.example.toml"),
            secret,
        )
        .expect("the example is a valid configuration")
        .live_details_items
    }

    /// A NAS with a community template, whose keys are its own and have no `component` tag,
    /// read with the table of the example configuration: its CPU usage as the standard measure
    /// `cpu`, in the place of the average of its CPUs that Zabbix's SNMP keys give; each volume's
    /// free share as the share used; its temperatures and fan speed, the disks in their order,
    /// the hot one a warning, as an open Average problem's trigger uses its item; its disks'
    /// health as text fields, before the inventory's; and when it started, from its uptime. The
    /// fourth disk, whose temperature is not supported and whose health has no value, shows
    /// neither.
    #[tokio::test]
    async fn a_nas_with_a_community_template_shows_its_items_as_the_table_says() {
        let nas = recorded_answer_with("10773", example_table()).await;
        let label = |en: &str, it: &str| json!({"en": en, "it": it});
        let same = |text: &str| label(text, text);
        let at = "2026-12-04T01:56:30Z";
        assert_eq!(
            nas["measures"],
            json!([
                {"label": same("CPU"), "value": 7.5, "unit": "percent", "measure": "cpu",
                 "as_of": "2026-12-04T01:56:00Z"},
                {"label": label("Volume 1 used", "Volume 1 usato"), "value": 57,
                 "unit": "percent", "as_of": "2026-12-04T01:55:00Z"},
                {"label": label("Volume 2 used", "Volume 2 usato"), "value": 11.5,
                 "unit": "percent", "as_of": "2026-12-04T01:55:00Z"},
                {"label": label("CPU temperature", "Temperatura CPU"), "value": 48,
                 "unit": "celsius", "as_of": at},
                {"label": label("Disk 1 temperature", "Temperatura disco 1"), "value": 36,
                 "unit": "celsius", "as_of": at},
                {"label": label("Disk 2 temperature", "Temperatura disco 2"), "value": 37,
                 "unit": "celsius", "as_of": at},
                {"label": label("Disk 3 temperature", "Temperatura disco 3"), "value": 52,
                 "unit": "celsius", "state": "warning", "as_of": at},
                {"label": same("System fan 1: speed"), "value": 1205, "unit": "rpm",
                 "as_of": at},
            ])
        );
        assert_eq!(
            nas["times"],
            json!([{"label": label("Started", "Avviato"), "at": "2026-11-18T01:56:30Z",
                    "measure": "boot", "as_of": at}])
        );
        let disk = |n: u8| {
            json!({"label": label(&format!("Disk {n} health"), &format!("Salute disco {n}")),
                   "value": "GOOD", "as_of": "2026-12-04T01:50:00Z"})
        };
        let fields = nas["fields"].as_array().unwrap();
        assert_eq!(fields[2..5], [disk(1), disk(2), disk(3)]);
        let labels: Vec<&str> = fields
            .iter()
            .map(|f| f["label"]["en"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            [
                "Availability",
                "Main interface",
                "Disk 1 health",
                "Disk 2 health",
                "Disk 3 health",
                "OS",
                "Hardware",
                "Software",
                "Vendor"
            ]
        );
    }

    /// The items of the table's rows, and of their maximums, are asked in the same call as those
    /// of the standard measures, with their names: the live details still ask Zabbix five times.
    #[tokio::test]
    async fn the_rows_items_are_asked_with_those_of_the_standard_measures() {
        use crate::zabbix::recorded;
        let (zabbix, calls) =
            crate::zabbix::stub(|method, params| recorded::answer(&recorded::ALL, method, params))
                .await;
        let rows = table(
            r#"
            [[live_details.items]]
            key = "SysVolumeFreeSizeEX[*]"
            as = "measure"
            unit = "bytes"
            max_key = "SysVolumeTotalSizeEX[*]"
            label = "Volume $1"

            [[live_details.items]]
            key = "system.cpu.util"
            as = "measure"
            unit = "percent"
            "#,
        );
        details(zabbix)
            .with_items(rows)
            .of("10773@brightfield")
            .await
            .unwrap()
            .expect("a recorded host");
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 5);
        let (_, measured) = calls
            .iter()
            .find(|(method, params)| method == "item.get" && params["search"].is_object())
            .expect("the items of standard measures and rows");
        let keys = measured["search"]["key_"].as_array().unwrap();
        assert_eq!(
            keys[keys.len() - 2..],
            [json!("SysVolumeFreeSizeEX"), json!("SysVolumeTotalSizeEX")]
        );
        assert_eq!(
            keys.iter()
                .filter(|k| **k == json!("system.cpu.util"))
                .count(),
            1
        );
        assert_eq!(
            measured["output"],
            json!([
                "key_",
                "type",
                "delay",
                "status",
                "state",
                "lastvalue",
                "lastclock",
                "name",
                "name_resolved",
                "inventory_link"
            ])
        );

        let (_, calls) = recorded_details("10773").await;
        let (_, measured) = calls
            .iter()
            .find(|(method, params)| method == "item.get" && params["search"].is_object())
            .unwrap();
        assert_eq!(
            measured["output"],
            json!([
                "key_",
                "type",
                "delay",
                "status",
                "state",
                "lastvalue",
                "lastclock"
            ])
        );
    }

    /// An item that fills a field of the inventory that never leaves the add-on, a serial number
    /// or a MAC address, is not shown by a row that matches it, with `*` or by its whole key, as
    /// the inventory's fields are not; the other items of the row are.
    #[tokio::test]
    async fn a_row_never_shows_an_item_filling_a_serial_number_or_a_mac_address() {
        let nas = recorded_answer_with(
            "10773",
            table(
                r#"
                [[live_details.items]]
                key = "SysInfoEX[*]"
                as = "text"
                label = "System $1"

                [[live_details.items]]
                key = "nas.serial"
                as = "text"

                [[live_details.items]]
                key = "nas.firmware"
                as = "text"
                "#,
            ),
        )
        .await;
        let fields: Vec<(&str, &str)> = nas["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                // The availability's value is in English and Italian, the others' as Zabbix has it.
                let value = &f["value"];
                (
                    f["label"]["en"].as_str().unwrap(),
                    value.get("en").unwrap_or(value).as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            fields[2..4],
            [
                ("System firmware", "5.2.3.3006"),
                ("Firmware version", "5.2.3.3006 build 20250108"),
            ]
        );
        let answer = nas.to_string();
        assert!(!answer.contains("Q22B0F8814"), "{answer}");
        assert!(
            !answer.to_lowercase().contains("02:00:5e:10:2a:7c"),
            "{answer}"
        );
    }

    /// Without a table, the NAS shows only what Zabbix's official keys give: the average of its
    /// CPUs over SNMP, and nothing of its template's own keys.
    #[tokio::test]
    async fn without_a_table_a_nas_shows_only_the_standard_keys() {
        let nas = recorded_answer("10773").await;
        assert_eq!(
            nas["measures"],
            json!([{"label": {"en": "CPU", "it": "CPU"}, "value": 50, "unit": "percent",
                    "measure": "cpu", "as_of": "2026-12-04T01:56:30Z"}])
        );
        assert_eq!(nas.get("times"), None);
    }

    /// A volume shown as a bar of the bytes used out of its size, from its free bytes and the
    /// item `max_key` names with the parameter the key's `*` matched, as of the older of the
    /// two; and a time read as a Unix time.
    #[tokio::test]
    async fn a_row_with_a_max_key_shows_a_bar_of_the_maximum_less_the_value() {
        let nas = recorded_answer_with(
            "10773",
            table(
                r#"
                [[live_details.items]]
                key = "SysVolumeFreeSizeEX[*]"
                as = "measure"
                unit = "bytes"
                complement = true
                max_key = "SysVolumeTotalSizeEX[*]"
                label = "Volume $1"
                measure = "volume:DataVol$1"
                "#,
            ),
        )
        .await;
        assert_eq!(
            nas["measures"][1],
            json!({"label": {"en": "Volume 1", "it": "Volume 1"}, "value": 6821141654078_i64,
                   "unit": "bytes", "max": 11966915182592_i64, "measure": "volume:datavol1",
                   "as_of": "2026-12-04T01:50:00Z"})
        );
    }

    /// A Windows PC with the template "Windows by Zabbix agent": its CPU and memory utilization,
    /// each drive as a bar of its used bytes out of its size, and when it started, from its
    /// uptime, each as of its item's latest value. The drive of a High problem's trigger is a
    /// problem, the memory of an Average one's a warning; E:, whose item is not supported, and
    /// F:, whose item is disabled, are left out.
    #[tokio::test]
    async fn a_windows_agent_host_answers_cpu_memory_each_drive_and_boot() {
        let pc = recorded_answer("10772").await;
        let label = |en: &str, it: &str| json!({"en": en, "it": it});
        assert_eq!(
            pc["measures"],
            json!([
                {"label": label("CPU", "CPU"), "value": 12.4818, "unit": "percent",
                 "measure": "cpu", "as_of": "2026-12-04T01:56:20Z"},
                {"label": label("Memory", "Memoria"), "value": 71.2, "unit": "percent",
                 "state": "warning", "measure": "memory", "as_of": "2026-12-04T01:56:10Z"},
                {"label": label("Volume C:", "Volume C:"), "value": 223750354259_i64,
                 "unit": "bytes", "max": 511101108224_i64, "measure": "volume:C:",
                 "as_of": "2026-12-04T01:54:00Z"},
                {"label": label("Volume D:", "Volume D:"), "value": 965194967921_i64,
                 "unit": "bytes", "max": 1000202039296_i64, "state": "problem",
                 "measure": "volume:D:", "as_of": "2026-12-04T01:55:00Z"},
            ])
        );
        assert_eq!(
            pc["times"],
            json!([{"label": label("Started", "Avviato"), "at": "2026-11-20T01:56:30Z",
                    "measure": "boot", "as_of": "2026-12-04T01:56:30Z"}])
        );
    }

    /// A Linux server read over SNMP: the average of its CPUs, as of the oldest of their values,
    /// leaving out the one not supported; its memory; its file systems named by their items'
    /// `filesystem` tags, `/` as a bar of its size and `/var`, whose size no item gives, as a
    /// percentage; and when it started by the hardware's uptime rather than the SNMP agent's.
    /// `/backup`, whose item is disabled, and `/srv`, whose item has no value, are left out.
    #[tokio::test]
    async fn an_snmp_host_answers_the_average_of_its_cpus() {
        let server = recorded_answer("10775").await;
        let label = |en: &str, it: &str| json!({"en": en, "it": it});
        assert_eq!(
            server["measures"],
            json!([
                {"label": label("CPU", "CPU"), "value": 25, "unit": "percent",
                 "measure": "cpu", "as_of": "2026-12-04T01:55:40Z"},
                {"label": label("Memory", "Memoria"), "value": 38.25, "unit": "percent",
                 "measure": "memory", "as_of": "2026-12-04T01:55:30Z"},
                {"label": label("Volume /", "Volume /"), "value": 2288450181169_i64,
                 "unit": "bytes", "max": 4000787030016_i64, "measure": "volume:/",
                 "as_of": "2026-12-04T01:55:00Z"},
                {"label": label("Volume /var", "Volume /var"), "value": 12, "unit": "percent",
                 "measure": "volume:/var", "as_of": "2026-12-04T01:55:00Z"},
            ])
        );
        assert_eq!(
            server["times"],
            json!([{"label": label("Started", "Avviato"), "at": "2026-11-18T01:56:30Z",
                    "measure": "boot", "as_of": "2026-12-04T01:56:30Z"}])
        );
        assert_eq!(server.get("problems"), None);
    }

    /// A firewall with the template "FreeBSD by Zabbix agent": when it started by
    /// `system.boottime` rather than its uptime, its memory, of which it gives no utilization, as
    /// a bar of the bytes used, its total less those available, and its file system without a
    /// size as a percentage; no CPU, of which it gives only the share of each mode such as idle.
    #[tokio::test]
    async fn a_host_answers_when_it_started_by_its_boot_time_before_its_uptime() {
        let firewall = recorded_answer("10776").await;
        let label = |en: &str, it: &str| json!({"en": en, "it": it});
        assert_eq!(
            firewall["measures"],
            json!([
                {"label": label("Memory", "Memoria"), "value": 2147483648_i64, "unit": "bytes",
                 "max": 8589934592_i64, "measure": "memory", "as_of": "2026-12-04T01:56:30Z"},
                {"label": label("Volume /", "Volume /"), "value": 23.5, "unit": "percent",
                 "measure": "volume:/", "as_of": "2026-12-04T01:55:00Z"},
            ])
        );
        assert_eq!(
            firewall["times"],
            json!([{"label": label("Started", "Avviato"), "at": "2026-12-04T01:55:28Z",
                    "measure": "boot", "as_of": "2026-12-04T01:56:00Z"}])
        );
    }

    /// A Windows PC read over SNMP, which names each file system, and so the problems of its
    /// triggers, with the volume's label and serial number: neither is anywhere in the answer,
    /// the problem's name reading the volume as `C:\`, and the drive's root is the volume `C:`
    /// while a folder a volume is mounted in is one of its own.
    #[tokio::test]
    async fn a_windows_host_over_snmp_answers_no_volume_label_or_serial_number() {
        let pc = recorded_answer("10777").await;
        let label = |text: &str| json!({"en": text, "it": text});
        assert_eq!(
            pc["problems"],
            json!([{
                "name": r"Windows: FS [C:\]: Space is critically low (used > 90%, total 465.1GB)",
                "state": "problem", "severity": {"en": "High", "it": "Alta"},
                "since": "2026-12-03T23:53:20Z",
                "url": "https://zabbix.example.com/tr_events.php?triggerid=34001&eventid=88201"
            }])
        );
        assert_eq!(
            pc["measures"],
            json!([
                {"label": label("Volume C:"), "value": 465445731697_i64, "unit": "bytes",
                 "max": 499405291520_i64, "state": "problem", "measure": "volume:C:",
                 "as_of": "2026-12-04T01:55:00Z"},
                {"label": label(r"Volume C:\mnt\data\"), "value": 41, "unit": "percent",
                 "measure": r"volume:c:\mnt\data", "as_of": "2026-12-04T01:55:00Z"},
            ])
        );
        let answer = pc.to_string();
        for hidden in ["Label", "System", "Serial", "1a2b3c4d", "9e8d7c6b"] {
            assert!(!answer.contains(hidden), "{hidden} in {answer}");
        }
    }

    /// The Windows PC's open problems, worst first and, of one severity, the latest first, each
    /// with its severity in Zabbix's words in English and Italian, when it started and a link to
    /// its event; a problem
    /// when High, else a warning. The fields that counted them are gone.
    #[tokio::test]
    async fn problems_are_listed_worst_first_with_their_severity_and_since() {
        let pc = recorded_answer("10772").await;
        let event = |trigger: &str, event: &str| {
            format!("https://zabbix.example.com/tr_events.php?triggerid={trigger}&eventid={event}")
        };
        assert_eq!(
            pc["problems"],
            json!([
                {"name": "Windows: FS [D:]: Space is critically low (used > 90%, total 931.5GB)",
                 "state": "problem", "severity": {"en": "High", "it": "Alta"},
                 "since": "2026-12-03T23:20:00Z", "url": event("31012", "88002")},
                {"name": "Windows: \"Print Spooler\" (Spooler) is not running",
                 "state": "warning", "severity": {"en": "Average", "it": "Media"},
                 "since": "2026-12-04T01:33:20Z", "url": event("31040", "88003")},
                {"name": "Windows: High memory utilization (>70% for 5m)",
                 "state": "warning", "severity": {"en": "Average", "it": "Media"},
                 "since": "2026-12-04T00:43:20Z", "url": event("31002", "88001")},
            ])
        );
        assert_eq!(pc.get("problems_total"), None);
        assert_eq!(pc["state"], "problem");
        let labels: Vec<&str> = pc["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["label"]["en"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["Availability", "Main interface", "Name"]);
    }

    /// The live details are read in one round of calls to Zabbix, made at once: the items of the
    /// standard measures by the beginnings of their keys, with their tags and triggers, and
    /// without a filter, which `searchByAny` would take as one more way to match.
    #[tokio::test]
    async fn the_live_details_ask_zabbix_once_for_the_items_of_standard_measures() {
        let (_, calls) = recorded_details("10772").await;
        let mut methods: Vec<&str> = calls.iter().map(|(method, _)| method.as_str()).collect();
        methods.sort();
        assert_eq!(
            methods,
            [
                "host.get",
                "item.get",
                "item.get",
                "item.get",
                "problem.get"
            ]
        );
        let (_, measured) = calls
            .iter()
            .find(|(method, params)| method == "item.get" && params["search"].is_object())
            .expect("the items of standard measures");
        assert_eq!(measured["hostids"], json!(["10772"]));
        assert_eq!(
            (&measured["startSearch"], &measured["searchByAny"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(measured.get("filter"), None);
        assert_eq!(measured["selectTriggers"], json!(["triggerid"]));
        assert_eq!(measured["selectPreprocessing"], json!(["type", "params"]));
        let (_, problems) = calls.iter().find(|(m, _)| m == "problem.get").unwrap();
        assert_eq!(
            (&problems["suppressed"], &problems["symptom"]),
            (&json!(false), &json!(false))
        );
    }

    /// An item as `item.get` answers it with its type and preprocessing, enabled and supported,
    /// with the value `value` received `ago` seconds before 2026-12-04T01:56:30Z, and the step that
    /// discards unchanged values with `heartbeat`, if any.
    fn item_received(
        key: &str,
        kind: &str,
        value: &str,
        ago: i64,
        heartbeat: Option<&str>,
    ) -> Value {
        let preprocessing = match heartbeat {
            Some(heartbeat) => json!([{"type": "20", "params": heartbeat}]),
            None => json!([{"type": "1", "params": "100"}]),
        };
        json!({"key_": key, "type": kind, "status": "0", "state": "0", "lastvalue": value,
               "lastclock": (1_796_349_390 - ago).to_string(), "tags": [], "triggers": [],
               "preprocessing": preprocessing})
    }

    /// A value Zabbix discards while unchanged, until its heartbeat has passed, is as of the
    /// latest instant the add-on can vouch for: the newest of when it was received and when the
    /// host's items last received a value, but never more than the heartbeat after it was
    /// received. A heartbeat in a user macro, which `item.get` does not resolve, and a value
    /// without such a step keep when they were received, and so does a host whose values no
    /// longer arrive, but for a value the server calculates, which does not vouch for the host.
    #[test]
    fn a_value_discarded_unchanged_within_its_heartbeat_is_as_of_the_host_s_latest_data() {
        const AGENT: &str = "0";
        const CALCULATED: &str = "15";
        let os = table(
            r#"
            [[live_details.items]]
            key = "system.sw.os"
            as = "text"
            measure = "os"
            label = "OS"
            "#,
        );
        let minutes = |m: i64| m * 60;
        let read = answered_with(
            json!([
                // The host's latest data, received at 01:56:30.
                item_received("system.cpu.util", AGENT, "12.5", 0, None),
                // Within its heartbeat: as of 01:56:30.
                item_received(
                    "system.boottime",
                    AGENT,
                    "1795744590",
                    minutes(30),
                    Some("1h")
                ),
                item_received("system.sw.os", AGENT, "Linux 6.1", minutes(180), Some("1d")),
                // Past its heartbeat: as of 00:56:30, the heartbeat after it was received.
                item_received("vfs.fs.size[/,pused]", AGENT, "61", 0, None),
                item_received(
                    "vfs.fs.size[/,total]",
                    AGENT,
                    "53687091200",
                    minutes(120),
                    Some("1h")
                ),
                // A heartbeat in a macro: as of 01:16:30, when it was received.
                item_received("vfs.fs.size[/srv,pused]", AGENT, "20", 0, None),
                item_received(
                    "vfs.fs.size[/srv,total]",
                    AGENT,
                    "107374182400",
                    minutes(40),
                    Some("{$FS.HEARTBEAT}")
                ),
                // Without such a step: as of 01:41:30, when it was received.
                item_received("vm.memory.util", AGENT, "40", minutes(15), None),
            ]),
            json!([]),
            &os,
        );
        let as_of = |list: &str, measure: &str| {
            read[list]
                .as_array()
                .unwrap()
                .iter()
                .find(|value| value["measure"] == measure)
                .unwrap_or_else(|| panic!("no {measure} in {read}"))["as_of"]
                .clone()
        };
        assert_eq!(as_of("measures", "cpu"), json!("2026-12-04T01:56:30Z"));
        assert_eq!(as_of("times", "boot"), json!("2026-12-04T01:56:30Z"));
        assert_eq!(as_of("fields", "os"), json!("2026-12-04T01:56:30Z"));
        assert_eq!(as_of("measures", "volume:/"), json!("2026-12-04T00:56:30Z"));
        assert_eq!(
            as_of("measures", "volume:/srv"),
            json!("2026-12-04T01:16:30Z")
        );
        assert_eq!(as_of("measures", "memory"), json!("2026-12-04T01:41:30Z"));
        assert_eq!(
            read["times"][0]["at"],
            json!("2026-11-27T01:56:30Z"),
            "the boot time is the value"
        );

        // The host fell silent at 01:36:30; only the server still calculates its memory's use.
        let silent = answered(
            json!([
                item_received("system.cpu.util", AGENT, "12.5", minutes(20), None),
                item_received("vm.memory.util", CALCULATED, "40", 0, None),
                item_received(
                    "system.boottime",
                    AGENT,
                    "1795744590",
                    minutes(40),
                    Some("1h")
                ),
            ]),
            json!([]),
        );
        assert_eq!(silent["times"][0]["as_of"], json!("2026-12-04T01:36:30Z"));
        assert_eq!(
            silent["measures"][1]["as_of"],
            json!("2026-12-04T01:56:30Z")
        );
    }

    /// `item` polled every `delay`, as `item.get` gives an item's update interval.
    fn polled_every(mut item: Value, delay: &str) -> Value {
        item["delay"] = json!(delay);
        item
    }

    /// Zabbix keeps an unchanged value again only at the item's first poll after its heartbeat
    /// has passed, so such a value is vouched for until the heartbeat plus the item's update
    /// interval after it was kept: an item polled hourly with a heartbeat of an hour is still
    /// current an hour and a half after its value was kept, and is as of two hours after it past
    /// both. An interval the add-on cannot read, given by a user macro, flexible or scheduling,
    /// or none for an item that does not poll, leaves the cap at the heartbeat.
    #[test]
    fn a_value_discarded_unchanged_stays_current_until_the_first_poll_after_its_heartbeat() {
        const AGENT: &str = "0";
        const DEPENDENT: &str = "18";
        let os = table(
            r#"
            [[live_details.items]]
            key = "system.sw.os"
            as = "text"
            measure = "os"
            label = "OS"
            "#,
        );
        let minutes = |m: i64| m * 60;
        let read = answered_with(
            json!([
                // The host's latest data, received at 01:56:30.
                item_received("system.cpu.util", AGENT, "12.5", 0, None),
                // Past its heartbeat, within its interval: as of 01:56:30.
                polled_every(
                    item_received(
                        "system.boottime",
                        AGENT,
                        "1795744590",
                        minutes(90),
                        Some("1h"),
                    ),
                    "1h",
                ),
                // Past both: as of 01:26:30, two hours after it was received at 23:26:30.
                polled_every(
                    item_received("system.sw.os", AGENT, "Linux 6.1", minutes(150), Some("1h")),
                    "3600",
                ),
                // An interval in a macro: as of 01:26:30, the heartbeat after it was received.
                item_received("vfs.fs.size[/,pused]", AGENT, "61", 0, None),
                polled_every(
                    item_received(
                        "vfs.fs.size[/,total]",
                        AGENT,
                        "53687091200",
                        minutes(60),
                        Some("30m"),
                    ),
                    "{$VFS.FS.INTERVAL}",
                ),
                // A flexible interval: as of 01:26:30.
                item_received("vfs.fs.size[/srv,pused]", AGENT, "20", 0, None),
                polled_every(
                    item_received(
                        "vfs.fs.size[/srv,total]",
                        AGENT,
                        "107374182400",
                        minutes(60),
                        Some("30m"),
                    ),
                    "1h;10s/1-5,09:00-18:00",
                ),
                // An item that does not poll: as of 01:26:30.
                item_received("vfs.fs.size[/data,pused]", AGENT, "30", 0, None),
                polled_every(
                    item_received(
                        "vfs.fs.size[/data,total]",
                        DEPENDENT,
                        "214748364800",
                        minutes(60),
                        Some("30m"),
                    ),
                    "0",
                ),
            ]),
            json!([]),
            &os,
        );
        let as_of = |list: &str, measure: &str| {
            read[list]
                .as_array()
                .unwrap()
                .iter()
                .find(|value| value["measure"] == measure)
                .unwrap_or_else(|| panic!("no {measure} in {read}"))["as_of"]
                .clone()
        };
        assert_eq!(as_of("times", "boot"), json!("2026-12-04T01:56:30Z"));
        assert_eq!(as_of("fields", "os"), json!("2026-12-04T01:26:30Z"));
        assert_eq!(as_of("measures", "volume:/"), json!("2026-12-04T01:26:30Z"));
        assert_eq!(
            as_of("measures", "volume:/srv"),
            json!("2026-12-04T01:26:30Z")
        );
        assert_eq!(
            as_of("measures", "volume:/data"),
            json!("2026-12-04T01:26:30Z")
        );

        // The host fell silent at 01:36:30: the value still ages from then.
        let silent = answered(
            json!([
                item_received("system.cpu.util", AGENT, "12.5", minutes(20), None),
                polled_every(
                    item_received(
                        "system.boottime",
                        AGENT,
                        "1795744590",
                        minutes(90),
                        Some("1h"),
                    ),
                    "1h",
                ),
            ]),
            json!([]),
        );
        assert_eq!(silent["times"][0]["as_of"], json!("2026-12-04T01:36:30Z"));
    }

    /// An item of a standard measure as `item.get` answers it, enabled and supported, with the
    /// value `value` received at 2026-12-04T01:56:30Z.
    fn measure_item(key: &str, value: &str, tags: Value) -> Value {
        json!({"key_": key, "status": "0", "state": "0", "lastvalue": value,
               "lastclock": "1796349390", "tags": tags, "triggers": []})
    }

    /// The answer the add-on gives for a host available through its agent with these items of
    /// standard measures and open problems, once the SDK has checked it against the contract.
    fn answered(measured: Value, open: Value) -> Value {
        answered_with(measured, open, &ItemTable::default())
    }

    /// The same, with these rows of the table of items.
    fn answered_with(measured: Value, open: Value, table: &ItemTable) -> Value {
        let answering = host(
            json!({"hostid": "7", "status": "0", "active_available": "0",
                                    "interfaces": [interface("1", "1", "1")], "inventory": []}),
        );
        let details = super::describe(
            "https://zabbix.example.com",
            &answering,
            &items(json!([{"interfaceid": "1", "type": "0"}])),
            &problems(open),
            &[],
            &serde_json::from_value::<Vec<RawMeasureItem>>(measured).unwrap(),
            table,
        );
        serde_json::from_slice(&details.answer().expect("within the contract")).unwrap()
    }

    /// Values that are no finite number, no value, a size of 0 or so large that the bytes used
    /// are no finite number (shown as a percentage instead), a key whose `component` tag says
    /// it is something else, a file system without a name or with one longer than the contract
    /// allows, and boot or uptime values that give no instant are left out; quoted parameters,
    /// a drive spelled two ways and a Windows drive as SNMP names it are read as one volume each.
    #[test]
    fn values_that_are_no_measure_are_left_out_and_the_answer_keeps_to_the_contract() {
        let storage = |fs: &str| json!([{"tag": "component", "value": "storage"}, {"tag": "filesystem", "value": fs}]);
        let long = format!("/srv/{}", "archive".repeat(25));
        let longer = format!("/srv/{}", "x".repeat(200));
        let read = answered(
            json!([
                measure_item("system.cpu.util", "NaN", json!([])),
                measure_item("system.cpu.util[snmp,1]", "inf", json!([])),
                measure_item("system.cpu.util[snmp,2]", "high", json!([])),
                measure_item("system.cpu.util[snmp,3]", "50", json!([])),
                // Utilization of a single CPU's idle time, not of all of them.
                measure_item("system.cpu.util[,idle]", "97", json!([])),
                {"key_": "vm.memory.util", "status": "0", "state": "0", "lastvalue": "",
                 "lastclock": "0", "tags": [], "triggers": []},
                measure_item("vm.memory.util[snmp]", "30",
                             json!([{"tag": "component", "value": "network"}])),
                measure_item(r#"vfs.fs.size["/mnt/a,b",pused]"#, "40", json!([])),
                measure_item(r#"vfs.fs.size["/mnt/a,b",total]"#, "0", json!([])),
                measure_item("vfs.fs.size[/huge,pused]", "50", json!([])),
                measure_item("vfs.fs.size[/huge,total]", "1e308", json!([])),
                measure_item(r"vfs.fs.dependent.size[C:\,pused]", "10", json!([])),
                measure_item("vfs.fs.dependent.size[c:,total]", "1000", json!([])),
                measure_item("vfs.fs.pused[7]", "55",
                             storage(r"D:\ Label:Data  Serial Number 5c8a1f2e")),
                measure_item("vfs.fs.pused[8]", "60",
                             json!([{"tag": "component", "value": "storage"}])),
                measure_item(&format!("vfs.fs.size[{long},pused]"), "70", json!([])),
                measure_item(&format!("vfs.fs.size[{longer},pused]"), "80", json!([])),
                measure_item("system.boottime", "-5", json!([])),
                measure_item("system.uptime", "99999999999999", json!([])),
                measure_item("system.hw.uptime[hrSystemUptime.0]", "3600", json!([])),
            ]),
            json!([]),
        );
        let long_label = format!("{}…", &format!("Volume {long}")[..99]);
        let label = |text: &str| json!({"en": text, "it": text});
        let at = "2026-12-04T01:56:30Z";
        assert_eq!(
            read["measures"],
            json!([
                {"label": label("CPU"), "value": 50, "unit": "percent", "measure": "cpu",
                 "as_of": at},
                {"label": label("Volume /huge"), "value": 50, "unit": "percent",
                 "measure": "volume:/huge", "as_of": at},
                {"label": label("Volume /mnt/a,b"), "value": 40, "unit": "percent",
                 "measure": "volume:/mnt/a,b", "as_of": at},
                {"label": label(&long_label), "value": 70, "unit": "percent",
                 "measure": format!("volume:{long}"), "as_of": at},
                {"label": label("Volume C:"), "value": 100, "unit": "bytes", "max": 1000,
                 "measure": "volume:C:", "as_of": at},
                {"label": label("Volume D:"), "value": 55, "unit": "percent",
                 "measure": "volume:D:", "as_of": at},
            ])
        );
        assert_eq!(read["times"][0]["at"], "2026-12-04T00:56:30Z");
    }

    /// An item of another template as `item.get` answers it with its name, enabled and
    /// supported, with the value `value` received at 2026-12-04T01:56:30Z and used by these
    /// triggers.
    fn named_item(key: &str, name: &str, value: &str, triggers: &[&str]) -> Value {
        let triggers: Vec<Value> = triggers.iter().map(|t| json!({"triggerid": t})).collect();
        json!({"key_": key, "name": name, "status": "0", "state": "0", "lastvalue": value,
               "lastclock": "1796349390", "tags": [], "triggers": triggers})
    }

    /// Without a label, a row's value is labelled by the item's name as Zabbix 7.0 resolves its
    /// user macros, else by its name as written.
    #[test]
    fn a_row_without_a_label_shows_the_item_s_resolved_name() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "fan[*]"
            as = "measure"
            unit = "rpm"
            "#,
        );
        let mut resolved = named_item("fan[1]", "{$FAN_NAME} speed", "1200", &[]);
        resolved["name_resolved"] = json!("Rear fan speed");
        let mut blank = named_item("fan[2]", "Front fan speed", "1100", &[]);
        blank["name_resolved"] = json!("");
        let read = answered_with(json!([resolved, blank]), json!([]), &rows);
        let labels: Vec<&str> = read["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["label"]["it"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["Rear fan speed", "Front fan speed"]);
    }

    /// The rows come before the standard keys: a row's standard measure takes the place of the
    /// one the keys give, CPU and boot here, and an item a row matches is the row's alone, as
    /// the memory's, shown as the row says and as no standard measure. Of two rows giving the
    /// CPU, the first's value is shown.
    #[test]
    fn the_rows_come_before_the_standard_keys_and_give_a_standard_measure_once() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "nas.cpu"
            as = "measure"
            unit = "percent"
            measure = "cpu"
            label = "CPU"

            [[live_details.items]]
            key = "nas.cpu.other"
            as = "measure"
            unit = "percent"
            measure = "cpu"

            [[live_details.items]]
            key = "vm.memory.util"
            as = "measure"
            unit = "percent"
            label = { en = "RAM", it = "RAM" }

            [[live_details.items]]
            key = "nas.boot"
            as = "time"
            unit = "unixtime"
            measure = "boot"
            label = { en = "Started", it = "Avviato" }
            "#,
        );
        let read = answered_with(
            json!([
                measure_item("system.cpu.util", "50", json!([])),
                named_item("nas.cpu.other", "Other CPU", "9", &[]),
                named_item("nas.cpu", "CPU usage", "7", &[]),
                measure_item("vm.memory.util", "30", json!([])),
                measure_item("system.uptime", "3600", json!([])),
                named_item("nas.boot", "Boot time", "1796000000", &[]),
            ]),
            json!([]),
            &rows,
        );
        let at = "2026-12-04T01:56:30Z";
        assert_eq!(
            read["measures"],
            json!([
                {"label": {"en": "CPU", "it": "CPU"}, "value": 7, "unit": "percent",
                 "measure": "cpu", "as_of": at},
                {"label": {"en": "RAM", "it": "RAM"}, "value": 30, "unit": "percent",
                 "as_of": at},
            ])
        );
        assert_eq!(
            read["times"],
            json!([{"label": {"en": "Started", "it": "Avviato"}, "at": "2026-11-30T00:53:20Z",
                    "measure": "boot", "as_of": at}])
        );
    }

    /// What a row cannot show is left out: a free share outside 0 to 100, free bytes of a size
    /// that has no value or is 0; a value without its maximum is shown without a bar, a value
    /// however large as it is, a text cut to the contract's length and coloured by the problem
    /// of a trigger that uses it. A label the parameters leave blank, or none, is the item's
    /// name, else its key. The items of a `*` are in the order of their parameters, numbers by
    /// their value.
    #[test]
    fn what_a_row_cannot_show_is_left_out_and_its_items_are_in_order() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "free[*]"
            as = "measure"
            unit = "percent"
            complement = true
            label = "Used $1"

            [[live_details.items]]
            key = "bytes.free[*]"
            as = "measure"
            unit = "bytes"
            complement = true
            max_key = "bytes.total[*]"

            [[live_details.items]]
            key = "bytes.used[*]"
            as = "measure"
            unit = "bytes"
            max_key = "bytes.size[*]"

            [[live_details.items]]
            key = "probe[*]"
            as = "measure"
            unit = "celsius"
            label = "$1"

            [[live_details.items]]
            key = "load"
            as = "measure"
            unit = "IOPS"

            [[live_details.items]]
            key = "status"
            as = "text"
            "#,
        );
        let long = "é".repeat(600);
        let read = answered_with(
            json!([
                named_item("free[10]", "", "0", &[]),
                named_item("free[3]", "", "10", &[]),
                named_item("free[2]", "", "-5", &[]),
                named_item("free[1]", "", "40", &[]),
                named_item("free[4]", "", "120", &[]),
                named_item("bytes.free[a]", "", "10", &[]),
                named_item("bytes.free[b]", "", "5", &[]),
                named_item("bytes.total[b]", "", "0", &[]),
                named_item("bytes.used[c]", "", "5", &[]),
                named_item("probe[]", "Inlet probe", "21", &[]),
                named_item("load", "Load", "1e308", &[]),
                named_item("status", "Status", &long, &["471"]),
            ]),
            json!([{"eventid": "971", "objectid": "471", "clock": "1796340000",
                    "severity": "4", "name": "Status is degraded"}]),
            &rows,
        );
        let at = "2026-12-04T01:56:30Z";
        let same = |text: &str| json!({"en": text, "it": text});
        assert_eq!(
            read["measures"],
            json!([
                {"label": same("Used 1"), "value": 60, "unit": "percent", "as_of": at},
                {"label": same("Used 3"), "value": 90, "unit": "percent", "as_of": at},
                {"label": same("Used 10"), "value": 100, "unit": "percent", "as_of": at},
                {"label": same("bytes.used[c]"), "value": 5, "unit": "bytes", "as_of": at},
                {"label": same("Inlet probe"), "value": 21, "unit": "celsius", "as_of": at},
                {"label": same("Load"), "value": 1e308, "unit": {"text": "IOPS"}, "as_of": at},
            ])
        );
        let status = &read["fields"][2];
        assert_eq!(
            (&status["label"], &status["state"], &status["as_of"]),
            (&same("Status"), &json!("problem"), &json!(at))
        );
        assert_eq!(
            status["value"].as_str().unwrap(),
            format!("{}…", "é".repeat(499))
        );
    }

    /// A row whose `*` matches many items with long names and values in characters of several
    /// bytes gives as many measures and fields as the contract allows, within its 64 KiB.
    #[test]
    fn a_row_matching_many_items_keeps_the_answer_to_the_contract() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "sensor[*]"
            as = "measure"
            unit = "celsius"

            [[live_details.items]]
            key = "note[*]"
            as = "text"

            [[live_details.items]]
            key = "started[*]"
            as = "time"
            unit = "uptime"
            "#,
        );
        let name = "温".repeat(150);
        let value = "度".repeat(600);
        let mut items: Vec<Value> = (1..=50)
            .map(|n| named_item(&format!("sensor[{n}]"), &format!("{n} {name}"), "40", &[]))
            .collect();
        items.extend(
            (1..=50)
                .map(|n| named_item(&format!("note[{n}]"), &format!("{n} {name}"), &value, &[])),
        );
        items.extend((1..=15).map(|n| {
            named_item(
                &format!("started[{n}]"),
                &format!("{n} {name}"),
                "3600",
                &[],
            )
        }));
        let read = answered_with(Value::Array(items), json!([]), &rows);
        assert_eq!(read["times"].as_array().unwrap().len(), 10);
        assert_eq!(read["measures"].as_array().unwrap().len(), 30);
        assert_eq!(
            read["measures"][29]["label"]["en"]
                .as_str()
                .unwrap()
                .chars()
                .next(),
            Some('3')
        );
        let fields = read["fields"].as_array().unwrap();
        assert!(fields.len() <= 20 && fields.len() > 2, "{}", fields.len());
        assert!(read.to_string().len() <= MAX_ANSWER_BYTES);
    }

    /// Beyond 30 measures, a row's values that are no standard measure and that no open problem
    /// colours are left out first, from the last, then the volumes least worth keeping, so that
    /// a NAS with many disks keeps its volumes and its hot disk.
    #[test]
    fn beyond_30_measures_the_rows_plain_values_are_left_out_before_the_volumes() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "sensor[*]"
            as = "measure"
            unit = "celsius"
            label = "Disk $1"
            "#,
        );
        let mut items = vec![measure_item("system.cpu.util", "12", json!([]))];
        items.extend(["C:", "D:", "E:"].map(|fs| {
            measure_item(
                &format!("vfs.fs.dependent.size[{fs},pused]"),
                "50",
                json!([{"tag": "filesystem", "value": fs}]),
            )
        }));
        items.extend((1..=40).map(|n| {
            let triggers: &[&str] = if n == 35 { &["471"] } else { &[] };
            named_item(&format!("sensor[{n}]"), "", "40", triggers)
        }));
        let read = answered_with(
            Value::Array(items),
            json!([{"eventid": "971", "objectid": "471", "clock": "1796340000",
                    "severity": "3", "name": "Disk 35 is hot"}]),
            &rows,
        );
        let labels: Vec<&str> = read["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["label"]["en"].as_str().unwrap())
            .collect();
        let mut expected = vec!["CPU", "Volume C:", "Volume D:", "Volume E:"];
        let disks: Vec<String> = (1..=25).chain([35]).map(|n| format!("Disk {n}")).collect();
        expected.extend(disks.iter().map(String::as_str));
        assert_eq!(labels, expected);
        assert_eq!(read["measures"][29]["state"], "warning");
    }

    /// Within the contract's 64 KiB, a row's values that are no standard measure are left out
    /// before the problems are: the problems an agent acts on stay, as the CPU and the boot do.
    /// Labels of characters of several bytes, or that JSON escapes, are counted as written.
    #[test]
    fn within_64_kib_the_rows_values_are_left_out_before_the_problems() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "sensor[*]"
            as = "measure"
            unit = "celsius"

            [[live_details.items]]
            key = "started[*]"
            as = "time"
            unit = "uptime"
            "#,
        );
        // Of `length` characters, of 4.5 bytes each in JSON on average, numbered `n`.
        let wide = |n: usize, length: usize| {
            let n = n.to_string();
            let text: String = "\u{1}\u{1}\"𝄞"
                .chars()
                .cycle()
                .take(length - n.len())
                .collect();
            format!("{n}{text}")
        };
        let mut items = vec![measure_item("system.cpu.util", "12", json!([]))];
        items.extend(
            (1..=30).map(|n| named_item(&format!("sensor[{n}]"), &wide(n, 100), "40", &[])),
        );
        items.extend(
            (1..=10).map(|n| named_item(&format!("started[{n}]"), &wide(n, 100), "3600", &[])),
        );
        let open: Vec<Value> = (1..=20)
            .map(|n| {
                json!({"eventid": format!("{n}"), "objectid": "1", "clock": "1796340000",
                       "severity": "4", "name": wide(n, 300)})
            })
            .collect();
        let read = answered_with(Value::Array(items), Value::Array(open), &rows);
        assert!(read.to_string().len() <= MAX_ANSWER_BYTES);
        assert_eq!(read["problems"].as_array().unwrap().len(), 20);
        assert_eq!(read.get("problems_total"), None);
        assert_eq!(read["times"].as_array().unwrap().len(), 10);
        let measures = read["measures"].as_array().unwrap();
        assert!(measures.len() < 30, "{}", measures.len());
        assert_eq!(measures[0]["measure"], "cpu");
    }

    /// An item a measure's row matches whose value is no finite number, such as a disk's health
    /// read as `GOOD`, or that has no value, and an item a text's row matches without a value,
    /// are left out of the answer rather than shown or refused.
    #[test]
    fn values_a_row_cannot_read_are_left_out() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "HdSmartInfoEX[*]"
            as = "measure"
            unit = "celsius"

            [[live_details.items]]
            key = "note[*]"
            as = "text"
            "#,
        );
        let read = answered_with(
            json!([
                named_item("HdSmartInfoEX[1]", "Disk 1", "GOOD", &[]),
                named_item("HdSmartInfoEX[2]", "Disk 2", "NaN", &[]),
                named_item("HdSmartInfoEX[3]", "Disk 3", "inf", &[]),
                named_item("HdSmartInfoEX[4]", "Disk 4", "", &[]),
                named_item("HdSmartInfoEX[5]", "Disk 5", "41", &[]),
                named_item("note[1]", "Note", " ", &[]),
            ]),
            json!([]),
            &rows,
        );
        let measures = read["measures"].as_array().unwrap();
        assert_eq!(measures.len(), 1);
        assert_eq!(measures[0]["label"]["en"], "Disk 5");
        assert_eq!(read["fields"].as_array().unwrap().len(), 2);
    }

    /// A row's label, the item's name or its parameters, never shows the label and serial number
    /// Windows over SNMP names its volumes with, as the standard volumes do not.
    #[test]
    fn a_row_s_label_shows_no_volume_label_nor_serial_number() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "storage.used[*]"
            as = "measure"
            unit = "percent"
            label = "Used $1"
            measure = "volume:$1"

            [[live_details.items]]
            key = "storage.free[*]"
            as = "measure"
            unit = "percent"
            "#,
        );
        let volume = r"C:\ Label:System  Serial Number 6a3d2f1c";
        let read = answered_with(
            json!([
                named_item(&format!("storage.used[\"{volume}\"]"), "", "30", &[]),
                named_item(
                    &format!("storage.free[\"{volume}\"]"),
                    &format!("{volume}: free"),
                    "70",
                    &[]
                ),
            ]),
            json!([]),
            &rows,
        );
        assert_eq!(read["measures"][0]["label"]["en"], r"Used C:\");
        assert_eq!(read["measures"][0]["measure"], "volume:C:");
        assert_eq!(read["measures"][1]["label"]["it"], r"C:\: free");
        assert!(!read.to_string().contains("6a3d2f1c"));
    }

    /// A row's text field that is the standard measure `os` takes the place of the inventory's
    /// OS, which is then not shown, and comes before the inventory's other fields.
    #[test]
    fn a_row_giving_the_os_takes_the_place_of_the_inventory_s() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "nas.firmware"
            as = "text"
            measure = "os"
            label = "OS"
            "#,
        );
        let nas = host(json!({
            "hostid": "7", "status": "0", "active_available": "0", "inventory_mode": "1",
            "interfaces": [interface("1", "1", "1")],
            "inventory": {"os": "Linux 5.10.60", "vendor": "Corvid Storage"}
        }));
        let details = super::describe(
            "https://zabbix.example.com",
            &nas,
            &items(json!([{"interfaceid": "1", "type": "0"}])),
            &[],
            // The vendor's field is number 31.
            &[inventory::OS.link, 31],
            &serde_json::from_value::<Vec<RawMeasureItem>>(json!([named_item(
                "nas.firmware",
                "Firmware",
                "NASOS 5.2.3",
                &[]
            )]))
            .unwrap(),
            &rows,
        );
        assert_eq!(
            fields(&details)
                .into_iter()
                .map(|(en, _, value)| (en, value))
                .collect::<Vec<_>>(),
            [
                ("Availability".into(), "Available".into()),
                ("Main interface".into(), "198.51.100.1".into()),
                ("OS".into(), "NASOS 5.2.3".into()),
                ("Vendor".into(), "Corvid Storage".into()),
            ]
        );
        assert_eq!(
            details.fields[2].standard_measure,
            Some(StandardMeasure::os())
        );
    }

    /// A row's OS and boot, which take the place of the inventory's OS and of the keys' boot,
    /// are kept when rows before theirs match more text fields or times than fit, so that the
    /// host does not lose both: each comes first of its kind.
    #[test]
    fn a_row_s_os_and_boot_stay_however_many_values_rows_before_give() {
        let rows = table(
            r#"
            [[live_details.items]]
            key = "note[*]"
            as = "text"

            [[live_details.items]]
            key = "started[*]"
            as = "time"
            unit = "uptime"

            [[live_details.items]]
            key = "nas.firmware"
            as = "text"
            measure = "os"
            label = "OS"

            [[live_details.items]]
            key = "nas.boot"
            as = "time"
            unit = "unixtime"
            measure = "boot"
            label = { en = "Started", it = "Avviato" }
            "#,
        );
        let mut measured: Vec<Value> = (1..=25)
            .map(|n| named_item(&format!("note[{n}]"), &format!("Note {n}"), "x", &[]))
            .collect();
        measured.extend(
            (1..=15)
                .map(|n| named_item(&format!("started[{n}]"), &format!("Part {n}"), "3600", &[])),
        );
        measured.extend([
            measure_item("system.uptime", "3600", json!([])),
            named_item("nas.firmware", "Firmware", "NASOS 5.2.3", &[]),
            named_item("nas.boot", "Boot time", "1796000000", &[]),
        ]);
        let nas = host(json!({
            "hostid": "7", "status": "0", "active_available": "0", "inventory_mode": "1",
            "interfaces": [interface("1", "1", "1")],
            "inventory": {"os": "Linux 5.10.60"}
        }));
        let details = super::describe(
            "https://zabbix.example.com",
            &nas,
            &items(json!([{"interfaceid": "1", "type": "0"}])),
            &[],
            &[inventory::OS.link],
            &serde_json::from_value::<Vec<RawMeasureItem>>(Value::Array(measured)).unwrap(),
            &rows,
        );
        assert_eq!(details.fields.len(), MOST_FIELDS);
        let os: Vec<_> = details
            .fields
            .iter()
            .filter(|f| f.standard_measure == Some(StandardMeasure::os()))
            .map(|f| f.value["en"].as_str())
            .collect();
        assert_eq!(os, ["NASOS 5.2.3"]);
        assert_eq!(details.times.len(), 10);
        let boot: Vec<_> = details
            .times
            .iter()
            .filter(|t| t.standard_measure == Some(StandardMeasure::boot()))
            .map(|t| t.label["en"].as_str())
            .collect();
        assert_eq!(boot, ["Started"]);
        assert_eq!(
            details.times[0].standard_measure,
            Some(StandardMeasure::boot())
        );
    }

    /// A volume's label and serial number are cut wherever Windows puts them, from ` Label:`,
    /// which Windows writes even for a volume without one, to the end of the serial number after
    /// it, a `]` in the label included, else up to the end of the file system's name or of its
    /// brackets in a problem's name; the volumes of one problem's name each. A serial number
    /// without a label is no volume's, and is left as it is.
    #[test]
    fn volume_labels_and_serial_numbers_are_cut_wherever_they_are() {
        let storage = |fs: &str| json!([{"tag": "component", "value": "storage"}, {"tag": "filesystem", "value": fs}]);
        let problem = |event: u32, name: &str| {
            json!({"eventid": event.to_string(), "objectid": "461", "clock": "1796340000",
                   "severity": "2", "name": name})
        };
        let read = answered(
            json!([
                measure_item("vfs.fs.pused[2]", "40", storage(r"E:\ Label:Backup")),
                measure_item(
                    "vfs.fs.pused[3]",
                    "50",
                    storage(r"C:\ Label:Data]Old  Serial Number 1a2b3c4d")
                ),
            ]),
            json!([
                problem(961, r"FS [E:\ Label:Backup]: Space is low"),
                problem(
                    962,
                    r"FS [C:\ Label:System  Serial Number 1a2b3c4d] is fuller than [D:\ Label:  Serial Number 5c8a1f2e]"
                ),
                problem(
                    963,
                    r"FS [C:\ Label:Data]Old  Serial Number 1a2b3c4d]: Space is low"
                ),
                problem(964, "Chassis Serial Number has changed"),
                problem(965, "Serial Number mismatch"),
                problem(966, " Label:Backup"),
            ]),
        );
        assert_eq!(
            read["measures"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| (
                    m["label"]["en"].as_str().unwrap(),
                    m["measure"].as_str().unwrap()
                ))
                .collect::<Vec<_>>(),
            [("Volume C:", "volume:C:"), ("Volume E:", "volume:E:")]
        );
        assert_eq!(
            read["problems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "Serial Number mismatch",
                "Chassis Serial Number has changed",
                r"FS [C:\]: Space is low",
                r"FS [C:\] is fuller than [D:\]",
                r"FS [E:\]: Space is low",
            ]
        );
        // A name that was nothing else is none: the problem is counted, not listed.
        assert_eq!(read["problems_total"], 6);
    }

    /// Memory from the items of Zabbix's official templates: the percentage used, by its name in
    /// Zabbix 7.0's templates or in 6.0's, before the bytes used out of the total, which are the
    /// total less those available, else the bytes used; the percentage available is not taken.
    #[test]
    fn memory_is_read_from_its_utilization_else_from_its_sizes() {
        let memory = |items: Value| answered(items, json!([]))["measures"][0].clone();
        let label = json!({"en": "Memory", "it": "Memoria"});
        let at = "2026-12-04T01:56:30Z";
        let percent = |value: Value| {
            json!({"label": label, "value": value, "unit": "percent", "measure": "memory",
                   "as_of": at})
        };
        let bytes = |value: i64, max: i64| {
            json!({"label": label, "value": value, "unit": "bytes", "max": max,
                   "measure": "memory", "as_of": at})
        };
        let item = |key: &str, value: &str| measure_item(key, value, json!([]));
        for (items, read) in [
            (
                json!([
                    item("vm.memory.size[total]", "1000"),
                    item("vm.memory.util", "62.5")
                ]),
                percent(json!(62.5)),
            ),
            (
                json!([item("vm.memory.utilization", "40")]),
                percent(json!(40)),
            ),
            (
                json!([
                    item("vm.memory.size[used]", "300"),
                    item("vm.memory.size[total]", "1000")
                ]),
                bytes(300, 1000),
            ),
            (
                json!([
                    item("vm.memory.size[used]", "900"),
                    item("vm.memory.size[available]", "600"),
                    item("vm.memory.size[total]", "1000"),
                    item("vm.memory.size[pavailable]", "60"),
                ]),
                bytes(400, 1000),
            ),
        ] {
            assert_eq!(memory(items.clone()), read, "{items}");
        }
        // Without the total, with a total of 0 or below what is available or used, the bytes are
        // no bar, and the percentage available alone is no utilization.
        for items in [
            json!([item("vm.memory.size[used]", "300")]),
            json!([
                item("vm.memory.size[available]", "1200"),
                item("vm.memory.size[total]", "1000")
            ]),
            json!([
                item("vm.memory.size[used]", "1200"),
                item("vm.memory.size[total]", "1000")
            ]),
            json!([
                item("vm.memory.size[used]", "-5"),
                item("vm.memory.size[total]", "1000")
            ]),
            json!([
                item("vm.memory.size[available]", "0"),
                item("vm.memory.size[total]", "0")
            ]),
            json!([item("vm.memory.size[pavailable]", "60")]),
        ] {
            assert_eq!(
                answered(items.clone(), json!([])).get("measures"),
                None,
                "{items}"
            );
        }
    }

    /// The contract's limits count characters, and the answer's 64 KiB count bytes: with texts of
    /// characters of four bytes each at their longest, every inventory field, 20 problems and
    /// 30 measures do not fit. The inventory's fields go first, from the last, then the volumes,
    /// those without a state from the last by name, then the problems from the least bad, with
    /// how many are open; the host's availability, main interface, CPU, memory, boot and links
    /// stay.
    #[test]
    fn the_answer_keeps_within_64_kib_leaving_out_the_least_useful_first() {
        let wide = |n: usize| "🗄".repeat(n);
        let mut inventory = serde_json::Map::new();
        for field in inventory::FIELDS {
            inventory.insert(field.name.into(), json!(wide(LONGEST_VALUE)));
        }
        let busy = host(json!({
            "hostid": "14", "status": "0", "active_available": "0", "inventory_mode": "1",
            "interfaces": [interface("1", "1", "1")], "inventory": inventory
        }));
        let links: Vec<u8> = inventory::FIELDS.iter().map(|f| f.link).collect();
        let open: Vec<Value> = (0..20)
            .map(|n| {
                json!({"eventid": format!("{}", 900 + n), "objectid": format!("{}", 400 + n),
                       "clock": "1796340000", "severity": "3",
                       "name": format!("{n:02} {}", wide(MAX_PROBLEM_NAME))})
            })
            .collect();
        let mut measured = vec![
            measure_item("system.cpu.util", "12", json!([])),
            measure_item("vm.memory.util", "34", json!([])),
            measure_item("system.uptime", "3600", json!([])),
        ];
        measured.extend((10..40).map(|n| {
            let mut volume = measure_item(
                &format!("vfs.fs.size[/{n}{},pused]", wide(190)),
                "5",
                json!([]),
            );
            // The last by name is used by an open problem's trigger.
            if n == 39 {
                volume["triggers"] = json!([{"triggerid": "419"}]);
            }
            volume
        }));
        let measured: Vec<RawMeasureItem> = serde_json::from_value(Value::Array(measured)).unwrap();
        let read = |frontend: &str| {
            let details = super::describe(
                frontend,
                &busy,
                &items(json!([{"interfaceid": "1", "type": "0"}])),
                &problems(Value::Array(open.clone())),
                &links,
                &measured,
                &ItemTable::default(),
            );
            let answer = details.answer().expect("within the contract");
            assert!(answer.len() <= MAX_ANSWER_BYTES);
            details
        };

        let details = read("https://zabbix.example.com");
        let labels: Vec<&str> = details
            .fields
            .iter()
            .map(|f| f.label["en"].as_str())
            .collect();
        assert_eq!(labels, ["Availability", "Main interface"]);
        assert_eq!(details.problems.len(), 20);
        assert_eq!(details.problems_total, None);
        let measures: Vec<&str> = details
            .measures
            .iter()
            .filter_map(|m| m.standard_measure.as_ref().map(|s| s.as_str()))
            .collect();
        assert!(measures.len() < 30, "{}", measures.len());
        assert_eq!(
            measures[..3],
            ["cpu", "memory", &format!("volume:/10{}", wide(190))]
        );
        assert_eq!(
            measures.last().copied(),
            Some(format!("volume:/39{}", wide(190)).as_str())
        );
        assert_eq!(details.times.len(), 1);

        // With a frontend whose address is as long as a link may be, the links of 20 problems
        // alone do not fit: the volumes are all gone, and the least bad problems with them.
        let frontend = format!("https://zabbix.example.com/{}", "a".repeat(1900));
        let details = read(&frontend);
        assert!(details.problems.len() < 20, "{}", details.problems.len());
        assert_eq!(details.problems_total, Some(20));
        assert_eq!(
            details.problems[0].name,
            format!("19 {}", wide(MAX_PROBLEM_NAME - 4) + "…")
        );
        assert_eq!(
            details
                .measures
                .iter()
                .filter_map(|m| m.standard_measure.as_ref().map(|s| s.as_str()))
                .collect::<Vec<_>>(),
            ["cpu", "memory"]
        );
        assert_eq!(details.links.len(), 2);
    }

    /// When the volumes are more than the measures left, those an open problem's trigger uses are
    /// kept, a problem's before a warning's, then the others by name; the kept ones are shown by
    /// name.
    #[test]
    fn volumes_with_open_problems_are_kept_before_the_others() {
        let mut measured = vec![
            measure_item("system.cpu.util", "12", json!([])),
            measure_item("vm.memory.util", "34", json!([])),
        ];
        measured.extend((10..50).map(|n| {
            let mut volume = measure_item(&format!("vfs.fs.size[/data{n},pused]"), "5", json!([]));
            match n {
                48 => volume["triggers"] = json!([{"triggerid": "548"}]),
                49 => volume["triggers"] = json!([{"triggerid": "549"}]),
                _ => {}
            }
            volume
        }));
        let read = answered(
            Value::Array(measured),
            json!([
                {"eventid": "948", "objectid": "548", "clock": "1796340000", "severity": "3",
                 "name": "FS [/data48]: Space is low"},
                {"eventid": "949", "objectid": "549", "clock": "1796340000", "severity": "4",
                 "name": "FS [/data49]: Space is critically low"}
            ]),
        );
        let measures = read["measures"].as_array().unwrap();
        let shown: Vec<(&str, Option<&str>)> = measures
            .iter()
            .map(|m| (m["measure"].as_str().unwrap(), m["state"].as_str()))
            .collect();
        let mut expected = vec![("cpu", None), ("memory", None)];
        let unstated: Vec<String> = (10..36).map(|n| format!("volume:/data{n}")).collect();
        expected.extend(unstated.iter().map(|m| (m.as_str(), None)));
        expected.push(("volume:/data48", Some("warning")));
        expected.push(("volume:/data49", Some("problem")));
        assert_eq!(shown, expected);
    }

    /// A boot time of 0, or of less than a second, is none rather than a host started in 1970:
    /// the host's uptime says when it started instead.
    #[test]
    fn a_boot_time_of_zero_falls_back_to_the_uptime() {
        for boot_time in ["0", "0.5"] {
            let read = answered(
                json!([
                    measure_item("system.boottime", boot_time, json!([])),
                    measure_item("system.uptime", "3600", json!([])),
                ]),
                json!([]),
            );
            assert_eq!(
                read["times"][0]["at"], "2026-12-04T00:56:30Z",
                "{boot_time}"
            );
        }
    }

    /// A volume's name is as long as the contract allows once read as the contract compares
    /// names, in lower case, which may lengthen it: `İ` is two characters in lower case. Such a
    /// volume is left out, rather than the whole answer refused.
    #[test]
    fn a_volume_whose_name_is_too_long_in_lower_case_is_left_out() {
        let lengthening = format!("/{}", "İ".repeat(199));
        let read = answered(
            json!([
                measure_item(
                    &format!("vfs.fs.size[{lengthening},pused]"),
                    "50",
                    json!([])
                ),
                measure_item("vfs.fs.size[/home,pused]", "60", json!([])),
            ]),
            json!([]),
        );
        assert_eq!(
            read["measures"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["measure"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["volume:/home"]
        );
    }

    /// A host with more problems and file systems than the contract lists: 20 problems, the
    /// worst, with how many are open, a long name cut to the contract's length and a problem
    /// without a name counted but not listed; and 30 measures, CPU and memory first.
    #[test]
    fn problems_and_volumes_beyond_the_contract_s_limits_are_left_out() {
        let mut open: Vec<Value> = (1..=24)
            .map(|n| {
                json!({"eventid": format!("{}", 900 + n), "objectid": format!("{}", 400 + n),
                       "clock": format!("{}", 1796340000 + n), "severity": format!("{}", n % 6),
                       "name": format!("Problem {n}")})
            })
            .collect();
        open.push(
            json!({"eventid": "990", "objectid": "490", "clock": "1796349999",
                         "severity": "5", "name": "Disk failure ".repeat(40)}),
        );
        open.push(
            json!({"eventid": "991", "objectid": "491", "clock": "1796340000",
                         "severity": "5", "name": "  "}),
        );
        let mut measured = vec![
            measure_item("system.cpu.util", "12", json!([])),
            measure_item("vm.memory.util", "34", json!([])),
        ];
        measured.extend(
            (10..50).map(|n| measure_item(&format!("vfs.fs.size[/data{n},pused]"), "5", json!([]))),
        );
        let read = answered(Value::Array(measured), Value::Array(open));

        let problems = read["problems"].as_array().unwrap();
        assert_eq!(problems.len(), 20);
        assert_eq!(read["problems_total"], 26);
        let name = problems[0]["name"].as_str().unwrap();
        assert_eq!(name.chars().count(), 300);
        assert!(
            name.starts_with("Disk failure ") && name.ends_with('…'),
            "{name}"
        );
        // Then the Disaster problems, the latest first.
        assert_eq!(problems[1]["name"], "Problem 23");
        assert_eq!(problems[2]["name"], "Problem 17");

        let measures = read["measures"].as_array().unwrap();
        assert_eq!(measures.len(), 30);
        assert_eq!(
            measures[..3]
                .iter()
                .map(|m| m["measure"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["cpu", "memory", "volume:/data10"]
        );
        assert_eq!(measures[29]["measure"], "volume:/data37");
    }

    /// When Zabbix refuses the items of standard measures, or answers them with what is no list
    /// of items, the live details are unavailable as a whole, as for its other calls, rather than
    /// shown without them as if the host had none.
    #[tokio::test]
    async fn when_zabbix_does_not_answer_the_items_of_measures_the_details_are_unavailable() {
        let (refusing, _) = crate::zabbix::stub(|method, params| match method {
            "item.get" if params["search"].is_object() => None,
            _ => one_host_without_problems(method, params),
        })
        .await;
        let (unreadable, _) = crate::zabbix::stub(|method, params| match method {
            "item.get" if params["search"].is_object() => Some(json!([{"key": 1}])),
            _ => one_host_without_problems(method, params),
        })
        .await;
        for (zabbix, said) in [
            (refusing, "Zabbix refused item.get"),
            (unreadable, "reading Zabbix's answer to item.get"),
        ] {
            let error = details(zabbix).of("101@brightfield").await.unwrap_err();
            assert!(format!("{error:#}").starts_with(said), "{error:#}");
        }
    }

    fn shown(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(en, value)| ((*en).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// A NAS whose inventory has a name copied from another host, a contact and a location typed
    /// by hand, and its firmware, model, vendor and OS filled by items: only these, in Zabbix's
    /// order and by its fields' names. The serial number an item fills goes to the catalog, not
    /// here, and the architecture a disabled item filled once is left out.
    #[tokio::test]
    async fn a_host_s_inventory_shows_only_the_fields_its_enabled_items_fill() {
        let (nas, calls) = recorded_details("10773").await;
        assert_eq!(
            nas,
            shown(&[
                ("Availability", "Available"),
                ("Main interface", "203.0.113.40"),
                ("OS", "Linux 5.10.60"),
                ("Hardware", "NX-453 storage"),
                ("Software", "5.2.3.3006 build 20250108"),
                ("Vendor", "Corvid Storage"),
            ])
        );
        // The inventory asked for with its mode, and the items that fill it whatever their type.
        let host_get = calls.iter().find(|c| c.0 == "host.get").unwrap();
        assert!(
            host_get.1["output"]
                .as_array()
                .unwrap()
                .contains(&json!("inventory_mode")),
            "{host_get:?}"
        );
        assert_eq!(
            host_get.1["selectInventory"].as_array().unwrap().len(),
            inventory::FIELDS.len()
        );
        let filling = calls
            .iter()
            .find(|c| c.0 == "item.get" && c.1["filter"]["inventory_link"].is_array())
            .unwrap();
        assert!(filling.1["filter"].get("type").is_none(), "{filling:?}");

        // On a Windows server, the items fill the name and the architecture; its location was
        // typed by hand.
        let (server, _) = recorded_details("10771").await;
        assert_eq!(
            server,
            shown(&[
                ("Availability", "Available"),
                ("Main interface", "198.51.100.21"),
                ("Name", "OAK-FS01"),
                ("HW architecture", "x64"),
            ])
        );
    }

    /// A host whose inventory is manual: every field was typed by hand, even the one an item is
    /// linked to, which fills nothing in that mode.
    #[tokio::test]
    async fn a_host_whose_inventory_is_manual_shows_no_inventory_field() {
        let (typed, _) = recorded_details("10774").await;
        assert_eq!(
            typed,
            shown(&[
                ("Availability", "Available"),
                ("Main interface", "192.0.2.30"),
            ])
        );
    }

    /// Items filling every field, one of them with a long list: the fields the contract allows,
    /// the others' first, and the value cut to its length.
    #[test]
    fn the_inventory_s_fields_keep_to_the_contract_s_limits() {
        let mut inventory = serde_json::Map::new();
        for field in inventory::FIELDS {
            inventory.insert(field.name.into(), json!(format!("{} value", field.en)));
        }
        let long = "Ledger Suite 4.2; ".repeat(60);
        inventory.insert("type".into(), json!(long));
        let busy = host(json!({
            "hostid": "14", "status": "0", "active_available": "0", "inventory_mode": "1",
            "interfaces": [interface("1", "1", "1")], "inventory": inventory
        }));
        let links: Vec<u8> = inventory::FIELDS.iter().map(|f| f.link).collect();
        let details = describe(
            "https://zabbix.example.com",
            &busy,
            &[],
            &problems(json!([{"eventid": "901", "severity": "4"}])),
            &links,
        );
        assert_eq!(details.fields.len(), MOST_FIELDS);
        let labels: Vec<&str> = details
            .fields
            .iter()
            .map(|f| f.label["en"].as_str())
            .collect();
        assert_eq!(
            labels[..4],
            [
                "Availability",
                "Main interface",
                "Type",
                "Type (Full details)"
            ]
        );
        let cut = &details.fields[2].value["en"];
        assert_eq!(cut.chars().count(), LONGEST_VALUE);
        assert!(
            cut.starts_with("Ledger Suite 4.2; ") && cut.ends_with('…'),
            "{cut}"
        );
        assert_eq!(details.fields[3].value["en"], "Type (Full details) value");
        details.answer().expect("within the contract");
    }

    /// The main interface is the default one of the agent, else SNMP, JMX and IPMI, by the DNS
    /// name when Zabbix connects through it; without interfaces, inventory or OS, the fields are
    /// left out.
    #[test]
    fn the_main_interface_is_the_one_zabbix_s_frontend_shows() {
        let printer = host(json!({
            "hostid": "12", "status": "0", "active_available": "0",
            "interfaces": [
                {"interfaceid": "3", "type": "3", "main": "1", "useip": "1",
                 "ip": "203.0.113.3", "dns": "", "available": "0"},
                {"interfaceid": "4", "type": "4", "main": "1", "useip": "0",
                 "ip": "203.0.113.4", "dns": "printer.harbor.example.com", "available": "0"}
            ],
            "inventory": {"os": ""}
        }));
        let shown = fields(&describe(
            "https://zabbix.example.com",
            &printer,
            &[],
            &[],
            &[],
        ));
        assert_eq!(
            shown
                .iter()
                .map(|(en, _, value)| (en.as_str(), value.as_str()))
                .collect::<Vec<_>>(),
            [
                ("Availability", "Unknown"),
                ("Main interface", "printer.harbor.example.com"),
            ]
        );
        let bare = host(json!({"hostid": "13", "status": "0", "interfaces": [], "inventory": []}));
        assert_eq!(
            fields(&describe(
                "https://zabbix.example.com",
                &bare,
                &[],
                &[],
                &[]
            ))
            .len(),
            1
        );
    }

    /// The state and the summary, in English and Italian, of the bulk read's entry for a host.
    fn said(entry: &Entry) -> (DetailState, String, String) {
        let summary = entry.summary.as_ref().expect("a summary");
        (entry.state, summary["en"].clone(), summary["it"].clone())
    }

    #[test]
    fn a_host_s_summary_says_how_many_problems_it_has_and_the_highest_severity() {
        use DetailState::*;
        let answering = || {
            host(
                json!({"hostid": "7", "status": "0", "active_available": "0",
                        "interfaces": [interface("1", "1", "1")], "inventory": []}),
            )
        };
        let polled = || items(json!([{"interfaceid": "1", "type": "0"}]));
        for (severities, state, en, it) in [
            (vec![], Ok, "no problems", "nessun problema"),
            (
                vec!["0"],
                Warning,
                "1 problem, severity Not classified",
                "1 problema, gravità Non classificato",
            ),
            (
                vec!["1", "1", "1"],
                Warning,
                "3 problems, severity Information",
                "3 problemi, gravità Informazioni",
            ),
            (
                vec!["2"],
                Warning,
                "1 problem, severity Warning",
                "1 problema, gravità Bassa",
            ),
            (
                vec!["1", "3"],
                Warning,
                "2 problems, severity Average",
                "2 problemi, gravità Media",
            ),
            (
                vec!["4", "2"],
                Problem,
                "2 problems, severity High",
                "2 problemi, gravità Alta",
            ),
            (
                vec!["5"],
                Problem,
                "1 problem, severity Disaster",
                "1 problema, gravità Disastro",
            ),
            // Severities Zabbix does not have: counted, with no highest.
            (vec!["9", "high"], Warning, "2 problems", "2 problemi"),
        ] {
            let read = HostRead {
                host: answering(),
                items: polled(),
                problems: severities
                    .iter()
                    .map(|s| RawProblem {
                        severity: s.to_string(),
                        name: format!("A problem of severity {s}"),
                        ..RawProblem::default()
                    })
                    .collect(),
            };
            let entry = entry("7@x".into(), &read);
            assert_eq!(
                said(&entry),
                (state, en.to_owned(), it.to_owned()),
                "{severities:?}"
            );
            assert_eq!(
                (entry.reference.as_str(), &entry.remote_access),
                ("7@x", &None)
            );
            // As the live details of the same host say: its state, its problems and, first, the
            // highest severity.
            let live = describe(
                "https://zabbix.example.com",
                &read.host,
                &read.items,
                &read.problems,
                &[],
            );
            assert_eq!(entry.state, live.state, "{severities:?}");
            let listed = live.problems.len();
            match live.problems.first().and_then(|p| p.severity.as_ref()) {
                Some(highest) => assert!(
                    en.starts_with(&format!("{listed} problem"))
                        && en.ends_with(&format!(", severity {}", highest["en"]))
                        && it.ends_with(&format!(", gravità {}", highest["it"])),
                    "{en:?} {it:?}"
                ),
                None if read.problems.is_empty() => assert_eq!(listed, 0),
                None => assert_eq!(en, format!("{listed} problems"), "{en:?}"),
            }
        }
    }

    /// Without problems, the summary of a host anything but available says its availability, as
    /// the live details word it, which the state is a warning or a problem for.
    #[test]
    fn a_host_s_summary_says_its_availability_when_it_is_not_available() {
        use DetailState::*;
        let polled = || items(json!([{"interfaceid": "1", "type": "0"}]));
        let open = |severity: &str| {
            vec![RawProblem {
                severity: severity.to_owned(),
                ..RawProblem::default()
            }]
        };
        for (what, status, available, problems, said_as) in [
            (
                "not available",
                "0",
                "2",
                vec![],
                (Problem, "not available", "non disponibile"),
            ),
            (
                "not available with a problem: still not available",
                "0",
                "2",
                open("2"),
                (Problem, "not available", "non disponibile"),
            ),
            (
                "unknown",
                "0",
                "0",
                vec![],
                (Warning, "availability unknown", "disponibilità sconosciuta"),
            ),
            (
                "unknown with a problem: the problem",
                "0",
                "0",
                open("4"),
                (
                    Problem,
                    "1 problem, severity High",
                    "1 problema, gravità Alta",
                ),
            ),
            (
                "disabled",
                "1",
                "1",
                vec![],
                (Warning, "disabled", "disabilitato"),
            ),
        ] {
            let read = HostRead {
                host: host(
                    json!({"hostid": "8", "status": status, "active_available": "0",
                                  "interfaces": [interface("1", "1", available)],
                                  "inventory": []}),
                ),
                items: polled(),
                problems,
            };
            let entry = entry("8@x".into(), &read);
            let (state, en, it) = said_as;
            assert_eq!(
                said(&entry),
                (state, en.to_owned(), it.to_owned()),
                "{what}"
            );
            // As the live details of the same host say: its state, and the availability the
            // summary names.
            let live = describe(
                "https://zabbix.example.com",
                &read.host,
                &read.items,
                &read.problems,
                &[],
            );
            assert_eq!(entry.state, live.state, "{what}");
            let availability = live.fields[0].value["en"].to_lowercase();
            if read.problems.is_empty() || availability == "not available" {
                assert!(en.contains(&availability), "{what}: {en:?}");
            }
        }
        // Partly available: one of two polled interfaces does not answer.
        let partly = HostRead {
            host: host(
                json!({"hostid": "9", "status": "0", "active_available": "0",
                              "interfaces": [interface("1", "1", "1"), interface("2", "2", "2")],
                              "inventory": []}),
            ),
            items: items(json!([{"interfaceid": "1", "type": "0"},
                                {"interfaceid": "2", "type": "20"}])),
            problems: vec![],
        };
        assert_eq!(
            said(&entry("9@x".into(), &partly)),
            (
                Warning,
                "partly available".to_owned(),
                "parzialmente disponibile".to_owned()
            )
        );
    }

    /// A Zabbix with the hosts `101` (an Average problem, and a High one of a trigger on both
    /// hosts) and `102` (that High problem alone), each with an agent interface it polls and that
    /// answers: no host `103`, as one deleted since the round.
    fn two_hosts(method: &str, params: &Value) -> Option<Value> {
        let host = |id: &str| {
            json!({"hostid": id, "status": "0", "active_available": "0",
                   "interfaces": [interface(id, "1", "1")], "inventory": []})
        };
        Some(match method {
            "host.get" => json!([host("101"), host("102")]),
            // No item fills their inventories, which are off, nor gives a standard measure.
            "item.get"
                if params["filter"]["inventory_link"].is_array()
                    || params["search"].is_object() =>
            {
                json!([])
            }
            "item.get" => json!([
                {"hostid": "101", "interfaceid": "101", "type": "0"},
                {"hostid": "102", "interfaceid": "102", "type": "0"},
            ]),
            "problem.get" => json!([
                {"eventid": "901", "severity": "3"},
                {"eventid": "902", "severity": "4"},
            ]),
            "event.get" => {
                assert_eq!(params["eventids"], json!(["901", "902"]), "{params}");
                json!([
                    {"eventid": "901", "hosts": [{"hostid": "101"}]},
                    {"eventid": "902", "hosts": [{"hostid": "101"}, {"hostid": "102"}]},
                ])
            }
            _ => return None,
        })
    }

    fn details(zabbix: Zabbix) -> Details {
        Details::new(zabbix, "https://zabbix.example.com")
    }

    /// The entries of the bulk read by reference, as state, English summary and Italian one.
    async fn states(details: &Details) -> Vec<(String, (DetailState, String, String))> {
        let mut read: Vec<_> = details
            .asset_states()
            .await
            .iter()
            .map(|entry| (entry.reference.clone(), said(entry)))
            .collect();
        read.sort_by(|a, b| a.0.cmp(&b.0));
        read
    }

    #[tokio::test]
    async fn the_bulk_read_asks_zabbix_once_for_all_the_hosts_of_the_latest_round() {
        let (zabbix, calls) = crate::zabbix::stub(two_hosts).await;
        let addon = details(zabbix);
        // Before the first round, the add-on does not know its assets: none, and Zabbix is not
        // asked.
        assert_eq!(states(&addon).await, []);
        assert!(calls.lock().unwrap().is_empty());

        // Host 101 is an asset of two customers' at once, as when it moved, the reference of the
        // other given by an earlier round.
        addon.set_references(
            [
                "101@brightfield",
                "102@brightfield",
                "103@oakmont",
                "101@oakmont",
            ]
            .map(String::from),
        );
        let both = |en: &str, it: &str| (en.to_owned(), it.to_owned());
        let problem = |(en, it): (String, String)| (DetailState::Problem, en, it);
        assert_eq!(
            states(&addon).await,
            [
                (
                    "101@brightfield".to_owned(),
                    problem(both(
                        "2 problems, severity High",
                        "2 problemi, gravità Alta"
                    ))
                ),
                (
                    "101@oakmont".to_owned(),
                    problem(both(
                        "2 problems, severity High",
                        "2 problemi, gravità Alta"
                    ))
                ),
                (
                    "102@brightfield".to_owned(),
                    problem(both("1 problem, severity High", "1 problema, gravità Alta"))
                ),
            ]
        );
        // One call of each method, whatever the number of hosts.
        let calls = calls.lock().unwrap().clone();
        let mut methods: Vec<&str> = calls.iter().map(|(method, _)| method.as_str()).collect();
        methods.sort();
        assert_eq!(
            methods,
            ["event.get", "host.get", "item.get", "problem.get"],
            "{calls:?}"
        );
        for (method, params) in calls.iter().filter(|(method, _)| method != "event.get") {
            assert_eq!(params["hostids"], json!(["101", "102", "103"]), "{method}");
        }

        // A thousand more hosts, which this Zabbix no longer has: still four calls.
        let (zabbix, calls) = crate::zabbix::stub(two_hosts).await;
        let many = details(zabbix);
        many.set_references(
            (1000..2000)
                .map(|host| format!("{host}@brightfield"))
                .chain(["101@brightfield".to_owned()]),
        );
        assert_eq!(states(&many).await.len(), 1);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert_eq!(
            calls
                .iter()
                .find(|(method, _)| method == "host.get")
                .map(|(_, params)| params["hostids"].as_array().unwrap().len()),
            Some(1001)
        );
    }

    /// A Zabbix with the host `101`, available and without problems.
    fn one_host_without_problems(method: &str, params: &Value) -> Option<Value> {
        Some(match method {
            "host.get" => json!([{"hostid": "101", "status": "0", "active_available": "0",
                                  "interfaces": [interface("101", "1", "1")], "inventory": []}]),
            // No item fills its inventory, which is off, nor gives a standard measure.
            "item.get"
                if params["filter"]["inventory_link"].is_array()
                    || params["search"].is_object() =>
            {
                json!([])
            }
            "item.get" => json!([{"hostid": "101", "interfaceid": "101", "type": "0"}]),
            "problem.get" => json!([]),
            _ => return None,
        })
    }

    #[tokio::test]
    async fn without_problems_the_bulk_read_asks_for_no_events_nor_for_references_not_of_hosts() {
        let (zabbix, calls) = crate::zabbix::stub(one_host_without_problems).await;
        let details = details(zabbix);
        // References that name no host of Zabbix: nothing to ask.
        details.set_references(["srv-01".to_owned(), "@brightfield".to_owned()]);
        assert_eq!(states(&details).await, []);
        assert!(calls.lock().unwrap().is_empty());

        details.set_references(["101@brightfield".to_owned(), "srv-01".to_owned()]);
        assert_eq!(
            states(&details).await,
            [(
                "101@brightfield".to_owned(),
                (
                    DetailState::Ok,
                    "no problems".to_owned(),
                    "nessun problema".to_owned()
                )
            )]
        );
        // Without problems, event.get, which would answer every event without eventids, is not
        // called.
        let mut methods: Vec<String> = calls.lock().unwrap().iter().map(|c| c.0.clone()).collect();
        methods.sort();
        assert_eq!(methods, ["host.get", "item.get", "problem.get"]);
    }

    /// When Zabbix refuses a call, does not answer or answers what is no list, the bulk read
    /// gives no entry at all, never some: the core shows no answer from the add-on.
    #[tokio::test]
    async fn when_zabbix_does_not_answer_as_it_should_the_bulk_read_gives_no_entry() {
        let (refusing, _) = crate::zabbix::stub(|_, _| None).await;
        // A role that allows host.get, item.get and problem.get but not event.get.
        let (refusing_events, _) = crate::zabbix::stub(|method, params| match method {
            "event.get" => None,
            _ => two_hosts(method, params),
        })
        .await;
        let (unreadable, _) = crate::zabbix::stub(|_, _| Some(json!({"not": "hosts"}))).await;
        let unreachable = Zabbix::new("http://127.0.0.1:9", "a-token", DEADLINE).unwrap();
        for (what, zabbix) in [
            ("refusing", refusing),
            ("refusing event.get", refusing_events),
            ("unreadable", unreadable),
            ("unreachable", unreachable),
        ] {
            let details = details(zabbix);
            details.set_references(["101@brightfield".to_owned(), "102@brightfield".to_owned()]);
            assert_eq!(states(&details).await, [], "{what}");
        }
    }

    /// The add-on's router answers the core's bulk read, signed over `GET /assets`, beside the
    /// live details, and refuses one unsigned.
    #[tokio::test]
    async fn the_router_answers_the_signed_bulk_read_beside_the_live_details() {
        use hd_addon_sdk::events::{HEADER_SIGNATURE, HEADER_TIMESTAMP};
        let (zabbix, _) = crate::zabbix::stub(one_host_without_problems).await;
        let details = Arc::new(details(zabbix));
        details.set_references(["101@brightfield".to_owned()]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = router(details, Verifier::new("event-secret"));
        tokio::spawn(async move { axum::serve(listener, app).await });

        let http = hd_addon_sdk::http_client(Duration::from_secs(10)).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let signed = |path: &str, over: &str| {
            http.get(format!("{url}{path}"))
                .header(HEADER_TIMESTAMP, now.to_string())
                .header(
                    HEADER_SIGNATURE,
                    hd_addon_sdk::signature::sign("event-secret", now, over.as_bytes()),
                )
        };
        let read = signed("/assets", "GET /assets").send().await.unwrap();
        assert_eq!(read.status(), reqwest::StatusCode::OK);
        assert_eq!(
            read.json::<Value>().await.unwrap(),
            json!({"assets": [{"reference": "101@brightfield", "state": "ok",
                               "summary": {"en": "no problems", "it": "nessun problema"}}]})
        );
        let unsigned = http.get(format!("{url}/assets")).send().await.unwrap();
        assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);
        let one = signed(
            "/assets/101%40brightfield",
            &hd_addon_sdk::signature::signed_read("101@brightfield"),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(one.status(), reqwest::StatusCode::OK);
    }

    /// A problem without an event id, which would be counted for no host or under one shared
    /// key, is an answer the add-on cannot read: the bulk read gives no entry, and the live
    /// details are unavailable, rather than counts that may be wrong.
    #[tokio::test]
    async fn a_problem_without_an_event_id_is_an_answer_the_add_on_cannot_read() {
        let (no_id, _) = crate::zabbix::stub(|method, params| match method {
            "problem.get" => Some(json!([{"severity": "4"}, {"severity": "3"}])),
            _ => two_hosts(method, params),
        })
        .await;
        let (empty_id, _) = crate::zabbix::stub(|method, params| match method {
            "problem.get" => Some(json!([{"eventid": "", "severity": "4"}])),
            _ => two_hosts(method, params),
        })
        .await;
        for (what, zabbix) in [("no event id", no_id), ("an empty one", empty_id)] {
            let addon = details(zabbix);
            addon.set_references(["101@brightfield".to_owned()]);
            assert_eq!(states(&addon).await, [], "{what}");
            let live = addon.of("101@brightfield").await.unwrap_err();
            assert!(
                format!("{live:#}").starts_with("reading Zabbix's answer to problem.get: "),
                "{what}: {live:#}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_bulk_read_says_which_methods_the_role_must_allow() {
        let (refusing, _) = crate::zabbix::stub(|_, _| None).await;
        let refused = refusing
            .call::<Vec<RawHost>>("host.get", host_params(&["101"]))
            .await
            .unwrap_err();
        assert_eq!(
            format!("{:#}", asset_states_unread(refused)),
            "the role of the add-on's Zabbix user must allow host.get, item.get, problem.get and \
             event.get: Zabbix refused host.get: Application error. No permissions to call \
             \"host.get\". (-32500)"
        );
        let unreachable = Zabbix::new("http://127.0.0.1:9", "a-token", DEADLINE).unwrap();
        let failed = unreachable
            .call::<Vec<RawHost>>("host.get", host_params(&["101"]))
            .await
            .unwrap_err();
        assert!(
            !format!("{:#}", asset_states_unread(failed)).contains("role"),
            "a Zabbix that does not answer is no matter of its role"
        );
    }
}
