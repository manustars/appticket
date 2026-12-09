//! The standard measures of a host's live details (ADR 0018), read from the items of Zabbix's
//! official templates by their keys: its CPU and memory utilization, else the memory's sizes,
//! each file system as a volume, and when it started. The items' `component` tag confirms a key:
//! an item tagged as another component is not taken for one, while an item without the tag is
//! taken by its key. Only the latest value of an enabled, supported item counts, and each measure
//! is as of when Zabbix received it, or, for an item whose preprocessing discards unchanged values
//! until a heartbeat, of the latest instant the add-on can vouch for it ([`as_of`]), which its
//! update interval moves on. The items of other templates are read by the rows of the
//! configuration's [`ItemTable`], which come before these keys.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use hd_addon_sdk::live_details::{
    MAX_LABEL, MAX_MEASURES, MAX_TIMES, MAX_VOLUME_NAME, Measure, StandardMeasure, Time, Unit,
};
use hd_addon_sdk::{DetailState, Field};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::details::{at_most, item, label, measure_state};
use crate::item_table::ItemTable;
use crate::rules::Severity;

/// The beginnings of the keys of the items that may give a standard measure, which `item.get`
/// looks for: a few items more than those taken, such as `system.cpu.util[,idle]`, rather than
/// every item of the host.
const KEYS: [&str; 11] = [
    "system.cpu.util",
    "vm.memory.util",
    "vm.memory.size[",
    "vfs.fs.dependent.size[",
    "vfs.fs.size[",
    "vfs.fs.pused[",
    "vfs.fs.total[",
    "system.boottime",
    "system.uptime",
    "system.hw.uptime[",
    "system.net.uptime[",
];

/// `item.get` of the items of the host with this id whose keys begin as one of [`KEYS`] or as the
/// name of a key of `table`'s, with their types, update intervals, latest values, preprocessing,
/// tags and the triggers that use them, and, for the table's rows, their names and the inventory
/// fields they fill. Disabled and unsupported items are left out by [`of`], since `searchByAny`
/// would take a filter as one more way to match.
pub fn item_params(host: &str, table: &ItemTable) -> Value {
    let mut output = vec![
        "key_",
        "type",
        "delay",
        "status",
        "state",
        "lastvalue",
        "lastclock",
    ];
    let mut keys: Vec<&str> = KEYS.to_vec();
    if !table.is_empty() {
        output.extend(["name", "name_resolved", "inventory_link"]);
        for name in table.key_names() {
            if !keys.contains(&name) {
                keys.push(name);
            }
        }
    }
    json!({
        "output": output,
        "hostids": [host],
        "search": {"key_": keys},
        "startSearch": true,
        "searchByAny": true,
        "selectTags": ["tag", "value"],
        "selectTriggers": ["triggerid"],
        "selectPreprocessing": ["type", "params"],
    })
}

/// An item of the host as [`item_params`] asks for it.
#[derive(Debug, Deserialize)]
pub struct RawMeasureItem {
    pub(crate) key_: String,
    /// Its name as written, `name_resolved` with its user macros resolved, and the number of
    /// the inventory field it fills, `0` for none, asked for only with a table of items.
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) name_resolved: String,
    #[serde(default)]
    pub(crate) inventory_link: String,
    /// One of the codes in [`item`](crate::details::item).
    #[serde(default, rename = "type")]
    kind: String,
    /// Its update interval as written: `0` for an item that does not poll, such as a dependent
    /// one, and with `;` and flexible or scheduling intervals after the first.
    #[serde(default)]
    delay: String,
    /// `0` enabled, `1` disabled.
    #[serde(default)]
    status: String,
    /// `0` normal, `1` not supported.
    #[serde(default)]
    state: String,
    /// Empty when it has no value within Zabbix's *Max history display period*.
    #[serde(default)]
    pub(crate) lastvalue: String,
    /// `0` when it has none.
    #[serde(default)]
    lastclock: String,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    triggers: Vec<RawTrigger>,
    /// Its preprocessing steps, in their order.
    #[serde(default)]
    preprocessing: Vec<RawStep>,
}

/// A preprocessing step of an item.
#[derive(Debug, Deserialize)]
struct RawStep {
    /// Zabbix's code of the step, such as [`DISCARD_UNCHANGED_WITH_HEARTBEAT`].
    #[serde(rename = "type")]
    kind: String,
    /// Its parameters, one per line.
    #[serde(default)]
    params: String,
}

/// The code of the preprocessing step that discards a value unchanged since the one kept before,
/// until its heartbeat, its only parameter, has passed since that one.
const DISCARD_UNCHANGED_WITH_HEARTBEAT: &str = "20";

#[derive(Debug, Deserialize)]
struct RawTag {
    tag: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Deserialize)]
struct RawTrigger {
    triggerid: String,
}

/// What an item gives, by its key.
#[derive(Debug)]
enum Role {
    /// `system.cpu.util`: the utilization of all the CPUs.
    Cpu,
    /// `system.cpu.util[snmp,<cpu>]`: the utilization of one CPU of several.
    OneCpu,
    /// The percentage of memory used.
    Memory(MemoryItem),
    /// A size of the memory in bytes, of which a host whose template gives no percentage used
    /// shows the share used.
    MemorySize(MemorySize),
    /// The percentage of a file system's space used, by the file system's name.
    Used(String),
    /// A file system's size in bytes.
    Total(String),
    /// When the host started.
    Boot(BootItem),
}

/// The items that give the percentage of memory used, the one taken first first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MemoryItem {
    /// `vm.memory.util` of the agent's templates of Zabbix 7.0, `vm.memory.utilization` of
    /// Linux's of Zabbix 6.0, which an upgrade keeps until the template is imported again.
    Agent,
    /// `vm.memory.util[snmp]`.
    Snmp,
}

/// The sizes of the memory, in bytes, that `vm.memory.size[<mode>]` gives.
#[derive(Debug, Clone, Copy)]
enum MemorySize {
    Total,
    Available,
    Used,
}

/// The items that say when the host started, the one taken first first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BootItem {
    /// `system.boottime`, when it started as a Unix time.
    BootTime,
    /// `system.uptime`, the seconds since it started, as the others below.
    Uptime,
    /// `system.hw.uptime[…]`, SNMP's of the hardware.
    HardwareUptime,
    /// `system.net.uptime[…]`, the SNMP agent's own, which restarts with the agent alone.
    AgentUptime,
}

impl Role {
    /// The value of the `component` tag that confirms the role; none for boot, whose items the
    /// templates tag as the system.
    fn component(&self) -> Option<&'static str> {
        match self {
            Role::Cpu | Role::OneCpu => Some("cpu"),
            Role::Memory(_) | Role::MemorySize(_) => Some("memory"),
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
        ("vm.memory.util" | "vm.memory.utilization", []) => Role::Memory(MemoryItem::Agent),
        ("vm.memory.util", [snmp]) if snmp.eq_ignore_ascii_case("snmp") => {
            Role::Memory(MemoryItem::Snmp)
        }
        ("vm.memory.size", ["total"]) => Role::MemorySize(MemorySize::Total),
        ("vm.memory.size", ["available"]) => Role::MemorySize(MemorySize::Available),
        ("vm.memory.size", ["used"]) => Role::MemorySize(MemorySize::Used),
        ("vfs.fs.dependent.size" | "vfs.fs.size", [fs, "pused"]) => Role::Used((*fs).to_owned()),
        // The size's mode is `total` when it is not given.
        ("vfs.fs.dependent.size" | "vfs.fs.size", [fs] | [fs, "" | "total"]) => {
            Role::Total((*fs).to_owned())
        }
        ("vfs.fs.pused", [_]) => Role::Used(file_system()?),
        ("vfs.fs.total", [_]) => Role::Total(file_system()?),
        ("system.boottime", []) => Role::Boot(BootItem::BootTime),
        ("system.uptime", []) => Role::Boot(BootItem::Uptime),
        ("system.hw.uptime", _) => Role::Boot(BootItem::HardwareUptime),
        ("system.net.uptime", _) => Role::Boot(BootItem::AgentUptime),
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
pub(crate) fn parse_key(key: &str) -> Option<(&str, Vec<String>)> {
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

/// The latest value of an item, when Zabbix received it and the latest instant it is known to
/// hold ([`as_of`]), with the severity of the worst open problem of a trigger that uses it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reading {
    pub value: f64,
    /// When Zabbix received the value, from which an uptime counts.
    pub at: OffsetDateTime,
    /// What the value is as of.
    pub as_of: OffsetDateTime,
    pub severity: Option<Severity>,
}

/// The latest value of `item` when it is enabled, supported and has one that is a finite number,
/// as of the latest instant it is known to hold when the host's items last received a value at
/// `latest` ([`latest_received`]).
pub(crate) fn reading(
    item: &RawMeasureItem,
    triggers: &HashMap<String, Severity>,
    latest: Option<OffsetDateTime>,
) -> Option<Reading> {
    let at = received(item)?;
    let value: f64 = item.lastvalue.trim().parse().ok()?;
    value.is_finite().then(|| Reading {
        value,
        at,
        as_of: vouched(item, at, latest),
        severity: severity(item, triggers),
    })
}

/// When the host's `items` last received a value, as the newest of their latest values: those
/// whose values come from the host, leaving out the items the server makes itself (calculated
/// and internal ones), whose values may keep coming when the host's do not.
pub(crate) fn latest_received(items: &[RawMeasureItem]) -> Option<OffsetDateTime> {
    items
        .iter()
        .filter(|item| !MADE_BY_THE_SERVER.contains(&item.kind.as_str()))
        .filter_map(received)
        .max()
}

/// The types of the items whose values Zabbix's server makes itself.
const MADE_BY_THE_SERVER: [&str; 2] = [item::CALCULATED, item::INTERNAL];

/// What the latest value of `item` is as of, when it is enabled, supported and has one, the host's
/// items having last received a value at `latest` ([`latest_received`]): when Zabbix received it,
/// unless the item's preprocessing discards unchanged values until a heartbeat, so that an
/// unchanged value is not received again; then the latest instant the add-on can vouch for it,
/// the newest of when it was received and `latest`, but never more than the heartbeat and the
/// item's update interval after it was received, by when its first poll after the heartbeat
/// would have kept an unchanged value again. An interval it cannot read ([`interval`]) leaves
/// the heartbeat alone.
pub(crate) fn as_of(
    item: &RawMeasureItem,
    latest: Option<OffsetDateTime>,
) -> Option<OffsetDateTime> {
    received(item).map(|at| vouched(item, at, latest))
}

/// What `item`'s value received at `at` is as of, as [`as_of`] says.
fn vouched(
    item: &RawMeasureItem,
    at: OffsetDateTime,
    latest: Option<OffsetDateTime>,
) -> OffsetDateTime {
    let Some(heartbeat) = heartbeat(item) else {
        return at;
    };
    let vouched_for = interval(item)
        .and_then(|interval| heartbeat.checked_add(interval))
        .unwrap_or(heartbeat);
    let until = at.checked_add(vouched_for).unwrap_or(at);
    latest.map_or(at, |latest| latest.max(at)).min(until)
}

/// The heartbeat of the step of `item`'s preprocessing that discards unchanged values, as
/// [`duration`] reads it. None without such a step, or when it is anything else, such as a user
/// macro, which `item.get` does not resolve.
fn heartbeat(item: &RawMeasureItem) -> Option<time::Duration> {
    let step = item
        .preprocessing
        .iter()
        .find(|step| step.kind == DISCARD_UNCHANGED_WITH_HEARTBEAT)?;
    duration(&step.params)
}

/// The update interval of `item`, as [`duration`] reads it. None for an item that does not poll,
/// and when it is anything else: a user macro, which `item.get` does not resolve, or an interval
/// with flexible or scheduling ones after it, when the poll after the heartbeat may come later.
fn interval(item: &RawMeasureItem) -> Option<time::Duration> {
    duration(&item.delay)
}

/// A time as Zabbix writes it: whole seconds, or a whole number with `s`, `m`, `h`, `d` or `w`.
/// None when it is anything else, or zero.
fn duration(given: &str) -> Option<time::Duration> {
    let given = given.trim();
    let (number, unit) = match given.strip_suffix(|c: char| c.is_ascii_alphabetic()) {
        Some(number) => (number, &given[number.len()..]),
        None => (given, "s"),
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: i64 = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => return None,
    };
    let duration = number.parse::<i64>().ok()?.checked_mul(seconds)?;
    (duration > 0).then(|| time::Duration::seconds(duration))
}

/// When Zabbix received the latest value of `item`, when it is enabled, supported and has one.
pub(crate) fn received(item: &RawMeasureItem) -> Option<OffsetDateTime> {
    if item.status != "0" || item.state != "0" {
        return None;
    }
    let clock: i64 = item.lastclock.trim().parse().ok()?;
    if clock <= 0 {
        return None;
    }
    instant(OffsetDateTime::from_unix_timestamp(clock).ok()?)
}

/// The severity of the worst open problem of a trigger that uses `item`, if any.
pub(crate) fn severity(
    item: &RawMeasureItem,
    triggers: &HashMap<String, Severity>,
) -> Option<Severity> {
    item.triggers
        .iter()
        .filter_map(|t| triggers.get(&t.triggerid).copied())
        .max()
}

/// `at`, when the contract can write it: years 0 to 9999.
pub(crate) fn instant(at: OffsetDateTime) -> Option<OffsetDateTime> {
    at.format(&Rfc3339).is_ok().then_some(at)
}

/// `measure` read at `as_of`, with the state an open problem of `severity` gives it, if any.
pub(crate) fn measured(
    measure: Measure,
    as_of: OffsetDateTime,
    severity: Option<Severity>,
) -> Measure {
    let measure = measure.as_of(as_of);
    match severity {
        Some(severity) => measure.state(measure_state(severity)),
        None => measure,
    }
}

/// The items of one file system: its name as first given, the percentage used and the size.
#[derive(Debug)]
struct Volume {
    name: String,
    used: Option<Reading>,
    total: Option<Reading>,
}

impl Volume {
    /// Its measure, none without the percentage used: a bar of the bytes used out of its size
    /// when it has one, else the percentage.
    fn measure(self) -> Option<Measure> {
        let used = self.used?;
        let named = at_most(&format!("Volume {}", self.name), MAX_LABEL);
        let label = label(&named, &named);
        let standard = StandardMeasure::volume(&self.name);
        // The bar is filled as Zabbix's percentage, which its triggers judge.
        let bytes = self
            .total
            .map(|total| (total, (total.value * used.value / 100.0).round()))
            .filter(|(total, bytes)| total.value > 0.0 && bytes.is_finite());
        Some(match bytes {
            Some((total, bytes)) => measured(
                Measure::new(label, bytes, Unit::Bytes)
                    .max(total.value)
                    .standard_measure(standard),
                used.as_of.min(total.as_of),
                used.severity.max(total.severity),
            ),
            None => measured(
                Measure::new(label, used.value, Unit::Percent).standard_measure(standard),
                used.as_of,
                used.severity,
            ),
        })
    }
}

/// The sizes of the memory, each from its first item.
#[derive(Debug, Default)]
struct MemorySizes {
    total: Option<Reading>,
    available: Option<Reading>,
    used: Option<Reading>,
}

impl MemorySizes {
    /// The memory as a bar of the bytes used out of the total, for a template that gives no
    /// percentage used: the total less those available, as Linux's `vm.memory.util` is
    /// `100 - pavailable`, else those used, as Windows's is `used / total`. None without a total.
    fn measure(self) -> Option<Measure> {
        let total = self.total.filter(|total| total.value > 0.0)?;
        let (bytes, read) = match (self.available, self.used) {
            (Some(available), _) => (total.value - available.value, available),
            (None, Some(used)) => (used.value, used),
            (None, None) => return None,
        };
        // More available or used than the total is no reading of the memory a bar could show.
        (0.0..=total.value).contains(&bytes).then(|| {
            measured(
                Measure::new(label("Memory", "Memoria"), bytes, Unit::Bytes)
                    .max(total.value)
                    .standard_measure(StandardMeasure::memory()),
                total.as_of.min(read.as_of),
                total.severity.max(read.severity),
            )
        })
    }
}

/// How much a measure is worth keeping when not all of them fit: one with a problem more than
/// one with a warning, more than one without a state, which an open problem would give it.
fn worth(measure: &Measure) -> u8 {
    match measure.state {
        Some(DetailState::Problem) => 2,
        Some(DetailState::Warning) => 1,
        _ => 0,
    }
}

/// Where in `measures` the measure least worth keeping is, other than the CPU and the memory:
/// of those of the least [`worth`], a value of a row of the table that is no standard measure
/// before a volume, and the last first, so that a full disk is not left out for being late in
/// the alphabet, nor a hot one for being late among the table's. None with nothing else.
pub(crate) fn least_worth_measure(measures: &[Measure]) -> Option<usize> {
    measures
        .iter()
        .enumerate()
        .filter_map(|(at, measure)| {
            let volume = match &measure.standard_measure {
                None => false,
                Some(standard) if standard.as_str().starts_with("volume:") => true,
                Some(_) => return None,
            };
            Some((at, (worth(measure), volume, Reverse(at))))
        })
        .min_by_key(|(_, order)| *order)
        .map(|(at, _)| at)
}

/// The measures, times and text fields of a host whose items, as [`item_params`] asks for them,
/// are `items`, the worst open problems of the triggers with these ids being of these
/// severities: its standard measures by the keys of Zabbix's templates, its CPU, memory and
/// volumes, by name, and when it started, then what the rows of `table` give, which come first:
/// an item a row matches is no standard key's, and a standard measure a row gives takes the
/// place of the one the keys give. As many as the contract allows, those least worth keeping
/// left out first ([`least_worth_measure`]), and the boot and the OS first of the times and of
/// the text fields.
pub fn of(
    items: &[RawMeasureItem],
    triggers: &HashMap<String, Severity>,
    table: &ItemTable,
) -> (Vec<Measure>, Vec<Time>, Vec<Field>) {
    let latest = latest_received(items);
    let given = table.read_items(items, triggers, latest);
    let mut cpu: Option<Reading> = None;
    let mut cpus: Vec<Reading> = vec![];
    let mut memory: Option<(MemoryItem, Reading)> = None;
    let mut memory_sizes = MemorySizes::default();
    // By the volume's standard measure.
    let mut volumes: BTreeMap<String, Volume> = BTreeMap::new();
    let mut boot: Option<(BootItem, Reading)> = None;
    for (i, item) in items.iter().enumerate() {
        if given.taken.contains(&i) {
            continue;
        }
        let (Some(role), Some(read)) = (role(item), reading(item, triggers, latest)) else {
            continue;
        };
        match &role {
            Role::Cpu => cpu = cpu.or(Some(read)),
            Role::OneCpu => cpus.push(read),
            Role::Memory(source) => {
                if memory.is_none_or(|(first, _)| *source < first) {
                    memory = Some((*source, read));
                }
            }
            Role::MemorySize(size) => {
                let slot = match size {
                    MemorySize::Total => &mut memory_sizes.total,
                    MemorySize::Available => &mut memory_sizes.available,
                    MemorySize::Used => &mut memory_sizes.used,
                };
                *slot = slot.or(Some(read));
            }
            Role::Used(file_system) | Role::Total(file_system) => {
                let Some((name, measure)) = volume_name(file_system) else {
                    continue;
                };
                // Two items of one volume, its name spelled apart, give it once: the first.
                let volume = volumes.entry(measure).or_insert(Volume {
                    name,
                    used: None,
                    total: None,
                });
                let slot = if matches!(role, Role::Used(_)) {
                    &mut volume.used
                } else {
                    &mut volume.total
                };
                *slot = slot.or(Some(read));
            }
            Role::Boot(source) => {
                if boot.is_none_or(|(first, _)| *source < first)
                    && started(*source, &read).is_some()
                {
                    boot = Some((*source, read));
                }
            }
        }
    }

    let mut measures = vec![];
    // The average of the CPUs, as of the oldest of their values.
    let cpu = cpu.or_else(|| {
        Some(Reading {
            at: cpus.iter().map(|c| c.at).min()?,
            as_of: cpus.iter().map(|c| c.as_of).min()?,
            value: cpus.iter().map(|c| c.value).sum::<f64>() / cpus.len() as f64,
            severity: cpus.iter().filter_map(|c| c.severity).max(),
        })
    });
    if let Some(cpu) = cpu {
        measures.push(measured(
            Measure::new(label("CPU", "CPU"), cpu.value, Unit::Percent)
                .standard_measure(StandardMeasure::cpu()),
            cpu.as_of,
            cpu.severity,
        ));
    }
    let memory = match memory {
        Some((_, memory)) => Some(measured(
            Measure::new(label("Memory", "Memoria"), memory.value, Unit::Percent)
                .standard_measure(StandardMeasure::memory()),
            memory.as_of,
            memory.severity,
        )),
        None => memory_sizes.measure(),
    };
    measures.extend(memory);
    measures.extend(volumes.into_values().filter_map(Volume::measure));
    let mut times: Vec<Time> = boot
        .and_then(|(source, read)| {
            Some(
                Time::new(label("Started", "Avviato"), started(source, &read)?)
                    .standard_measure(StandardMeasure::boot())
                    .as_of(read.as_of),
            )
        })
        .into_iter()
        .collect();

    let replaced = given.standard_measures();
    let kept = |standard: &Option<StandardMeasure>| {
        standard
            .as_ref()
            .is_none_or(|standard| !replaced.contains(standard.as_str()))
    };
    measures.retain(|measure| kept(&measure.standard_measure));
    times.retain(|time| kept(&time.standard_measure));
    measures.extend(given.measures);
    times.extend(given.times);
    while measures.len() > MAX_MEASURES
        && let Some(least) = least_worth_measure(&measures)
    {
        measures.remove(least);
    }
    // The boot and the OS first of their kind, so that, when the values the rows give do not all
    // fit, the one that took the place of the keys' boot, or of the inventory's OS, is kept.
    times.sort_by_key(|time| time.standard_measure != Some(StandardMeasure::boot()));
    times.truncate(MAX_TIMES);
    let mut fields = given.fields;
    fields.sort_by_key(|field| field.standard_measure != Some(StandardMeasure::os()));
    (measures, times, fields)
}

/// When the host started by `source` read as `read`: its value for `system.boottime`, a Unix
/// time; else the time of its value less the uptime it gives in seconds.
pub(crate) fn started(source: BootItem, read: &Reading) -> Option<OffsetDateTime> {
    // Beyond about 3000 years either way, the value is nothing the contract can write.
    if !(0.0..1e11).contains(&read.value) {
        return None;
    }
    let seconds = read.value.trunc() as i64;
    let at = if source == BootItem::BootTime {
        // A boot time of 0 is no time the host started, which was not in 1970, but none known.
        if seconds <= 0 {
            return None;
        }
        OffsetDateTime::from_unix_timestamp(seconds).ok()?
    } else {
        read.at.checked_sub(time::Duration::seconds(seconds))?
    };
    instant(at)
}

/// `text` without the labels and serial numbers Windows over SNMP names its volumes with, as in
/// `C:\ Label:System  Serial Number 6a3d2f1c`, which Zabbix copies into the names of file systems
/// and of their problems: `C:\`, and `FS [C:\]: Space is low` for a problem's name, so that no
/// serial number is shown. Windows writes ` Label:` for every volume, an empty label included,
/// so each is cut from there to the end of the serial number after it, before the next volume's
/// label, a label with a `]` included; else, without one, to the next `]` or the end. `Serial
/// Number` without a label before it is no volume's, as in `Chassis Serial Number has changed`,
/// and is left as it is.
pub(crate) fn without_volume_labels(text: &str) -> String {
    const LABEL: &str = " Label:";
    const SERIAL: &str = "Serial Number";
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(LABEL) {
        kept.push_str(&rest[..start]);
        let cut = &rest[start..];
        let next_label = cut[LABEL.len()..]
            .find(LABEL)
            .map_or(cut.len(), |at| LABEL.len() + at);
        let end = match cut[..next_label].find(SERIAL) {
            Some(at) => {
                let number = cut[at + SERIAL.len()..].trim_start();
                let length = number
                    .find(|c: char| !c.is_ascii_hexdigit())
                    .unwrap_or(number.len());
                cut.len() - number.len() + length
            }
            None => cut.find(']').unwrap_or(cut.len()),
        };
        rest = &cut[end..];
    }
    kept.push_str(rest);
    kept
}

/// The name of a volume as the label shows it and its standard measure, by the name of its file
/// system, without what [`without_volume_labels`] cuts: a drive's root alone is the drive by its
/// letter, `C:`, as the contract reads it, while a folder a volume is mounted in, as
/// `C:\mnt\data\`, is a volume of its own. None for a name empty or longer than the contract
/// allows.
pub(crate) fn volume_name(file_system: &str) -> Option<(String, String)> {
    let name = without_volume_labels(file_system);
    let name = name.trim();
    let bytes = name.as_bytes();
    let root = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2..].iter().all(|b| matches!(b, b'\\' | b'/'));
    let name = if root { &name[..2] } else { name };
    // The contract counts the name as it compares it, in lower case, which may be longer.
    let measure = StandardMeasure::volume(name);
    measure
        .as_str()
        .strip_prefix("volume:")
        .filter(|n| !n.is_empty() && n.chars().count() <= MAX_VOLUME_NAME)?;
    Some((name.to_owned(), measure.as_str().to_owned()))
}
