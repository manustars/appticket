//! The standard measures of a host's live details (ADR 0018), read from the items of Zabbix's
//! official templates by their keys: its CPU and memory utilization, each file system as a
//! volume, and when it started. The items' `component` tag confirms a key: an item tagged as
//! another component is not taken for one, while an item without the tag is taken by its key.
//! Only the latest value of an enabled, supported item counts, and each measure is as of when
//! Zabbix received it.

use std::collections::{BTreeMap, HashMap};

use hd_addon_sdk::DetailState;
use hd_addon_sdk::live_details::{
    MAX_LABEL, MAX_MEASURES, MAX_VOLUME_NAME, Measure, StandardMeasure, Time, Unit,
};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::details::label;

/// The beginnings of the keys of the items that may give a standard measure, which `item.get`
/// looks for: a few items more than those taken, such as `system.cpu.util[,idle]`, rather than
/// every item of the host.
const KEYS: [&str; 10] = [
    "system.cpu.util",
    "vm.memory.util",
    "vfs.fs.dependent.size[",
    "vfs.fs.size[",
    "vfs.fs.pused[",
    "vfs.fs.total[",
    "system.boottime",
    "system.uptime",
    "system.hw.uptime[",
    "system.net.uptime[",
];

/// `item.get` of the items of the host with this id whose keys begin as one of [`KEYS`], with
/// their latest values, tags and the triggers that use them. Disabled and unsupported items are
/// left out by [`of`], since `searchByAny` would take a filter as one more way to match.
pub fn item_params(host: &str) -> Value {
    json!({
        "output": ["key_", "status", "state", "lastvalue", "lastclock"],
        "hostids": [host],
        "search": {"key_": KEYS},
        "startSearch": true,
        "searchByAny": true,
        "selectTags": ["tag", "value"],
        "selectTriggers": ["triggerid"],
    })
}

/// An item of the host as [`item_params`] asks for it.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct RawMeasureItem {
    key_: String,
    /// `0` enabled, `1` disabled.
    #[serde(default)]
    status: String,
    /// `0` normal, `1` not supported.
    #[serde(default)]
    state: String,
    /// Empty when it has no value within Zabbix's *Max history display period*.
    #[serde(default)]
    lastvalue: String,
    /// `0` when it has none.
    #[serde(default)]
    lastclock: String,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    triggers: Vec<RawTrigger>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawTag {
    tag: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawTrigger {
    triggerid: String,
}

/// What an item gives, by its key.
#[derive(Debug, Clone, PartialEq)]
enum Role {
    /// `system.cpu.util`: the utilization of all the CPUs.
    Cpu,
    /// `system.cpu.util[snmp,<cpu>]`: the utilization of one CPU of several.
    OneCpu,
    /// `vm.memory.util`, before `vm.memory.util[snmp]` (rank 1).
    Memory(u8),
    /// The percentage of a file system's space used, by the file system's name.
    Used(String),
    /// A file system's size in bytes.
    Total(String),
    /// When the host started: `system.boottime` (rank 0), else its uptime, `system.uptime`, the
    /// SNMP `system.hw.uptime[…]`, then `system.net.uptime[…]`, the SNMP agent's own.
    Boot(u8),
}

impl Role {
    /// The value of the `component` tag that confirms the role; none for boot, whose items the
    /// templates tag as the system.
    fn component(&self) -> Option<&'static str> {
        match self {
            Role::Cpu | Role::OneCpu => Some("cpu"),
            Role::Memory(_) => Some("memory"),
            Role::Used(_) | Role::Total(_) => Some("storage"),
            Role::Boot(_) => None,
        }
    }
}

/// The role of `item`, by its key and the file system its `filesystem` tag names, unless one of
/// its `component` tags says it is something else and none says it is that.
fn role(item: &RawMeasureItem) -> Option<Role> {
    let (name, params) = parse_key(&item.key_)?;
    let params: Vec<&str> = params.iter().map(String::as_str).collect();
    let tagged = |tag: &'static str| {
        item.tags
            .iter()
            .filter(move |t| t.tag == tag)
            .map(|t| t.value.trim())
    };
    let file_system = || {
        tagged("filesystem")
            .find(|fs| !fs.is_empty())
            .map(str::to_owned)
    };
    let role = match (name, params.as_slice()) {
        ("system.cpu.util", []) => Role::Cpu,
        ("system.cpu.util", [snmp, _]) if snmp.eq_ignore_ascii_case("snmp") => Role::OneCpu,
        ("vm.memory.util", []) => Role::Memory(0),
        ("vm.memory.util", [snmp]) if snmp.eq_ignore_ascii_case("snmp") => Role::Memory(1),
        ("vfs.fs.dependent.size" | "vfs.fs.size", [fs, "pused"]) => Role::Used((*fs).to_owned()),
        // The size's mode is `total` when it is not given.
        ("vfs.fs.dependent.size" | "vfs.fs.size", [fs] | [fs, "" | "total"]) => {
            Role::Total((*fs).to_owned())
        }
        ("vfs.fs.pused", [_]) => Role::Used(file_system()?),
        ("vfs.fs.total", [_]) => Role::Total(file_system()?),
        ("system.boottime", []) => Role::Boot(0),
        ("system.uptime", []) => Role::Boot(1),
        ("system.hw.uptime", _) => Role::Boot(2),
        ("system.net.uptime", _) => Role::Boot(3),
        _ => return None,
    };
    if let Some(expected) = role.component() {
        let mut components = tagged("component").peekable();
        if components.peek().is_some() && !components.any(|c| c == expected) {
            return None;
        }
    }
    Some(role)
}

/// The name and parameters of an item key as Zabbix writes it, such as
/// `vfs.fs.dependent.size[C:,pused]` or `vfs.fs.size["/mnt/a,b",pused]`: parameters split at
/// commas, quoted ones with `\"` for a quote, unquoted ones without their leading spaces. `None`
/// for a key with arrays of parameters, which no key read here has, or that is not one.
fn parse_key(key: &str) -> Option<(&str, Vec<String>)> {
    let key = key.trim();
    let Some(open) = key.find('[') else {
        return Some((key, vec![]));
    };
    let name = &key[..open];
    let mut rest = key[open + 1..].strip_suffix(']')?.chars().peekable();
    let mut params = vec![];
    loop {
        while rest.next_if_eq(&' ').is_some() {}
        let mut param = String::new();
        if rest.next_if_eq(&'"').is_some() {
            loop {
                match rest.next()? {
                    '\\' if rest.peek() == Some(&'"') => {
                        rest.next();
                        param.push('"');
                    }
                    '"' => break,
                    c => param.push(c),
                }
            }
            while rest.next_if_eq(&' ').is_some() {}
            params.push(param);
            match rest.next() {
                None => return Some((name, params)),
                Some(',') => continue,
                Some(_) => return None,
            }
        }
        loop {
            match rest.next() {
                None => {
                    params.push(param);
                    return Some((name, params));
                }
                Some(',') => break,
                Some('[' | ']' | '"') => return None,
                Some(c) => param.push(c),
            }
        }
        params.push(param);
    }
}

/// The latest value of an item and when Zabbix received it, with the state of the worst open
/// problem of a trigger that uses it.
#[derive(Debug, Clone, Copy)]
struct Reading {
    value: f64,
    at: OffsetDateTime,
    state: Option<DetailState>,
}

/// The latest value of `item` when it is enabled, supported and has one that is a finite number.
fn reading(item: &RawMeasureItem, triggers: &HashMap<String, DetailState>) -> Option<Reading> {
    if item.status != "0" || item.state != "0" {
        return None;
    }
    let value: f64 = item.lastvalue.trim().parse().ok()?;
    let clock: i64 = item.lastclock.trim().parse().ok()?;
    if !value.is_finite() || clock <= 0 {
        return None;
    }
    let at = instant(OffsetDateTime::from_unix_timestamp(clock).ok()?)?;
    let state = item
        .triggers
        .iter()
        .filter_map(|t| triggers.get(&t.triggerid).copied())
        .max_by_key(|state| how_bad(*state));
    Some(Reading { value, at, state })
}

/// `at`, when the contract can write it: years 0 to 9999.
fn instant(at: OffsetDateTime) -> Option<OffsetDateTime> {
    at.format(&Rfc3339).is_ok().then_some(at)
}

fn how_bad(state: DetailState) -> u8 {
    match state {
        DetailState::Ok => 0,
        DetailState::Warning => 1,
        DetailState::Problem => 2,
    }
}

/// The worse of two states, either of which may be none.
fn worse(a: Option<DetailState>, b: Option<DetailState>) -> Option<DetailState> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if how_bad(a) >= how_bad(b) { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// `measure` read at `as_of`, with `state` when it has one.
fn measured(measure: Measure, as_of: OffsetDateTime, state: Option<DetailState>) -> Measure {
    let measure = measure.as_of(as_of);
    match state {
        Some(state) => measure.state(state),
        None => measure,
    }
}

/// The standard measures of a host whose items, as [`item_params`] asks for them, are `items`,
/// the open problems of the triggers with these ids being of these states: its CPU, memory and
/// volumes, by name, as many as the contract allows, and when it started.
pub fn of(
    items: &[RawMeasureItem],
    triggers: &HashMap<String, DetailState>,
) -> (Vec<Measure>, Vec<Time>) {
    let mut cpu: Option<Reading> = None;
    let mut cpus: Vec<Reading> = vec![];
    let mut memory: Option<(u8, Reading)> = None;
    // By the volume's standard measure: its name as given first, the percentage used, the size.
    let mut volumes: BTreeMap<String, (String, Option<Reading>, Option<Reading>)> = BTreeMap::new();
    let mut boot: Option<(u8, Reading)> = None;
    for item in items {
        let (Some(role), Some(read)) = (role(item), reading(item, triggers)) else {
            continue;
        };
        match &role {
            Role::Cpu => cpu = cpu.or(Some(read)),
            Role::OneCpu => cpus.push(read),
            Role::Memory(rank) => {
                if memory.is_none_or(|(first, _)| *rank < first) {
                    memory = Some((*rank, read));
                }
            }
            Role::Used(file_system) | Role::Total(file_system) => {
                let Some((name, measure)) = volume_name(file_system) else {
                    continue;
                };
                // Two items of one volume, its name spelled apart, give it once: the first.
                let volume = volumes.entry(measure).or_insert((name, None, None));
                let slot = if matches!(role, Role::Used(_)) {
                    &mut volume.1
                } else {
                    &mut volume.2
                };
                *slot = slot.or(Some(read));
            }
            Role::Boot(rank) => {
                if boot.is_none_or(|(first, _)| *rank < first) && started(*rank, &read).is_some() {
                    boot = Some((*rank, read));
                }
            }
        }
    }

    let mut measures = vec![];
    // The average of the CPUs, as of the oldest of their values.
    let cpu = cpu.or_else(|| {
        Some(Reading {
            at: cpus.iter().map(|c| c.at).min()?,
            value: cpus.iter().map(|c| c.value).sum::<f64>() / cpus.len() as f64,
            state: cpus.iter().fold(None, |worst, c| worse(worst, c.state)),
        })
    });
    if let Some(cpu) = cpu {
        measures.push(measured(
            Measure::new(label("CPU", "CPU"), cpu.value, Unit::Percent)
                .standard_measure(StandardMeasure::cpu()),
            cpu.at,
            cpu.state,
        ));
    }
    if let Some((_, memory)) = memory {
        measures.push(measured(
            Measure::new(label("Memory", "Memoria"), memory.value, Unit::Percent)
                .standard_measure(StandardMeasure::memory()),
            memory.at,
            memory.state,
        ));
    }
    let room = MAX_MEASURES.saturating_sub(measures.len());
    measures.extend(
        volumes
            .into_iter()
            .filter_map(|(_, (name, used, total))| {
                let used = used?;
                let named = at_most_label(&format!("Volume {name}"));
                let label = label(&named, &named);
                let standard = StandardMeasure::volume(&name);
                // The bar is filled as Zabbix's percentage, which its triggers judge.
                let bytes = total
                    .map(|total| (total, (total.value * used.value / 100.0).round()))
                    .filter(|(total, bytes)| total.value > 0.0 && bytes.is_finite());
                Some(match bytes {
                    Some((total, bytes)) => measured(
                        Measure::new(label, bytes, Unit::Bytes)
                            .max(total.value)
                            .standard_measure(standard),
                        used.at.min(total.at),
                        worse(used.state, total.state),
                    ),
                    None => measured(
                        Measure::new(label, used.value, Unit::Percent).standard_measure(standard),
                        used.at,
                        used.state,
                    ),
                })
            })
            .take(room),
    );

    let times = boot
        .and_then(|(rank, read)| {
            Some(
                Time::new(label("Started", "Avviato"), started(rank, &read)?)
                    .standard_measure(StandardMeasure::boot())
                    .as_of(read.at),
            )
        })
        .into_iter()
        .collect();
    (measures, times)
}

/// When the host started by an item of rank `rank` of [`Role::Boot`] read as `read`: its value
/// for `system.boottime`, a Unix time; else the time of its value less the uptime it gives in
/// seconds.
fn started(rank: u8, read: &Reading) -> Option<OffsetDateTime> {
    // Beyond about 3000 years either way, the value is nothing the contract can write.
    if !(0.0..1e11).contains(&read.value) {
        return None;
    }
    let seconds = read.value.trunc() as i64;
    let at = if rank == 0 {
        OffsetDateTime::from_unix_timestamp(seconds).ok()?
    } else {
        read.at.checked_sub(time::Duration::seconds(seconds))?
    };
    instant(at)
}

/// The name of a volume as the label shows it and its standard measure, by the name of its file
/// system: a Windows drive as SNMP names it, such as `C:\ Label:System  Serial Number 6a3d2f1c`,
/// by its letter alone. None for a name empty or longer than the contract allows.
fn volume_name(file_system: &str) -> Option<(String, String)> {
    let name = file_system.trim();
    let bytes = name.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let name = if drive { &name[..2] } else { name };
    if name.is_empty() || name.chars().count() > MAX_VOLUME_NAME {
        return None;
    }
    let measure = StandardMeasure::volume(name);
    measure
        .as_str()
        .strip_prefix("volume:")
        .filter(|n| !n.is_empty())?;
    Some((name.to_owned(), measure.as_str().to_owned()))
}

/// `text`, cut to [`MAX_LABEL`] characters with an ellipsis when it is longer.
fn at_most_label(text: &str) -> String {
    if text.chars().count() <= MAX_LABEL {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MAX_LABEL - 1).collect();
    cut.push('…');
    cut
}
