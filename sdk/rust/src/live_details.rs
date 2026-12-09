//! The live details of an asset, which the core asks the add-on an asset comes from and each
//! add-on linked to it for as `GET <url>/assets/{reference}` whenever agents look at the asset,
//! and waits 2 seconds for.
//!
//! [`LiveDetails`] are a state, text fields and links. [`TypedDetails`] add typed values beside
//! them (ADR 0018): the asset's open [`Problem`]s, [`Measure`]s with a [`Unit`], such as CPU,
//! memory and disks, and [`Time`]s, such as when it started; a measure, a time or a field may name
//! a [`StandardMeasure`] that other add-ons of the asset may give too. Typed values carry no
//! language: the core formats them for each agent.
//!
//! The core takes an answer only as a whole: one that breaks a limit of the contract
//! (`sdk/README.md`, "Live details") is unavailable. [`TypedDetails::answer`] says why before the
//! add-on sends it, and the routers of `server` (feature `axum`) answer 500 rather than send it.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::remote_access::RemoteAccess;

/// How long the core waits for the answer, from connecting to its last byte.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// The most an answer may weigh, in bytes; the core reads no more.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// The most fields an answer may have; a core older than typed values reads at most 20.
pub const MAX_FIELDS: usize = 40;
/// The most problems an answer may list; [`TypedDetails::problems_total`] says how many are open
/// beyond them.
pub const MAX_PROBLEMS: usize = 20;
/// The most measures an answer may have.
pub const MAX_MEASURES: usize = 30;
/// The most times an answer may have.
pub const MAX_TIMES: usize = 10;
/// The most links an answer may have.
pub const MAX_LINKS: usize = 10;
/// The longest label, in characters, in each language, once trimmed.
pub const MAX_LABEL: usize = 100;
/// The longest value of a field, in characters, once trimmed.
pub const MAX_VALUE: usize = 500;
/// The longest link, in characters, once trimmed.
pub const MAX_URL: usize = 2000;
/// The longest name of a problem, in characters, once trimmed.
pub const MAX_PROBLEM_NAME: usize = 300;
/// The longest severity of a problem, in characters, once trimmed.
pub const MAX_SEVERITY: usize = 50;
/// The longest unit given as text, in characters, once trimmed.
pub const MAX_UNIT_TEXT: usize = 20;
/// The longest name of a volume in a standard measure, in characters.
pub const MAX_VOLUME_NAME: usize = 200;

/// A label per language of the agents' UI, keyed by language tag: `{"en": "Disk", "it":
/// "Disco"}`. Agents whose language is missing read the English one.
pub type Label = BTreeMap<String, String>;

/// A label with only an English text.
pub fn in_english(text: impl Into<String>) -> Label {
    Label::from([("en".to_owned(), text.into())])
}

/// What the add-on says of an asset now: a state, fields and links. The core shows it beside the
/// asset only as a whole: at most 40 fields and 10 links, labels of at most 100 characters,
/// values of at most 500 and `http` or `https` links of at most 2000, all within 64 KiB; anything
/// else is unavailable. [`TypedDetails`] add problems, measures and times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveDetails {
    pub state: DetailState,
    #[serde(default)]
    pub fields: Vec<Field>,
    #[serde(default)]
    pub links: Vec<Link>,
}

/// How the asset is doing, as the add-on sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailState {
    Ok,
    Warning,
    Problem,
}

/// A value with its label, such as "Firewall: Off". Built with [`Field::new`] and its methods,
/// so that the contract can grow without breaking the add-ons that build them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Field {
    pub label: Label,
    /// Per language of the agents' UI, as a label is; agents read theirs, else English. Written
    /// as one text when it has only English, as add-ons gave it before, and read from either.
    #[serde(
        serialize_with = "english_alone_as_one_text",
        deserialize_with = "one_text_or_per_language"
    )]
    pub value: Label,
    /// Colours this field alone, as a firewall that is off; the asset's state is the answer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<DetailState>,
    /// The standard measure the value is, as the operating system.
    #[serde(default, rename = "measure", skip_serializing_if = "Option::is_none")]
    pub standard_measure: Option<StandardMeasure>,
    /// When the value was read, if not now.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

/// A link into the add-on's system, such as the asset's page there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub label: Label,
    /// `http` or `https`.
    pub url: String,
}

impl Field {
    /// A field with a value in one language, taken as English.
    pub fn new(label: Label, value: impl Into<String>) -> Self {
        Field::new_in(label, in_english(value))
    }

    /// A field with a value in each language of the agents' UI, as a label: `{"en": "Available",
    /// "it": "Disponibile"}`.
    pub fn new_in(label: Label, value: Label) -> Self {
        Field {
            label,
            value,
            state: None,
            standard_measure: None,
            as_of: None,
        }
    }

    /// The field coloured by `state`.
    pub fn state(mut self, state: DetailState) -> Self {
        self.state = Some(state);
        self
    }

    /// The field as the standard measure `measure`.
    pub fn standard_measure(mut self, measure: StandardMeasure) -> Self {
        self.standard_measure = Some(measure);
        self
    }

    /// The field read at `as_of`.
    pub fn as_of(mut self, as_of: OffsetDateTime) -> Self {
        self.as_of = Some(as_of);
        self
    }
}

impl Link {
    pub fn new(label: Label, url: impl Into<String>) -> Self {
        Link {
            label,
            url: url.into(),
        }
    }
}

/// Live details with typed values beside the fields and links (ADR 0018), and the remote access
/// the add-on offers on the asset, if any: what the typed routers of `server` answer the core's
/// read with. Without problems, measures, times and remote access it is the JSON of
/// [`LiveDetails`].
///
/// Built with [`TypedDetails::new`] and its methods, so that the contract can grow without
/// breaking the add-ons that build them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct TypedDetails {
    pub state: DetailState,
    /// The open problems, worst first as the add-on orders them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Problem>,
    /// How many problems are open, when more than those listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems_total: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<Measure>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<Time>,
    pub fields: Vec<Field>,
    pub links: Vec<Link>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_access: Option<RemoteAccess>,
}

impl TypedDetails {
    /// Live details in `state`, with nothing else yet.
    pub fn new(state: DetailState) -> Self {
        TypedDetails {
            state,
            problems: vec![],
            problems_total: None,
            measures: vec![],
            times: vec![],
            fields: vec![],
            links: vec![],
            remote_access: None,
        }
    }

    /// With `problem` after those given before: give them worst first.
    pub fn problem(mut self, problem: Problem) -> Self {
        self.problems.push(problem);
        self
    }

    /// With how many problems are open, when more than those listed.
    pub fn problems_total(mut self, total: u32) -> Self {
        self.problems_total = Some(total);
        self
    }

    pub fn measure(mut self, measure: Measure) -> Self {
        self.measures.push(measure);
        self
    }

    pub fn time(mut self, time: Time) -> Self {
        self.times.push(time);
        self
    }

    pub fn field(mut self, field: Field) -> Self {
        self.fields.push(field);
        self
    }

    pub fn link(mut self, link: Link) -> Self {
        self.links.push(link);
        self
    }

    /// With the remote access the add-on offers on the asset.
    pub fn remote_access(mut self, remote_access: RemoteAccess) -> Self {
        self.remote_access = Some(remote_access);
        self
    }

    /// The JSON to answer the core with, or why the core would refuse it as a whole, naming the
    /// limit it breaks and where, as `measures[2].max: not above 0`. The rules are the core's
    /// (sdk/README.md, "Live details"): texts are counted once trimmed, as the core trims them.
    pub fn answer(&self) -> Result<Vec<u8>, ContractBreach> {
        self.checked_json().map_err(ContractBreach)
    }

    fn checked_json(&self) -> Result<Vec<u8>, String> {
        for (given, most, what) in [
            (self.problems.len(), MAX_PROBLEMS, "problems"),
            (self.measures.len(), MAX_MEASURES, "measures"),
            (self.times.len(), MAX_TIMES, "times"),
            (self.fields.len(), MAX_FIELDS, "fields"),
            (self.links.len(), MAX_LINKS, "links"),
        ] {
            if given > most {
                return Err(format!("{given} {what}, more than {most}"));
            }
        }
        if let Some(total) = self.problems_total
            && (total as usize) < self.problems.len()
        {
            return Err(format!(
                "problems_total is {total}, fewer than the {} problems listed",
                self.problems.len()
            ));
        }
        each("problems", &self.problems, check_problem)?;
        each("measures", &self.measures, check_measure)?;
        each("times", &self.times, |time| {
            within("label", check_label(&time.label, MAX_LABEL))?;
            within("at", check_instant(&time.at))?;
            check_measure_and_as_of(&time.standard_measure, &time.as_of)
        })?;
        each("fields", &self.fields, |field| {
            within("label", check_label(&field.label, MAX_LABEL))?;
            within("value", check_texts(&field.value, MAX_VALUE))?;
            check_measure_and_as_of(&field.standard_measure, &field.as_of)
        })?;
        each("links", &self.links, |link| {
            within("label", check_label(&link.label, MAX_LABEL))?;
            within("url", check_url(&link.url))
        })?;
        let body =
            serde_json::to_vec(self).map_err(|error| format!("the answer is not JSON: {error}"))?;
        if body.len() > MAX_ANSWER_BYTES {
            return Err(format!(
                "{} bytes, more than {MAX_ANSWER_BYTES}",
                body.len()
            ));
        }
        Ok(body)
    }
}

/// Why the core would refuse live details as a whole, given by [`TypedDetails::answer`]: its
/// `Display` names the limit of the contract they break and where, such as
/// `measures[2].max: not above 0` or `41 fields, more than 40`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractBreach(String);

impl fmt::Display for ContractBreach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ContractBreach {}

/// Each of `items` through `check`, or why the first that breaks the contract breaks it, after
/// where it is in the list `what`.
fn each<T>(
    what: &str,
    items: &[T],
    check: impl Fn(&T) -> Result<(), String>,
) -> Result<(), String> {
    for (i, item) in items.iter().enumerate() {
        check(item).map_err(|why| format!("{what}[{i}].{why}"))?;
    }
    Ok(())
}

/// `checked`, its reason after the key it is about.
fn within(key: &str, checked: Result<(), String>) -> Result<(), String> {
    checked.map_err(|why| format!("{key}: {why}"))
}

fn check_problem(problem: &Problem) -> Result<(), String> {
    let name = problem.name.trim();
    if name.is_empty() {
        return Err("name: it is empty".into());
    }
    within("name", check_text(name, MAX_PROBLEM_NAME))?;
    // A severity blank in every language is none, as the core reads it.
    if let Some(severity) = &problem.severity {
        within("severity", check_texts(severity, MAX_SEVERITY))?;
    }
    if let Some(since) = &problem.since {
        within("since", check_instant(since))?;
    }
    match &problem.url {
        Some(url) => within("url", check_url(url)),
        None => Ok(()),
    }
}

fn check_measure(measure: &Measure) -> Result<(), String> {
    within("label", check_label(&measure.label, MAX_LABEL))?;
    // JSON has no NaN nor infinity: they would be written as null, which the core refuses as a
    // value and reads as no maximum.
    if !measure.value.is_finite() {
        return Err("value: not a finite number".into());
    }
    if let Some(max) = measure.max {
        if !max.is_finite() {
            return Err("max: not a finite number".into());
        }
        // No bar is out of nothing; the value may still be below 0, or above its maximum.
        if max <= 0.0 {
            return Err("max: not above 0".into());
        }
    }
    if let Unit::Text(text) = &measure.unit {
        let text = text.trim();
        if text.is_empty() {
            return Err("unit: its text is empty".into());
        }
        if text.chars().count() > MAX_UNIT_TEXT {
            return Err(format!(
                "unit: its text is longer than {MAX_UNIT_TEXT} characters"
            ));
        }
    }
    check_measure_and_as_of(&measure.standard_measure, &measure.as_of)
}

fn check_measure_and_as_of(
    measure: &Option<StandardMeasure>,
    as_of: &Option<OffsetDateTime>,
) -> Result<(), String> {
    if let Some(name) = measure
        .as_ref()
        .and_then(|measure| measure.as_str().strip_prefix("volume:"))
    {
        if name.is_empty() {
            return Err("measure: a volume has no name".into());
        }
        if name.chars().count() > MAX_VOLUME_NAME {
            return Err(format!(
                "measure: the volume's name is longer than {MAX_VOLUME_NAME} characters"
            ));
        }
    }
    match as_of {
        Some(as_of) => within("as_of", check_instant(as_of)),
        None => Ok(()),
    }
}

/// Whether `text`, trimmed, has at most `most` characters.
fn check_text(text: &str, most: usize) -> Result<(), String> {
    if text.trim().chars().count() > most {
        return Err(format!("longer than {most} characters"));
    }
    Ok(())
}

/// Whether `at` can be written as RFC 3339, as the core reads it: years 0 to 9999, an offset in
/// whole minutes.
fn check_instant(at: &OffsetDateTime) -> Result<(), String> {
    at.format(&Rfc3339)
        .map(drop)
        .map_err(|_| "not an RFC 3339 instant".into())
}

/// Whether `url`, trimmed, is a link agents' browsers go to: `http` or `https`, of at most
/// [`MAX_URL`] characters. The reason never repeats it, since it may be long.
fn check_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.chars().count() > MAX_URL {
        return Err(format!("longer than {MAX_URL} characters"));
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| "not a URL".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("not http or https".into());
    }
    Ok(())
}

/// Whether `label` keeps the rules the core gives a label, with texts of at most `most`
/// characters: language tags of 2 to 8 lowercase letters, each text trimmed, and at least one not
/// empty. The core trims the texts and drops the empty ones itself.
pub(crate) fn check_label(label: &Label, most: usize) -> Result<(), String> {
    check_texts(label, most)?;
    if label.values().all(|text| text.trim().is_empty()) {
        return Err("it has no text".into());
    }
    Ok(())
}

/// Whether `texts` have language tags of 2 to 8 lowercase letters and texts of at most `most`
/// characters once trimmed, as a label's; unlike a label, they may have no text, as a problem's
/// severity, which is then none, or a field's value.
fn check_texts(texts: &Label, most: usize) -> Result<(), String> {
    for (language, text) in texts {
        let tag =
            (2..=8).contains(&language.len()) && language.chars().all(|c| c.is_ascii_lowercase());
        if !tag {
            return Err(format!("{language:?} is not a language tag"));
        }
        if text.trim().chars().count() > most {
            return Err(format!(
                "the text in {language:?} is longer than {most} characters"
            ));
        }
    }
    Ok(())
}

impl From<LiveDetails> for TypedDetails {
    fn from(details: LiveDetails) -> Self {
        TypedDetails {
            fields: details.fields,
            links: details.links,
            ..TypedDetails::new(details.state)
        }
    }
}

/// An open problem of the asset in the add-on's system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Problem {
    /// What is wrong, in the language of the add-on's system.
    pub name: String,
    pub state: ProblemState,
    /// In the words of the add-on's system, such as `High`, per language of the agents' UI as a
    /// label is; agents read theirs, else English. Written as one text when it has only English,
    /// as add-ons gave it before.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "severity_text"
    )]
    pub severity: Option<Label>,
    /// When the problem started.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub since: Option<OffsetDateTime>,
    /// An `http` or `https` link to the problem in the add-on's system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// How bad an open problem is: never ok, since it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProblemState {
    Warning,
    Problem,
}

impl Problem {
    pub fn new(name: impl Into<String>, state: ProblemState) -> Self {
        Problem {
            name: name.into(),
            state,
            severity: None,
            since: None,
            url: None,
        }
    }

    /// With a severity in one language, taken as English.
    pub fn severity(mut self, severity: impl Into<String>) -> Self {
        self.severity = Some(in_english(severity));
        self
    }

    /// With a severity in each language of the agents' UI, as a label: `{"en": "Warning", "it":
    /// "Bassa"}`.
    pub fn severity_in(mut self, severity: Label) -> Self {
        self.severity = Some(severity);
        self
    }

    pub fn since(mut self, since: OffsetDateTime) -> Self {
        self.since = Some(since);
        self
    }

    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }
}

/// A value with its unit, such as a disk's use, which the core formats for each agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Measure {
    pub label: Label,
    /// A finite number; written as an integer when it is one.
    #[serde(serialize_with = "number")]
    pub value: f64,
    pub unit: Unit,
    /// The largest the value can be, above 0, which makes the measure a bar; a [`Unit::Percent`]
    /// is a bar out of 100 without it. The value may be below 0 or above it.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_number"
    )]
    pub max: Option<f64>,
    /// How the add-on's system judges the value, which colours it; the core sets no thresholds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<DetailState>,
    #[serde(rename = "measure", skip_serializing_if = "Option::is_none")]
    pub standard_measure: Option<StandardMeasure>,
    /// When the value was read, if not now.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

impl Measure {
    pub fn new(label: Label, value: f64, unit: Unit) -> Self {
        Measure {
            label,
            value,
            unit,
            max: None,
            state: None,
            standard_measure: None,
            as_of: None,
        }
    }

    /// The measure as a bar out of `max`.
    pub fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    pub fn state(mut self, state: DetailState) -> Self {
        self.state = Some(state);
        self
    }

    pub fn standard_measure(mut self, measure: StandardMeasure) -> Self {
        self.standard_measure = Some(measure);
        self
    }

    pub fn as_of(mut self, as_of: OffsetDateTime) -> Self {
        self.as_of = Some(as_of);
        self
    }
}

/// The unit of a measure: one the core formats in each agent's language, bytes in base 1024 as
/// monitoring tools show them, or a text shown as given, such as `IOPS`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unit {
    Percent,
    Bytes,
    BitsPerSecond,
    Celsius,
    Rpm,
    /// Any other unit, of at most [`MAX_UNIT_TEXT`] characters once trimmed.
    Text(String),
}

impl Serialize for Unit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let name = match self {
            Unit::Percent => "percent",
            Unit::Bytes => "bytes",
            Unit::BitsPerSecond => "bits_per_second",
            Unit::Celsius => "celsius",
            Unit::Rpm => "rpm",
            Unit::Text(text) => {
                let mut unit = serializer.serialize_map(Some(1))?;
                unit.serialize_entry("text", text)?;
                return unit.end();
            }
        };
        serializer.serialize_str(name)
    }
}

/// An instant of the asset, such as when it started, which agents see as how long ago.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Time {
    pub label: Label,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    #[serde(rename = "measure", skip_serializing_if = "Option::is_none")]
    pub standard_measure: Option<StandardMeasure>,
    /// When the instant was read, if not now.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub as_of: Option<OffsetDateTime>,
}

impl Time {
    pub fn new(label: Label, at: OffsetDateTime) -> Self {
        Time {
            label,
            at,
            standard_measure: None,
            as_of: None,
        }
    }

    pub fn standard_measure(mut self, measure: StandardMeasure) -> Self {
        self.standard_measure = Some(measure);
        self
    }

    pub fn as_of(mut self, as_of: OffsetDateTime) -> Self {
        self.as_of = Some(as_of);
        self
    }
}

/// A value that other add-ons of the asset may give too: when two give the same one, agents see
/// the value of the add-on the help desk puts first. Written as the core reads it, a volume's
/// name read as one name for one volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct StandardMeasure(String);

impl StandardMeasure {
    pub fn cpu() -> Self {
        StandardMeasure("cpu".into())
    }

    pub fn memory() -> Self {
        StandardMeasure("memory".into())
    }

    /// When the asset started.
    pub fn boot() -> Self {
        StandardMeasure("boot".into())
    }

    /// The asset's operating system.
    pub fn os() -> Self {
        StandardMeasure("os".into())
    }

    /// The volume named `name`, as the core reads it so that two add-ons that name it differently
    /// give the same one: without the spaces around it, a drive letter with or without its root
    /// as the drive in upper case (`C:\`, `c:` and `C:` are `C:`), any other name in lower case
    /// and without its trailing `/` and `\`, unless that is all of it (`/Var//` is `/var`, `/`
    /// and `//` are `/`). It is read again until that changes nothing: read once, `/Var /` is
    /// `/var ` and `C: \` is `c: `, which the core reads again from what the SDK writes as `/var`
    /// and `C:`, so the SDK writes and compares what the core keeps. A name empty or longer than
    /// [`MAX_VOLUME_NAME`] characters is kept, and refused in the answer.
    pub fn volume(name: &str) -> Self {
        let mut name = volume_name(name);
        loop {
            let again = volume_name(&name);
            if again == name {
                return StandardMeasure(format!("volume:{name}"));
            }
            name = again;
        }
    }

    /// As the contract writes it, such as `cpu` or `volume:C:`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A volume's name read once as the core reads it, see [`StandardMeasure::volume`]. Once read,
/// reading it again changes it only by making it shorter, so reading until nothing changes ends.
fn volume_name(name: &str) -> String {
    let name = name.trim();
    let bytes = name.as_bytes();
    let drive = bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2..].iter().all(|b| matches!(b, b'/' | b'\\'));
    if drive {
        return format!("{}:", char::from(bytes[0].to_ascii_uppercase()));
    }
    let name = name.to_lowercase();
    let without_separators = name.trim_end_matches(['/', '\\']);
    match name.chars().next() {
        // Separators alone are the root: the first of them, as `//` is `/`.
        Some(first) if without_separators.is_empty() => first.to_string(),
        _ => without_separators.to_owned(),
    }
}

impl From<StandardMeasure> for String {
    fn from(measure: StandardMeasure) -> String {
        measure.0
    }
}

impl TryFrom<String> for StandardMeasure {
    type Error = String;

    fn try_from(given: String) -> Result<Self, String> {
        match given.as_str() {
            "cpu" | "memory" | "boot" | "os" => Ok(StandardMeasure(given)),
            _ => match given.strip_prefix("volume:") {
                Some(name) => Ok(StandardMeasure::volume(name)),
                None => Err(format!(
                    "{given:?} is not a standard measure: cpu, memory, volume:<name>, boot or os"
                )),
            },
        }
    }
}

/// `value` as JSON: an integer when it is one, so that 71 reads `71` and not `71.0`.
fn number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    // Up to 2^53 every integer is exact in an f64, and so is its conversion.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() <= EXACT {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

fn optional_number<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => number(value, serializer),
        None => serializer.serialize_none(),
    }
}

/// A problem's severity as JSON, as [`english_alone_as_one_text`] writes it.
fn severity_text<S: Serializer>(
    severity: &Option<Label>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match severity {
        Some(texts) => english_alone_as_one_text(texts, serializer),
        None => serializer.serialize_none(),
    }
}

/// Texts per language as JSON: one text when they have only English, so that what an add-on
/// giving one text answers is as it was before severities and values per language, else the
/// texts by language.
fn english_alone_as_one_text<S: Serializer>(
    texts: &Label,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match texts.get("en") {
        Some(text) if texts.len() == 1 => serializer.serialize_str(text),
        _ => texts.serialize(serializer),
    }
}

/// Texts per language as JSON gives them: by language, or one text taken as English.
fn one_text_or_per_language<'de, D: Deserializer<'de>>(given: D) -> Result<Label, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Given {
        PerLanguage(Label),
        English(String),
    }
    Ok(match Given::deserialize(given)? {
        Given::PerLanguage(texts) => texts,
        Given::English(text) => in_english(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn instant(text: &str) -> OffsetDateTime {
        OffsetDateTime::parse(text, &Rfc3339).unwrap()
    }

    fn label(pairs: &[(&str, &str)]) -> Label {
        pairs
            .iter()
            .map(|(language, text)| ((*language).to_owned(), (*text).to_owned()))
            .collect()
    }

    #[test]
    fn live_details_have_the_core_json() {
        let details = LiveDetails {
            state: DetailState::Warning,
            fields: vec![Field::new(
                Label::from([
                    ("en".to_owned(), "Disk /var".to_owned()),
                    ("it".to_owned(), "Disco /var".to_owned()),
                ]),
                "91% full",
            )],
            links: vec![Link::new(
                in_english("Open in Watchtower"),
                "https://watchtower.example.com/hosts/1042",
            )],
        };
        let expected = json!({
            "state": "warning",
            "fields": [{"label": {"en": "Disk /var", "it": "Disco /var"}, "value": "91% full"}],
            "links": [{"label": {"en": "Open in Watchtower"},
                       "url": "https://watchtower.example.com/hosts/1042"}]
        });
        assert_eq!(serde_json::to_value(&details).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<LiveDetails>(expected).unwrap(),
            details
        );
        assert_eq!(
            serde_json::from_value::<LiveDetails>(json!({"state": "ok"})).unwrap(),
            LiveDetails {
                state: DetailState::Ok,
                fields: vec![],
                links: vec![]
            }
        );
    }

    /// The example of sdk/README.md with all the typed values, as it is written there.
    fn readme_example() -> Value {
        let readme = include_str!("../../README.md");
        let block = readme
            .split("```json")
            .map(|after| after.split("```").next().unwrap())
            .find(|block| block.contains("\"problems_total\""))
            .expect("the README's example with all the typed values");
        serde_json::from_str(block).unwrap()
    }

    /// The README's example built with the SDK's builders.
    fn built_example() -> TypedDetails {
        let watchtower = "https://watchtower.example.com";
        TypedDetails::new(DetailState::Problem)
            .problem(
                Problem::new(
                    "CPU utilization is over 90% for 5 minutes",
                    ProblemState::Problem,
                )
                .severity("High")
                .since(instant("2026-12-07T07:12:00Z"))
                .url(format!("{watchtower}/problems/7731")),
            )
            .problem(
                Problem::new("Less than 10% free on C:", ProblemState::Warning)
                    .severity_in(label(&[("en", "Warning"), ("it", "Bassa")])),
            )
            .problems_total(3)
            .measure(
                Measure::new(in_english("CPU"), 97.5, Unit::Percent)
                    .state(DetailState::Problem)
                    .standard_measure(StandardMeasure::cpu())
                    .as_of(instant("2026-12-07T09:58:00Z")),
            )
            .measure(
                Measure::new(
                    label(&[("en", "Disk C:"), ("it", "Disco C:")]),
                    461_708_984_320.0,
                    Unit::Bytes,
                )
                .max(511_101_108_224.0)
                .state(DetailState::Warning)
                .standard_measure(StandardMeasure::volume("C:\\")),
            )
            .measure(Measure::new(
                label(&[("en", "CPU temperature"), ("it", "Temperatura CPU")]),
                71.0,
                Unit::Celsius,
            ))
            .measure(Measure::new(
                in_english("Disk I/O"),
                240.0,
                Unit::Text("IOPS".into()),
            ))
            .time(
                Time::new(
                    label(&[("en", "Started"), ("it", "Avviato")]),
                    instant("2026-11-21T06:40:00+01:00"),
                )
                .standard_measure(StandardMeasure::boot()),
            )
            .field(
                Field::new(
                    label(&[("en", "Operating system"), ("it", "Sistema operativo")]),
                    "Windows Server 2022 Standard",
                )
                .standard_measure(StandardMeasure::os()),
            )
            .field(
                Field::new_in(
                    in_english("Firewall"),
                    label(&[("en", "Off"), ("it", "Disattivato")]),
                )
                .state(DetailState::Warning)
                .as_of(instant("2026-12-07T06:00:00Z")),
            )
            .link(Link::new(
                in_english("Open in Watchtower"),
                format!("{watchtower}/hosts/1042"),
            ))
    }

    #[test]
    fn the_builders_give_the_readme_example() {
        assert_eq!(
            serde_json::to_value(built_example()).unwrap(),
            readme_example()
        );
    }

    /// The README's example is within the contract, and answered as built.
    #[test]
    fn the_readme_example_is_answered() {
        let body = built_example().answer().unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            readme_example()
        );
    }

    fn problem() -> Problem {
        Problem::new("Disk C: is almost full", ProblemState::Warning)
    }

    /// A severity is written per language, but as one text when it has only English, as add-ons
    /// gave it before, so that what an add-on giving one text answers does not change.
    #[test]
    fn a_severity_in_english_alone_is_written_as_one_text() {
        let written = |problem: Problem| serde_json::to_value(problem).unwrap()["severity"].clone();
        assert_eq!(written(problem().severity("High")), json!("High"));
        assert_eq!(
            written(problem().severity_in(in_english("High"))),
            json!("High")
        );
        assert_eq!(
            written(problem().severity_in(label(&[("en", "Warning"), ("it", "Bassa")]))),
            json!({"en": "Warning", "it": "Bassa"})
        );
        assert_eq!(
            written(problem().severity_in(label(&[("it", "Bassa")]))),
            json!({"it": "Bassa"})
        );
        assert_eq!(written(problem()), Value::Null, "none is left out");
    }

    /// A field's value is written per language, but as one text when it has only English, as
    /// add-ons gave it before; it is read from either, one text taken as English.
    #[test]
    fn a_value_in_english_alone_is_written_as_one_text() {
        let availability = || in_english("Availability");
        let written = |field: Field| serde_json::to_value(field).unwrap()["value"].clone();
        assert_eq!(
            written(Field::new(availability(), "Available")),
            json!("Available")
        );
        assert_eq!(
            written(Field::new_in(availability(), in_english("Available"))),
            json!("Available")
        );
        let both = label(&[("en", "Available"), ("it", "Disponibile")]);
        assert_eq!(
            written(Field::new_in(availability(), both.clone())),
            json!({"en": "Available", "it": "Disponibile"})
        );
        assert_eq!(written(Field::new(availability(), "")), json!(""));

        let read = |value: Value| {
            serde_json::from_value::<Field>(
                json!({"label": {"en": "Availability"}, "value": value}),
            )
            .map(|field| field.value)
        };
        assert_eq!(read(json!("Available")).unwrap(), in_english("Available"));
        assert_eq!(
            read(json!({"en": "Available", "it": "Disponibile"})).unwrap(),
            both
        );
        assert!(read(json!(1)).is_err());
    }

    fn percent(value: f64) -> Measure {
        Measure::new(in_english("CPU"), value, Unit::Percent)
    }

    fn started() -> Time {
        Time::new(in_english("Started"), instant("2026-11-21T06:40:00Z"))
    }

    fn text(value: &str) -> Field {
        Field::new(in_english("Firewall"), value)
    }

    fn link(url: &str) -> Link {
        Link::new(in_english("Open in Watchtower"), url)
    }

    fn ok() -> TypedDetails {
        TypedDetails::new(DetailState::Ok)
    }

    /// `n` copies of `item`, each added by `add`.
    fn many<T: Clone>(n: usize, item: T, add: fn(TypedDetails, T) -> TypedDetails) -> TypedDetails {
        (0..n).fold(ok(), |details, _| add(details, item.clone()))
    }

    /// What the core would take: each list at its most, each text at its longest once trimmed,
    /// a blank severity (none) or language beside another, an empty value, a value below 0 or
    /// above its maximum.
    #[test]
    fn an_answer_within_the_limits_is_answered() {
        let at_most = |n: usize| "à".repeat(n);
        let url = format!("https://watchtower.example.com/{}", "h".repeat(1969));
        assert_eq!(url.len(), MAX_URL);
        let volume = format!("/{}", "v".repeat(199));
        for (why, details) in [
            ("20 problems", many(20, problem(), TypedDetails::problem)),
            ("30 measures", many(30, percent(5.0), TypedDetails::measure)),
            ("10 times", many(10, started(), TypedDetails::time)),
            ("40 fields", many(40, text("On"), TypedDetails::field)),
            (
                "10 links",
                many(
                    10,
                    link("https://watchtower.example.com/h/1"),
                    TypedDetails::link,
                ),
            ),
            (
                "as many problems in total as listed",
                ok().problem(problem()).problems_total(1),
            ),
            (
                "a name of 300 characters once trimmed",
                ok().problem(Problem::new(
                    format!(" {} ", at_most(300)),
                    ProblemState::Problem,
                )),
            ),
            (
                "a severity of 50 characters",
                ok().problem(problem().severity(at_most(50))),
            ),
            ("a blank severity", ok().problem(problem().severity("  "))),
            (
                "a severity of 50 characters in each language",
                ok().problem(problem().severity_in(label(&[
                    ("en", at_most(50).as_str()),
                    ("it", format!(" {} ", at_most(50)).as_str()),
                ]))),
            ),
            (
                "a severity blank in every language",
                ok().problem(problem().severity_in(label(&[("en", " "), ("it", "")]))),
            ),
            (
                "a severity in no language",
                ok().problem(problem().severity_in(Label::new())),
            ),
            (
                "a link of 2000 characters",
                ok().problem(problem().url(&url)),
            ),
            (
                "a link of 2000 characters once trimmed",
                ok().link(link(&format!("  {url}  "))),
            ),
            (
                "a label of 100 characters once trimmed",
                ok().field(Field::new(in_english(format!("  {}", at_most(100))), "On")),
            ),
            (
                "a blank language beside another",
                ok().field(Field::new(label(&[("en", "Firewall"), ("it", " ")]), "On")),
            ),
            (
                "a language tag of 8 letters",
                ok().field(Field::new(label(&[("abcdefgh", "Firewall")]), "On")),
            ),
            ("a value of 500 characters", ok().field(text(&at_most(500)))),
            ("an empty value", ok().field(text(""))),
            (
                "a value of 500 characters in each language",
                ok().field(Field::new_in(
                    in_english("Availability"),
                    label(&[
                        ("en", at_most(500).as_str()),
                        ("it", format!(" {} ", at_most(500)).as_str()),
                    ]),
                )),
            ),
            (
                "a value in no language",
                ok().field(Field::new_in(in_english("Availability"), Label::new())),
            ),
            (
                "a value below 0",
                ok().measure(Measure::new(in_english("Outside"), -12.5, Unit::Celsius)),
            ),
            (
                "a value above its maximum",
                ok().measure(percent(130.0).max(100.0)),
            ),
            (
                "a unit of 20 characters",
                ok().measure(Measure::new(
                    in_english("Disk I/O"),
                    1.0,
                    Unit::Text(at_most(20)),
                )),
            ),
            (
                "a volume's name of 200 characters",
                ok().measure(percent(57.0).standard_measure(StandardMeasure::volume(&volume))),
            ),
        ] {
            assert!(details.answer().is_ok(), "{why}: {:?}", details.answer());
        }
    }

    /// What the core would refuse as a whole is refused before answering, naming the limit it
    /// breaks and where.
    #[test]
    fn an_answer_over_a_limit_is_refused_naming_it() {
        let too_long = |n: usize| "à".repeat(n + 1);
        let before_year_0 = instant("0000-01-01T00:00:00Z") - time::Duration::days(1);
        let offset_in_seconds =
            instant("2026-12-07T06:00:00Z").to_offset(time::UtcOffset::from_hms(1, 0, 30).unwrap());
        for (why, details, named) in [
            (
                "21 problems",
                many(21, problem(), TypedDetails::problem),
                "21 problems, more than 20",
            ),
            (
                "31 measures",
                many(31, percent(5.0), TypedDetails::measure),
                "31 measures, more than 30",
            ),
            (
                "11 times",
                many(11, started(), TypedDetails::time),
                "11 times, more than 10",
            ),
            (
                "41 fields",
                many(41, text("On"), TypedDetails::field),
                "41 fields, more than 40",
            ),
            (
                "11 links",
                many(
                    11,
                    link("https://watchtower.example.com/h/1"),
                    TypedDetails::link,
                ),
                "11 links, more than 10",
            ),
            (
                "fewer problems in total than listed",
                ok().problem(problem()).problem(problem()).problems_total(1),
                "problems_total is 1, fewer than the 2 problems listed",
            ),
            (
                "a blank name",
                ok().problem(Problem::new("  ", ProblemState::Problem)),
                "problems[0].name: it is empty",
            ),
            (
                "a name of 301 characters",
                ok().problem(Problem::new(too_long(300), ProblemState::Problem)),
                "problems[0].name: longer than 300 characters",
            ),
            (
                "a severity of 51 characters",
                ok().problem(problem().severity(too_long(50))),
                "problems[0].severity: the text in \"en\" is longer than 50 characters",
            ),
            (
                "a severity of 51 characters in Italian",
                ok().problem(
                    problem()
                        .severity_in(label(&[("en", "Warning"), ("it", too_long(50).as_str())])),
                ),
                "problems[0].severity: the text in \"it\" is longer than 50 characters",
            ),
            (
                "a severity's language tag in upper case",
                ok().problem(problem().severity_in(label(&[("EN", "Warning")]))),
                "problems[0].severity: \"EN\" is not a language tag",
            ),
            (
                "a link to another scheme",
                ok().problem(problem().url("javascript:alert(1)")),
                "problems[0].url: not http or https",
            ),
            (
                "a link that is no URL",
                ok().link(link("/hosts/1042")),
                "links[0].url: not a URL",
            ),
            (
                "a link of 2001 characters",
                ok().link(link(&format!(
                    "https://watchtower.example.com/{}",
                    "h".repeat(1970)
                ))),
                "links[0].url: longer than 2000 characters",
            ),
            (
                "a value that is no number",
                ok().measure(percent(f64::NAN)),
                "measures[0].value: not a finite number",
            ),
            (
                "an infinite value",
                ok().measure(percent(f64::INFINITY)),
                "measures[0].value: not a finite number",
            ),
            (
                "a maximum of 0",
                ok().measure(percent(0.0).max(0.0)),
                "measures[0].max: not above 0",
            ),
            (
                "a maximum below 0",
                ok().measure(percent(-1.0).max(-5.0)),
                "measures[0].max: not above 0",
            ),
            (
                "a maximum that is no number",
                ok().measure(percent(1.0).max(f64::NAN)),
                "measures[0].max: not a finite number",
            ),
            (
                "an empty unit",
                ok().measure(Measure::new(
                    in_english("Disk I/O"),
                    1.0,
                    Unit::Text(" ".into()),
                )),
                "measures[0].unit: its text is empty",
            ),
            (
                "a unit of 21 characters",
                ok().measure(Measure::new(
                    in_english("Disk I/O"),
                    1.0,
                    Unit::Text(too_long(20)),
                )),
                "measures[0].unit: its text is longer than 20 characters",
            ),
            (
                "a volume without a name",
                ok().measure(percent(1.0).standard_measure(StandardMeasure::volume("  "))),
                "measures[0].measure: a volume has no name",
            ),
            (
                "a volume's name of 201 characters",
                ok().time(started().standard_measure(StandardMeasure::volume(&too_long(200)))),
                "times[0].measure: the volume's name is longer than 200 characters",
            ),
            (
                "an instant before the year 0",
                ok().time(Time::new(in_english("Started"), before_year_0)),
                "times[0].at: not an RFC 3339 instant",
            ),
            (
                "an offset in seconds",
                ok().field(text("On").as_of(offset_in_seconds)),
                "fields[0].as_of: not an RFC 3339 instant",
            ),
            (
                "an empty label",
                ok().measure(Measure::new(Label::new(), 1.0, Unit::Rpm)),
                "measures[0].label: it has no text",
            ),
            (
                "a blank label",
                ok().field(Field::new(label(&[("en", " "), ("it", "")]), "On")),
                "fields[0].label: it has no text",
            ),
            (
                "a label of 101 characters",
                ok().link(Link::new(in_english(too_long(100)), "https://example.com/")),
                "links[0].label: the text in \"en\" is longer than 100 characters",
            ),
            (
                "an upper-case language tag",
                ok().time(Time::new(
                    label(&[("EN", "Started")]),
                    instant("2026-11-21T06:40:00Z"),
                )),
                "times[0].label: \"EN\" is not a language tag",
            ),
            (
                "a language tag of one letter",
                ok().field(Field::new(label(&[("e", "Firewall")]), "On")),
                "\"e\" is not a language tag",
            ),
            (
                "a language tag of 9 letters",
                ok().field(Field::new(label(&[("abcdefghi", "Firewall")]), "On")),
                "\"abcdefghi\" is not a language tag",
            ),
            (
                "a language tag with a region",
                ok().field(Field::new(label(&[("en-gb", "Firewall")]), "On")),
                "\"en-gb\" is not a language tag",
            ),
            (
                "a value of 501 characters",
                ok().field(text(&too_long(500))),
                "fields[0].value: the text in \"en\" is longer than 500 characters",
            ),
            (
                "a value of 501 characters in Italian",
                ok().field(Field::new_in(
                    in_english("Availability"),
                    label(&[("en", "Available"), ("it", too_long(500).as_str())]),
                )),
                "fields[0].value: the text in \"it\" is longer than 500 characters",
            ),
            (
                "a value's language tag in upper case",
                ok().field(Field::new_in(
                    in_english("Availability"),
                    label(&[("EN", "Available")]),
                )),
                "fields[0].value: \"EN\" is not a language tag",
            ),
        ] {
            let refused = details.answer().expect_err(why).to_string();
            assert!(refused.contains(named), "{why}: {refused}");
        }
    }

    /// The whole answer stays within 64 KiB even where each list keeps its own limits: one of
    /// exactly 65,536 bytes is answered, one byte more is refused.
    #[test]
    fn an_answer_over_64_kib_is_refused() {
        let wide = || "é".repeat(MAX_LABEL);
        let wide = label(&[("de", &wide()), ("en", &wide()), ("it", &wide())]);
        let url = format!("https://watchtower.example.com/{}", "h".repeat(1969));
        // The links at their longest, and every field's value `filled` with as many bytes as
        // fit in it, first to last.
        let heavy = |filled: usize| {
            let details = (0..MAX_LINKS).fold(ok(), |details, _| details.link(link(&url)));
            (0..MAX_FIELDS).fold(details, |details, i| {
                let value = "x".repeat(filled.saturating_sub(i * MAX_VALUE).min(MAX_VALUE));
                details.field(Field::new(wide.clone(), value))
            })
        };
        let to_fill = MAX_ANSWER_BYTES - heavy(0).answer().unwrap().len();
        assert!(to_fill < MAX_FIELDS * MAX_VALUE, "{to_fill} bytes to fill");

        assert_eq!(heavy(to_fill).answer().unwrap().len(), MAX_ANSWER_BYTES);
        let refused = heavy(to_fill + 1).answer().unwrap_err().to_string();
        assert!(
            refused.contains("65537 bytes, more than 65536"),
            "{refused}"
        );
    }

    /// A volume is built from its name as the core reads it, so that two add-ons that write it
    /// differently give the same standard measure (sdk/README.md, "Live details").
    #[test]
    fn a_volume_is_named_as_the_core_reads_it() {
        // The names the core's test of the agents' API reads these as
        // (core/src/http/tests/live_details.rs).
        for (given, read) in [
            ("C:\\", "volume:C:"),
            ("c:", "volume:C:"),
            ("C:", "volume:C:"),
            (" C: ", "volume:C:"),
            ("C:\\\\", "volume:C:"),
            ("d:/", "volume:D:"),
            ("/", "volume:/"),
            ("//", "volume:/"),
            ("/var/", "volume:/var"),
            ("/var//", "volume:/var"),
            ("/Volume1", "volume:/volume1"),
            ("\\", "volume:\\"),
        ] {
            assert_eq!(StandardMeasure::volume(given).as_str(), read, "{given:?}");
        }
        for (given, read) in [
            ("/Var//", "volume:/var"),
            ("C:\\Data\\", "volume:c:\\data"),
            ("\\\\Brightfield\\Share\\", "volume:\\\\brightfield\\share"),
            // Read once, these keep a space before the separators dropped, which the core trims
            // from the name the SDK writes: the SDK writes what the core then keeps.
            ("/Var /", "volume:/var"),
            ("C: \\", "volume:C:"),
            ("/ /", "volume:/"),
        ] {
            let written = StandardMeasure::volume(given);
            assert_eq!(written.as_str(), read, "{given:?}");
            let name = &read["volume:".len()..];
            assert_eq!(volume_name(name), name, "the core reads {read:?} unchanged");
        }
        assert_eq!(
            StandardMeasure::volume("C:\\"),
            StandardMeasure::volume("c:")
        );
        assert_eq!(
            StandardMeasure::volume("/Var /"),
            StandardMeasure::volume("/var")
        );
        let read = |given: &str| {
            serde_json::from_value::<Field>(
                json!({"label": {"en": "Disk"}, "value": "57%", "measure": given}),
            )
            .map(|field| field.standard_measure)
        };
        assert_eq!(
            read("volume:c:\\").unwrap(),
            Some(StandardMeasure::volume("C:"))
        );
        assert_eq!(read("os").unwrap(), Some(StandardMeasure::os()));
        assert!(read("disk").is_err());
    }

    /// A field given no state, standard measure or time, and live details without typed values,
    /// are written as before typed values came.
    #[test]
    fn what_has_no_typed_value_is_written_as_before() {
        assert_eq!(
            serde_json::to_value(text("On")).unwrap(),
            json!({"label": {"en": "Firewall"}, "value": "On"})
        );
        assert_eq!(
            serde_json::to_value(TypedDetails::from(LiveDetails {
                state: DetailState::Ok,
                fields: vec![],
                links: vec![],
            }))
            .unwrap(),
            json!({"state": "ok", "fields": [], "links": []})
        );
    }
}
