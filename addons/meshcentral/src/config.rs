//! Settings: a configuration file in TOML, named by `HD_MESHCENTRAL_CONFIG` (`meshcentral.toml`
//! in the working directory by default), and three secrets, each given in its variable or read
//! from the file its `_FILE` variant names, as the Zabbix add-on reads its own (also from a
//! `.env` file). `HD_MESHCENTRAL_CA_FILE` names the CA file in place of `meshcentral.ca_file`, as
//! the installs set it, never beside it.
//!
//! There is no setting for MeshCentral's server login key, which signs in as any account, nor
//! one that turns TLS verification off: an unknown setting refuses the file.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::Deserialize;

use crate::kinds::{KindRule, Kinds};
use crate::meshcentral::LoginToken;
use crate::serials::IgnoredSerials;

/// The add-on's settings.
#[derive(Clone)]
pub struct Config {
    /// The core's base URL, such as `https://helpdesk.example.com`.
    pub core_url: String,
    /// The add-on's token, printed by `hd addon add`.
    pub core_token: String,
    /// The address of MeshCentral's domain, such as `https://meshcentral.example.com/`;
    /// the control channel is `<url>control.ashx`.
    pub meshcentral_url: String,
    /// A file of PEM certificates trusted besides the public roots, such as MeshCentral's own
    /// root certificate.
    pub ca_file: Option<PathBuf>,
    /// A login token of the add-on's own MeshCentral account.
    pub login_token: LoginToken,
    /// How long each step of a session with MeshCentral may take.
    pub meshcentral_timeout: Duration,
    /// The address of MeshCentral's domain as agents' browsers reach it, ending in `/`, for the
    /// links of the live details: given apart from `meshcentral_url`, which the add-on connects
    /// to.
    pub public_url: String,
    /// Where the add-on answers the core's reads of live details and asset states.
    pub listen: SocketAddr,
    /// The add-on's event secret, printed by `hd addon add`, which the core signs its reads of
    /// live details and asset states with.
    pub event_secret: String,
    /// The system's name as customers' external references name it, such as `MeshCentral`.
    pub system: String,
    /// Time between two rounds.
    pub interval: Duration,
    /// The asset kind of each device, by the rules in their order, else the default.
    pub kinds: Kinds,
    /// The values of `assets.ignored_serials`, ignored as no serial number besides the fixed
    /// placeholders.
    pub ignored_serials: IgnoredSerials,
    /// How many minutes a link of remote access lasts, and a session through it, when the add-on
    /// offers remote access (`remote_access.enabled`); none when it does not.
    pub remote_access_lifetime_minutes: Option<u32>,
}

/// Everything but the secrets.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("core_url", &self.core_url)
            .field("meshcentral_url", &self.meshcentral_url)
            .field("ca_file", &self.ca_file)
            .field("meshcentral_timeout", &self.meshcentral_timeout)
            .field("public_url", &self.public_url)
            .field("listen", &self.listen)
            .field("system", &self.system)
            .field("interval", &self.interval)
            .field("kinds", &self.kinds)
            .field("ignored_serials", &self.ignored_serials)
            .field(
                "remote_access_lifetime_minutes",
                &self.remote_access_lifetime_minutes,
            )
            .finish_non_exhaustive()
    }
}

/// The add-on's secrets. Each can be given in its variable or read from the file its `_FILE`
/// variant names, such as a mounted secret.
pub const SECRETS: [&str; 4] = [
    "HD_MESHCENTRAL_TOKEN",
    "HD_MESHCENTRAL_LOGIN_TOKEN_USER",
    "HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD",
    "HD_MESHCENTRAL_EVENT_SECRET",
];

/// The variable that names the CA file instead of `meshcentral.ca_file`, as the installs set it.
pub const CA_FILE: &str = "HD_MESHCENTRAL_CA_FILE";

/// The configuration file as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    core: CoreSection,
    meshcentral: MeshCentralSection,
    #[serde(default)]
    sync: SyncSection,
    assets: AssetsSection,
    #[serde(default)]
    addon: AddonSection,
    #[serde(default)]
    remote_access: RemoteAccessSection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteAccessSection {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_lifetime_minutes")]
    lifetime_minutes: u64,
}

impl Default for RemoteAccessSection {
    fn default() -> Self {
        RemoteAccessSection {
            enabled: false,
            lifetime_minutes: default_lifetime_minutes(),
        }
    }
}

fn default_lifetime_minutes() -> u64 {
    60
}

/// The lifetimes a link of remote access may have, in minutes: the core takes an end at most 480
/// minutes ahead (`sdk/README.md`, "Remote access: core to add-on").
const LIFETIME_MINUTES: std::ops::RangeInclusive<u32> = 5..=480;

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
    "127.0.0.1:8092".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoreSection {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeshCentralSection {
    url: String,
    public_url: String,
    #[serde(default = "default_system")]
    system: String,
    #[serde(default)]
    ca_file: Option<String>,
    #[serde(default = "default_timeout_seconds")]
    timeout_seconds: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncSection {
    #[serde(default = "default_interval_minutes")]
    interval_minutes: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetsSection {
    default_kind: String,
    #[serde(default)]
    kinds: Vec<KindRule>,
    #[serde(default)]
    ignored_serials: Vec<String>,
}

impl Default for SyncSection {
    fn default() -> Self {
        SyncSection {
            interval_minutes: default_interval_minutes(),
        }
    }
}

fn default_system() -> String {
    "MeshCentral".into()
}

fn default_timeout_seconds() -> u64 {
    30
}

fn default_interval_minutes() -> u64 {
    5
}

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

        let meshcentral = file.meshcentral;
        let system = meshcentral.system.trim().to_owned();
        if system.is_empty() {
            bail!("meshcentral.system is blank: give the system's name, such as MeshCentral");
        }
        let ca_file = match meshcentral.ca_file.as_deref().map(str::trim) {
            Some("") => bail!(
                "meshcentral.ca_file is blank: name a file of PEM certificates, or leave it out"
            ),
            Some(file) => Some(PathBuf::from(file)),
            None => None,
        };
        // As the core's HD_DATABASE_CA_FILE and HD_MAIL_CA_FILE: an install mounts the file
        // where it chooses and names it here, without writing into the configuration file.
        let ca_file = match (ca_file, get(CA_FILE).map(PathBuf::from)) {
            (Some(_), Some(_)) => bail!(
                "meshcentral.ca_file and {CA_FILE} both name a CA file: give it in one of them"
            ),
            (file, variable) => file.or(variable),
        };
        if meshcentral.timeout_seconds == 0 {
            bail!("meshcentral.timeout_seconds is 0: give 1 or more");
        }
        if file.sync.interval_minutes == 0 {
            bail!("sync.interval_minutes is 0: give 1 or more");
        }
        let default_kind = file.assets.default_kind.trim().to_owned();
        if default_kind.is_empty() {
            bail!("assets.default_kind is blank: give an asset kind of the help desk's list");
        }
        if file
            .assets
            .ignored_serials
            .iter()
            .any(|s| s.trim().is_empty())
        {
            bail!(
                "assets.ignored_serials holds a blank value: give the serial numbers to ignore, \
                 such as \"Chassis Serial Number\""
            );
        }
        let meshcentral_url = domain_url(
            "meshcentral.url",
            &meshcentral.url,
            "the login token goes with every connection",
        )?;
        let public_url = domain_url(
            "meshcentral.public_url",
            &meshcentral.public_url,
            "agents sign in to MeshCentral through the links",
        )?;
        // Checked also when off, so that turning it on later does not uncover a mistake.
        let given = file.remote_access.lifetime_minutes;
        let Some(lifetime) = u32::try_from(given)
            .ok()
            .filter(|minutes| LIFETIME_MINUTES.contains(minutes))
        else {
            bail!(
                "remote_access.lifetime_minutes is {given}: give {} to {} minutes, the longest a \
                 link to a device, and a session through it, may last",
                LIFETIME_MINUTES.start(),
                LIFETIME_MINUTES.end()
            );
        };
        let listen = file.addon.listen.trim();
        let listen: SocketAddr = listen.parse().map_err(|_| {
            anyhow::anyhow!("addon.listen is {listen:?}, not an address such as 127.0.0.1:8092")
        })?;
        let core_url = core_url(&file.core.url)?;
        Ok(Config {
            core_url,
            core_token: secret("HD_MESHCENTRAL_TOKEN")?,
            meshcentral_url,
            ca_file,
            login_token: LoginToken {
                user: secret("HD_MESHCENTRAL_LOGIN_TOKEN_USER")?,
                password: secret("HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD")?,
            },
            meshcentral_timeout: Duration::from_secs(meshcentral.timeout_seconds),
            public_url,
            listen,
            event_secret: secret("HD_MESHCENTRAL_EVENT_SECRET")?,
            system,
            interval: Duration::from_secs(file.sync.interval_minutes.saturating_mul(60)),
            kinds: Kinds {
                rules: file.assets.kinds,
                default: default_kind,
            },
            ignored_serials: IgnoredSerials::new(&file.assets.ignored_serials),
            remote_access_lifetime_minutes: file.remote_access.enabled.then_some(lifetime),
        })
    }

    /// Reads `.env` (in this directory or a parent), then the configuration file that
    /// `HD_MESHCENTRAL_CONFIG` names and the environment.
    pub fn from_env() -> anyhow::Result<Config> {
        let _ = dotenvy::dotenv();
        let path = PathBuf::from(
            std::env::var("HD_MESHCENTRAL_CONFIG")
                .ok()
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| "meshcentral.toml".into()),
        );
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "reading the configuration file {} (HD_MESHCENTRAL_CONFIG names it)",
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

/// The core's base URL, http(s), without a trailing `/`.
fn core_url(raw: &str) -> anyhow::Result<String> {
    let raw = raw.trim();
    let parsed = url::Url::parse(raw).with_context(|| format!("core.url is {raw:?}, not a URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("core.url is {raw:?}: it must use http or https");
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

/// MeshCentral's domain address in the setting `setting`, https only, for the reason `https`
/// gives, and ending in `/`, so that `control.ashx`, or a link's query, follows it.
fn domain_url(setting: &str, raw: &str, https: &str) -> anyhow::Result<String> {
    let raw = raw.trim();
    let parsed =
        url::Url::parse(raw).with_context(|| format!("{setting} is {raw:?}, not a URL"))?;
    if parsed.scheme() != "https" {
        bail!("{setting} is {raw:?}: it must use https, since {https}");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        bail!("{setting} is {raw:?}: give the domain's address without a query");
    }
    let mut url = parsed.to_string();
    if !url.ends_with('/') {
        url.push('/');
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::{KindRule, Os};
    use crate::serials::IgnoredSerials;
    use std::collections::HashMap;

    const FULL: &str = r#"
[core]
url = "https://helpdesk.example.com/"

[meshcentral]
url = "https://meshcentral.example.com/remote"
public_url = "https://remote.example.com/desk"
system = "Remote desktops"
ca_file = "/etc/hd/meshcentral-root.pem"
timeout_seconds = 10

[sync]
interval_minutes = 2

[addon]
listen = "0.0.0.0:8092"

[assets]
default_kind = "Workstation"
ignored_serials = ["Chassis Serial Number", " INVALID "]

[[assets.kinds]]
os = "windows"
os_description = "server"
kind = "Server"

[[assets.kinds]]
group = "Brightfield printers"
kind = "Printer"
"#;

    const SMALLEST: &str = r#"
[core]
url = "http://127.0.0.1:8080"

[assets]
default_kind = "Workstation"

[meshcentral]
url = "https://127.0.0.1:55443"
public_url = "https://127.0.0.1:55443"
"#;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| vars.get(name).cloned()
    }

    const SECRET_VALUES: [(&str, &str); 4] = [
        ("HD_MESHCENTRAL_TOKEN", "core-token"),
        ("HD_MESHCENTRAL_LOGIN_TOKEN_USER", "~t:token-user"),
        ("HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD", "token-password"),
        ("HD_MESHCENTRAL_EVENT_SECRET", "event-secret"),
    ];

    fn parse(text: &str) -> anyhow::Result<Config> {
        Config::parse(Path::new("meshcentral.toml"), text, vars(&SECRET_VALUES))
    }

    fn error(text: &str) -> String {
        format!("{:#}", parse(text).unwrap_err())
    }

    #[test]
    fn the_file_gives_the_settings_and_the_variables_the_secrets() {
        let config = parse(FULL).unwrap();
        assert_eq!(config.core_url, "https://helpdesk.example.com");
        assert_eq!(config.core_token, "core-token");
        assert_eq!(
            config.meshcentral_url,
            "https://meshcentral.example.com/remote/"
        );
        assert_eq!(
            config.ca_file.as_deref(),
            Some(Path::new("/etc/hd/meshcentral-root.pem"))
        );
        assert_eq!(config.login_token.user, "~t:token-user");
        assert_eq!(config.login_token.password, "token-password");
        assert_eq!(config.event_secret, "event-secret");
        assert_eq!(config.meshcentral_timeout, Duration::from_secs(10));
        assert_eq!(config.public_url, "https://remote.example.com/desk/");
        assert_eq!(config.listen.to_string(), "0.0.0.0:8092");
        assert_eq!(config.system, "Remote desktops");
        assert_eq!(config.interval, Duration::from_secs(120));
        assert_eq!(
            config.kinds,
            Kinds {
                rules: vec![
                    KindRule::new(Some(Os::Windows), Some("server"), None, "Server").unwrap(),
                    KindRule::new(None, None, Some("Brightfield printers"), "Printer").unwrap(),
                ],
                default: "Workstation".into(),
            }
        );
        assert_eq!(
            config.ignored_serials,
            IgnoredSerials::new(&["Chassis Serial Number", "INVALID"])
        );
    }

    #[test]
    fn an_ignored_serial_cannot_be_blank() {
        let blank = SMALLEST.replace(
            "default_kind = \"Workstation\"",
            "default_kind = \"Workstation\"\nignored_serials = [\"N/A\", \" \"]",
        );
        assert_eq!(
            error(&blank),
            "assets.ignored_serials holds a blank value: give the serial numbers to ignore, \
             such as \"Chassis Serial Number\""
        );
    }

    #[test]
    fn a_default_kind_is_required() {
        let without = SMALLEST.replace("[assets]\ndefault_kind = \"Workstation\"\n", "");
        let refused = error(&without);
        assert!(
            refused.contains("meshcentral.toml") && refused.contains("assets"),
            "{refused}"
        );
        let blank = SMALLEST.replace("\"Workstation\"", "\" \"");
        assert_eq!(
            error(&blank),
            "assets.default_kind is blank: give an asset kind of the help desk's list"
        );
        let unruly = format!("{SMALLEST}\n[[assets.kinds]]\nkind = \"Server\"\n");
        let refused = error(&unruly);
        assert!(
            refused.contains("meshcentral.toml") && refused.contains("has no condition"),
            "{refused}"
        );
    }

    #[test]
    fn the_example_in_the_readme_s_folder_is_a_valid_configuration() {
        let example = include_str!("../meshcentral.example.toml");
        let config = parse(example).unwrap();
        assert_eq!(config.system, "MeshCentral");
        assert_eq!(config.kinds.rules.len(), 3);
        assert_eq!(config.kinds.default, "Desktop");
        assert!(config.ignored_serials.ignores("chassis serial number"));
        assert_eq!(config.remote_access_lifetime_minutes, None);
        // Turned on, its links last the 60 minutes it shows.
        let turned_on = example.replace("enabled = false", "enabled = true");
        assert_eq!(
            parse(&turned_on).unwrap().remote_access_lifetime_minutes,
            Some(60)
        );
    }

    #[test]
    fn the_compose_install_s_example_is_valid_with_its_remote_access_uncommented_or_not() {
        let example = include_str!("../../../deploy/compose/meshcentral.example.toml");
        assert_eq!(parse(example).unwrap().remote_access_lifetime_minutes, None);
        let uncommented = example
            .replace("# [remote_access]", "[remote_access]")
            .replace("# enabled = true", "enabled = true")
            .replace("# lifetime_minutes = 60", "lifetime_minutes = 60");
        assert_eq!(
            parse(&uncommented).unwrap().remote_access_lifetime_minutes,
            Some(60)
        );
    }

    #[test]
    fn what_is_left_out_has_a_default() {
        let config = parse(SMALLEST).unwrap();
        assert_eq!(config.meshcentral_url, "https://127.0.0.1:55443/");
        assert_eq!(config.system, "MeshCentral");
        assert_eq!(config.ca_file, None);
        assert_eq!(config.meshcentral_timeout, Duration::from_secs(30));
        assert_eq!(config.public_url, "https://127.0.0.1:55443/");
        assert_eq!(config.listen.to_string(), "127.0.0.1:8092");
        assert_eq!(config.interval, Duration::from_secs(300));
        assert_eq!(config.kinds.rules, []);
        assert_eq!(config.kinds.default, "Workstation");
        assert_eq!(config.ignored_serials, IgnoredSerials::default());
    }

    #[test]
    fn the_settings_as_logged_leave_the_secrets_out() {
        let shown = format!("{:?}", parse(FULL).unwrap());
        assert!(shown.contains("https://meshcentral.example.com"), "{shown}");
        for (_, secret) in SECRET_VALUES {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn there_is_no_setting_for_the_server_login_key_nor_for_skipping_tls_verification() {
        for setting in [
            "login_key = \"0123456789abcdef\"",
            "login_key_file = \"/run/secrets/key\"",
            "insecure = true",
            "verify_tls = false",
        ] {
            let refused = error(&format!("{SMALLEST}{setting}\n"));
            let name = setting.split(' ').next().unwrap();
            assert!(
                refused.contains("meshcentral.toml") && refused.contains(name),
                "{refused}"
            );
        }
    }

    #[test]
    fn meshcentral_is_read_over_tls_only() {
        let plain = SMALLEST.replace("https://127.0.0.1:55443", "http://127.0.0.1:55443");
        assert_eq!(
            error(&plain),
            "meshcentral.url is \"http://127.0.0.1:55443\": it must use https, since the login \
             token goes with every connection"
        );
        let not_a_url = SMALLEST.replace("https://127.0.0.1:55443", "meshcentral");
        assert!(
            error(&not_a_url).starts_with("meshcentral.url is \"meshcentral\", not a URL"),
            "{}",
            error(&not_a_url)
        );
    }

    #[test]
    fn the_links_address_is_given_apart_from_the_one_the_add_on_connects_to() {
        let without = SMALLEST.replace("public_url = \"https://127.0.0.1:55443\"\n", "");
        let refused = error(&without);
        assert!(
            refused.contains("meshcentral.toml") && refused.contains("public_url"),
            "{refused}"
        );
        for (public, why) in [
            ("http://remote.example.com/", "it must use https"),
            ("https://remote.example.com/?key=x", "without a query"),
            ("https://remote.example.com/#top", "without a query"),
            ("remote.example.com", "not a URL"),
        ] {
            let text = SMALLEST.replace(
                "public_url = \"https://127.0.0.1:55443\"",
                &format!("public_url = \"{public}\""),
            );
            let refused = error(&text);
            assert!(
                refused.starts_with(&format!("meshcentral.public_url is \"{public}\""))
                    && refused.contains(why),
                "{refused}"
            );
        }
    }

    #[test]
    fn remote_access_is_off_unless_turned_on_and_its_links_last_60_minutes_by_default() {
        assert_eq!(
            parse(SMALLEST).unwrap().remote_access_lifetime_minutes,
            None
        );
        let off = format!("{SMALLEST}\n[remote_access]\nenabled = false\nlifetime_minutes = 30\n");
        assert_eq!(parse(&off).unwrap().remote_access_lifetime_minutes, None);
        let on = format!("{SMALLEST}\n[remote_access]\nenabled = true\n");
        assert_eq!(parse(&on).unwrap().remote_access_lifetime_minutes, Some(60));
        for minutes in [5, 120, 480] {
            let set = format!(
                "{SMALLEST}\n[remote_access]\nenabled = true\nlifetime_minutes = {minutes}\n"
            );
            assert_eq!(
                parse(&set).unwrap().remote_access_lifetime_minutes,
                Some(minutes)
            );
        }
    }

    #[test]
    fn a_link_lifetime_outside_5_to_480_minutes_is_refused_on_or_off() {
        for (enabled, minutes) in [(true, 4), (true, 481), (false, 0), (true, 100_000)] {
            let text = format!(
                "{SMALLEST}\n[remote_access]\nenabled = {enabled}\nlifetime_minutes = {minutes}\n"
            );
            assert_eq!(
                error(&text),
                format!(
                    "remote_access.lifetime_minutes is {minutes}: give 5 to 480 minutes, the \
                     longest a link to a device, and a session through it, may last"
                )
            );
        }
        let unknown = format!("{SMALLEST}\n[remote_access]\nenabled = true\nview_only = true\n");
        let refused = error(&unknown);
        assert!(
            refused.contains("meshcentral.toml") && refused.contains("view_only"),
            "{refused}"
        );
    }

    #[test]
    fn the_add_on_listens_on_an_address() {
        let elsewhere = format!("{SMALLEST}\n[addon]\nlisten = \"localhost\"\n");
        assert_eq!(
            error(&elsewhere),
            "addon.listen is \"localhost\", not an address such as 127.0.0.1:8092"
        );
    }

    #[test]
    fn a_file_that_does_not_fit_is_refused_with_a_sentence_naming_it() {
        assert!(error("[core]\n").contains("meshcentral.toml"));
        let blank_system = format!("{SMALLEST}system = \" \"\n");
        assert_eq!(
            error(&blank_system),
            "meshcentral.system is blank: give the system's name, such as MeshCentral"
        );
        let blank_ca = format!("{SMALLEST}ca_file = \" \"\n");
        assert_eq!(
            error(&blank_ca),
            "meshcentral.ca_file is blank: name a file of PEM certificates, or leave it out"
        );
        let never = format!("{SMALLEST}timeout_seconds = 0\n");
        assert_eq!(
            error(&never),
            "meshcentral.timeout_seconds is 0: give 1 or more"
        );
        let never = format!("{SMALLEST}\n[sync]\ninterval_minutes = 0\n");
        assert_eq!(error(&never), "sync.interval_minutes is 0: give 1 or more");
    }

    #[test]
    fn the_ca_file_can_be_named_by_a_variable_but_not_by_both_it_and_the_file() {
        let mut pairs = SECRET_VALUES.to_vec();
        pairs.push(("HD_MESHCENTRAL_CA_FILE", "/etc/hd/meshcentral-ca/ca.crt"));
        let named = Config::parse(Path::new("m.toml"), SMALLEST, vars(&pairs)).unwrap();
        assert_eq!(
            named.ca_file.as_deref(),
            Some(Path::new("/etc/hd/meshcentral-ca/ca.crt"))
        );

        let both = format!("{SMALLEST}ca_file = \"/etc/ssl/meshcentral.pem\"\n");
        let refused = Config::parse(Path::new("m.toml"), &both, vars(&pairs)).unwrap_err();
        assert_eq!(
            format!("{refused:#}"),
            "meshcentral.ca_file and HD_MESHCENTRAL_CA_FILE both name a CA file: give it in one \
             of them"
        );

        pairs.pop();
        pairs.push(("HD_MESHCENTRAL_CA_FILE", " "));
        let blank = Config::parse(Path::new("m.toml"), SMALLEST, vars(&pairs)).unwrap();
        assert_eq!(blank.ca_file, None);
    }

    #[test]
    fn each_secret_can_be_read_from_its_file_and_giving_both_is_refused() {
        let dir = std::env::temp_dir().join(format!("hd-meshcentral-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secret");
        std::fs::write(&file, "  from-the-file\n").unwrap();
        let path = file.to_str().unwrap();
        for secret in SECRETS {
            let file_variable = format!("{secret}_FILE");
            let mut pairs: Vec<(&str, &str)> = SECRET_VALUES
                .iter()
                .copied()
                .filter(|(n, _)| *n != secret)
                .collect();
            pairs.push((&file_variable, path));
            let config = Config::parse(Path::new("m.toml"), SMALLEST, vars(&pairs)).unwrap();
            let read = match secret {
                "HD_MESHCENTRAL_TOKEN" => config.core_token,
                "HD_MESHCENTRAL_LOGIN_TOKEN_USER" => config.login_token.user,
                "HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD" => config.login_token.password,
                _ => config.event_secret,
            };
            assert_eq!(read, "from-the-file");

            pairs.push((secret, "too"));
            let both = Config::parse(Path::new("m.toml"), SMALLEST, vars(&pairs)).unwrap_err();
            assert_eq!(
                format!("{both:#}"),
                format!("set {secret} or {secret}_FILE, not both")
            );

            let missing: Vec<(&str, &str)> = SECRET_VALUES
                .iter()
                .copied()
                .filter(|(n, _)| *n != secret)
                .collect();
            let none = Config::parse(Path::new("m.toml"), SMALLEST, vars(&missing)).unwrap_err();
            assert_eq!(
                format!("{none:#}"),
                format!("set {secret} or {secret}_FILE")
            );
        }
        std::fs::write(&file, "\n").unwrap();
        let empty = Config::parse(
            Path::new("m.toml"),
            SMALLEST,
            vars(&[
                ("HD_MESHCENTRAL_TOKEN", "t"),
                ("HD_MESHCENTRAL_LOGIN_TOKEN_USER", "u"),
                ("HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD_FILE", path),
                ("HD_MESHCENTRAL_EVENT_SECRET", "e"),
            ]),
        )
        .unwrap_err();
        assert!(format!("{empty:#}").contains("is empty"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
