//! Zabbix's JSON-RPC API (`<frontend>/api_jsonrpc.php`), called with an API token in
//! `Authorization: Bearer`, as Zabbix 7.0 and later take it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::coverage::HostGroup;
use crate::details::item;
use crate::inventory;
use crate::kinds::{HostTraits, ReportedOs};
use crate::rules::Severity;

/// The API of one Zabbix, called with one token.
pub struct Zabbix {
    http: reqwest::Client,
    endpoint: String,
    token: String,
    id: AtomicU64,
}

impl std::fmt::Debug for Zabbix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Zabbix")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// A host of Zabbix, with what the add-on supplies of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub id: String,
    /// The visible name, or the technical one when it has none.
    pub name: String,
    /// The ids of its host groups.
    pub group_ids: Vec<String>,
    /// Its templates and tags, which decide its kind.
    pub traits: HostTraits,
    /// The inventory's serial number A, when the inventory is on and has one.
    pub serial_number: Option<String>,
    /// The inventory's OS, empty when it has none, when the inventory is automatic, in which an
    /// item may fill it; none when it is manual or off, in which only a hand may.
    pub inventory_os: Option<String>,
}

#[derive(Deserialize)]
struct RpcError {
    code: i64,
    message: String,
    #[serde(default)]
    data: String,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

#[derive(Deserialize)]
struct RawGroup {
    groupid: String,
    /// Not asked for a host's groups.
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct RawTemplate {
    name: String,
}

#[derive(Deserialize)]
struct RawTag {
    tag: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct RawHost {
    hostid: String,
    host: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    hostgroups: Vec<RawGroup>,
    #[serde(default, rename = "parentTemplates")]
    parent_templates: Vec<RawTemplate>,
    #[serde(default)]
    tags: Vec<RawTag>,
    /// `-1` off, `0` manual, [`AUTOMATIC`](inventory::AUTOMATIC).
    #[serde(default)]
    inventory_mode: String,
    /// An object with the fields asked for, or an empty array when the inventory is off.
    #[serde(default)]
    inventory: Value,
}

/// Zabbix answering a call with an error, such as a method the user may not call: Zabbix
/// answered, and said no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub method: String,
    pub message: String,
    pub data: String,
    pub code: i64,
}

impl Refused {
    /// Why Zabbix refused, as it says it, such as `Cannot close problem: trigger does not allow
    /// manual closing.`
    pub fn reason(&self) -> String {
        match self.data.trim() {
            "" => self.message.clone(),
            data => data.to_owned(),
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Zabbix refused {}: {} {} ({})",
            self.method, self.message, self.data, self.code
        )
    }
}

impl std::error::Error for Refused {}

impl Zabbix {
    /// The API of the Zabbix whose frontend is at `url` (such as `https://zabbix.example.com`),
    /// each call taking at most `timeout`.
    pub fn new(url: &str, token: &str, timeout: Duration) -> anyhow::Result<Zabbix> {
        Ok(Zabbix {
            http: hd_addon_sdk::http_client(timeout)?,
            endpoint: format!("{}/api_jsonrpc.php", url.trim_end_matches('/')),
            token: token.to_owned(),
            id: AtomicU64::new(1),
        })
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        authorized: bool,
    ) -> anyhow::Result<T> {
        self.send_within(method, params, authorized, None).await
    }

    /// Sends the call, taking at most `timeout` in place of the client's own when one is given.
    async fn send_within<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        authorized: bool,
        timeout: Option<Duration>,
    ) -> anyhow::Result<T> {
        let id = self.id.fetch_add(1, Ordering::Relaxed);
        let mut request = self
            .http
            .post(&self.endpoint)
            .header(reqwest::header::CONTENT_TYPE, "application/json-rpc")
            .body(
                json!({"jsonrpc": "2.0", "method": method, "params": params, "id": id}).to_string(),
            );
        if authorized {
            request = request.bearer_auth(&self.token);
        }
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = request
            .send()
            .await
            .with_context(|| format!("calling {method} on {}", self.endpoint))?;
        let status = response.status();
        if !status.is_success() {
            bail!("Zabbix answered {method} with {status}");
        }
        let answer: Answer = response
            .json()
            .await
            .with_context(|| format!("reading Zabbix's answer to {method}"))?;
        match (answer.error, answer.result) {
            (Some(e), _) => Err(Refused {
                method: method.to_owned(),
                message: e.message,
                data: e.data,
                code: e.code,
            }
            .into()),
            (None, Some(result)) => serde_json::from_value(result)
                .with_context(|| format!("reading Zabbix's answer to {method}")),
            (None, None) => bail!("Zabbix answered {method} with neither result nor error"),
        }
    }

    /// Calls `method` with `params`, with the token.
    pub async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> anyhow::Result<T> {
        self.send(method, params, true).await
    }

    /// Calls `method` with `params`, with the token, taking at most `timeout` rather than the
    /// time this API's calls are given, as a read of many hosts at once may need.
    pub async fn call_within<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> anyhow::Result<T> {
        self.send_within(method, params, true, Some(timeout)).await
    }

    /// The API's version, such as `7.0.5`; Zabbix answers it only to a call without a token.
    pub async fn version(&self) -> anyhow::Result<String> {
        self.send("apiinfo.version", json!({}), false).await
    }

    /// Every host group the token's user can read.
    pub async fn host_groups(&self) -> anyhow::Result<Vec<HostGroup>> {
        let groups: Vec<RawGroup> = self
            .call("hostgroup.get", json!({"output": ["groupid", "name"]}))
            .await?;
        Ok(groups
            .into_iter()
            .map(|g| HostGroup {
                id: g.groupid,
                name: g.name,
            })
            .collect())
    }

    /// The hosts in any of the groups with these ids, with all their groups; none for no group.
    pub async fn hosts(&self, group_ids: &[String]) -> anyhow::Result<Vec<Host>> {
        // Without groupids, host.get answers every host.
        if group_ids.is_empty() {
            return Ok(vec![]);
        }
        let hosts: Vec<RawHost> = self
            .call(
                "host.get",
                json!({
                    "output": ["hostid", "host", "name", "inventory_mode"],
                    "groupids": group_ids,
                    "selectHostGroups": ["groupid"],
                    "selectParentTemplates": ["name"],
                    "selectTags": ["tag", "value"],
                    "selectInventory": ["serialno_a", inventory::OS.name],
                }),
            )
            .await?;
        Ok(hosts.into_iter().map(Host::from).collect())
    }

    /// Gives each of these hosts the operating system it reports ([`reported_os`]): the latest
    /// value of its enabled item [`OS_ITEM`], else the inventory's OS when an enabled item fills
    /// it. Read in two calls for all the hosts at once, and in none for no host.
    pub async fn read_operating_systems(&self, hosts: &mut [Host]) -> anyhow::Result<()> {
        // Without hostids, item.get answers the items of every host.
        if hosts.is_empty() {
            return Ok(());
        }
        let host_ids: Vec<&str> = hosts.iter().map(|host| host.id.as_str()).collect();
        let (values, filling): (Vec<RawItemValue>, Vec<RawItemHost>) = tokio::try_join!(
            self.call(
                "item.get",
                json!({
                    "output": ["hostid", "key_", "lastvalue", "lastclock"],
                    "hostids": host_ids,
                    "filter": {"key_": [OS_ITEM], "status": item::ENABLED},
                }),
            ),
            self.call(
                "item.get",
                json!({
                    "output": ["hostid"],
                    "hostids": host_ids,
                    "filter": {
                        "inventory_link": inventory::OS.link.to_string(),
                        "status": item::ENABLED,
                    },
                }),
            ),
        )?;
        let mut values = first_values(values, &[OS_ITEM.to_owned()]);
        let filling: HashSet<String> = filling.into_iter().map(|item| item.hostid).collect();
        for host in hosts {
            let inventory = host
                .inventory_os
                .as_deref()
                .filter(|_| filling.contains(&host.id));
            host.traits.os = reported_os(values.remove(&host.id), inventory);
        }
        Ok(())
    }

    /// What the items with these keys hold of the hardware UUID of each of the hosts with these
    /// ids that has any of them, by host id. Read in one call for all the hosts, and in none for
    /// no host or no key.
    pub async fn hardware_uuids(
        &self,
        host_ids: &[String],
        keys: &[String],
    ) -> anyhow::Result<HashMap<String, LatestValue>> {
        // Without hostids, item.get answers the items of every host.
        if host_ids.is_empty() || keys.is_empty() {
            return Ok(HashMap::new());
        }
        let items: Vec<RawItemValue> = self
            .call(
                "item.get",
                json!({
                    "output": ["hostid", "key_", "lastvalue", "lastclock"],
                    "hostids": host_ids,
                    // An exact match of each key, as the help desk wrote it.
                    "filter": {"key_": keys},
                }),
            )
            .await?;
        Ok(first_values(items, keys))
    }
}

/// The default key of the item whose value is a host's hardware UUID: the SMBIOS UUID that
/// Windows reports through WMI, which Zabbix's agent on Windows reads.
pub const WMI_HARDWARE_UUID_ITEM: &str =
    r#"wmi.get[root\cimv2,"select UUID from Win32_ComputerSystemProduct"]"#;

/// The key of the item whose value is the operating system a host reports, which Zabbix's agent
/// answers on Windows as on Linux, such as `Windows Server 2025 Standard 24H2 build 26100.4061`.
pub const OS_ITEM: &str = "system.sw.os";

/// The operating system of a host whose item [`OS_ITEM`] holds `item` (`None` for a host without
/// it) and whose inventory's OS is `inventory` when an enabled item fills it, the inventory being
/// automatic (`Some("")` when it holds nothing yet): the item's latest value, else the
/// inventory's, which Zabbix keeps however old; no value when there is either and neither holds
/// one now, and none without either.
fn reported_os(item: Option<LatestValue>, inventory: Option<&str>) -> ReportedOs {
    let inventory = inventory.map(str::trim);
    match (item, inventory) {
        (Some(LatestValue::Value(os)), _) => ReportedOs::Value(os),
        (_, Some(os)) if !os.is_empty() => ReportedOs::Value(os.to_owned()),
        (Some(LatestValue::NoValue), _) | (None, Some(_)) => ReportedOs::NoValue,
        (None, None) => ReportedOs::Unreported,
    }
}

/// The keys of `assets.hardware_uuid_items` when the configuration gives none: the WMI query.
pub fn default_hardware_uuid_items() -> Vec<String> {
    vec![WMI_HARDWARE_UUID_ITEM.to_owned()]
}

/// What a host's items of some keys hold, such as those of the hardware UUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LatestValue {
    /// The latest value of the first of them, in the keys' order, that has one, trimmed.
    Value(String),
    /// None has a value: none yet, or none within Zabbix's *Max history display period* (24
    /// hours by default), as for an item that a computer switched off for longer has not sent.
    NoValue,
}

/// An item with its latest value, as `item.get` answers it.
#[derive(Deserialize)]
struct RawItemValue {
    hostid: String,
    key_: String,
    /// Empty when the item has no value within the frontend's *Max history display period* (24
    /// hours by default): never had one, or none since.
    #[serde(default)]
    lastvalue: String,
    /// `0` when it has none.
    #[serde(default)]
    lastclock: String,
}

/// An item, as `item.get` answers it with the host it is of alone.
#[derive(Deserialize)]
struct RawItemHost {
    hostid: String,
}

/// What each host's items with these keys hold, by host id: the value of the one whose key comes
/// first in `keys` among those with a value, trimmed, else no value; a host with none of the
/// items is left out.
fn first_values(items: Vec<RawItemValue>, keys: &[String]) -> HashMap<String, LatestValue> {
    let mut found: HashMap<String, Option<(usize, String)>> = HashMap::new();
    for item in items {
        let Some(rank) = keys.iter().position(|k| *k == item.key_) else {
            continue;
        };
        let first = found.entry(item.hostid).or_default();
        let value = item.lastvalue.trim();
        if value.is_empty() || matches!(item.lastclock.as_str(), "" | "0") {
            continue;
        }
        if first.as_ref().is_none_or(|(r, _)| rank < *r) {
            *first = Some((rank, value.to_owned()));
        }
    }
    found
        .into_iter()
        .map(|(host, first)| {
            let items = match first {
                Some((_, value)) => LatestValue::Value(value),
                None => LatestValue::NoValue,
            };
            (host, items)
        })
        .collect()
}

/// A Zabbix at a port of the test's own whose API answers each method as `answer` says: a result,
/// or `None` for the refusal a role that does not allow the method gives; with the calls it
/// received, as method and params.
#[cfg(test)]
pub(crate) async fn stub(
    answer: fn(&str, &Value) -> Option<Value>,
) -> (
    Zabbix,
    std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
) {
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let received = calls.clone();
    let app = axum::Router::new().route(
        "/api_jsonrpc.php",
        axum::routing::post(move |body: axum::body::Bytes| async move {
            let call: Value = serde_json::from_slice(&body).unwrap();
            let method = call["method"].as_str().unwrap_or_default().to_owned();
            received
                .lock()
                .unwrap()
                .push((method.clone(), call["params"].clone()));
            let mut answered = match answer(&method, &call["params"]) {
                Some(result) => json!({"result": result}),
                None => json!({"error": {"code": -32500, "message": "Application error.",
                    "data": format!("No permissions to call \"{method}\".")}}),
            };
            answered["jsonrpc"] = json!("2.0");
            answered["id"] = call["id"].clone();
            axum::Json(answered)
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let zabbix = Zabbix::new(&url, "zabbix-token", Duration::from_secs(5)).unwrap();
    (zabbix, calls)
}

/// Answers of Zabbix 7.0 about single hosts in `tests/fixtures`, in the shape real hosts are
/// answered with, their names, addresses and values invented: each the host as `host.get`
/// answers it with every field the add-on asks for, and its items as `item.get` does:
///
/// - `windows-server.json`: a Windows server with Zabbix's agent, whose host name and
///   architecture items fill the inventory, and whose location was typed by hand;
/// - `windows-pc.json`: a Windows PC with the same template;
/// - `nas.json`: a NAS read over SNMP, whose firmware, model, vendor, system description and
///   serial number items fill the inventory, with a disabled item linked to the architecture,
///   and a name (copied from another host), contact and location typed by hand; and the items
///   of a community template in the shape of QNAP's, with keys of its own and no tags (CPU usage,
///   volumes' free share and sizes, temperatures, a fan, disks' health, uptime), one disk's
///   temperature not supported and its health without a value, beside two CPUs of Zabbix's SNMP
///   keys;
/// - `hand-typed.json`: a Linux server whose inventory is manual, typed by hand, though an item
///   is linked to its OS;
/// - `linux-snmp.json`: a Linux server read over SNMP with the template "Linux by SNMP", with four
///   CPUs, one of them not supported, and file systems named by their items' `filesystem` tags;
/// - `firewall.json`: a firewall with the template "FreeBSD by Zabbix agent", which reports when
///   it started and its uptime, and no CPU or memory utilization;
/// - `windows-snmp.json`: a Windows PC read over SNMP with the template "Windows by SNMP", whose
///   file systems, and the problem of one, Windows names with their labels and serial numbers.
///
/// The items carry their tags and the triggers they are used in, as `selectTags` and
/// `selectTriggers` answer them; the Windows PCs, the NAS and the firewall have open problems, as
/// `problem.get` answers them.
#[cfg(test)]
pub(crate) mod recorded {
    pub const WINDOWS_SERVER: &str = include_str!("../tests/fixtures/windows-server.json");
    pub const WINDOWS_PC: &str = include_str!("../tests/fixtures/windows-pc.json");
    pub const NAS: &str = include_str!("../tests/fixtures/nas.json");
    pub const HAND_TYPED: &str = include_str!("../tests/fixtures/hand-typed.json");
    pub const LINUX_SNMP: &str = include_str!("../tests/fixtures/linux-snmp.json");
    pub const FIREWALL: &str = include_str!("../tests/fixtures/firewall.json");
    pub const WINDOWS_SNMP: &str = include_str!("../tests/fixtures/windows-snmp.json");
    pub const ALL: [&str; 7] = [
        WINDOWS_SERVER,
        WINDOWS_PC,
        NAS,
        HAND_TYPED,
        LINUX_SNMP,
        FIREWALL,
        WINDOWS_SNMP,
    ];

    use serde_json::{Value, json};

    /// What a Zabbix with the hosts of `recordings` answers, for [`stub`](super::stub): the
    /// hosts and items of the ids and groups asked for that match the exact `filter` and the
    /// `search` (ignoring case, from the start with `startSearch`; any of them with
    /// `searchByAny`), as Zabbix picks them, their problems, and no events.
    pub fn answer(recordings: &[&str], method: &str, params: &Value) -> Option<Value> {
        let recorded: Vec<Value> = recordings
            .iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        let all = |method: &str| -> Vec<Value> {
            recorded
                .iter()
                .flat_map(|r| r[method].as_array().cloned().unwrap_or_default())
                .collect()
        };
        let asked = |object: &Value| {
            let of_host = |key: &str, value: &Value| match params[key].as_array() {
                Some(ids) => ids.contains(value),
                None => true,
            };
            let in_group = match params["groupids"].as_array() {
                Some(groups) => object["hostgroups"]
                    .as_array()
                    .is_some_and(|hg| hg.iter().any(|g| groups.contains(&g["groupid"]))),
                None => true,
            };
            let as_list = |wanted: &Value| match wanted {
                Value::Array(values) => values.clone(),
                value => vec![value.clone()],
            };
            let mut criteria: Vec<bool> = vec![];
            if let Some(filter) = params["filter"].as_object() {
                criteria.extend(filter.iter().map(|(field, wanted)| {
                    as_list(wanted).iter().any(|w| match w {
                        Value::String(_) => object[field] == *w,
                        other => object[field] == json!(other.to_string()),
                    })
                }));
            }
            if let Some(search) = params["search"].as_object() {
                let from_start = params["startSearch"] == json!(true);
                criteria.extend(search.iter().map(|(field, patterns)| {
                    let value = object[field].as_str().unwrap_or_default().to_lowercase();
                    as_list(patterns).iter().any(|pattern| {
                        let pattern = pattern.as_str().unwrap_or_default().to_lowercase();
                        if from_start {
                            value.starts_with(&pattern)
                        } else {
                            value.contains(&pattern)
                        }
                    })
                }));
            }
            // As Zabbix does, `searchByAny` takes an object matching any criterion of the filter
            // or the search, not all of them.
            let matched = if params["searchByAny"] == json!(true) {
                criteria.is_empty() || criteria.contains(&true)
            } else {
                !criteria.contains(&false)
            };
            of_host("hostids", &object["hostid"]) && in_group && matched
        };
        Some(match method {
            "host.get" | "item.get" => {
                Value::Array(all(method).into_iter().filter(|o| asked(o)).collect())
            }
            // Problems name no host: those of the recordings of the hosts asked for.
            "problem.get" => Value::Array(
                recorded
                    .iter()
                    .filter(|r| {
                        r["host.get"]
                            .as_array()
                            .is_some_and(|h| h.iter().any(asked))
                    })
                    .flat_map(|r| r[method].as_array().cloned().unwrap_or_default())
                    .collect(),
            ),
            "event.get" => json!([]),
            _ => panic!("no recorded answer to {method}"),
        })
    }
}

impl RawHost {
    /// The visible name, or the technical one when it has none.
    fn visible_name(&self) -> String {
        match self.name.trim() {
            "" => self.host.trim().to_owned(),
            name => name.to_owned(),
        }
    }
}

impl From<RawHost> for Host {
    fn from(raw: RawHost) -> Host {
        let name = raw.visible_name();
        Host {
            id: raw.hostid,
            name,
            group_ids: raw.hostgroups.into_iter().map(|g| g.groupid).collect(),
            traits: HostTraits {
                templates: raw.parent_templates.into_iter().map(|t| t.name).collect(),
                tags: raw.tags.into_iter().map(|t| (t.tag, t.value)).collect(),
                os: ReportedOs::Unreported,
            },
            serial_number: raw
                .inventory
                .get("serialno_a")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            inventory_os: (raw.inventory_mode == inventory::AUTOMATIC).then(|| {
                raw.inventory
                    .get(inventory::OS.name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            }),
        }
    }
}

/// Zabbix's event of an alert: a problem event of a trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    /// Its current severity, which an update in Zabbix may have changed from the trigger's.
    pub severity: Severity,
    /// The event's name: the trigger's name, or its event name when it has one, with the macros
    /// resolved when the problem started.
    pub name: String,
    /// The event's tags, as name and value: the trigger's, the items' and the host's.
    pub tags: Vec<(String, String)>,
    /// The ids of the hosts of the trigger's items; usually one.
    pub host_ids: Vec<String>,
    /// When the problem started, in seconds since the Unix epoch.
    pub clock: i64,
    /// The trigger's operational data, with its macros resolved when the problem started; empty
    /// when the trigger has none.
    pub operational_data: String,
    /// The id of the event that recovered the problem; none while it is open.
    pub recovery_id: Option<String>,
}

/// The recovery event of a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryEvent {
    /// When it happened, in seconds since the Unix epoch.
    pub clock: i64,
    /// The id of the user who closed the problem by hand; none when it recovered by itself.
    pub closed_by: Option<String>,
}

/// The Zabbix user the add-on calls Zabbix as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnUser {
    pub id: String,
    pub username: String,
}

/// An update a user made of a problem, as `event.acknowledge` makes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acknowledgement {
    pub user_id: String,
    /// Empty when it has none.
    pub message: String,
}

/// The bits of `event.acknowledge`'s `action`.
const CLOSE: u32 = 1;
const ACKNOWLEDGE: u32 = 2;
const ADD_MESSAGE: u32 = 4;

/// A host by its visible name, with its host groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostWithGroups {
    pub id: String,
    /// The visible name, or the technical one when it has none.
    pub name: String,
    pub groups: Vec<HostGroup>,
}

/// An event as `event.get` answers it; Zabbix's numbers come as strings, such as `"4"`.
#[derive(Deserialize)]
struct RawEvent {
    eventid: String,
    value: String,
    severity: String,
    name: String,
    clock: String,
    #[serde(default)]
    opdata: String,
    /// `0` while the problem is open.
    #[serde(default)]
    r_eventid: String,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    hosts: Vec<RawHost>,
}

impl RawEvent {
    fn read(self) -> anyhow::Result<Event> {
        if self.value != "1" {
            bail!(
                "Zabbix's event {} is the recovery of a problem: give the event id of the problem",
                self.eventid
            );
        }
        let severity = self
            .severity
            .parse()
            .ok()
            .and_then(Severity::from_number)
            .with_context(|| {
                format!(
                    "Zabbix's event {} has the severity {:?}, which is none of Zabbix's",
                    self.eventid, self.severity
                )
            })?;
        let clock = self.clock.parse().with_context(|| {
            format!(
                "Zabbix's event {} started at {:?}, which is no time",
                self.eventid, self.clock
            )
        })?;
        Ok(Event {
            id: self.eventid,
            severity,
            name: self.name,
            tags: self.tags.into_iter().map(|t| (t.tag, t.value)).collect(),
            host_ids: self.hosts.into_iter().map(|h| h.hostid).collect(),
            clock,
            operational_data: self.opdata.trim().to_owned(),
            recovery_id: Some(self.r_eventid).filter(|id| !id.is_empty() && id != "0"),
        })
    }
}

/// How Zabbix's sending of a message alert stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertStatus {
    Sent,
    /// Failed, after its retries.
    Failed,
    /// Not sent yet, or not yet processed: Zabbix is still trying.
    Underway,
}

impl AlertStatus {
    /// From `alert.get`'s `status` of a message alert: 0 not sent, 1 sent, 2 failed, 3 new.
    fn from_number(status: &str) -> Option<AlertStatus> {
        match status {
            "1" => Some(AlertStatus::Sent),
            "2" => Some(AlertStatus::Failed),
            "0" | "3" => Some(AlertStatus::Underway),
            _ => None,
        }
    }
}

/// A message alert as `alert.get` answers it with the fields the add-on asks for.
#[derive(Deserialize)]
struct RawAlert {
    /// The event that set the action's operation off: a recovery's alert has the recovery event.
    eventid: String,
    status: String,
    /// `0` for a message, `1` for a remote command.
    #[serde(default)]
    alerttype: String,
}

/// The statuses of the message alerts, by the event that set them off.
fn statuses(alerts: Vec<RawAlert>) -> HashMap<String, Vec<AlertStatus>> {
    let mut by_event: HashMap<String, Vec<AlertStatus>> = HashMap::new();
    for alert in alerts {
        if !matches!(alert.alerttype.as_str(), "" | "0") {
            continue;
        }
        if let Some(status) = AlertStatus::from_number(&alert.status) {
            by_event.entry(alert.eventid).or_default().push(status);
        }
    }
    by_event
}

/// What the add-on's Zabbix user reads of the alerts Zabbix sent through the webhook's media
/// type: since Zabbix 7.0.9, a user that is not a Super admin reads only the message alerts sent
/// to itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertAccess {
    pub super_admin: bool,
    /// The user has a media of the webhook's media type, so that the alerts sent to it are its
    /// own.
    pub has_the_media: bool,
}

impl AlertAccess {
    pub fn reads_the_webhook_s_alerts(self) -> bool {
        self.super_admin || self.has_the_media
    }
}

/// The user type of `user.checkAuthentication`: a number, 3 for a Super admin.
fn super_admin(user_type: &Value) -> bool {
    match user_type {
        Value::Number(n) => n.as_u64() == Some(3),
        Value::String(s) => s == "3",
        _ => false,
    }
}

/// A problem as `problem.get` answers it with the fields the add-on asks for.
#[derive(Deserialize)]
struct RawProblem {
    eventid: String,
    /// `1` while suppressed.
    #[serde(default)]
    suppressed: String,
    /// The problem it is a symptom of; `0` for a cause.
    #[serde(default)]
    cause_eventid: String,
}

/// The event ids of the problems that are neither suppressed nor symptoms.
fn active(problems: Vec<RawProblem>) -> Vec<String> {
    problems
        .into_iter()
        .filter(|p| p.suppressed != "1" && matches!(p.cause_eventid.as_str(), "" | "0"))
        .map(|p| p.eventid)
        .collect()
}

impl Zabbix {
    /// The id of the media type with this name, when the add-on's user reads it.
    pub async fn media_type_id(&self, name: &str) -> anyhow::Result<Option<String>> {
        #[derive(Deserialize)]
        struct MediaType {
            mediatypeid: String,
        }
        let found: Vec<MediaType> = self
            .call(
                "mediatype.get",
                json!({"output": ["mediatypeid"], "filter": {"name": [name]}}),
            )
            .await?;
        Ok(found.into_iter().next().map(|m| m.mediatypeid))
    }

    /// What the add-on's user reads of the alerts of the media type `media_type`.
    pub async fn alert_access(&self, media_type: &str) -> anyhow::Result<AlertAccess> {
        #[derive(Deserialize)]
        struct Me {
            userid: String,
            #[serde(rename = "type", default)]
            user_type: Value,
        }
        #[derive(Deserialize)]
        struct Media {
            mediatypeid: String,
        }
        #[derive(Deserialize)]
        struct User {
            #[serde(default)]
            medias: Vec<Media>,
        }
        // Zabbix answers it only to a call without a token in the header.
        let me: Me = self
            .send(
                "user.checkAuthentication",
                json!({"token": self.token}),
                false,
            )
            .await?;
        if super_admin(&me.user_type) {
            return Ok(AlertAccess {
                super_admin: true,
                has_the_media: false,
            });
        }
        let users: Vec<User> = self
            .call(
                "user.get",
                json!({"userids": [me.userid], "output": ["userid"],
                       "selectMedias": ["mediatypeid"]}),
            )
            .await?;
        Ok(AlertAccess {
            super_admin: false,
            has_the_media: users
                .iter()
                .flat_map(|u| &u.medias)
                .any(|m| m.mediatypeid == media_type),
        })
    }

    /// The statuses of the message alerts of the media type `media_type` that these events set
    /// off, such as recovery events, by event id; an event without any is left out.
    pub async fn alert_statuses(
        &self,
        events: &[String],
        media_type: &str,
    ) -> anyhow::Result<HashMap<String, Vec<AlertStatus>>> {
        if events.is_empty() {
            return Ok(HashMap::new());
        }
        let alerts: Vec<RawAlert> = self
            .call(
                "alert.get",
                json!({"eventids": events, "mediatypeids": [media_type],
                       "output": ["eventid", "status", "alerttype"]}),
            )
            .await?;
        Ok(statuses(alerts))
    }

    /// Whether the add-on's user reads any alert of the media type `media_type` at all.
    pub async fn any_alert(&self, media_type: &str) -> anyhow::Result<bool> {
        let alerts: Vec<Value> = self
            .call(
                "alert.get",
                json!({"mediatypeids": [media_type], "output": ["alertid"], "limit": 1}),
            )
            .await?;
        Ok(!alerts.is_empty())
    }
}

impl From<RawHost> for HostWithGroups {
    fn from(raw: RawHost) -> HostWithGroups {
        HostWithGroups {
            name: raw.visible_name(),
            id: raw.hostid,
            groups: raw
                .hostgroups
                .into_iter()
                .map(|g| HostGroup {
                    id: g.groupid,
                    name: g.name,
                })
                .collect(),
        }
    }
}

impl Zabbix {
    /// The problem event of a trigger with this id.
    pub async fn problem_event(&self, id: &str) -> anyhow::Result<Event> {
        match self.find_problem_event(id).await? {
            Some(event) => Ok(event),
            None => bail!(
                "Zabbix has no event {id} of a trigger's problem that the add-on's user can read"
            ),
        }
    }

    /// The problem event of a trigger with this id; none when Zabbix has none that the add-on's
    /// user can read, such as one its housekeeper removed.
    pub async fn find_problem_event(&self, id: &str) -> anyhow::Result<Option<Event>> {
        self.readable_problem_events(&[id.to_owned()])
            .await?
            .into_iter()
            .next()
            .transpose()
    }

    /// The problem events of triggers with these ids that the add-on's user can read, each read
    /// on its own, so that one the add-on cannot read as a problem leaves the others; none for no
    /// id.
    pub async fn readable_problem_events(
        &self,
        ids: &[String],
    ) -> anyhow::Result<Vec<anyhow::Result<Event>>> {
        // Without eventids, event.get answers every event.
        if ids.is_empty() {
            return Ok(vec![]);
        }
        // event.get answers the events of triggers only, unless asked for another source.
        let events: Vec<RawEvent> = self
            .call(
                "event.get",
                json!({
                    "eventids": ids,
                    "output": ["eventid", "value", "severity", "name", "clock", "opdata",
                               "r_eventid"],
                    "selectTags": ["tag", "value"],
                    "selectHosts": ["hostid", "host", "name"],
                }),
            )
            .await?;
        Ok(events.into_iter().map(RawEvent::read).collect())
    }

    /// The event ids of the problems of triggers open now on the hosts of the groups with these
    /// ids, in id order; none for no group. Left out are those a trigger action pauses its
    /// operations for by default, so that the webhook never had them: suppressed problems (in a
    /// maintenance, or suppressed by hand) and symptoms of another problem.
    pub async fn active_problems(&self, group_ids: &[String]) -> anyhow::Result<Vec<String>> {
        // Without groupids, problem.get answers the problems of every host.
        if group_ids.is_empty() {
            return Ok(vec![]);
        }
        let problems: Vec<RawProblem> = self
            .call(
                "problem.get",
                json!({
                    "groupids": group_ids,
                    "source": 0,
                    "object": 0,
                    "recent": false,
                    "output": ["eventid", "suppressed", "cause_eventid"],
                    "sortfield": ["eventid"],
                }),
            )
            .await?;
        Ok(active(problems))
    }

    /// The recovery event of a problem with this id: when it happened and, for a problem closed
    /// by hand, who closed it.
    pub async fn recovery_event(&self, id: &str) -> anyhow::Result<RecoveryEvent> {
        #[derive(Deserialize)]
        struct Raw {
            clock: String,
            #[serde(default)]
            userid: String,
        }
        let events: Vec<Raw> = self
            .call(
                "event.get",
                json!({"eventids": [id], "output": ["clock", "userid"]}),
            )
            .await?;
        let Raw { clock, userid } = events
            .into_iter()
            .next()
            .with_context(|| format!("Zabbix has no event {id} that the add-on's user can read"))?;
        let clock = clock.parse().with_context(|| {
            format!("Zabbix's event {id} happened at {clock:?}, which is no time")
        })?;
        Ok(RecoveryEvent {
            clock,
            // 0 when the trigger's expression recovered it rather than a user.
            closed_by: Some(userid).filter(|id| !id.is_empty() && id != "0"),
        })
    }

    /// The Zabbix user whose API token the add-on calls Zabbix with.
    pub async fn own_user(&self) -> anyhow::Result<OwnUser> {
        #[derive(Deserialize)]
        struct User {
            userid: String,
            username: String,
        }
        // Zabbix answers it only to a call without a token in the header.
        let user: User = self
            .send(
                "user.checkAuthentication",
                json!({"token": self.token}),
                false,
            )
            .await?;
        Ok(OwnUser {
            id: user.userid,
            username: user.username,
        })
    }

    /// Whether the trigger of the problem event with this id allows closing its problems by hand
    /// (its `manual_close`).
    pub async fn allows_manual_close(&self, event: &str) -> anyhow::Result<bool> {
        #[derive(Deserialize)]
        struct Trigger {
            manual_close: String,
        }
        #[derive(Deserialize)]
        struct Related {
            #[serde(rename = "relatedObject")]
            related: Trigger,
        }
        let events: Vec<Related> = self
            .call(
                "event.get",
                json!({"eventids": [event], "output": ["eventid"],
                       "selectRelatedObject": ["triggerid", "manual_close"]}),
            )
            .await?;
        let event = events.into_iter().next().with_context(|| {
            format!("Zabbix has no event {event} that the add-on's user can read")
        })?;
        Ok(event.related.manual_close == "1")
    }

    /// The updates users made of the problem event with this id, such as acknowledgements.
    pub async fn acknowledgements(&self, event: &str) -> anyhow::Result<Vec<Acknowledgement>> {
        #[derive(Deserialize)]
        struct Raw {
            userid: String,
            #[serde(default)]
            message: String,
        }
        #[derive(Deserialize)]
        struct WithAcknowledges {
            #[serde(default)]
            acknowledges: Vec<Raw>,
        }
        let events: Vec<WithAcknowledges> = self
            .call(
                "event.get",
                json!({"eventids": [event], "output": ["eventid"],
                       "selectAcknowledges": ["userid", "message"]}),
            )
            .await?;
        Ok(events
            .into_iter()
            .flat_map(|e| e.acknowledges)
            .map(|a| Acknowledgement {
                user_id: a.userid,
                message: a.message,
            })
            .collect())
    }

    /// Acknowledges the problem event with this id with `message`, closing the problem when
    /// `close` says so, which its trigger must allow.
    pub async fn acknowledge(&self, event: &str, close: bool, message: &str) -> anyhow::Result<()> {
        let mut action = ACKNOWLEDGE | ADD_MESSAGE;
        if close {
            action |= CLOSE;
        }
        let _: Value = self
            .call(
                "event.acknowledge",
                json!({"eventids": [event], "action": action, "message": message}),
            )
            .await?;
        Ok(())
    }

    /// The hosts that `filter` selects, such as `{"hostids": [...]}`, with their groups.
    async fn hosts_with_groups(&self, filter: Value) -> anyhow::Result<Vec<HostWithGroups>> {
        let mut params = filter;
        params["output"] = json!(["hostid", "host", "name"]);
        params["selectHostGroups"] = json!(["groupid", "name"]);
        let hosts: Vec<RawHost> = self.call("host.get", params).await?;
        Ok(hosts.into_iter().map(HostWithGroups::from).collect())
    }

    /// The hosts with these ids, with their groups.
    pub async fn hosts_by_id(&self, ids: &[String]) -> anyhow::Result<Vec<HostWithGroups>> {
        // Without hostids, host.get answers every host.
        if ids.is_empty() {
            return Ok(vec![]);
        }
        self.hosts_with_groups(json!({"hostids": ids})).await
    }

    /// The host with this technical name, else with this visible name, with its groups; each is
    /// unique in Zabbix.
    pub async fn host_by_name(&self, name: &str) -> anyhow::Result<HostWithGroups> {
        for field in ["host", "name"] {
            let hosts = self
                .hosts_with_groups(json!({"filter": {field: [name]}}))
                .await?;
            if let Some(host) = hosts.into_iter().next() {
                return Ok(host);
            }
        }
        bail!("Zabbix has no host named {name:?} that the add-on's user can read")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An event as Zabbix 7.0 answers `event.get` with the fields the add-on asks for.
    #[test]
    fn a_problem_event_is_read_with_its_severity_name_tags_and_hosts() {
        let raw: RawEvent = serde_json::from_value(json!(
            {"eventid": "4213", "value": "1", "severity": "4",
             "name": "Mail queue of SRV-01 is too long", "clock": "1795801516",
             "opdata": "Queue: 1200", "r_eventid": "0",
             "tags": [{"tag": "service", "value": "mail"}, {"tag": "scope", "value": ""}],
             "hosts": [{"hostid": "10683", "host": "srv-01", "name": "SRV-01"}]}
        ))
        .unwrap();
        assert_eq!(
            raw.read().unwrap(),
            Event {
                id: "4213".into(),
                severity: Severity::High,
                name: "Mail queue of SRV-01 is too long".into(),
                tags: vec![
                    ("service".into(), "mail".into()),
                    ("scope".into(), String::new())
                ],
                host_ids: vec!["10683".into()],
                clock: 1_795_801_516,
                operational_data: "Queue: 1200".into(),
                recovery_id: None,
            }
        );
        // Recovered: the id of its recovery event.
        let recovered: RawEvent = serde_json::from_value(json!(
            {"eventid": "4213", "value": "1", "severity": "4", "name": "Disk full",
             "clock": "1795801516", "opdata": "", "r_eventid": "4220"}
        ))
        .unwrap();
        assert_eq!(
            recovered.read().unwrap().recovery_id.as_deref(),
            Some("4220")
        );
    }

    /// Alerts as Zabbix 7.0 answers `alert.get` with the fields the add-on asks for.
    #[test]
    fn the_alerts_statuses_are_read_by_their_event() {
        let raw: Vec<RawAlert> = serde_json::from_value(json!([
            {"eventid": "4220", "status": "2", "alerttype": "0"},
            {"eventid": "4220", "status": "1", "alerttype": "0"},
            {"eventid": "4221", "status": "3", "alerttype": "0"},
            {"eventid": "4222", "status": "0", "alerttype": "0"},
            {"eventid": "4223", "status": "1", "alerttype": "1"},
            {"eventid": "4224", "status": "9", "alerttype": "0"}
        ]))
        .unwrap();
        assert_eq!(
            statuses(raw),
            HashMap::from([
                (
                    "4220".to_owned(),
                    vec![AlertStatus::Failed, AlertStatus::Sent]
                ),
                ("4221".to_owned(), vec![AlertStatus::Underway]),
                ("4222".to_owned(), vec![AlertStatus::Underway]),
            ]),
            "a remote command's and an unknown status are left out"
        );
    }

    #[test]
    fn a_super_admin_reads_every_alert_and_another_user_those_of_its_own_media() {
        assert!(super_admin(&json!(3)) && super_admin(&json!("3")));
        for other in [json!(1), json!(2), json!("2"), Value::Null] {
            assert!(!super_admin(&other), "{other}");
        }
        let access = |super_admin, has_the_media| AlertAccess {
            super_admin,
            has_the_media,
        };
        assert!(access(true, false).reads_the_webhook_s_alerts());
        assert!(access(false, true).reads_the_webhook_s_alerts());
        assert!(!access(false, false).reads_the_webhook_s_alerts());
    }

    /// Problems as Zabbix 7.0 answers `problem.get` with the fields the add-on asks for.
    #[test]
    fn the_active_problems_leave_out_the_suppressed_ones_and_the_symptoms() {
        let raw: Vec<RawProblem> = serde_json::from_value(json!([
            {"eventid": "4213", "suppressed": "0", "cause_eventid": "0"},
            {"eventid": "4214", "suppressed": "1", "cause_eventid": "0"},
            {"eventid": "4215", "suppressed": "0", "cause_eventid": "4213"},
            {"eventid": "4216", "suppressed": "0", "cause_eventid": "0"}
        ]))
        .unwrap();
        assert_eq!(active(raw), ["4213", "4216"]);
    }

    #[test]
    fn a_recovery_event_is_no_alert() {
        let raw: RawEvent = serde_json::from_value(json!(
            {"eventid": "4220", "value": "0", "severity": "0", "name": "Mail queue is too long",
             "clock": "1795801522", "opdata": "", "r_eventid": "0", "tags": [], "hosts": []}
        ))
        .unwrap();
        assert_eq!(
            raw.read().unwrap_err().to_string(),
            "Zabbix's event 4220 is the recovery of a problem: give the event id of the problem"
        );
    }

    #[test]
    fn a_host_is_read_with_its_groups_and_its_visible_name() {
        let raw: Vec<RawHost> = serde_json::from_value(json!([
            {"hostid": "10683", "host": "srv-01", "name": "SRV-01 (Brightfield)",
             "hostgroups": [{"groupid": "22", "name": "Brightfield/Offices"}]},
            {"hostid": "10685", "host": "printer-02", "name": "", "hostgroups": []}
        ]))
        .unwrap();
        let hosts: Vec<HostWithGroups> = raw.into_iter().map(HostWithGroups::from).collect();
        assert_eq!(
            hosts,
            [
                HostWithGroups {
                    id: "10683".into(),
                    name: "SRV-01 (Brightfield)".into(),
                    groups: vec![HostGroup {
                        id: "22".into(),
                        name: "Brightfield/Offices".into()
                    }],
                },
                HostWithGroups {
                    id: "10685".into(),
                    name: "printer-02".into(),
                    groups: vec![],
                },
            ]
        );
    }

    /// Items as Zabbix 7.0 answers `item.get` with the fields the add-on asks for, in no order
    /// in particular: an item without a value, one never pushed to and one whose value is older
    /// than the frontend's *Max history display period*, has an empty `lastvalue` and a
    /// `lastclock` of `0`.
    #[test]
    fn a_host_s_hardware_uuid_is_the_first_value_of_the_items_keys_in_their_order() {
        let keys = [
            WMI_HARDWARE_UUID_ITEM.to_owned(),
            "system.hw.uuid".to_owned(),
        ];
        let item = |host: &str, key: &str, value: &str, clock: &str| {
            json!({"itemid": "1", "hostid": host, "key_": key, "lastvalue": value,
                   "lastclock": clock})
        };
        let raw: Vec<RawItemValue> = serde_json::from_value(json!([
            // A value, as read, but for surrounding white space.
            item(
                "10683",
                WMI_HARDWARE_UUID_ITEM,
                " 9B2E4F71-3C8D-4A06-B5E2-7D1F0A6C4E93 ",
                "1796349390"
            ),
            // Both keys: the first, though Zabbix answers it last.
            item(
                "10684",
                "system.hw.uuid",
                "6a0d3e58-1f4c-4b97-8e2a-c35b9d7f1046",
                "1796349390"
            ),
            item(
                "10684",
                WMI_HARDWARE_UUID_ITEM,
                "E7C41B09-8D26-4F3A-9B5E-0A2C6D8F1374",
                "1796349390"
            ),
            // The first without a value yet, or with a blank one: the next.
            item("10685", WMI_HARDWARE_UUID_ITEM, "", "0"),
            item(
                "10685",
                "system.hw.uuid",
                "3f9a7c20-5e1b-4d84-a6c3-b20e8d4f7a15",
                "1796349390"
            ),
            item("10686", WMI_HARDWARE_UUID_ITEM, "  ", "1796349390"),
            item(
                "10686",
                "system.hw.uuid",
                "c18e5b3d-7a2f-4096-b4d1-e95f0c2a6b87",
                "1796349390"
            ),
            // The items, but no value at all.
            item("10687", WMI_HARDWARE_UUID_ITEM, "", "0"),
            item("10687", "system.hw.uuid", "", "0"),
            // A key not asked for.
            item(
                "10688",
                "system.uname",
                "Windows WS-07 10.0.19045",
                "1796349390"
            ),
        ]))
        .unwrap();
        let value = |uuid: &str| LatestValue::Value(uuid.to_owned());
        assert_eq!(
            first_values(raw, &keys),
            HashMap::from([
                (
                    "10683".to_owned(),
                    value("9B2E4F71-3C8D-4A06-B5E2-7D1F0A6C4E93")
                ),
                (
                    "10684".to_owned(),
                    value("E7C41B09-8D26-4F3A-9B5E-0A2C6D8F1374")
                ),
                (
                    "10685".to_owned(),
                    value("3f9a7c20-5e1b-4d84-a6c3-b20e8d4f7a15")
                ),
                (
                    "10686".to_owned(),
                    value("c18e5b3d-7a2f-4096-b4d1-e95f0c2a6b87")
                ),
                ("10687".to_owned(), LatestValue::NoValue),
            ]),
            "a host without any of the items is left out"
        );
    }

    #[tokio::test]
    async fn the_hardware_uuids_of_all_the_hosts_take_one_call_and_no_key_none() {
        let (zabbix, received) = stub(|_, _| {
            Some(json!([
                {"itemid": "50740", "hostid": "10683", "key_": "system.hw.uuid",
                 "lastvalue": "9b2e4f71-3c8d-4a06-b5e2-7d1f0a6c4e93", "lastclock": "1796349390"},
                {"itemid": "50741", "hostid": "10684", "key_": "system.hw.uuid",
                 "lastvalue": "e7c41b09-8d26-4f3a-9b5e-0a2c6d8f1374", "lastclock": "1796349390"}
            ]))
        })
        .await;
        let hosts = ["10683".to_owned(), "10684".to_owned()];
        let keys = ["system.hw.uuid".to_owned()];

        // No key, or no host: nothing to read, and no call.
        assert_eq!(
            zabbix.hardware_uuids(&hosts, &[]).await.unwrap(),
            HashMap::new()
        );
        assert_eq!(
            zabbix.hardware_uuids(&[], &keys).await.unwrap(),
            HashMap::new()
        );
        assert!(received.lock().unwrap().is_empty());

        let read = zabbix.hardware_uuids(&hosts, &keys).await.unwrap();
        assert_eq!(read.len(), 2, "{read:?}");
        let received = received.lock().unwrap();
        let [(method, params)] = &received[..] else {
            panic!("one call for every host, not {received:?}");
        };
        assert_eq!(method, "item.get");
        assert_eq!(params["hostids"], json!(hosts));
        assert_eq!(params["filter"], json!({"key_": keys}));
    }

    /// Hosts as Zabbix 7.0 answers `host.get` with the fields the add-on asks for: an inventory
    /// that is automatic, one that is manual and one that is off (an empty array). The serial
    /// number is read whatever the inventory's mode, the OS only from an automatic one.
    #[test]
    fn a_host_is_read_with_its_groups_templates_tags_serial_number_and_inventory_s_os() {
        let raw: Vec<RawHost> = serde_json::from_value(json!([
            {"hostid": "10683", "host": "srv-01", "name": "SRV-01 (Brightfield)",
             "inventory_mode": "1",
             "hostgroups": [{"groupid": "22"}, {"groupid": "23"}],
             "parentTemplates": [{"name": "Linux by Zabbix agent"}],
             "tags": [{"tag": "device", "value": "server"}],
             "inventory": {"serialno_a": " SN-0042 ", "os": " Linux 6.1.0-31-amd64 "}},
            {"hostid": "10684", "host": "srv-02", "name": "", "inventory_mode": "0",
             "hostgroups": [{"groupid": "22"}], "parentTemplates": [], "tags": [],
             "inventory": {"serialno_a": "SN-0043", "os": "Debian GNU/Linux 12"}},
            {"hostid": "10685", "host": "printer-02", "name": "", "inventory_mode": "-1",
             "hostgroups": [{"groupid": "22"}], "parentTemplates": [], "tags": [],
             "inventory": []}
        ]))
        .unwrap();
        let hosts: Vec<Host> = raw.into_iter().map(Host::from).collect();
        assert_eq!(
            hosts,
            [
                Host {
                    id: "10683".into(),
                    name: "SRV-01 (Brightfield)".into(),
                    group_ids: vec!["22".into(), "23".into()],
                    traits: HostTraits {
                        templates: vec!["Linux by Zabbix agent".into()],
                        tags: vec![("device".into(), "server".into())],
                        os: ReportedOs::Unreported,
                    },
                    serial_number: Some("SN-0042".into()),
                    inventory_os: Some("Linux 6.1.0-31-amd64".into()),
                },
                Host {
                    id: "10684".into(),
                    name: "srv-02".into(),
                    group_ids: vec!["22".into()],
                    traits: HostTraits::default(),
                    serial_number: Some("SN-0043".into()),
                    inventory_os: None,
                },
                Host {
                    id: "10685".into(),
                    name: "printer-02".into(),
                    group_ids: vec!["22".into()],
                    traits: HostTraits::default(),
                    serial_number: None,
                    inventory_os: None,
                },
            ]
        );
    }

    #[test]
    fn a_host_reports_its_os_item_s_value_else_the_inventory_s_an_item_fills() {
        let value = |os: &str| LatestValue::Value(os.into());
        let windows = "Windows Server 2025 Standard 24H2 build 26100.4061";
        let cases = [
            (
                Some(value(windows)),
                None,
                ReportedOs::Value(windows.into()),
            ),
            // The item first, as the inventory may hold another item's words for it.
            (
                Some(value(windows)),
                Some("Windows Server 2025"),
                ReportedOs::Value(windows.into()),
            ),
            // The item without a value now: the inventory's, which Zabbix keeps however old.
            (
                Some(LatestValue::NoValue),
                Some(" Windows Server 2025 "),
                ReportedOs::Value("Windows Server 2025".into()),
            ),
            (
                None,
                Some("StoreOS 5.2.3"),
                ReportedOs::Value("StoreOS 5.2.3".into()),
            ),
            // Something that reports it, holding nothing now.
            (Some(LatestValue::NoValue), None, ReportedOs::NoValue),
            (Some(LatestValue::NoValue), Some(""), ReportedOs::NoValue),
            (None, Some(" "), ReportedOs::NoValue),
            // Nothing that reports it.
            (None, None, ReportedOs::Unreported),
        ];
        for (item, inventory, os) in cases {
            assert_eq!(
                reported_os(item.clone(), inventory),
                os,
                "{item:?} {inventory:?}"
            );
        }
    }

    /// Hosts with an automatic inventory: `10683` with the item `system.sw.os`, `10684` with an
    /// item filling the inventory's OS, `10685` with neither (its inventory's OS typed by hand);
    /// `10686`'s inventory is manual, so the item linked to its OS fills nothing.
    fn reporting_hosts(method: &str, params: &Value) -> Option<Value> {
        assert_eq!(method, "item.get");
        assert_eq!(
            params["hostids"],
            json!(["10683", "10684", "10685", "10686"])
        );
        Some(if params["filter"]["key_"] == json!([OS_ITEM]) {
            assert_eq!(params["filter"]["status"], "0", "{params}");
            json!([{"itemid": "70412", "hostid": "10683", "key_": "system.sw.os",
                    "lastvalue": "Windows 11 Pro 23H2 build 22631.5335",
                    "lastclock": "1796349390"}])
        } else {
            assert_eq!(
                params["filter"],
                json!({"inventory_link": "5", "status": "0"}),
                "{params}"
            );
            json!([{"itemid": "70533", "hostid": "10684"},
                   {"itemid": "70534", "hostid": "10686"}])
        })
    }

    #[tokio::test]
    async fn the_hosts_operating_systems_take_two_calls_and_no_host_none() {
        let (zabbix, received) = stub(reporting_hosts).await;
        zabbix.read_operating_systems(&mut []).await.unwrap();
        assert!(received.lock().unwrap().is_empty());

        let host = |id: &str, inventory_os: Option<&str>| Host {
            id: id.into(),
            name: format!("host {id}"),
            group_ids: vec![],
            traits: HostTraits::default(),
            serial_number: None,
            inventory_os: inventory_os.map(Into::into),
        };
        let mut hosts = [
            host("10683", Some("")),
            host("10684", Some("Linux 5.10.60")),
            host("10685", Some("Hand-typed Linux")),
            host("10686", None),
        ];
        zabbix.read_operating_systems(&mut hosts).await.unwrap();
        assert_eq!(
            hosts.iter().map(|h| &h.traits.os).collect::<Vec<_>>(),
            [
                &ReportedOs::Value("Windows 11 Pro 23H2 build 22631.5335".into()),
                &ReportedOs::Value("Linux 5.10.60".into()),
                &ReportedOs::Unreported,
                &ReportedOs::Unreported,
            ]
        );
        assert_eq!(received.lock().unwrap().len(), 2);
    }

    /// A mapping by operating system before one by template, as `zabbix.example.toml` has them:
    /// the Windows server is a server, the Windows PC a desktop, though both have the template.
    #[tokio::test]
    async fn recorded_hosts_take_the_kind_of_the_operating_system_they_report() {
        use crate::kinds::{KindMapping, Kinds, Match};
        let (zabbix, _) =
            stub(|method, params| recorded::answer(&recorded::ALL, method, params)).await;
        let mapping = |matches: Match, kind: &str| KindMapping {
            matches,
            kind: kind.into(),
        };
        let kinds = Kinds {
            mappings: vec![
                mapping(Match::Os("Server".into()), "Server"),
                mapping(Match::Template("Windows by Zabbix agent".into()), "Desktop"),
                mapping(Match::Os("debian".into()), "Server"),
            ],
            default: "Network device".into(),
        };
        let mut hosts = zabbix.hosts(&["41".into(), "22".into()]).await.unwrap();
        zabbix.read_operating_systems(&mut hosts).await.unwrap();
        let read: Vec<(&str, &ReportedOs, &str)> = hosts
            .iter()
            .map(|h| {
                (
                    h.name.as_str(),
                    &h.traits.os,
                    kinds.kind_of(&h.traits, None),
                )
            })
            .collect();
        let os = |os: &str| ReportedOs::Value(os.into());
        assert_eq!(
            read,
            [
                (
                    "OAK-FS01",
                    &os("Windows Server 2025 Standard 24H2 build 26100.4061"),
                    "Server"
                ),
                (
                    "OAK-PC-014",
                    &os("Windows 11 Pro 23H2 build 22631.5335"),
                    "Desktop"
                ),
                // No item system.sw.os: the inventory's OS, which an item fills.
                ("BF-NAS-01", &os("Linux 5.10.60"), "Network device"),
                // The item, never the inventory typed by hand.
                ("BF-SRV-02", &os("Debian GNU/Linux 12 (bookworm)"), "Server"),
            ]
        );
        assert_eq!(
            hosts
                .iter()
                .map(|h| h.serial_number.as_deref())
                .collect::<Vec<_>>(),
            [None, None, Some("Q22B0F8814"), Some("SN-0042")],
            "the serial number for the catalog, as before, whatever fills it"
        );
    }
}
