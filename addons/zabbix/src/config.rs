//! Settings: a configuration file in TOML, named by `HD_ZABBIX_CONFIG` (`zabbix.toml` in the
//! working directory by default), and three secrets, each given in its variable or read from the
//! file its `_FILE` variant names, as the Assistant reads its own (also from a `.env` file).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::Deserialize;

use crate::item_table::ItemTable;
use crate::kinds::{KindMapping, Kinds};
use crate::rules::Rules;
use crate::safety::Limit;
use crate::zabbix::default_hardware_uuid_items;

/// The add-on's settings.
#[derive(Clone)]
pub struct Config {
    /// The core's base URL, such as `https://helpdesk.example.com`.
    pub core_url: String,
    /// The base URL of the help desk's UI as agents' browsers reach it, for the address of a
    /// ticket's page that Zabbix's event menu opens; `core_url` unless the configuration gives
    /// another.
    pub ui_url: String,
    /// The add-on's token, printed by `hd addon add`.
    pub core_token: String,
    /// The base URL of Zabbix's frontend, such as `https://zabbix.example.com`; the API is
    /// `<url>/api_jsonrpc.php`.
    pub zabbix_url: String,
    /// An API token of a Zabbix user that reads the host groups and their hosts.
    pub zabbix_token: String,
    /// How long a call to Zabbix may take.
    pub zabbix_timeout: Duration,
    /// The system's name as customers' external references name it, such as `Zabbix`.
    pub system: String,
    /// Time between two reads of Zabbix's hosts.
    pub interval: Duration,
    /// The asset kind of each host.
    pub kinds: Kinds,
    /// The keys of the items whose latest value is a host's hardware UUID, tried in order; none
    /// reads no hardware UUID.
    pub hardware_uuid_items: Vec<String>,
    /// What each alert does.
    pub rules: Rules,
    /// How many tickets the alerts open at most in how long.
    pub safety_limit: Limit,
    /// The base URL of Zabbix's frontend as agents' browsers reach it, for the links of the live
    /// details; `zabbix_url` unless the configuration gives another.
    pub frontend_url: String,
    /// Where the add-on answers the core's reads of live details and asset states.
    pub listen: SocketAddr,
    /// The event secret, printed by `hd addon add`, with which the core signs its reads; needed
    /// to answer them, not by `check`.
    pub event_secret: Option<String>,
    /// The secret Zabbix's webhook media type sends with each event, read from the file
    /// `webhook.secret_file` names; none without a `[webhook]` section, when the add-on receives
    /// no alerts.
    pub webhook_secret: Option<String>,
    /// The name of the media type that sends Zabbix's events to the webhook, whose alerts tell
    /// the reconciliation which recoveries the webhook received.
    pub webhook_media_type: String,
    /// What the items of templates other than Zabbix's official ones mean in live details.
    pub live_details_items: ItemTable,
}

/// Everything but the two tokens and the event secret.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("core_url", &self.core_url)
            .field("ui_url", &self.ui_url)
            .field("zabbix_url", &self.zabbix_url)
            .field("zabbix_timeout", &self.zabbix_timeout)
            .field("system", &self.system)
            .field("interval", &self.interval)
            .field("kinds", &self.kinds)
            .field("hardware_uuid_items", &self.hardware_uuid_items)
            .field("rules", &self.rules)
            .field("safety_limit", &self.safety_limit)
            .field("frontend_url", &self.frontend_url)
            .field("listen", &self.listen)
            .field("live_details_items", &self.live_details_items)
            .finish_non_exhaustive()
    }
}

/// The configuration file as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    core: CoreSection,
    zabbix: ZabbixSection,
    #[serde(default)]
    sync: SyncSection,
    assets: AssetsSection,
    #[serde(default)]
    alerts: AlertsSection,
    #[serde(default)]
    addon: AddonSection,
    #[serde(default)]
    webhook: Option<WebhookSection>,
    #[serde(default)]
    live_details: LiveDetailsSection,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LiveDetailsSection {
    /// The rows as written, each read with its position, so that a sentence names it.
    #[serde(default)]
    items: Vec<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebhookSection {
    secret_file: String,
    #[serde(default = "default_media_type")]
    media_type: String,
}

fn default_media_type() -> String {
    crate::webhook::MEDIA_TYPE.to_owned()
}

/// The fewest characters of the webhook's secret.
const WEBHOOK_SECRET_MIN: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoreSection {
    url: String,
    #[serde(default)]
    ui_url: Option<String>,
}

/// The most characters of `core.ui_url`: a ticket's address, `<ui_url>/#/tickets/<number>`,
/// then fits in the 255 of a tag's value in Zabbix.
const UI_URL_MAX: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZabbixSection {
    url: String,
    #[serde(default = "default_system")]
    system: String,
    #[serde(default = "default_timeout_seconds")]
    timeout_seconds: u64,
    #[serde(default)]
    frontend_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncSection {
    #[serde(default = "default_interval_minutes")]
    interval_minutes: u64,
}

impl Default for SyncSection {
    fn default() -> Self {
        SyncSection {
            interval_minutes: default_interval_minutes(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetsSection {
    default_kind: String,
    #[serde(default)]
    kinds: Vec<KindMapping>,
    #[serde(default = "default_hardware_uuid_items")]
    hardware_uuid_items: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlertsSection {
    /// The rules as written, each read with its position, so that a sentence names it.
    #[serde(default)]
    rules: Vec<toml::Value>,
    #[serde(default = "default_safety_limit_tickets")]
    safety_limit_tickets: u64,
    #[serde(default = "default_safety_limit_minutes")]
    safety_limit_minutes: u64,
}

impl Default for AlertsSection {
    fn default() -> Self {
        AlertsSection {
            rules: Vec::new(),
            safety_limit_tickets: default_safety_limit_tickets(),
            safety_limit_minutes: default_safety_limit_minutes(),
        }
    }
}

fn default_safety_limit_tickets() -> u64 {
    Limit::default().tickets as u64
}

fn default_safety_limit_minutes() -> u64 {
    Limit::default().window.as_secs() / 60
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddonSection {
    #[serde(default = "default_listen")]
    listen: String,
}

impl Default for AddonSection {
    fn default() -> Self {
        AddonSection {
            listen: default_listen(),
        }
    }
}

fn default_listen() -> String {
    "127.0.0.1:8091".into()
}

fn default_system() -> String {
    "Zabbix".into()
}

fn default_timeout_seconds() -> u64 {
    30
}

fn default_interval_minutes() -> u64 {
    5
}

/// The add-on's secrets. Each can be given in its variable or read from the file its `_FILE`
/// variant names, such as a mounted secret.
const SECRETS: [&str; 3] = [
    "HD_ZABBIX_TOKEN",
    "HD_ZABBIX_API_TOKEN",
    "HD_ZABBIX_EVENT_SECRET",
];

impl Config {
    /// Reads the configuration file `text` (read from `path`, which errors name) and the secrets
    /// through `var`, which returns a variable's value when it is set.
    pub fn parse(
        path: &Path,
        text: &str,
        var: impl Fn(&str) -> Option<String>,
    ) -> anyhow::Result<Config> {
        let file: File = toml::from_str(text)
            .with_context(|| format!("the configuration file {} is not valid", path.display()))?;
        let get = |name: &str| {
            var(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let secret = |name: &str| {
            debug_assert!(SECRETS.contains(&name), "{name} is not listed in SECRETS");
            let file = get(&format!("{name}_FILE")).map(PathBuf::from);
            read_secret(name, get(name), file.as_deref())?
                .with_context(|| format!("set {name} or {name}_FILE"))
        };

        let system = file.zabbix.system.trim().to_owned();
        if system.is_empty() {
            bail!("zabbix.system is blank: give the system's name, such as Zabbix");
        }
        if file.zabbix.timeout_seconds == 0 {
            bail!("zabbix.timeout_seconds is 0: give 1 or more");
        }
        if file.sync.interval_minutes == 0 {
            bail!("sync.interval_minutes is 0: give 1 or more");
        }
        if file.alerts.safety_limit_tickets == 0 {
            bail!("alerts.safety_limit_tickets is 0: give 1 or more");
        }
        if file.alerts.safety_limit_minutes == 0 {
            bail!("alerts.safety_limit_minutes is 0: give 1 or more");
        }
        let safety_limit = Limit {
            tickets: usize::try_from(file.alerts.safety_limit_tickets).unwrap_or(usize::MAX),
            window: Duration::from_secs(file.alerts.safety_limit_minutes.saturating_mul(60)),
        };
        let rules = Rules::read(file.alerts.rules)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("the configuration file {} is not valid", path.display()))?;
        let live_details_items = ItemTable::read(file.live_details.items)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("the configuration file {} is not valid", path.display()))?;
        let default = file.assets.default_kind.trim().to_owned();
        if default.is_empty() {
            bail!("assets.default_kind is blank: give an asset kind of the help desk's list");
        }
        let hardware_uuid_items = hardware_uuid_items(file.assets.hardware_uuid_items)?;
        let listen = file.addon.listen.trim();
        let listen: SocketAddr = listen.parse().map_err(|_| {
            anyhow::anyhow!("addon.listen is {listen:?}, not an address such as 127.0.0.1:8091")
        })?;
        let zabbix_url = checked_url("zabbix.url", &file.zabbix.url)?;
        let frontend_url = match &file.zabbix.frontend_url {
            Some(url) => checked_url("zabbix.frontend_url", url)?,
            None => zabbix_url.clone(),
        };
        let webhook_secret = match &file.webhook {
            Some(webhook) => Some(webhook_secret(&webhook.secret_file)?),
            None => None,
        };
        let core_url = checked_url("core.url", &file.core.url)?;
        let ui_url = match &file.core.ui_url {
            Some(url) => checked_url("core.ui_url", url)?,
            None => core_url.clone(),
        };
        let characters = ui_url.chars().count();
        if characters > UI_URL_MAX {
            bail!(
                "core.ui_url is {ui_url:?}, of {characters} characters: give one of {UI_URL_MAX} \
                 or fewer, so that a ticket's address fits in a tag of Zabbix"
            );
        }
        let webhook_media_type = match &file.webhook {
            Some(webhook) => match webhook.media_type.trim() {
                "" => bail!("webhook.media_type is blank: name the webhook's media type in Zabbix"),
                name => name.to_owned(),
            },
            None => default_media_type(),
        };
        Ok(Config {
            core_url,
            ui_url,
            core_token: secret("HD_ZABBIX_TOKEN")?,
            zabbix_url,
            zabbix_token: secret("HD_ZABBIX_API_TOKEN")?,
            zabbix_timeout: Duration::from_secs(file.zabbix.timeout_seconds),
            system,
            interval: Duration::from_secs(file.sync.interval_minutes * 60),
            kinds: Kinds {
                mappings: file.assets.kinds,
                default,
            },
            hardware_uuid_items,
            rules,
            safety_limit,
            frontend_url,
            listen,
            event_secret: read_secret(
                "HD_ZABBIX_EVENT_SECRET",
                get("HD_ZABBIX_EVENT_SECRET"),
                get("HD_ZABBIX_EVENT_SECRET_FILE")
                    .map(PathBuf::from)
                    .as_deref(),
            )?,
            webhook_secret,
            webhook_media_type,
            live_details_items,
        })
    }

    /// Reads `.env` (in this directory or a parent), then the configuration file that
    /// `HD_ZABBIX_CONFIG` names and the environment.
    pub fn from_env() -> anyhow::Result<Config> {
        let _ = dotenvy::dotenv();
        let path = PathBuf::from(
            std::env::var("HD_ZABBIX_CONFIG")
                .ok()
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| "zabbix.toml".into()),
        );
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "reading the configuration file {} (HD_ZABBIX_CONFIG names it)",
                path.display()
            )
        })?;
        Config::parse(&path, &text, |name| std::env::var(name).ok())
    }
}

/// The secret `variable` gives, either as its `value` or read from its `_FILE` variant's `file`,
/// trimmed of surrounding whitespace; `value` is already trimmed, and `None` when blank. A blank
/// file, a missing one or giving both is an error naming the variables.
fn read_secret(
    variable: &str,
    value: Option<String>,
    file: Option<&Path>,
) -> anyhow::Result<Option<String>> {
    match (value, file) {
        (Some(_), Some(_)) => bail!("set {variable} or {variable}_FILE, not both"),
        (Some(value), None) => Ok(Some(value)),
        (None, Some(file)) => {
            let content = std::fs::read_to_string(file)
                .with_context(|| format!("reading {variable}_FILE {}", file.display()))?;
            let secret = content.trim();
            if secret.is_empty() {
                bail!("{variable}_FILE {} is empty", file.display());
            }
            Ok(Some(secret.to_owned()))
        }
        (None, None) => Ok(None),
    }
}

/// The webhook's secret, read from the file `webhook.secret_file` names, trimmed of surrounding
/// whitespace.
fn webhook_secret(file: &str) -> anyhow::Result<String> {
    let file = file.trim();
    if file.is_empty() {
        bail!("webhook.secret_file is blank: name the file that holds the webhook's secret");
    }
    let content = std::fs::read_to_string(file)
        .with_context(|| format!("reading webhook.secret_file {file}"))?;
    let secret = content.trim();
    if secret.is_empty() {
        bail!("webhook.secret_file {file} is empty");
    }
    let characters = secret.chars().count();
    if characters < WEBHOOK_SECRET_MIN {
        bail!(
            "webhook.secret_file {file} holds {characters} characters: give a secret of \
             {WEBHOOK_SECRET_MIN} or more"
        );
    }
    Ok(secret.to_owned())
}

/// The item keys of `assets.hardware_uuid_items`, trimmed, in order; a blank one is refused.
fn hardware_uuid_items(keys: Vec<String>) -> anyhow::Result<Vec<String>> {
    keys.into_iter()
        .enumerate()
        .map(|(i, key)| match key.trim() {
            "" => bail!(
                "assets.hardware_uuid_items: item key {} is blank: give the key of an item whose \
                 value is the host's hardware UUID, or [] to read none",
                i + 1
            ),
            key => Ok(key.to_owned()),
        })
        .collect()
}

/// Checks an http(s) URL and drops a trailing `/`.
fn checked_url(setting: &str, raw: &str) -> anyhow::Result<String> {
    let raw = raw.trim();
    let parsed =
        url::Url::parse(raw).with_context(|| format!("{setting} is {raw:?}, not a URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("{setting} is {raw:?}: it must use http or https");
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::Match;
    use crate::zabbix::WMI_HARDWARE_UUID_ITEM;
    use std::collections::HashMap;

    const FULL: &str = r#"
[core]
url = "https://helpdesk.example.com/"

[zabbix]
url = "https://zabbix.example.com/"
system = "Monitoring"
timeout_seconds = 10
frontend_url = "https://monitoring.example.com/zabbix/"

[sync]
interval_minutes = 2

[assets]
default_kind = "Server"

[addon]
listen = "0.0.0.0:8091"

[[assets.kinds]]
template = "Linux by Zabbix agent"
kind = "Server"

[[assets.kinds]]
tag = "device"
value = "printer"
kind = "Printer"
"#;

    const SMALLEST: &str = r#"
[core]
url = "http://127.0.0.1:8080"

[zabbix]
url = "http://127.0.0.1:8180"

[assets]
default_kind = "Server"
"#;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| vars.get(name).cloned()
    }

    const TOKENS: [(&str, &str); 3] = [
        ("HD_ZABBIX_TOKEN", "core-token"),
        ("HD_ZABBIX_API_TOKEN", "zabbix-token"),
        ("HD_ZABBIX_EVENT_SECRET", "event-secret"),
    ];

    fn parse(text: &str) -> anyhow::Result<Config> {
        Config::parse(Path::new("zabbix.toml"), text, vars(&TOKENS))
    }

    fn error(text: &str) -> String {
        format!("{:#}", parse(text).unwrap_err())
    }

    #[test]
    fn the_file_gives_the_settings_and_the_variables_the_secrets() {
        let config = parse(FULL).unwrap();
        assert_eq!(config.core_url, "https://helpdesk.example.com");
        assert_eq!(config.core_token, "core-token");
        assert_eq!(config.zabbix_url, "https://zabbix.example.com");
        assert_eq!(config.zabbix_token, "zabbix-token");
        assert_eq!(config.zabbix_timeout, Duration::from_secs(10));
        assert_eq!(config.system, "Monitoring");
        assert_eq!(config.interval, Duration::from_secs(120));
        assert_eq!(config.kinds.default, "Server");
        assert_eq!(config.frontend_url, "https://monitoring.example.com/zabbix");
        assert_eq!(config.listen.to_string(), "0.0.0.0:8091");
        assert_eq!(config.event_secret.as_deref(), Some("event-secret"));
        assert_eq!(
            config
                .kinds
                .mappings
                .iter()
                .map(|m| m.kind.as_str())
                .collect::<Vec<_>>(),
            ["Server", "Printer"]
        );
    }

    #[test]
    fn the_example_in_the_readme_s_folder_is_a_valid_configuration() {
        let config = parse(include_str!("../zabbix.example.toml")).unwrap();
        assert_eq!(
            config
                .kinds
                .mappings
                .iter()
                .map(|m| (&m.matches, m.kind.as_str()))
                .collect::<Vec<_>>(),
            [
                (
                    &Match::Tag {
                        name: "device".into(),
                        value: Some("printer".into())
                    },
                    "Printer"
                ),
                (&Match::Os("Server".into()), "Server"),
                (
                    &Match::Template("Windows by Zabbix agent".into()),
                    "Desktop"
                ),
            ]
        );
        assert_eq!(config.rules.rules().len(), 4);
        assert_eq!(config.safety_limit, Limit::default());
        assert_eq!(config.live_details_items.len(), 7);
    }

    /// The README's example of the table of items, the first TOML block of its section, is a
    /// valid table.
    #[test]
    fn the_readme_s_table_of_items_is_a_valid_configuration() {
        let readme = include_str!("../README.md");
        let section = &readme[readme
            .find("\n## Items of other templates\n")
            .expect("the README has the section")..];
        let block = &section[section.find("```toml\n").expect("with an example") + 8..];
        let block = &block[..block.find("```").expect("closed")];
        let config = parse(&format!("{SMALLEST}\n{block}")).unwrap();
        assert_eq!(config.live_details_items.len(), 5);
    }

    #[test]
    fn the_settings_as_logged_leave_the_tokens_out() {
        let shown = format!("{:?}", parse(FULL).unwrap());
        assert!(shown.contains("https://zabbix.example.com"), "{shown}");
        assert!(
            !shown.contains("core-token")
                && !shown.contains("zabbix-token")
                && !shown.contains("event-secret"),
            "{shown}"
        );
    }

    #[test]
    fn what_is_left_out_has_a_default() {
        let config = parse(SMALLEST).unwrap();
        assert_eq!(config.system, "Zabbix");
        assert_eq!(config.zabbix_timeout, Duration::from_secs(30));
        assert_eq!(config.interval, Duration::from_secs(300));
        assert!(config.kinds.mappings.is_empty());
        assert_eq!(config.frontend_url, "http://127.0.0.1:8180");
        assert_eq!(config.listen.to_string(), "127.0.0.1:8091");
        assert_eq!(config.safety_limit, Limit::default());
    }

    #[test]
    fn the_safety_limit_is_a_number_of_tickets_in_a_number_of_minutes() {
        let limit =
            format!("{SMALLEST}\n[alerts]\nsafety_limit_tickets = 3\nsafety_limit_minutes = 10\n");
        assert_eq!(
            parse(&limit).unwrap().safety_limit,
            Limit {
                tickets: 3,
                window: Duration::from_secs(600)
            }
        );
        let only = format!("{SMALLEST}\n[alerts]\nsafety_limit_tickets = 50\n");
        assert_eq!(
            parse(&only).unwrap().safety_limit,
            Limit {
                tickets: 50,
                window: Duration::from_secs(300)
            }
        );
        for (setting, sentence) in [
            (
                "safety_limit_tickets = 0",
                "alerts.safety_limit_tickets is 0: give 1 or more",
            ),
            (
                "safety_limit_minutes = 0",
                "alerts.safety_limit_minutes is 0: give 1 or more",
            ),
        ] {
            assert_eq!(
                error(&format!("{SMALLEST}\n[alerts]\n{setting}\n")),
                sentence
            );
        }
    }

    #[test]
    fn the_ui_s_address_is_the_core_s_unless_given_and_fits_in_a_tag_of_zabbix() {
        assert_eq!(parse(SMALLEST).unwrap().ui_url, "http://127.0.0.1:8080");
        let given = SMALLEST.replace(
            "[zabbix]",
            "ui_url = \"https://helpdesk.example.com/\"\n\n[zabbix]",
        );
        assert_eq!(
            parse(&given).unwrap().ui_url,
            "https://helpdesk.example.com"
        );
        let long = format!("https://helpdesk.example.com/{}", "x".repeat(200));
        let too_long = SMALLEST.replace("[zabbix]", &format!("ui_url = \"{long}\"\n\n[zabbix]"));
        assert_eq!(
            error(&too_long),
            format!(
                "core.ui_url is {long:?}, of 229 characters: give one of 200 or fewer, so that a \
                 ticket's address fits in a tag of Zabbix"
            )
        );
        let ftp = SMALLEST.replace(
            "[zabbix]",
            "ui_url = \"ftp://helpdesk.example.com\"\n\n[zabbix]",
        );
        assert_eq!(
            error(&ftp),
            "core.ui_url is \"ftp://helpdesk.example.com\": it must use http or https"
        );
    }

    #[test]
    fn a_file_that_does_not_fit_is_refused_with_a_sentence_naming_it() {
        let unknown = SMALLEST.replace("[assets]", "[assets]\ndefault_knd = \"Server\"");
        assert!(
            error(&unknown).contains("default_knd"),
            "{}",
            error(&unknown)
        );
        assert!(error("[core]\n").contains("zabbix.toml"));
        let bad_mapping =
            format!("{SMALLEST}\n[[assets.kinds]]\nvalue = \"x\"\nkind = \"Server\"\n");
        let refused = error(&bad_mapping);
        assert!(
            refused.contains("zabbix.toml")
                && refused.contains("assets.kinds")
                && refused.contains(
                    "the mapping to Server names none of a template, a tag and os_contains"
                ),
            "{refused}"
        );
        let ftp = SMALLEST.replace("http://127.0.0.1:8180", "ftp://zabbix.example.com");
        assert_eq!(
            error(&ftp),
            "zabbix.url is \"ftp://zabbix.example.com\": it must use http or https"
        );
        let blank = SMALLEST.replace("\"Server\"", "\" \"");
        assert!(error(&blank).starts_with("assets.default_kind is blank"));
        let never = format!("{SMALLEST}\n[sync]\ninterval_minutes = 0\n");
        assert_eq!(error(&never), "sync.interval_minutes is 0: give 1 or more");
    }

    #[test]
    fn each_secret_can_be_read_from_its_file_and_giving_both_is_refused() {
        let dir = std::env::temp_dir().join(format!("hd-zabbix-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "  from-the-file\n").unwrap();
        let path = file.to_str().unwrap();
        for secret in SECRETS {
            let file_variable = format!("{secret}_FILE");
            let mut pairs: Vec<(&str, &str)> = TOKENS
                .iter()
                .copied()
                .filter(|(n, _)| *n != secret)
                .collect();
            pairs.push((&file_variable, path));
            let config = Config::parse(Path::new("z.toml"), SMALLEST, vars(&pairs)).unwrap();
            let read = match secret {
                "HD_ZABBIX_TOKEN" => config.core_token,
                "HD_ZABBIX_API_TOKEN" => config.zabbix_token,
                _ => config.event_secret.unwrap(),
            };
            assert_eq!(read, "from-the-file");

            pairs.push((secret, "too"));
            let both = Config::parse(Path::new("z.toml"), SMALLEST, vars(&pairs)).unwrap_err();
            assert_eq!(
                format!("{both:#}"),
                format!("set {secret} or {secret}_FILE, not both")
            );

            let missing: Vec<(&str, &str)> = TOKENS
                .iter()
                .copied()
                .filter(|(n, _)| *n != secret)
                .collect();
            let none = Config::parse(Path::new("z.toml"), SMALLEST, vars(&missing));
            if secret == "HD_ZABBIX_EVENT_SECRET" {
                // Only answering the core's reads needs it, which `check` does not.
                assert_eq!(none.unwrap().event_secret, None);
            } else {
                assert_eq!(
                    format!("{:#}", none.unwrap_err()),
                    format!("set {secret} or {secret}_FILE")
                );
            }
        }
        std::fs::write(&file, "\n").unwrap();
        let empty = Config::parse(
            Path::new("z.toml"),
            SMALLEST,
            vars(&[
                ("HD_ZABBIX_TOKEN", "t"),
                ("HD_ZABBIX_EVENT_SECRET", "s"),
                ("HD_ZABBIX_API_TOKEN_FILE", path),
            ]),
        )
        .unwrap_err();
        assert!(format!("{empty:#}").contains("is empty"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_webhook_s_secret_is_read_from_the_file_the_configuration_names() {
        assert_eq!(parse(SMALLEST).unwrap().webhook_secret, None, "no webhook");
        assert_eq!(parse(SMALLEST).unwrap().webhook_media_type, "Help desk");
        let dir = std::env::temp_dir().join(format!("hd-zabbix-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("webhook-secret");
        let with_webhook = format!(
            "{SMALLEST}\n[webhook]\nsecret_file = {:?}\n",
            file.to_str().unwrap()
        );
        std::fs::write(&file, "  0123456789abcdef-webhook\n").unwrap();
        assert_eq!(
            parse(&with_webhook).unwrap().webhook_secret.as_deref(),
            Some("0123456789abcdef-webhook")
        );
        assert!(
            !format!("{:?}", parse(&with_webhook).unwrap()).contains("0123456789abcdef"),
            "the secret is not logged"
        );
        assert_eq!(
            parse(&with_webhook).unwrap().webhook_media_type,
            "Help desk"
        );
        let named = format!("{with_webhook}media_type = \" Monitoring desk \"\n");
        assert_eq!(parse(&named).unwrap().webhook_media_type, "Monitoring desk");
        let blank = format!("{with_webhook}media_type = \" \"\n");
        assert_eq!(
            error(&blank),
            "webhook.media_type is blank: name the webhook's media type in Zabbix"
        );

        std::fs::write(&file, "\n").unwrap();
        let empty = error(&with_webhook);
        assert!(
            empty.starts_with("webhook.secret_file ") && empty.ends_with(" is empty"),
            "{empty}"
        );
        std::fs::write(&file, "short").unwrap();
        let short = error(&with_webhook);
        assert!(
            short.ends_with(" holds 5 characters: give a secret of 16 or more"),
            "{short}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let missing = error(&with_webhook);
        assert!(
            missing.starts_with("reading webhook.secret_file "),
            "{missing}"
        );
        let blank = format!("{SMALLEST}\n[webhook]\nsecret_file = \" \"\n");
        assert_eq!(
            error(&blank),
            "webhook.secret_file is blank: name the file that holds the webhook's secret"
        );
    }

    #[test]
    fn the_hardware_uuid_items_are_keys_in_order_and_the_wmi_query_by_default() {
        assert_eq!(
            parse(SMALLEST).unwrap().hardware_uuid_items,
            [WMI_HARDWARE_UUID_ITEM]
        );
        let example = parse(include_str!("../zabbix.example.toml")).unwrap();
        assert_eq!(example.hardware_uuid_items, [WMI_HARDWARE_UUID_ITEM]);
        assert!(
            include_str!("../README.md").contains(&format!("`{WMI_HARDWARE_UUID_ITEM}`")),
            "the README gives the default key as it is"
        );

        let two = SMALLEST.replace(
            "[assets]",
            "[assets]\nhardware_uuid_items = [\" system.hw.uuid \", 'wmi.get[root\\cimv2,\"select \
             UUID from Win32_ComputerSystemProduct\"]']",
        );
        assert_eq!(
            parse(&two).unwrap().hardware_uuid_items,
            ["system.hw.uuid", WMI_HARDWARE_UUID_ITEM]
        );
        let none = SMALLEST.replace("[assets]", "[assets]\nhardware_uuid_items = []");
        assert!(parse(&none).unwrap().hardware_uuid_items.is_empty());

        let blank = SMALLEST.replace(
            "[assets]",
            "[assets]\nhardware_uuid_items = [\"system.hw.uuid\", \" \"]",
        );
        assert_eq!(
            error(&blank),
            "assets.hardware_uuid_items: item key 2 is blank: give the key of an item whose \
             value is the host's hardware UUID, or [] to read none"
        );
        for wrong in ["\"system.hw.uuid\"", "[1]"] {
            let refused = error(&SMALLEST.replace(
                "[assets]",
                &format!("[assets]\nhardware_uuid_items = {wrong}"),
            ));
            assert!(
                refused.contains("zabbix.toml") && refused.contains("hardware_uuid_items"),
                "{refused}"
            );
        }
    }

    #[test]
    fn the_table_of_items_is_read_in_order_and_an_invalid_row_stops_the_add_on() {
        assert!(parse(SMALLEST).unwrap().live_details_items.is_empty());
        let table = format!(
            "{SMALLEST}\n[[live_details.items]]\nkey = \"CPU-TemperatureEX\"\nas = \"measure\"\n\
             unit = \"celsius\"\n\n[[live_details.items]]\nkey = \"HdSmartInfoEX[*]\"\n\
             as = \"text\"\n"
        );
        assert_eq!(parse(&table).unwrap().live_details_items.len(), 2);

        let invalid = table.replace("\"celsius\"", "\"celsius\"\ncomplement = true");
        assert_eq!(
            error(&invalid),
            "the configuration file zabbix.toml is not valid: live_details.items: row 1 (key \
             \"CPU-TemperatureEX\"): complement shows 100 or the maximum less the value: give \
             unit = \"percent\" or a max_key, or leave complement out"
        );
        let unknown = table.replace("as = \"text\"", "as = \"text\"\nunits = \"C\"");
        assert!(
            error(&unknown).contains("live_details.items: row 2 (key \"HdSmartInfoEX[*]\"): ")
                && error(&unknown).contains("unknown field `units`"),
            "{}",
            error(&unknown)
        );
    }

    #[test]
    fn the_alert_rules_are_read_in_order_and_an_invalid_one_stops_the_add_on() {
        assert!(parse(SMALLEST).unwrap().rules.is_default());
        let with_alerts = format!("{SMALLEST}\n[alerts]\n");
        assert!(parse(&with_alerts).unwrap().rules.is_default());

        let rules = format!(
            "{SMALLEST}\n[[alerts.rules]]\nname = \"Backups\"\ntrigger_contains = \"backup\"\n\
             outcome = \"ignore\"\n\n[[alerts.rules]]\noutcome = \"open\"\npriority = \"low\"\n"
        );
        let config = parse(&rules).unwrap();
        assert!(!config.rules.is_default());
        assert_eq!(config.rules.rules()[0].name.as_deref(), Some("Backups"));
        assert_eq!(config.rules.rules().len(), 2);

        let invalid = rules.replace("\"low\"", "\"soon\"");
        assert_eq!(
            error(&invalid),
            "the configuration file zabbix.toml is not valid: alerts.rules: rule 2: priority is \
             \"soon\": give low, normal, high or urgent"
        );
    }
}
