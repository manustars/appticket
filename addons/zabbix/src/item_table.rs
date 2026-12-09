//! The table `[[live_details.items]]` of the configuration, which says what the items of templates
//! other than Zabbix's official ones mean, such as a NAS's community template with keys of its
//! own: each row an item key, with `*` for any parameter, shown as a measure, a time or a text
//! field, with its unit, its label, the standard measure it is and the item that gives its
//! maximum. The rows come before the standard keys ([`measures`](crate::measures)): an item a row
//! matches is shown as the row says and as no standard key, and a standard measure a row gives a
//! host takes the place of the one the standard keys would give it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use hd_addon_sdk::Field;
use hd_addon_sdk::live_details::{
    Label, MAX_LABEL, MAX_UNIT_TEXT, MAX_VALUE, MAX_VOLUME_NAME, Measure, StandardMeasure, Time,
    Unit,
};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::details::{at_most, label, measure_state};
use crate::inventory;
use crate::measures::{self, BootItem, RawMeasureItem};
use crate::rules::Severity;

/// The rows of the table, in the configuration's order.
#[derive(Debug, Clone, Default)]
pub struct ItemTable {
    rows: Vec<Row>,
}

/// A row as the configuration file writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRow {
    key: String,
    #[serde(rename = "as")]
    shown_as: String,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    complement: bool,
    /// A text, the same in every language, or a table of `en` and `it`.
    #[serde(default)]
    label: Option<toml::Value>,
    #[serde(default)]
    measure: Option<String>,
    #[serde(default)]
    max_key: Option<String>,
}

/// A row of the table, checked.
#[derive(Debug, Clone)]
struct Row {
    key: Pattern,
    shown: Shown,
    /// In English and Italian, with `$1` to `$9` for the item key's parameters; the item's name
    /// when none.
    label: Option<(String, String)>,
    measure: Option<Standard>,
}

/// The standard measure of a row's values.
#[derive(Debug, Clone)]
enum Standard {
    /// The same for each item, such as `cpu`.
    Is(StandardMeasure),
    /// A volume named by the item key's parameters, as `volume:$1` writes it.
    Volume(String),
}

/// How a row shows the value of its items.
#[derive(Debug, Clone)]
enum Shown {
    Measure {
        unit: Unit,
        /// The value shown is 100, or the maximum, less the item's.
        complement: bool,
        /// The item that gives the maximum, which makes the measure a bar.
        max_key: Option<Pattern>,
    },
    /// When the host started, from an uptime in seconds or a Unix time.
    Time(BootItem),
    Text,
}

/// An item key as a row writes it, with `*` for any parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
    name: String,
    /// Empty for a key without brackets.
    params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Param {
    Any,
    Is(String),
}

impl Pattern {
    /// The key `written`, or why it is none.
    fn read(written: &str, setting: &str) -> Result<Pattern, String> {
        let written = written.trim();
        if written.is_empty() {
            return Err(format!(
                "{setting} is blank: give the key of an item as Zabbix has it, with * for any \
                 parameter"
            ));
        }
        let whole = || {
            format!(
                "{setting} is {written:?}: * stands for a whole parameter, as in \
                 HdTemperatureEX[*]"
            )
        };
        let (name, params) = measures::parse_key(written)
            .filter(|(name, _)| !name.is_empty())
            .ok_or_else(|| {
                format!("{setting} is {written:?}, not an item key as Zabbix writes one")
            })?;
        if name.contains('*') {
            return Err(whole());
        }
        let params = params
            .into_iter()
            .map(|param| match param.as_str() {
                "*" => Ok(Param::Any),
                _ if param.contains('*') => Err(whole()),
                _ => Ok(Param::Is(param)),
            })
            .collect::<Result<_, _>>()?;
        Ok(Pattern {
            name: name.to_owned(),
            params,
        })
    }

    /// The parameters of `key` when it is an item key that matches.
    fn matches(&self, key: &str) -> Option<Vec<String>> {
        let (name, params) = measures::parse_key(key)?;
        let matched = name == self.name
            && params.len() == self.params.len()
            && self
                .params
                .iter()
                .zip(&params)
                .all(|(pattern, param)| match pattern {
                    Param::Any => true,
                    Param::Is(given) => given == param,
                });
        matched.then_some(params)
    }

    /// Of `params`, those of an item it matches, the ones its `*` stand for, in order.
    fn any_of<'a>(&self, params: &'a [String]) -> Vec<&'a str> {
        self.params
            .iter()
            .zip(params)
            .filter(|(pattern, _)| **pattern == Param::Any)
            .map(|(_, param)| param.as_str())
            .collect()
    }

    /// Whether `key` matches with its `*` standing for `wanted`, in order.
    fn matches_with(&self, key: &str, wanted: &[&str]) -> bool {
        self.matches(key)
            .is_some_and(|params| self.any_of(&params).iter().zip(wanted).all(|(a, b)| a == b))
    }

    fn anys(&self) -> usize {
        self.params.iter().filter(|p| **p == Param::Any).count()
    }

    /// Whether the parameter numbered `n`, from 1, is a `*`.
    fn is_any(&self, n: usize) -> bool {
        self.params.get(n - 1) == Some(&Param::Any)
    }
}

/// `text` with each `$n`, `$1` to `$9`, replaced by what `param` gives for `n`, and kept as it is
/// when it gives nothing.
fn replaced<'a>(text: &str, mut param: impl FnMut(usize) -> Option<&'a str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let n = (c == '$')
            .then(|| chars.peek().and_then(|d| d.to_digit(10)))
            .flatten()
            .filter(|n| *n > 0);
        match n.and_then(|n| param(n as usize)) {
            Some(param) => {
                chars.next();
                out.push_str(param);
            }
            None => out.push(c),
        }
    }
    out
}

/// The numbers `n` of the `$n` in `text`, `$1` to `$9`.
fn referenced(text: &str) -> Vec<usize> {
    let mut numbers = vec![];
    replaced(text, |n| {
        numbers.push(n);
        None
    });
    numbers
}

/// `text` with each `$n` replaced by the `n`th of `params`, from 1.
fn substituted(text: &str, params: &[String]) -> String {
    replaced(text, |n| params.get(n - 1).map(String::as_str))
}

impl ItemTable {
    /// The rows as the configuration file writes them, each a table of `[[live_details.items]]`.
    /// A row that does not fit is refused with a sentence naming it by its position and its key.
    pub fn read(written: Vec<toml::Value>) -> Result<ItemTable, String> {
        let mut rows: Vec<Row> = Vec::with_capacity(written.len());
        for (i, value) in written.into_iter().enumerate() {
            let position = i + 1;
            let named = match value.get("key").and_then(toml::Value::as_str) {
                Some(key) => format!("row {position} (key {:?})", key.trim()),
                None => format!("row {position}"),
            };
            if !value.is_table() {
                return Err(format!(
                    "live_details.items: row {position} is {value}, not a table: write each row \
                     under [[live_details.items]], with its key and as"
                ));
            }
            let row = RawRow::deserialize(value)
                .map_err(|e| e.message().trim().to_owned())
                .and_then(Row::try_from)
                .map_err(|reason| format!("live_details.items: {named}: {reason}"))?;
            if let Some(other) = rows.iter().position(|r| r.key == row.key) {
                return Err(format!(
                    "live_details.items: {named}: row {} has that key too: give each key one row",
                    other + 1
                ));
            }
            rows.push(row);
        }
        Ok(ItemTable { rows })
    }

    /// The table of `toml`, a configuration file or the part of one with the table.
    #[cfg(test)]
    pub(crate) fn from_toml(toml: &str) -> Result<ItemTable, String> {
        let file: toml::Value = toml::from_str(toml).unwrap();
        ItemTable::read(file["live_details"]["items"].as_array().unwrap().clone())
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The names of the keys of its rows' items and of their maximums, which `item.get` looks for
    /// as the beginnings of keys.
    pub(crate) fn key_names(&self) -> impl Iterator<Item = &str> {
        self.rows.iter().flat_map(|row| {
            let max_key = match &row.shown {
                Shown::Measure {
                    max_key: Some(max_key),
                    ..
                } => Some(max_key.name.as_str()),
                _ => None,
            };
            std::iter::once(row.key.name.as_str()).chain(max_key)
        })
    }

    /// What the rows give of a host whose items, as [`measures::item_params`] asks for them, are
    /// `items`, the worst open problems of the triggers with these ids being of these severities:
    /// for each row in order, each item it matches that no row before it did, by its parameters,
    /// numbers in their order. A standard measure is given once, by the first value that names
    /// it; another value naming it is left out. An item that fills a field of the inventory that
    /// never leaves the add-on, such as a serial number or a MAC address, is no row's.
    pub(crate) fn read_items(
        &self,
        items: &[RawMeasureItem],
        triggers: &HashMap<String, Severity>,
        latest: Option<OffsetDateTime>,
    ) -> Given {
        let mut given = Given::default();
        let mut standard: HashSet<String> = HashSet::new();
        for row in &self.rows {
            let mut matched: Vec<(usize, Vec<String>)> = items
                .iter()
                .enumerate()
                .filter(|(i, item)| {
                    !given.taken.contains(i)
                        && !inventory::fills_a_field_left_out(&item.inventory_link)
                })
                .filter_map(|(i, item)| Some((i, row.key.matches(&item.key_)?)))
                .collect();
            matched.sort_by(|a, b| in_order(&a.1, &b.1));
            for (i, params) in matched {
                given.taken.insert(i);
                let measure = row.standard_measure(&params);
                if measure
                    .as_ref()
                    .is_some_and(|m| standard.contains(m.as_str()))
                {
                    continue;
                }
                let Some(value) = row.value(&items[i], &params, items, triggers, latest) else {
                    continue;
                };
                if let Some(measure) = &measure {
                    standard.insert(measure.as_str().to_owned());
                }
                let value = match measure {
                    Some(measure) => value.standard_measure(measure),
                    None => value,
                };
                match value {
                    RowValue::Measure(shown) => given.measures.push(shown),
                    RowValue::Time(shown) => given.times.push(shown),
                    RowValue::Text(shown) => given.fields.push(shown),
                }
            }
        }
        given
    }
}

/// The value a row gives of an item.
enum RowValue {
    Measure(Measure),
    Time(Time),
    Text(Field),
}

impl RowValue {
    fn standard_measure(self, measure: StandardMeasure) -> RowValue {
        match self {
            RowValue::Measure(shown) => RowValue::Measure(shown.standard_measure(measure)),
            RowValue::Time(shown) => RowValue::Time(shown.standard_measure(measure)),
            RowValue::Text(shown) => RowValue::Text(shown.standard_measure(measure)),
        }
    }
}

/// Two items' parameters in the order their values are shown: parameter by parameter, numbers by
/// their value, before the others.
fn in_order(a: &[String], b: &[String]) -> Ordering {
    for (a, b) in a.iter().zip(b) {
        let order = match (a.trim().parse::<u64>(), b.trim().parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// What the rows give of a host: the values, and the items the rows matched, by their position
/// among the host's, which are no standard key's.
#[derive(Debug, Default)]
pub(crate) struct Given {
    pub measures: Vec<Measure>,
    pub times: Vec<Time>,
    pub fields: Vec<Field>,
    pub taken: HashSet<usize>,
}

impl Given {
    /// The standard measures its values name, as the contract writes them.
    pub fn standard_measures(&self) -> HashSet<&str> {
        let measures = self.measures.iter().map(|m| &m.standard_measure);
        let times = self.times.iter().map(|t| &t.standard_measure);
        let fields = self.fields.iter().map(|f| &f.standard_measure);
        measures
            .chain(times)
            .chain(fields)
            .flatten()
            .map(StandardMeasure::as_str)
            .collect()
    }
}

impl Row {
    /// The value of `item`, whose key's parameters are `params`, of the host whose items are
    /// `items`, with the state the open problems of the triggers that use it give it; none
    /// without a value. A measure with a maximum is as of the older of the two items' values,
    /// and coloured by the worse of their states. A measure shown as 100, or its maximum, less
    /// the item's value has none when that is outside 0 to 100, or to the maximum, as a free
    /// share or free bytes would then give no share or bytes used, or when its maximum has no
    /// value.
    fn value(
        &self,
        item: &RawMeasureItem,
        params: &[String],
        items: &[RawMeasureItem],
        triggers: &HashMap<String, Severity>,
        latest: Option<OffsetDateTime>,
    ) -> Option<RowValue> {
        let shown = self.label(item, params);
        match &self.shown {
            Shown::Measure {
                unit,
                complement,
                max_key,
            } => {
                let max = match max_key {
                    Some(max_key) => {
                        let wanted = self.key.any_of(params);
                        let max = items
                            .iter()
                            .filter(|m| max_key.matches_with(&m.key_, &wanted))
                            .find_map(|m| measures::reading(m, triggers, latest))
                            .filter(|max| max.value > 0.0);
                        if *complement && max.is_none() {
                            return None;
                        }
                        max
                    }
                    None => None,
                };
                let mut read = measures::reading(item, triggers, latest)?;
                if let Some(max) = max {
                    read.as_of = read.as_of.min(max.as_of);
                    read.severity = read.severity.max(max.severity);
                }
                let mut value = read.value;
                if *complement {
                    let ceiling = max.map_or(100.0, |max| max.value);
                    if !(0.0..=ceiling).contains(&value) {
                        return None;
                    }
                    value = ceiling - value;
                }
                let mut measure = Measure::new(shown, value, unit.clone());
                if let Some(max) = max {
                    measure = measure.max(max.value);
                }
                Some(RowValue::Measure(measures::measured(
                    measure,
                    read.as_of,
                    read.severity,
                )))
            }
            Shown::Time(clock) => {
                let read = measures::reading(item, triggers, latest)?;
                let at = measures::started(*clock, &read)?;
                Some(RowValue::Time(Time::new(shown, at).as_of(read.as_of)))
            }
            Shown::Text => {
                let at = measures::as_of(item, latest)?;
                let value = item.lastvalue.trim();
                if value.is_empty() {
                    return None;
                }
                let field = Field::new(shown, at_most(value, MAX_VALUE)).as_of(at);
                Some(RowValue::Text(match measures::severity(item, triggers) {
                    Some(severity) => field.state(measure_state(severity)),
                    None => field,
                }))
            }
        }
    }

    /// The label of the value of `item`, whose key's parameters are `params`: the row's, `$n`
    /// replaced by the `n`th parameter, else the item's name with its user macros resolved, else
    /// as written, else its key, at most as long as
    /// the contract allows. A language whose text the parameters leave blank has the item's name.
    /// What comes from Zabbix is without the labels and serial numbers of volumes, which Windows
    /// over SNMP writes into the names of file systems.
    fn label(&self, item: &RawMeasureItem, params: &[String]) -> Label {
        let name = [&item.name_resolved, &item.name, &item.key_]
            .into_iter()
            .map(|name| name.trim())
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        let name = measures::without_volume_labels(name);
        let name = name.trim();
        let params: Vec<String> = params
            .iter()
            .map(|param| measures::without_volume_labels(param).trim().to_owned())
            .collect();
        let text = |written: Option<&String>| {
            let text = written.map(|w| substituted(w, &params)).unwrap_or_default();
            let text = match text.trim() {
                "" => name,
                text => text,
            };
            at_most(text, MAX_LABEL)
        };
        label(
            &text(self.label.as_ref().map(|(en, _)| en)),
            &text(self.label.as_ref().map(|(_, it)| it)),
        )
    }

    /// The standard measure of the value of an item whose key's parameters are `params`; for a
    /// volume named by a parameter that is no volume's name, none.
    fn standard_measure(&self, params: &[String]) -> Option<StandardMeasure> {
        match self.measure.as_ref()? {
            Standard::Is(measure) => Some(measure.clone()),
            Standard::Volume(name) => {
                let (name, _) = measures::volume_name(&substituted(name, params))?;
                Some(StandardMeasure::volume(&name))
            }
        }
    }
}

/// The units a measure's row may give.
const UNITS: &str =
    "percent, bytes, bits_per_second, celsius, rpm or the text to show after the value";

/// A row's unit for a measure: one the core formats, else the text shown after the value.
fn unit(written: Option<String>) -> Result<Unit, String> {
    let written = written.ok_or_else(|| format!("unit is missing: give {UNITS}"))?;
    Ok(match written.trim() {
        "percent" => Unit::Percent,
        "bytes" => Unit::Bytes,
        "bits_per_second" => Unit::BitsPerSecond,
        "celsius" => Unit::Celsius,
        "rpm" => Unit::Rpm,
        "" => return Err(format!("unit is blank: give {UNITS}")),
        text if text.chars().count() > MAX_UNIT_TEXT => {
            return Err(format!(
                "unit is {text:?}: give a text of {MAX_UNIT_TEXT} characters or fewer"
            ));
        }
        text => Unit::Text(text.to_owned()),
    })
}

/// A row's label: a text, the same in English and Italian, or a table of `en` and `it`.
fn row_label(written: toml::Value) -> Result<(String, String), String> {
    const FORMS: &str = "give a text, or a table of en and it, such as label = { en = \"Fan $1\", \
                         it = \"Ventola $1\" }";
    let (en, it) = match &written {
        toml::Value::String(text) => (text.clone(), text.clone()),
        toml::Value::Table(table) if table.len() == 2 => {
            let text = |language: &str| table.get(language).and_then(toml::Value::as_str);
            match (text("en"), text("it")) {
                (Some(en), Some(it)) => (en.to_owned(), it.to_owned()),
                _ => return Err(format!("label is {written}: {FORMS}")),
            }
        }
        _ => return Err(format!("label is {written}: {FORMS}")),
    };
    for text in [&en, &it] {
        if text.trim().is_empty() {
            return Err(format!(
                "label is blank: {FORMS}, or leave label out to show the item's name"
            ));
        }
        let characters = text.trim().chars().count();
        if characters > MAX_LABEL {
            return Err(format!(
                "label {:?} is of {characters} characters: give one of {MAX_LABEL} or fewer",
                text.trim()
            ));
        }
    }
    Ok((en.trim().to_owned(), it.trim().to_owned()))
}

impl TryFrom<RawRow> for Row {
    type Error = String;

    fn try_from(raw: RawRow) -> Result<Row, String> {
        let key = Pattern::read(&raw.key, "key")?;
        let several = key.anys() > 0;
        let only_measures = |setting: &str| {
            format!(
                "{setting} is for a row with as = \"measure\": leave it out of a time or text row"
            )
        };
        let shown = match raw.shown_as.trim() {
            "measure" => {
                let unit = unit(raw.unit)?;
                let max_key = match raw.max_key {
                    Some(max_key) => {
                        let max_key = Pattern::read(&max_key, "max_key")?;
                        if unit == Unit::Percent {
                            return Err("a percentage is out of 100: leave max_key out, or give \
                                        the unit of the item's value"
                                .into());
                        }
                        if max_key.anys() > key.anys() {
                            return Err(format!(
                                "max_key has {} *, more than the key's {}: each * of max_key \
                                 stands for the parameter the key's * at its place matched",
                                max_key.anys(),
                                key.anys()
                            ));
                        }
                        Some(max_key)
                    }
                    None => None,
                };
                if raw.complement && unit != Unit::Percent && max_key.is_none() {
                    return Err(
                        "complement shows 100 or the maximum less the value: give unit = \
                                \"percent\" or a max_key, or leave complement out"
                            .into(),
                    );
                }
                Shown::Measure {
                    unit,
                    complement: raw.complement,
                    max_key,
                }
            }
            shown_as @ ("time" | "text") => {
                if raw.complement {
                    return Err(only_measures("complement"));
                }
                if raw.max_key.is_some() {
                    return Err(only_measures("max_key"));
                }
                match (shown_as, raw.unit.as_deref().map(str::trim)) {
                    ("time", Some("uptime")) => Shown::Time(BootItem::Uptime),
                    ("time", Some("unixtime")) => Shown::Time(BootItem::BootTime),
                    ("time", _) => {
                        return Err("a time's unit says what the value is: give unit = \
                                    \"uptime\", the seconds since the host started, or \
                                    \"unixtime\", when it started as a Unix time"
                            .into());
                    }
                    (_, None) => Shown::Text,
                    (_, Some(_)) => {
                        return Err("a text has no unit: leave unit out".into());
                    }
                }
            }
            other => return Err(format!("as is {other:?}: give measure, time or text")),
        };

        let label = raw.label.map(row_label).transpose()?;
        let params = key.params.len();
        if let Some((en, it)) = &label {
            for n in referenced(en).into_iter().chain(referenced(it)) {
                if n > params {
                    return Err(format!(
                        "label names ${n}, but the key has {params} parameter{}",
                        if params == 1 { "" } else { "s" }
                    ));
                }
            }
            let tells_apart = |text: &str| referenced(text).into_iter().any(|n| key.is_any(n));
            if several && !(tells_apart(en) && tells_apart(it)) {
                return Err(
                    "a key with * matches several items, which this label would not \
                            tell apart: write $1 where the item's first parameter goes, or \
                            leave label out to show each item's name"
                        .into(),
                );
            }
        }

        let measure = match raw.measure {
            None => None,
            Some(written) => Some(standard_measure(written.trim(), &key, &shown)?),
        };
        Ok(Row {
            key,
            shown,
            label,
            measure,
        })
    }
}

/// The standard measure `written` of a row with the key `key` that shows its items as `shown`,
/// checked: one the row's values can be, and, for a key with `*`, one each item can be.
fn standard_measure(written: &str, key: &Pattern, shown: &Shown) -> Result<Standard, String> {
    let (kind, wanted) = match shown {
        Shown::Measure { .. } => ("measure", "cpu, memory or volume:<name>"),
        Shown::Time(_) => ("time", "boot"),
        Shown::Text => ("text", "os"),
    };
    let fits = match (written, shown) {
        ("cpu" | "memory", Shown::Measure { .. }) => true,
        ("boot", Shown::Time(_)) | ("os", Shown::Text) => true,
        (volume, Shown::Measure { .. }) => volume.starts_with("volume:"),
        _ => false,
    };
    if !fits {
        let known =
            ["cpu", "memory", "boot", "os"].contains(&written) || written.starts_with("volume:");
        return Err(if known {
            format!(
                "measure {written:?} is not one a {kind} can be: give {wanted}, or leave measure out"
            )
        } else {
            format!("measure is {written:?}: give cpu, memory, volume:<name>, boot or os")
        });
    }
    if let Shown::Measure { unit, .. } = shown {
        match (written, unit) {
            ("cpu", Unit::Percent) => {}
            ("cpu", _) => {
                return Err(
                    "measure \"cpu\" is the CPU's utilization: give unit = \"percent\"".into(),
                );
            }
            (_, Unit::Percent | Unit::Bytes) => {}
            _ => {
                return Err(format!(
                    "measure {written:?} is a share or a size: give unit = \"percent\" or \"bytes\""
                ));
            }
        }
    }
    let several = key.anys() > 0;
    match written.strip_prefix("volume:") {
        Some(name) => {
            let numbers = referenced(name);
            if several && !numbers.iter().any(|n| key.is_any(*n)) {
                return Err(
                    "a key with * matches several items, each a volume of its own: name \
                            the volume by the parameter, such as measure = \"volume:$1\""
                        .into(),
                );
            }
            if numbers.iter().any(|n| *n > key.params.len()) {
                return Err(format!(
                    "measure {written:?} names a parameter the key does not have"
                ));
            }
            if !numbers.is_empty() {
                return Ok(Standard::Volume(name.to_owned()));
            }
            match measures::volume_name(name) {
                Some((name, _)) => Ok(Standard::Is(StandardMeasure::volume(&name))),
                None => Err(format!(
                    "measure {written:?} names no volume: give its name, of {MAX_VOLUME_NAME} \
                     characters or fewer, such as volume:DataVol1"
                )),
            }
        }
        None if several => Err(format!(
            "a key with * matches several items, which cannot all be the host's {written}: give \
             the item's parameters instead of *"
        )),
        None => Ok(Standard::Is(match written {
            "cpu" => StandardMeasure::cpu(),
            "memory" => StandardMeasure::memory(),
            "boot" => StandardMeasure::boot(),
            _ => StandardMeasure::os(),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(row: &str) -> String {
        ItemTable::from_toml(&format!("[[live_details.items]]\n{row}")).unwrap_err()
    }

    #[test]
    fn a_valid_row_of_each_kind_is_read() {
        let table = ItemTable::from_toml(
            r#"
            [[live_details.items]]
            key = "SysVolumeFreeSizeEX[*]"
            as = "measure"
            unit = "bytes"
            complement = true
            max_key = "SysVolumeTotalSizeEX[*]"
            measure = "volume:$1"
            label = { en = "Volume $1 used", it = "Volume $1 usato" }

            [[live_details.items]]
            key = "nas.load"
            as = "measure"
            unit = " IOPS "

            [[live_details.items]]
            key = "nas.boot"
            as = "time"
            unit = "unixtime"
            measure = "boot"

            [[live_details.items]]
            key = 'nas.os["system"]'
            as = "text"
            measure = "os"
            label = "Firmware"
            "#,
        )
        .unwrap();
        assert_eq!(table.len(), 4);
        assert_eq!(
            table.key_names().collect::<Vec<_>>(),
            [
                "SysVolumeFreeSizeEX",
                "SysVolumeTotalSizeEX",
                "nas.load",
                "nas.boot",
                "nas.os"
            ]
        );
    }

    /// Each row that does not fit is refused with a sentence that says what to give instead.
    #[test]
    fn an_invalid_row_is_refused_with_what_to_give() {
        let measure = "as = \"measure\"\nunit = \"percent\"";
        for (row, reason) in [
            (
                "key = \" \"\nas = \"text\"".to_owned(),
                "row 1 (key \"\"): key is blank: give the key of an item as Zabbix has it, \
                 with * for any parameter",
            ),
            (
                "key = \"Hd*\"\nas = \"text\"".to_owned(),
                "row 1 (key \"Hd*\"): key is \"Hd*\": * stands for a whole parameter, as in \
                 HdTemperatureEX[*]",
            ),
            (
                "key = \"HdTemp[1*]\"\nas = \"text\"".to_owned(),
                "row 1 (key \"HdTemp[1*]\"): key is \"HdTemp[1*]\": * stands for a whole \
                 parameter, as in HdTemperatureEX[*]",
            ),
            (
                "key = \"HdTemp[1\"\nas = \"text\"".to_owned(),
                "row 1 (key \"HdTemp[1\"): key is \"HdTemp[1\", not an item key as Zabbix \
                 writes one",
            ),
            (
                "key = \"k\"\nas = \"gauge\"".to_owned(),
                "row 1 (key \"k\"): as is \"gauge\": give measure, time or text",
            ),
            (
                "key = \"k\"\nas = \"measure\"".to_owned(),
                "row 1 (key \"k\"): unit is missing: give percent, bytes, bits_per_second, \
                 celsius, rpm or the text to show after the value",
            ),
            (
                "key = \"k\"\nas = \"measure\"\nunit = \"revolutions per minute\"".to_owned(),
                "row 1 (key \"k\"): unit is \"revolutions per minute\": give a text of 20 \
                 characters or fewer",
            ),
            (
                "key = \"k\"\nas = \"time\"".to_owned(),
                "row 1 (key \"k\"): a time's unit says what the value is: give unit = \
                 \"uptime\", the seconds since the host started, or \"unixtime\", when it \
                 started as a Unix time",
            ),
            (
                "key = \"k\"\nas = \"text\"\nunit = \"C\"".to_owned(),
                "row 1 (key \"k\"): a text has no unit: leave unit out",
            ),
            (
                "key = \"k\"\nas = \"text\"\ncomplement = true".to_owned(),
                "row 1 (key \"k\"): complement is for a row with as = \"measure\": leave it \
                 out of a time or text row",
            ),
            (
                "key = \"k\"\nas = \"time\"\nunit = \"uptime\"\nmax_key = \"m\"".to_owned(),
                "row 1 (key \"k\"): max_key is for a row with as = \"measure\": leave it out \
                 of a time or text row",
            ),
            (
                format!("key = \"k\"\n{measure}\nmax_key = \"m\""),
                "row 1 (key \"k\"): a percentage is out of 100: leave max_key out, or give \
                 the unit of the item's value",
            ),
            (
                "key = \"k[1]\"\nas = \"measure\"\nunit = \"bytes\"\nmax_key = \"m[*]\"".to_owned(),
                "row 1 (key \"k[1]\"): max_key has 1 *, more than the key's 0: each * of \
                 max_key stands for the parameter the key's * at its place matched",
            ),
            (
                "key = \"k\"\nas = \"measure\"\nunit = \"celsius\"\ncomplement = true".to_owned(),
                "row 1 (key \"k\"): complement shows 100 or the maximum less the value: give \
                 unit = \"percent\" or a max_key, or leave complement out",
            ),
            (
                format!("key = \"k\"\n{measure}\nmeasure = \"disk\""),
                "row 1 (key \"k\"): measure is \"disk\": give cpu, memory, volume:<name>, \
                 boot or os",
            ),
            (
                format!("key = \"k\"\n{measure}\nmeasure = \"boot\""),
                "row 1 (key \"k\"): measure \"boot\" is not one a measure can be: give cpu, \
                 memory or volume:<name>, or leave measure out",
            ),
            (
                "key = \"k\"\nas = \"text\"\nmeasure = \"cpu\"".to_owned(),
                "row 1 (key \"k\"): measure \"cpu\" is not one a text can be: give os, or \
                 leave measure out",
            ),
            (
                "key = \"k\"\nas = \"measure\"\nunit = \"celsius\"\nmeasure = \"cpu\"".to_owned(),
                "row 1 (key \"k\"): measure \"cpu\" is the CPU's utilization: give unit = \
                 \"percent\"",
            ),
            (
                "key = \"k\"\nas = \"measure\"\nunit = \"rpm\"\nmeasure = \"volume:/\"".to_owned(),
                "row 1 (key \"k\"): measure \"volume:/\" is a share or a size: give unit = \
                 \"percent\" or \"bytes\"",
            ),
            (
                format!("key = \"k\"\n{measure}\nmeasure = \"volume: \""),
                "row 1 (key \"k\"): measure \"volume:\" names no volume: give its name, of \
                 200 characters or fewer, such as volume:DataVol1",
            ),
            (
                format!("key = \"k[*]\"\n{measure}\nmeasure = \"cpu\""),
                "row 1 (key \"k[*]\"): a key with * matches several items, which cannot all \
                 be the host's cpu: give the item's parameters instead of *",
            ),
            (
                format!("key = \"k[*]\"\n{measure}\nmeasure = \"volume:data\""),
                "row 1 (key \"k[*]\"): a key with * matches several items, each a volume of \
                 its own: name the volume by the parameter, such as measure = \"volume:$1\"",
            ),
            (
                format!("key = \"k[*]\"\n{measure}\nlabel = \"Disk temperature\""),
                "row 1 (key \"k[*]\"): a key with * matches several items, which this label \
                 would not tell apart: write $1 where the item's first parameter goes, or \
                 leave label out to show each item's name",
            ),
            (
                format!("key = \"k[*]\"\n{measure}\nlabel = \"Disk $2\""),
                "row 1 (key \"k[*]\"): label names $2, but the key has 1 parameter",
            ),
            (
                format!("key = \"k\"\n{measure}\nlabel = \" \""),
                "row 1 (key \"k\"): label is blank: give a text, or a table of en and it, \
                 such as label = { en = \"Fan $1\", it = \"Ventola $1\" }, or leave label out \
                 to show the item's name",
            ),
            (
                format!("key = \"k\"\n{measure}\nlabel = {{ en = \"Fan\" }}"),
                "row 1 (key \"k\"): label is { en = \"Fan\" }: give a text, or a table of en \
                 and it, such as label = { en = \"Fan $1\", it = \"Ventola $1\" }",
            ),
            (
                format!("key = \"k\"\n{measure}\nlabel = \"{}\"", "x".repeat(101)),
                &format!(
                    "row 1 (key \"k\"): label {:?} is of 101 characters: give one of 100 or \
                     fewer",
                    "x".repeat(101)
                ),
            ),
        ] {
            assert_eq!(
                refused(&row),
                format!("live_details.items: {reason}"),
                "{row}"
            );
        }
        let unknown = refused("key = \"k\"\nas = \"text\"\nunits = \"C\"");
        assert!(
            unknown.starts_with("live_details.items: row 1 (key \"k\"): unknown field `units`"),
            "{unknown}"
        );
        assert_eq!(
            ItemTable::read(vec![toml::Value::String("k".into())]).unwrap_err(),
            "live_details.items: row 1 is \"k\", not a table: write each row under \
             [[live_details.items]], with its key and as"
        );
        let missing = refused("as = \"text\"");
        assert!(
            missing.starts_with("live_details.items: row 1: missing field `key`"),
            "{missing}"
        );
        let twice = ItemTable::from_toml(
            "[[live_details.items]]\nkey = \"k[*]\"\nas = \"text\"\n\n[[live_details.items]]\n\
             key = \" k[*] \"\nas = \"text\"\n",
        )
        .unwrap_err();
        assert_eq!(
            twice,
            "live_details.items: row 2 (key \"k[*]\"): row 1 has that key too: give each key \
             one row"
        );
    }

    #[test]
    fn a_key_with_a_star_matches_any_value_of_that_parameter_alone() {
        let key = Pattern::read("vfs.fs.size[*,pused]", "key").unwrap();
        assert_eq!(
            key.matches(r#"vfs.fs.size["/mnt/a,b",pused]"#),
            Some(vec!["/mnt/a,b".to_owned(), "pused".to_owned()])
        );
        for other in [
            "vfs.fs.size[/,total]",
            "vfs.fs.size[/]",
            "vfs.fs.size[/,pused,x]",
            "vfs.fs.sizes[/,pused]",
            "VFS.FS.SIZE[/,pused]",
        ] {
            assert_eq!(key.matches(other), None, "{other}");
        }
        let bare = Pattern::read("sysUptime", "key").unwrap();
        assert!(bare.matches("sysUptime").is_some());
        assert!(bare.matches("sysUptime[]").is_none());
        let max = Pattern::read("total[*]", "max_key").unwrap();
        assert!(max.matches_with("total[2]", &["2"]));
        assert!(!max.matches_with("total[1]", &["2"]));
    }

    #[test]
    fn a_label_s_dollar_numbers_are_the_key_s_parameters() {
        let params = ["1".to_owned(), "a b".to_owned()];
        assert_eq!(
            substituted("Disk $1 ($2), $0 $3 $$1 $", &params),
            "Disk 1 (a b), $0 $3 $1 $"
        );
        assert_eq!(referenced("Disk $1 ($2) $0 $x"), [1, 2]);
    }
}
