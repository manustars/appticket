//! The asset kind of a host: the first mapping of the configuration that matches one of the
//! templates linked to the host itself, one of its tags or the operating system it reports, else
//! the default kind.

use serde::Deserialize;

use crate::text::{has_tag, same};

/// What of a host a mapping looks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// A template linked to the host itself (not one a template links), by its visible name,
    /// compared ignoring case.
    Template(String),
    /// A tag of the host, by name, and with the value when one is given; compared ignoring case.
    Tag { name: String, value: Option<String> },
    /// Text that the operating system the host reports contains, compared ignoring case.
    Os(String),
}

/// A mapping of the configuration: a host that matches gets the kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawMapping")]
pub struct KindMapping {
    pub matches: Match,
    /// The asset kind, by its name in the help desk's list.
    pub kind: String,
}

/// A mapping as the configuration file writes it: `template`, `tag` with an optional `value`, or
/// `os_contains`, and `kind`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMapping {
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    os_contains: Option<String>,
    kind: String,
}

impl TryFrom<RawMapping> for KindMapping {
    type Error = String;

    fn try_from(raw: RawMapping) -> Result<Self, String> {
        let filled = |s: Option<String>, what: &str| match s {
            Some(s) if s.trim().is_empty() => Err(format!("a mapping's {what} is blank")),
            other => Ok(other.map(|s| s.trim().to_owned())),
        };
        let kind = filled(Some(raw.kind), "kind")?.unwrap_or_default();
        let template = filled(raw.template, "template")?;
        let tag = filled(raw.tag, "tag")?;
        let value = filled(raw.value, "value")?;
        let os = filled(raw.os_contains, "os_contains")?;
        let given = [template.is_some(), tag.is_some(), os.is_some()];
        if given.iter().filter(|given| **given).count() > 1 {
            return Err(format!(
                "the mapping to {kind} names more than one of a template, a tag and os_contains: \
                 give one"
            ));
        }
        let matches = match (template, tag, os) {
            (None, None, None) => {
                return Err(format!(
                    "the mapping to {kind} names none of a template, a tag and os_contains: give \
                     one"
                ));
            }
            (_, None, _) if value.is_some() => {
                return Err(format!("the mapping to {kind} gives a value without a tag"));
            }
            (Some(template), _, _) => Match::Template(template),
            (_, Some(name), _) => Match::Tag { name, value },
            (_, _, Some(os)) => Match::Os(os),
        };
        Ok(KindMapping { matches, kind })
    }
}

/// The operating system a host reports, for the mappings by operating system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ReportedOs {
    /// Nothing of the host reports one, or no mapping asks for it: the mappings by operating
    /// system match nothing.
    #[default]
    Unreported,
    /// What it reports.
    Value(String),
    /// What reports it holds no value now, as an item whose latest value is older than Zabbix's
    /// *Max history display period*: the host keeps the kind it had ([`Kinds::kind_of`]).
    NoValue,
}

/// What of a host decides its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostTraits {
    /// The visible names of the templates linked to the host itself.
    pub templates: Vec<String>,
    /// The host's tags, as name and value.
    pub tags: Vec<(String, String)>,
    /// The operating system it reports.
    pub os: ReportedOs,
}

/// The mappings in their order, with the kind of a host none of them matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kinds {
    pub mappings: Vec<KindMapping>,
    pub default: String,
}

impl KindMapping {
    /// Whether the host matches; `None` for a mapping by operating system of a host whose
    /// operating system has no value now, which cannot tell.
    fn matches(&self, host: &HostTraits) -> Option<bool> {
        Some(match &self.matches {
            Match::Template(template) => host.templates.iter().any(|t| same(t, template)),
            Match::Tag { name, value } => has_tag(&host.tags, name, value.as_deref()),
            Match::Os(text) => match &host.os {
                ReportedOs::Value(os) => os.to_lowercase().contains(&text.to_lowercase()),
                ReportedOs::Unreported => false,
                ReportedOs::NoValue => return None,
            },
        })
    }
}

impl Kinds {
    /// The kind of the first mapping that matches the host, else the default. When a mapping by
    /// operating system comes before any that matches and the host's operating system has no
    /// value now, the host keeps the kind it had, `before`, rather than taking the next mapping's
    /// until its operating system has a value again; a host without one, as a new host, is given
    /// the kind of the mappings after it.
    pub fn kind_of<'a>(&'a self, host: &HostTraits, before: Option<&'a str>) -> &'a str {
        for mapping in &self.mappings {
            match mapping.matches(host) {
                Some(true) => return &mapping.kind,
                Some(false) => {}
                None => {
                    if let Some(before) = before {
                        return before;
                    }
                }
            }
        }
        &self.default
    }

    /// Whether the host's kind is the one it had ([`Kinds::kind_of`]), which only a read of it
    /// tells.
    pub fn waits_for_os(&self, host: &HostTraits) -> bool {
        self.mappings
            .iter()
            .map(|mapping| mapping.matches(host))
            .find(|matched| *matched != Some(false))
            .is_some_and(|matched| matched.is_none())
    }

    /// Whether a mapping looks for the operating system, which then has to be read.
    pub fn reads_os(&self) -> bool {
        self.mappings
            .iter()
            .any(|mapping| matches!(mapping.matches, Match::Os(_)))
    }

    /// Whether a mapping looks for a template.
    pub fn reads_templates(&self) -> bool {
        self.mappings
            .iter()
            .any(|mapping| matches!(mapping.matches, Match::Template(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(name: &str, kind: &str) -> KindMapping {
        KindMapping {
            matches: Match::Template(name.into()),
            kind: kind.into(),
        }
    }

    fn tag(name: &str, value: Option<&str>, kind: &str) -> KindMapping {
        KindMapping {
            matches: Match::Tag {
                name: name.into(),
                value: value.map(Into::into),
            },
            kind: kind.into(),
        }
    }

    fn os(text: &str, kind: &str) -> KindMapping {
        KindMapping {
            matches: Match::Os(text.into()),
            kind: kind.into(),
        }
    }

    fn host(templates: &[&str], tags: &[(&str, &str)]) -> HostTraits {
        HostTraits {
            templates: templates.iter().map(|t| (*t).to_owned()).collect(),
            tags: tags
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
            os: ReportedOs::Unreported,
        }
    }

    fn reporting(templates: &[&str], os: ReportedOs) -> HostTraits {
        HostTraits {
            os,
            ..host(templates, &[])
        }
    }

    fn value(os: &str) -> ReportedOs {
        ReportedOs::Value(os.into())
    }

    #[test]
    fn the_first_mapping_that_matches_decides_else_the_default() {
        let kinds = Kinds {
            mappings: vec![
                tag("device", Some("printer"), "Printer"),
                template("Linux by Zabbix agent", "Server"),
                tag("role", None, "Appliance"),
            ],
            default: "Network device".into(),
        };
        let cases = [
            (host(&["Linux by Zabbix agent"], &[]), "Server"),
            (host(&["linux BY zabbix agent"], &[]), "Server"),
            // Both match: the tag's mapping comes first.
            (
                host(&["Linux by Zabbix agent"], &[("Device", "PRINTER")]),
                "Printer",
            ),
            // A tag with another value does not match; one without a value matches any.
            (host(&[], &[("device", "scanner")]), "Network device"),
            (host(&[], &[("role", "")]), "Appliance"),
            (host(&["Windows by Zabbix agent"], &[]), "Network device"),
            (host(&[], &[]), "Network device"),
        ];
        for (traits, kind) in cases {
            assert_eq!(kinds.kind_of(&traits, None), kind, "{traits:?}");
        }

        // The other way round, the template's mapping comes first and decides.
        let kinds = Kinds {
            mappings: vec![
                template("Linux by Zabbix agent", "Server"),
                tag("device", Some("printer"), "Printer"),
            ],
            default: "Network device".into(),
        };
        let both = host(&["Linux by Zabbix agent"], &[("device", "printer")]);
        assert_eq!(kinds.kind_of(&both, None), "Server");
        assert_eq!(
            kinds.kind_of(&host(&[], &[("device", "printer")]), None),
            "Printer"
        );
    }

    /// The operating systems as Zabbix's agent reports them in `system.sw.os`.
    #[test]
    fn a_mapping_by_operating_system_matches_the_text_it_contains_ignoring_case_in_its_order() {
        let kinds = Kinds {
            mappings: vec![
                os("Server", "Server"),
                template("Windows by Zabbix agent", "Desktop"),
                os("linux", "Server"),
            ],
            default: "Network device".into(),
        };
        let windows = ["Windows by Zabbix agent"];
        let cases = [
            // The mapping by operating system comes before the template's: a Windows server is a
            // server, a Windows PC a desktop.
            (
                reporting(
                    &windows,
                    value("Windows Server 2025 Standard 24H2 build 26100.4061"),
                ),
                "Server",
            ),
            (
                reporting(&windows, value("Windows 11 Pro 23H2 build 22631.5335")),
                "Desktop",
            ),
            (
                reporting(&[], value("Debian GNU/Linux 12 (bookworm)")),
                "Server",
            ),
            (
                reporting(&[], value("WINDOWS SERVER 2022 DATACENTER")),
                "Server",
            ),
            // A host that reports no operating system: the mappings by operating system match
            // nothing.
            (reporting(&windows, ReportedOs::Unreported), "Desktop"),
            (reporting(&[], ReportedOs::Unreported), "Network device"),
            (reporting(&[], value("FreeBSD 14.2")), "Network device"),
        ];
        for (traits, kind) in cases {
            assert_eq!(kinds.kind_of(&traits, None), kind, "{traits:?}");
            assert_eq!(kinds.kind_of(&traits, Some("Printer")), kind, "{traits:?}");
            assert!(!kinds.waits_for_os(&traits), "{traits:?}");
        }
    }

    /// An item whose latest value is older than Zabbix's *Max history display period* reads as
    /// no value, as for a computer switched off over a weekend: the host keeps its kind rather
    /// than taking the next mapping's meanwhile.
    #[test]
    fn a_host_whose_operating_system_has_no_value_now_keeps_the_kind_it_had() {
        let kinds = Kinds {
            mappings: vec![
                tag("device", Some("printer"), "Printer"),
                os("Server", "Server"),
                template("Windows by Zabbix agent", "Desktop"),
            ],
            default: "Network device".into(),
        };
        let silent = reporting(&["Windows by Zabbix agent"], ReportedOs::NoValue);
        assert!(kinds.waits_for_os(&silent));
        assert_eq!(kinds.kind_of(&silent, Some("Server")), "Server");
        // Without a kind before, as for a new host: the mappings after the one by operating
        // system decide.
        assert_eq!(kinds.kind_of(&silent, None), "Desktop");
        // A mapping before the one by operating system that matches decides on its own.
        let printer = HostTraits {
            os: ReportedOs::NoValue,
            ..host(&[], &[("device", "printer")])
        };
        assert!(!kinds.waits_for_os(&printer));
        assert_eq!(kinds.kind_of(&printer, Some("Server")), "Printer");
        // Without mappings by operating system, nothing waits for it.
        let no_os = Kinds {
            mappings: vec![template("Windows by Zabbix agent", "Desktop")],
            default: "Server".into(),
        };
        assert!(kinds.reads_os() && !no_os.reads_os());
        assert!(!no_os.waits_for_os(&silent));
        assert_eq!(no_os.kind_of(&silent, Some("Server")), "Desktop");
    }

    #[test]
    fn a_mapping_names_a_template_a_tag_or_an_operating_system_and_a_kind() {
        let read = |toml: &str| -> Result<KindMapping, String> {
            toml::from_str(toml).map_err(|e| e.message().to_owned())
        };
        assert_eq!(
            read("template = \" Linux by Zabbix agent \"\nkind = \"Server\""),
            Ok(template("Linux by Zabbix agent", "Server"))
        );
        assert_eq!(
            read("tag = \"role\"\nvalue = \"web\"\nkind = \"Server\""),
            Ok(tag("role", Some("web"), "Server"))
        );
        assert_eq!(
            read("tag = \"role\"\nkind = \"Server\""),
            Ok(tag("role", None, "Server"))
        );
        assert_eq!(
            read("os_contains = \" Server \"\nkind = \"Server\""),
            Ok(os("Server", "Server"))
        );
        let more_than_one = "the mapping to Server names more than one of a template, a tag and \
                             os_contains: give one";
        for (toml, problem) in [
            (
                "template = \"Linux\"\ntag = \"role\"\nkind = \"Server\"",
                more_than_one,
            ),
            (
                "os_contains = \"Server\"\ntemplate = \"Linux\"\nkind = \"Server\"",
                more_than_one,
            ),
            (
                "os_contains = \"Server\"\ntag = \"role\"\nvalue = \"web\"\nkind = \"Server\"",
                more_than_one,
            ),
            (
                "kind = \"Server\"",
                "the mapping to Server names none of a template, a tag and os_contains: give one",
            ),
            (
                "value = \"web\"\nkind = \"Server\"",
                "the mapping to Server names none of a template, a tag and os_contains: give one",
            ),
            (
                "template = \"Linux\"\nvalue = \"web\"\nkind = \"Server\"",
                "the mapping to Server gives a value without a tag",
            ),
            (
                "os_contains = \"Server\"\nvalue = \"web\"\nkind = \"Server\"",
                "the mapping to Server gives a value without a tag",
            ),
            (
                "template = \"Linux\"\nkind = \" \"",
                "a mapping's kind is blank",
            ),
            ("tag = \" \"\nkind = \"Server\"", "a mapping's tag is blank"),
            (
                "os_contains = \"\"\nkind = \"Server\"",
                "a mapping's os_contains is blank",
            ),
        ] {
            assert_eq!(read(toml), Err(problem.to_owned()), "{toml}");
        }
        assert!(
            read("template = \"Linux\"\nkind = \"Server\"\nclass = \"x\"")
                .unwrap_err()
                .contains("class")
        );
    }
}
