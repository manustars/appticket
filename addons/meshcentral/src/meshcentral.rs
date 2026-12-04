//! MeshCentral's control channel (`docs/research/meshcentral.md`, sections 1 and 3): a WebSocket
//! to `<domain URL>control.ashx`, opened with the `x-meshauth` header and a login token of the
//! add-on's own account, over TLS that trusts the public roots and, when given, the certificates
//! of a CA file, such as MeshCentral's own root. Never the server login key: it signs in as any
//! account.
//!
//! After the login MeshCentral sends `serverinfo` and `userinfo`; each command then gets one reply
//! with the same `action`, and the add-on sends the next only once it has it, skipping whatever
//! else arrives (events, `traceinfo`).
//!
//! A domain the add-on does not work on, with `maxDeviceView` or `loginKey`, is told apart as the
//! session opens, which then fails with [`Error::Unsupported`]: every round opens its own session,
//! and so does the persistent session that keeps the devices' live state, so none runs on such a
//! domain, whatever it reads. After a refusal, or on such a domain, no session of any copy of a
//! [`MeshCentral`] signs in again for 15 minutes ([`LoginGate`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use hd_addon_sdk::remote_access::{Refusal, RemoteLink, View};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::{self, ClientConfig, RootCertStore};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::config::Config;
use crate::gate::LoginGate;

/// A login token of the add-on's MeshCentral account: the generated user (`~t:…`) and its
/// password, made in MeshCentral under *My Account → Login Tokens*.
#[derive(Clone)]
pub struct LoginToken {
    pub user: String,
    pub password: String,
}

/// Neither the user nor the password: both are secrets, and are never logged.
impl std::fmt::Debug for LoginToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginToken").finish_non_exhaustive()
    }
}

/// A MeshCentral to open sessions with.
#[derive(Clone)]
pub struct MeshCentral {
    /// `wss://…/control.ashx`.
    control: url::Url,
    host: String,
    port: u16,
    tls: TlsConnector,
    login: LoginToken,
    timeout: Duration,
    /// Shared by its copies.
    gate: LoginGate,
}

impl std::fmt::Debug for MeshCentral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeshCentral")
            .field("control", &self.control.as_str())
            .field("login", &self.login)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// Why a session could not be opened or used.
#[derive(Debug)]
pub enum Error {
    /// MeshCentral refused the login (`docs/research/meshcentral.md`, section 1): `noauth` for a
    /// wrong, revoked or expired token or a locked account, `banned` while it blocks the add-on's
    /// address after too many failed logins (`locked` when it blocks by user name instead),
    /// `notools` for an account with the server right No Tools, `expired` for an expired web
    /// session.
    Refused { cause: String, msg: String },
    /// The domain requires a second factor (`passwordRequirements.force2factor`) and the account
    /// has none: MeshCentral lets it in, then answers every command with `result: "Two-factor
    /// authentication required"` (section 2).
    SecondFactorRequired,
    /// The domain is one the add-on does not work on; the session is closed.
    Unsupported(Unsupported),
    /// MeshCentral closed a session it had let in, saying why.
    Closed { cause: String, msg: String },
    /// MeshCentral could not be reached, the TLS or WebSocket handshake failed, or it did not
    /// answer in time.
    Connection(anyhow::Error),
    /// It answered something the add-on cannot read.
    Answer(String),
    /// No session signs in until `until`, since MeshCentral answered `refusal`, a refused login,
    /// a missing second factor or a domain the add-on does not work on, less than 15 minutes
    /// before ([`LoginGate`]).
    HeldBack {
        until: tokio::time::Instant,
        refusal: Box<Error>,
    },
}

/// A domain setting the add-on does not work with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// `maxDeviceView`: a session sees one page of devices and gets no events of the others
    /// (section 3). `serverinfo` carries it, as `maxdeviceview`, only when the domain sets it.
    Paging { max: u64 },
    /// `loginKey`: every page, and so every link agents follow to MeshCentral, needs `?key=`,
    /// a secret shared by everyone (section 1). MeshCentral tells it only by refusing a session
    /// without the key with `cause: "noauth", msg: "nokey"`, before any login.
    UrlKey,
}

/// What `Two-factor authentication required` answers come with, in a command's `result`.
const SECOND_FACTOR_REQUIRED: &str = "Two-factor authentication required";

/// What to do while MeshCentral blocks failed logins.
const BLOCK_LIFTS: &str = "Check the login token; MeshCentral lifts the block by itself, as \
                           settings.maxInvalidLogin says";

/// The sentence that tells how to set a new login token.
const NEW_LOGIN_TOKEN: &str = "Make a new login token of the add-on's account and give its user \
                               and password in HD_MESHCENTRAL_LOGIN_TOKEN_USER and \
                               HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD";

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused { cause, msg } => {
                write!(f, "MeshCentral refused the login token ")?;
                why(f, cause, msg)?;
                match (cause.as_str(), msg.as_str()) {
                    ("noauth", "tokenrequired") => write!(
                        f,
                        ": it asks for a second factor, which a login token does not need. Give \
                         in HD_MESHCENTRAL_LOGIN_TOKEN_USER the user of a login token, which \
                         starts with ~t:"
                    ),
                    ("noauth", _) => write!(
                        f,
                        ": it is wrong, revoked or expired, or its account is locked. \
                         {NEW_LOGIN_TOKEN}"
                    ),
                    ("banned", _) => write!(
                        f,
                        ": it blocks the add-on's address after too many failed logins from it \
                         (settings.maxInvalidLogin: by default 10 in 10 minutes, blocking the \
                         address range, or with blocking set to ip the address alone). \
                         {BLOCK_LIFTS}"
                    ),
                    ("locked", _) => write!(
                        f,
                        ": it blocks the login token's user after too many failed logins with it \
                         (settings.maxInvalidLogin with blocking set to username). {BLOCK_LIFTS}"
                    ),
                    ("notools", _) => write!(
                        f,
                        ": the add-on's account has the server right No Tools (0x80), which keeps \
                         tools off MeshCentral's control channel. Take it off the account"
                    ),
                    // `req.session.expire`, set only by the web sign-in (webserver.js, the
                    // start of PerformWSSessionAuth): an expired login token is `noauth`.
                    ("expired", _) => write!(
                        f,
                        ": MeshCentral says the web session the connection came with has expired. \
                         The add-on uses no web session, since it sends its login token with \
                         each connection, so the token is not the cause: check that nothing \
                         between the add-on and MeshCentral, such as a proxy, adds a MeshCentral \
                         session cookie to its connections"
                    ),
                    _ => Ok(()),
                }
            }
            Error::SecondFactorRequired => write!(
                f,
                "MeshCentral lets the add-on's account in but answers nothing until it has a \
                 second factor ({SECOND_FACTOR_REQUIRED}), since the domain sets \
                 passwordRequirements.force2factor. Sign in to MeshCentral once as the account \
                 and set up a second factor, such as an authenticator app; its login token then \
                 works without it"
            ),
            Error::Unsupported(setting) => {
                write!(
                    f,
                    "the add-on does not work on this MeshCentral domain: it sets "
                )?;
                let name = match setting {
                    Unsupported::Paging { max } => {
                        write!(
                            f,
                            "maxDeviceView ({max}), whose paging hides devices and their events \
                             from the add-on"
                        )?;
                        "maxDeviceView"
                    }
                    Unsupported::UrlKey => {
                        write!(
                            f,
                            "loginKey, a key shared by everyone that would be in every link to \
                             MeshCentral agents see"
                        )?;
                        "loginKey"
                    }
                };
                write!(
                    f,
                    ". Take {name} off the domain in MeshCentral's config.json, or give the \
                     add-on a domain without it"
                )
            }
            Error::Closed { cause, msg } => {
                write!(f, "MeshCentral closed the session ")?;
                why(f, cause, msg)
            }
            Error::Connection(e) => write!(f, "{e:#}"),
            Error::Answer(what) => write!(
                f,
                "MeshCentral answered what the add-on cannot read: {what}"
            ),
            Error::HeldBack { until, refusal } => {
                let minutes = until
                    .saturating_duration_since(tokio::time::Instant::now())
                    .as_secs()
                    .div_ceil(60);
                write!(
                    f,
                    "{refusal} (the add-on signs in again in {minutes} minutes, no sooner)"
                )
            }
        }
    }
}

/// `(cause: msg)`, or `(cause)` when the message adds nothing.
fn why(f: &mut std::fmt::Formatter<'_>, cause: &str, msg: &str) -> std::fmt::Result {
    write!(f, "({cause}")?;
    if !msg.is_empty() && msg != cause {
        write!(f, ": {msg}")?;
    }
    write!(f, ")")
}

impl std::error::Error for Error {}

/// The account a session is signed in as, as `userinfo` describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    /// Such as `user//hd-addon`.
    pub id: String,
    pub name: String,
    /// Its MeshCentral server rights (`siteadmin`), `0` when it has none.
    pub server_rights: u64,
    /// Its own links to device groups (`mesh/…`) and devices (`node/…`), with its rights on
    /// each: not those it has through a user group.
    pub links: BTreeMap<String, u64>,
}

impl Account {
    fn from_userinfo(user: &Value) -> Account {
        let links = user["links"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| id.starts_with("mesh/") || id.starts_with("node/"))
            .map(|(id, link)| (id.clone(), link["rights"].as_u64().unwrap_or_default()))
            .collect();
        Account {
            id: user["_id"].as_str().unwrap_or_default().to_owned(),
            name: user["name"].as_str().unwrap_or_default().to_owned(),
            server_rights: user["siteadmin"].as_u64().unwrap_or_default(),
            links,
        }
    }
}

/// A device group the account sees.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Group {
    /// Such as `mesh//<base64>`.
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
}

/// A device of a group, by id and by the name MeshCentral shows (`name`, which can be edited, not
/// `rname`, the device's own computer name), with what decides its asset kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Device {
    /// Such as `node//<base64>`, the base64 with `@` for `+` and `$` for `/`.
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    /// What its agent says of its OS, such as `Debian GNU/Linux 12 (bookworm)`; none for a
    /// device without an agent, such as a local device.
    #[serde(default)]
    pub osdesc: Option<String>,
    /// Its agent, which a device of Intel AMT only or an IP-KVM port does not have; a local
    /// device has one with the type of the OS it was added with.
    #[serde(default)]
    pub agent: Option<Agent>,
    /// The type of its group when it was added, one of [`group_type`].
    #[serde(default)]
    pub mtype: Option<u64>,
    /// When its agent first connected, in milliseconds since the epoch by MeshCentral's clock;
    /// a device without an agent has none. Anything but a number reads as none, so that it never
    /// fails the read of its group.
    #[serde(default, deserialize_with = "millis")]
    pub firstconnect: Option<u64>,
}

/// The types of device group, MeshCentral's `mtype` (`docs/research/meshcentral.md`, section 3),
/// which a device keeps as its own.
pub mod group_type {
    /// Devices of Intel AMT only, without an agent.
    pub const AMT_ONLY: u64 = 1;
    /// Devices with a MeshAgent.
    pub const AGENTS: u64 = 2;
    /// Local devices, without an agent.
    pub const LOCAL: u64 = 3;
    /// IP-KVM ports.
    pub const IP_KVM: u64 = 4;
}

/// A time in milliseconds, if it is a number of them at all.
fn millis<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_u64()
        .or_else(|| value.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)))
}

/// A device's MeshAgent, as `nodes` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Agent {
    /// Its type (`agent.id`), the architecture number of `agenttypes.js`, such as `4` for
    /// Windows x86-64 or `6` for Linux x86-64.
    #[serde(default)]
    pub id: Option<u64>,
}

impl Device {
    /// The type of its agent, when it has one.
    pub fn agent_type(&self) -> Option<u64> {
        self.agent.as_ref().and_then(|a| a.id)
    }
}

/// An open session on the control channel.
pub struct Session {
    socket: WebSocketStream<TlsStream<TcpStream>>,
    timeout: Duration,
    /// MeshCentral let it in: a `close` from then on ends the session rather than refusing the
    /// login.
    signed_in: bool,
    /// The account it is signed in as.
    pub account: Account,
    /// Closed by a refusal MeshCentral answers once the session is open.
    gate: LoginGate,
    /// Commands sent, which number the ids of those sent without one.
    sent: u64,
}

impl MeshCentral {
    /// The MeshCentral the configuration names, with its CA file, login token and timeout.
    pub fn from_config(config: &Config) -> anyhow::Result<MeshCentral> {
        MeshCentral::new(
            &config.meshcentral_url,
            config.ca_file.as_deref(),
            config.login_token.clone(),
            config.meshcentral_timeout,
        )
    }

    /// A MeshCentral at `url`, its domain's address such as `https://meshcentral.example.com/`
    /// (or `…/<domain>/` for a domain without a name of its own), as the configuration checks it
    /// (`meshcentral.url`): the session always goes over TLS, whatever the scheme says. It trusts
    /// the public roots and the certificates in `ca_file`, signs in with `login`, and waits at
    /// most `timeout` for each step.
    pub fn new(
        url: &str,
        ca_file: Option<&Path>,
        login: LoginToken,
        timeout: Duration,
    ) -> anyhow::Result<MeshCentral> {
        let mut control = url::Url::parse(url).with_context(|| format!("{url:?} is not a URL"))?;
        if !control.path().ends_with('/') {
            let path = format!("{}/", control.path());
            control.set_path(&path);
        }
        let mut control = control.join("control.ashx")?;
        control
            .set_scheme("wss")
            .map_err(|()| anyhow::anyhow!("{url:?} cannot be made a wss:// address"))?;
        let host = control
            .host_str()
            .with_context(|| format!("{url:?} has no host"))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let port = control.port_or_known_default().unwrap_or(443);
        Ok(MeshCentral {
            control,
            host,
            port,
            tls: tls_connector(ca_file)?,
            login,
            timeout,
            gate: LoginGate::default(),
        })
    }

    /// Opens a session, signed in with the login token; for 15 minutes after a refusal, or on a
    /// domain the add-on does not work on, answers that again without signing in.
    pub async fn connect(&self) -> Result<Session, Error> {
        if let Some(refusal) = self.gate.closed() {
            return Err(refusal);
        }
        let opened = tokio::time::timeout(self.timeout, self.open())
            .await
            .unwrap_or_else(|_| {
                Err(Error::Connection(anyhow::anyhow!(
                    "MeshCentral at {} did not let the add-on in within {} seconds",
                    self.control,
                    self.timeout.as_secs()
                )))
            });
        self.gate.attempted(&opened);
        opened
    }

    /// Until a session may sign in: at once, or once the 15 minutes after a refusal end or
    /// another session is let in ([`Error::HeldBack`]).
    pub async fn login_allowed(&self) {
        self.gate.open().await;
    }

    async fn open(&self) -> Result<Session, Error> {
        let control = &self.control;
        let tcp = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .with_context(|| format!("connecting to MeshCentral at {control}"))
            .map_err(Error::Connection)?;
        let name = ServerName::try_from(self.host.clone())
            .with_context(|| format!("{} is not a valid TLS server name", self.host))
            .map_err(Error::Connection)?;
        let tls = self
            .tls
            .connect(name, tcp)
            .await
            .with_context(|| format!("the TLS handshake with MeshCentral at {control}"))
            .map_err(Error::Connection)?;
        let mut request = control
            .as_str()
            .into_client_request()
            .map_err(|e| Error::Connection(e.into()))?;
        let auth = format!(
            "{},{}",
            STANDARD.encode(&self.login.user),
            STANDARD.encode(&self.login.password)
        );
        request.headers_mut().insert(
            "x-meshauth",
            HeaderValue::from_str(&auth).map_err(|e| Error::Connection(e.into()))?,
        );
        let (socket, _) = tokio_tungstenite::client_async(request, tls)
            .await
            .map_err(|e| {
                Error::Connection(anyhow::Error::new(e).context(format!(
                    "the WebSocket handshake with MeshCentral at {control}"
                )))
            })?;
        let mut session = Session {
            socket,
            timeout: self.timeout,
            signed_in: false,
            account: Account::default(),
            gate: self.gate.clone(),
            sent: 0,
        };
        // `serverinfo` comes first, then `userinfo`, once signed in. `serverinfo` carries
        // `maxdeviceview` only when the domain pages the devices a session sees.
        let server = session.reply("serverinfo").await?;
        if let Some(max) = server["serverinfo"].get("maxdeviceview")
            && !max.is_null()
        {
            session.close().await;
            return Err(Error::Unsupported(Unsupported::Paging {
                max: max.as_u64().unwrap_or_default(),
            }));
        }
        let info = session.reply("userinfo").await?;
        session.account = Account::from_userinfo(&info["userinfo"]);
        session.signed_in = true;
        Ok(session)
    }
}

impl Session {
    /// Sends `command`, an object with an `action`, and answers MeshCentral's reply, skipping
    /// whatever else comes before it, as [`Session::request_taking`] says.
    pub async fn request(&mut self, command: Value) -> Result<Value, Error> {
        let action = action_of(&command)?.to_owned();
        let timeout = self.timeout;
        self.request_taking(command, |_| {})
            .await?
            .ok_or_else(|| late(&action, timeout))
    }

    /// Sends `command`, an object with an `action`, and answers MeshCentral's reply, giving each
    /// other message that comes before it to `other`, such as an event; none when the reply does
    /// not come within the session's timeout. The command gets an id of its own when it has no
    /// `responseid`, sent as `responseid` and as `tag`, since MeshCentral echoes one, the other,
    /// both or neither, depending on the command, and answers some refusals, such as a missing
    /// second factor, only to commands that have one ([`answers`]). A missing second factor
    /// closes the gate for every session.
    pub async fn request_taking(
        &mut self,
        command: Value,
        other: impl FnMut(&Value),
    ) -> Result<Option<Value>, Error> {
        self.exchange(command, None, other).await
    }

    /// As [`Session::request_taking`], also taking as the reply a message with the action
    /// `refused_as` and the command's id, as MeshCentral answers some refusals of a command under
    /// another action than the command's.
    async fn exchange(
        &mut self,
        mut command: Value,
        refused_as: Option<&str>,
        mut other: impl FnMut(&Value),
    ) -> Result<Option<Value>, Error> {
        let action = action_of(&command)?.to_owned();
        let id = match command["responseid"].as_str() {
            Some(id) => id.to_owned(),
            None => {
                self.sent += 1;
                format!("hd-{}", self.sent)
            }
        };
        if let Some(object) = command.as_object_mut() {
            object.insert("responseid".into(), json!(id));
            object.entry("tag").or_insert_with(|| json!(id));
        }
        self.send(&command).await?;
        let deadline = tokio::time::Instant::now() + self.timeout;
        loop {
            let Ok(message) = tokio::time::timeout_at(deadline, self.next()).await else {
                return Ok(None);
            };
            let message = message?;
            let refused = refused_as.is_some_and(|refused_as| {
                message["action"].as_str() == Some(refused_as)
                    && message["responseid"].as_str() == Some(&id)
            });
            if !refused && !answers(&action, &id, &message) {
                other(&message);
                continue;
            }
            if message["result"].as_str() == Some(SECOND_FACTOR_REQUIRED) {
                let refused = Error::SecondFactorRequired;
                self.gate.refused(&refused);
                return Err(refused);
            }
            return Ok(Some(message));
        }
    }

    /// How long each step of the session may take.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Sends `command`, an object with an `action`, without waiting for a reply: what comes back
    /// is read with [`Session::next`].
    pub async fn send(&mut self, command: &Value) -> Result<(), Error> {
        let action = action_of(command)?;
        let sent = tokio::time::timeout(
            self.timeout,
            self.socket.send(Message::text(command.to_string())),
        )
        .await;
        match sent {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(lost(e)),
            Err(_) => Err(late(action, self.timeout)),
        }
    }

    /// The next message whose `action` is `action`, ignoring case, skipping the others, as
    /// `serverinfo` and `userinfo` come when a session opens; a `close` is the refusal of the
    /// login it says.
    async fn reply(&mut self, action: &str) -> Result<Value, Error> {
        loop {
            let value = self.next().await?;
            if answers(action, "", &value) {
                return Ok(value);
            }
        }
    }

    /// The next message MeshCentral sends with an `action`, whatever it is, such as a reply or
    /// an event (`{"action": "event", "event": {…}}`), however long it takes; a `close` is the
    /// refusal of the login it says, or once signed in the reason the session ends. Waiting for
    /// it can be given up at any time without losing a message.
    pub async fn next(&mut self) -> Result<Value, Error> {
        loop {
            let message = match self.socket.next().await {
                Some(Ok(message)) => message,
                Some(Err(e)) => return Err(lost(e)),
                None => {
                    return Err(Error::Connection(anyhow::anyhow!(
                        "MeshCentral closed the session"
                    )));
                }
            };
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => {
                    return Err(Error::Connection(anyhow::anyhow!(
                        "MeshCentral closed the session"
                    )));
                }
                _ => continue,
            };
            let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            let Some(got) = value["action"].as_str() else {
                continue;
            };
            if got == "close" {
                let cause = value["cause"].as_str().unwrap_or_default().to_owned();
                let msg = value["msg"].as_str().unwrap_or_default().to_owned();
                return Err(if self.signed_in {
                    Error::Closed { cause, msg }
                } else if cause == "noauth" && msg == "nokey" {
                    Error::Unsupported(Unsupported::UrlKey)
                } else {
                    Error::Refused { cause, msg }
                });
            }
            return Ok(value);
        }
    }

    /// The device groups the account sees: those it has a link to, whatever its rights on them.
    pub async fn groups(&mut self) -> Result<Vec<Group>, Error> {
        let reply = self.request(json!({"action": "meshes"})).await?;
        let meshes = reply
            .get("meshes")
            .cloned()
            .ok_or_else(|| Error::Answer(format!("meshes without a list: {reply}")))?;
        serde_json::from_value(meshes).map_err(|e| Error::Answer(format!("the device groups: {e}")))
    }

    /// The devices of the group with this id.
    pub async fn devices(&mut self, group: &str) -> Result<Vec<Device>, Error> {
        let reply = self
            .request(json!({"action": "nodes", "meshid": group}))
            .await?;
        devices_of(group, &reply)
    }

    /// The system info the agent of the device with this id sent, or none (see
    /// [`system_info_of`]).
    pub async fn system_info(&mut self, node: &str) -> Result<Option<Value>, Error> {
        let reply = self
            .request(json!({"action": "getsysinfo", "nodeid": node}))
            .await?;
        system_info_of(node, reply)
    }

    /// Makes a device share link to one `view` of the device `node`, labelled `guest`, that ends
    /// in `minutes` ([`share_command`]), as the session's account, and answers it as a link on
    /// `public_url` ([`share_of`]), or MeshCentral's refusal. Whoever holds the link reaches the
    /// device until it ends: it is in no error, and the link's `Debug` leaves it out. A share
    /// made whose answer cannot be read is removed at once, since its link reaches nobody.
    pub async fn share(
        &mut self,
        node: &str,
        view: View,
        guest: &str,
        minutes: u32,
        public_url: &str,
    ) -> Result<Result<RemoteLink, Refusal>, Error> {
        let reply = self
            .exchange(
                share_command(node, view, guest, minutes),
                Some(REFUSED_SHARE),
                |_| {},
            )
            .await?
            .ok_or_else(|| unanswered_share(self.timeout))?;
        let made = share_of(&reply, public_url);
        if made.is_err()
            && let Some(publicid) = reply["publicid"].as_str()
        {
            // Best effort: MeshCentral refuses it from its end all the same.
            let _ = self.remove_share(node, publicid).await;
        }
        made
    }

    /// Removes the device share `publicid` of the device `node`: true when it removed it, false
    /// when MeshCentral had none such, as one already removed.
    pub async fn remove_share(&mut self, node: &str, publicid: &str) -> Result<bool, Error> {
        let command = json!({"action": "removeDeviceShare", "nodeid": node, "publicid": publicid});
        let reply = self
            .exchange(command, Some(REFUSED_SHARE), |_| {})
            .await?
            .ok_or_else(|| late("removeDeviceShare", self.timeout))?;
        removal_of(&reply)
            .map_err(|refused| Error::Answer(format!("removeDeviceShare answered {refused:?}")))
    }

    /// Ends the session.
    pub async fn close(mut self) {
        let _ = tokio::time::timeout(self.timeout, self.socket.close(None)).await;
    }
}

/// The devices of the group `group` in MeshCentral's `reply` to `nodes`: `{"nodes": {<group id>:
/// [device, …]}}`. MeshCentral always answers `nodes`, an empty object for an empty group, so an
/// answer without it is a failed read, not a group without devices, whose assets would be
/// retired; so is a refusal in `result`.
pub fn devices_of(group: &str, reply: &Value) -> Result<Vec<Device>, Error> {
    if let Some(result) = reply["result"].as_str() {
        return Err(Error::Answer(format!(
            "the devices of the group {group}: {result}"
        )));
    }
    let by_group = reply["nodes"].as_object().ok_or_else(|| {
        Error::Answer(format!(
            "the devices of the group {group}: nodes without a list: {reply}"
        ))
    })?;
    let mut devices = Vec::new();
    for nodes in by_group.values() {
        let nodes: Vec<Device> = serde_json::from_value(nodes.clone())
            .map_err(|e| Error::Answer(format!("the devices of the group {group}: {e}")))?;
        devices.extend(nodes);
    }
    Ok(devices)
}

/// The system info of the device `node` in MeshCentral's `reply` to `getsysinfo`, the record its
/// agent sent with `hardware` in it (`docs/research/meshcentral.md`, section 3), or none when
/// the reply says `noinfo`: MeshCentral has none, as for a device whose agent has not sent it yet,
/// or the account lacks Device Details on the device's group, which it answers the same way.
/// A reply about another device is one the add-on cannot read.
pub fn system_info_of(node: &str, reply: Value) -> Result<Option<Value>, Error> {
    if reply["nodeid"].as_str() != Some(node) {
        return Err(Error::Answer(format!(
            "the system info of the device {node}: {reply}"
        )));
    }
    if reply["noinfo"].as_bool() == Some(true) {
        return Ok(None);
    }
    Ok(Some(reply))
}

/// The command that makes a device share link (`docs/research/meshcentral.md`, section 9.5).
const SHARE: &str = "createDeviceShareLink";

/// The action MeshCentral 1.3.2 answers a refused `createDeviceShareLink` or `removeDeviceShare`
/// under, with the command's id: `Access denied` when the account lacks the rights on the
/// device, `Invalid node id` when it does not see it.
const REFUSED_SHARE: &str = "deviceShares";

/// What a `createDeviceShareLink` MeshCentral does not answer may come from.
pub const GUEST_SHARING_OFF: &str =
    "MeshCentral answers nothing when its domain sets guestDeviceSharing to false";

/// The error of a `createDeviceShareLink` MeshCentral did not answer within `timeout`.
fn unanswered_share(timeout: Duration) -> Error {
    Error::Connection(anyhow::anyhow!(
        "MeshCentral did not answer {SHARE} within {} seconds. {GUEST_SHARING_OFF}",
        timeout.as_secs()
    ))
}

/// The command that makes a device share link to the device `node` for one `view`, labelled
/// `guest`, that ends in `minutes`: `p` is 1 for the terminal, 2 for the desktop and 4 for the
/// files, never a sum, and there is no `viewOnly`. `consent` is 0, nothing beyond the device
/// group's own: MeshCentral adds the group's consent flags, and the domain's `userConsentFlags`,
/// to the share's whenever a session through it starts (`meshrelay.js`, `sendAgentMessage`), so
/// the group's settings as they are then apply.
pub fn share_command(node: &str, view: View, guest: &str, minutes: u32) -> Value {
    let p = match view {
        View::Terminal => 1,
        View::Desktop => 2,
        View::Files => 4,
    };
    json!({"action": SHARE, "nodeid": node, "guestname": guest, "p": p, "consent": 0,
           "expire": minutes})
}

/// MeshCentral's `reply` to [`share_command`], as a link on `public_url`, the domain's address as
/// agents' browsers reach it, ending in `/`; or why MeshCentral made none.
///
/// MeshCentral answers the command it got, with `url`, `publicid`, and `expire` turned into the
/// share's end in milliseconds, already shortened to the domain's
/// `guestDeviceSharing.maxSessionTime`. Its `url` is made of its certificate's name and its own
/// port, which agents may not reach; the link is its cookie on `public_url`, as the links of the
/// live details are. `Access denied` is a refusal for rights, `Invalid node id` one for a device
/// the account does not see. No error quotes the reply, which holds the link.
pub fn share_of(reply: &Value, public_url: &str) -> Result<Result<RemoteLink, Refusal>, Error> {
    let result = reply["result"].as_str();
    if reply["action"].as_str() == Some(REFUSED_SHARE) {
        return match result {
            Some("Access denied") => Ok(Err(Refusal::NoRights)),
            Some("Invalid node id") => Ok(Err(Refusal::NotOffered)),
            other => Err(Error::Answer(format!(
                "{SHARE} answered {:?}",
                other.unwrap_or_default()
            ))),
        };
    }
    if let Some(result) = result
        && !result.eq_ignore_ascii_case("ok")
    {
        return Err(Error::Answer(format!("{SHARE} answered {result:?}")));
    }
    let unreadable = |what: &str| Error::Answer(format!("{SHARE} answered a share without {what}"));
    let id = reply["publicid"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| unreadable("its publicid"))?;
    let ends_at = reply["expire"]
        .as_i64()
        .and_then(|ms| {
            time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
        })
        .ok_or_else(|| unreadable("its end"))?;
    // The cookie as MeshCentral wrote it: `c=` and nothing else.
    let cookie = reply["url"]
        .as_str()
        .and_then(|url| url::Url::parse(url).ok())
        .filter(|url| url.path().ends_with("/sharing"))
        .and_then(|url| url.query().map(str::to_owned))
        .filter(|query| query.len() > 2 && query.starts_with("c=") && !query.contains('&'))
        .ok_or_else(|| unreadable("a link to its sharing page"))?;
    let mut link = url::Url::parse(public_url)
        .and_then(|url| url.join("sharing"))
        .map_err(|_| unreadable("a link on the public address"))?;
    link.set_query(Some(&cookie));
    Ok(Ok(RemoteLink::new(link.to_string(), ends_at, id)))
}

/// MeshCentral's first reply to `removeDeviceShare`: true when it carries the share it removed,
/// false when it carries none, as when the share was already gone; MeshCentral's refusal, such as
/// `Access denied`, otherwise. The share removed holds its link, which nothing here quotes.
pub fn removal_of(reply: &Value) -> Result<bool, String> {
    if reply["action"].as_str() != Some(REFUSED_SHARE)
        && let Some(removed) = reply.get("removed")
    {
        return Ok(removed.is_object());
    }
    match reply["result"].as_str() {
        Some("OK") => Ok(true),
        Some("Invalid device share identifier.") => Ok(false),
        Some(refused) => Err(refused.to_owned()),
        None => Err("neither the share removed nor a result".to_owned()),
    }
}

/// The `action` of a command.
fn action_of(command: &Value) -> Result<&str, Error> {
    command["action"]
        .as_str()
        .ok_or_else(|| Error::Answer("a command without an action".into()))
}

/// Whether `message` is the reply to a command with `action` and the id `id`: it has the same
/// action, ignoring case, and carries the id as `responseid` or `tag`, or neither, as some
/// replies of MeshCentral do, such as `lastconnect` and `pong`. A reply to an earlier command
/// with the same action, which came late, carries another id.
pub fn answers(action: &str, id: &str, message: &Value) -> bool {
    let same_action = message["action"]
        .as_str()
        .is_some_and(|got| got.eq_ignore_ascii_case(action));
    let ids: Vec<&str> = ["responseid", "tag"]
        .iter()
        .filter_map(|key| message[*key].as_str())
        .collect();
    same_action && (ids.is_empty() || ids.contains(&id))
}

fn lost(e: tungstenite::Error) -> Error {
    Error::Connection(anyhow::Error::new(e).context("the session with MeshCentral broke"))
}

fn late(action: &str, timeout: Duration) -> Error {
    Error::Connection(anyhow::anyhow!(
        "MeshCentral did not answer {action} within {} seconds",
        timeout.as_secs()
    ))
}

/// Trusts the public web PKI plus, when given, the certificates in `ca_file`.
fn tls_connector(ca_file: Option<&Path>) -> anyhow::Result<TlsConnector> {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(path) = ca_file {
        let mut added = 0;
        for cert in CertificateDer::pem_file_iter(path)
            .with_context(|| format!("reading the CA file {}", path.display()))?
        {
            roots
                .add(cert.with_context(|| format!("parsing the CA file {}", path.display()))?)
                .with_context(|| format!("trusting a certificate of {}", path.display()))?;
            added += 1;
        }
        if added == 0 {
            bail!("the CA file {} holds no PEM certificate", path.display());
        }
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_token_as_logged_shows_neither_its_user_nor_its_password() {
        let login = LoginToken {
            user: "~t:SecretUser0001".into(),
            password: "secret-password".into(),
        };
        let shown = format!("{login:?}");
        assert!(
            !shown.contains("SecretUser0001") && !shown.contains("secret-password"),
            "{shown}"
        );
        let meshcentral = MeshCentral::new(
            "https://meshcentral.example.com/",
            None,
            login,
            Duration::from_secs(5),
        )
        .unwrap();
        let shown = format!("{meshcentral:?}");
        assert!(
            shown.contains("wss://meshcentral.example.com/control.ashx"),
            "{shown}"
        );
        assert!(
            !shown.contains("SecretUser0001") && !shown.contains("secret-password"),
            "{shown}"
        );
    }

    fn refused(cause: &str, msg: &str) -> String {
        Error::Refused {
            cause: cause.into(),
            msg: msg.into(),
        }
        .to_string()
    }

    #[test]
    fn a_refused_login_says_what_to_fix() {
        assert_eq!(
            refused("noauth", "noauth-2d"),
            "MeshCentral refused the login token (noauth: noauth-2d): it is wrong, revoked or \
             expired, or its account is locked. Make a new login token of the add-on's account \
             and give its user and password in HD_MESHCENTRAL_LOGIN_TOKEN_USER and \
             HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD"
        );
        assert_eq!(
            refused("noauth", "tokenrequired"),
            "MeshCentral refused the login token (noauth: tokenrequired): it asks for a second \
             factor, which a login token does not need. Give in HD_MESHCENTRAL_LOGIN_TOKEN_USER \
             the user of a login token, which starts with ~t:"
        );
        assert_eq!(
            refused("banned", "banned-1"),
            "MeshCentral refused the login token (banned: banned-1): it blocks the add-on's \
             address after too many failed logins from it (settings.maxInvalidLogin: by default \
             10 in 10 minutes, blocking the address range, or with blocking set to ip the \
             address alone). Check the login token; MeshCentral lifts the block by itself, as \
             settings.maxInvalidLogin says"
        );
        assert_eq!(
            refused("locked", "locked-1"),
            "MeshCentral refused the login token (locked: locked-1): it blocks the login token's \
             user after too many failed logins with it (settings.maxInvalidLogin with blocking \
             set to username). Check the login token; MeshCentral lifts the block by itself, as \
             settings.maxInvalidLogin says"
        );
        assert_eq!(
            refused("notools", "notools"),
            "MeshCentral refused the login token (notools): the add-on's account has the server \
             right No Tools (0x80), which keeps tools off MeshCentral's control channel. Take it \
             off the account"
        );
        assert_eq!(
            refused("expired", "expired-1"),
            "MeshCentral refused the login token (expired: expired-1): MeshCentral says the web \
             session the connection came with has expired. The add-on uses no web session, \
             since it sends its login token with each connection, so the token is not the cause: \
             check that nothing between the add-on and MeshCentral, such as a proxy, adds a \
             MeshCentral session cookie to its connections"
        );
        assert_eq!(
            refused("invalidorigin", "invalidorigin"),
            "MeshCentral refused the login token (invalidorigin)"
        );
        assert_eq!(
            Error::SecondFactorRequired.to_string(),
            "MeshCentral lets the add-on's account in but answers nothing until it has a second \
             factor (Two-factor authentication required), since the domain sets \
             passwordRequirements.force2factor. Sign in to MeshCentral once as the account and \
             set up a second factor, such as an authenticator app; its login token then works \
             without it"
        );
    }

    #[test]
    fn an_unsupported_domain_says_why_the_add_on_does_not_work_on_it() {
        assert_eq!(
            Error::Unsupported(Unsupported::Paging { max: 100 }).to_string(),
            "the add-on does not work on this MeshCentral domain: it sets maxDeviceView (100), \
             whose paging hides devices and their events from the add-on. Take maxDeviceView \
             off the domain in MeshCentral's config.json, or give the add-on a domain without it"
        );
        assert_eq!(
            Error::Unsupported(Unsupported::UrlKey).to_string(),
            "the add-on does not work on this MeshCentral domain: it sets loginKey, a key shared \
             by everyone that would be in every link to MeshCentral agents see. Take loginKey \
             off the domain in MeshCentral's config.json, or give the add-on a domain without it"
        );
    }

    #[test]
    fn a_nodes_answer_without_its_list_is_a_failed_read_not_an_empty_group() {
        let group = "mesh//GroupOne";
        let empty = json!({"action": "nodes", "responseid": "hd", "nodes": {}});
        assert_eq!(devices_of(group, &empty).unwrap(), []);
        for answer in [
            json!({"action": "nodes", "responseid": "hd"}),
            json!({"action": "nodes", "responseid": "hd", "nodes": null}),
            json!({"action": "nodes", "responseid": "hd", "nodes": []}),
        ] {
            let failed = devices_of(group, &answer).unwrap_err();
            assert!(matches!(failed, Error::Answer(_)), "{failed}");
            assert!(failed.to_string().contains(group), "{failed}");
        }
        let refused = json!({"action": "nodes", "responseid": "hd", "result": "Invalid group id"});
        assert!(matches!(
            devices_of(group, &refused).unwrap_err(),
            Error::Answer(_)
        ));
    }

    /// `getsysinfo` answers as MeshCentral 1.3.2 gave them for the seeded devices of
    /// `dev/meshcentral/seed.jq`: ws-02, with system info, and new-05, without.
    #[test]
    fn a_getsysinfo_answer_gives_the_system_info_or_none() {
        let node = "node//HKGLv6080wBsd3HaydaPML5Oo4CV5$xjmZncIPVmHJ8U6qkin71BbLK@J8$P5UiA";
        let sent = json!({"hash": format!("seeded-{node}"), "time": 1_767_225_600_000_u64,
            "hardware": {"identifiers": {"chassis_serial": "To be filled by O.E.M.",
                                         "bios_serial": "HD-SEED-0002"}},
            "action": "getsysinfo", "nodeid": node});
        let info = system_info_of(node, sent).unwrap().unwrap();
        assert_eq!(
            info["hardware"]["identifiers"]["bios_serial"],
            "HD-SEED-0002"
        );
        let new = "node//s@NvIEqqNI65ERERhsfExwMnyGuvoj3koA40nzZbNBTubU3ggFgQK3W@3OHRJ1gJ";
        let none = json!({"action": "getsysinfo", "nodeid": new, "noinfo": true,
                          "result": "Invalid device id"});
        assert_eq!(system_info_of(new, none).unwrap(), None);
        let other = json!({"action": "getsysinfo", "nodeid": "node//other", "noinfo": true});
        assert!(matches!(
            system_info_of(node, other).unwrap_err(),
            Error::Answer(_)
        ));
    }

    #[test]
    fn a_reply_is_told_by_its_action_and_the_id_it_echoes() {
        // `nodes` echoes `responseid` and `tag`, `meshes` and `lastconnects` only `tag`.
        let ours = [
            json!({"action": "nodes", "responseid": "hd-2", "tag": "hd-2", "nodes": {}}),
            json!({"action": "lastconnects", "tag": "hd-2", "lastconnects": {}}),
            json!({"action": "LastConnects", "tag": "hd-2", "lastconnects": {}}),
            // `lastconnect` and `pong` echo neither.
            json!({"action": "lastconnects", "lastconnects": {}}),
        ];
        for reply in ours {
            let action = reply["action"].as_str().unwrap().to_lowercase();
            assert!(answers(&action, "hd-2", &reply), "{reply}");
        }
        // A late reply to an earlier command, an event, another action.
        for other in [
            json!({"action": "lastconnects", "tag": "hd-1", "lastconnects": {}}),
            json!({"action": "nodes", "responseid": "hd-1", "tag": "hd-1", "nodes": {}}),
            json!({"action": "event", "event": {"action": "nodeconnect"}}),
            json!({"action": "meshes", "tag": "hd-2", "meshes": []}),
        ] {
            assert!(!answers("lastconnects", "hd-2", &other), "{other}");
        }
        assert!(!answers(
            "nodes",
            "hd-2",
            &json!({"action": "nodes", "responseid": "hd-1", "tag": "hd-1"})
        ));
    }

    const NODE: &str = "node//HKGLv6080wBsd3HaydaPML5Oo4CV5$xjmZncIPVmHJ8U6qkin71BbLK@J8$P5UiA";
    /// A share's cookie as MeshCentral writes it, base64 with `@` and `$`; whoever holds it
    /// reaches the device.
    const COOKIE: &str = "Secret$Cookie@0123456789abcdef";

    /// `createDeviceShareLink` as MeshCentral 1.3.2 answers it (`meshuser.js`, from `case
    /// 'createDeviceShareLink'`): the command sent, with `expire` turned into the share's end in
    /// milliseconds, `url` made of its certificate's name and its port, `publicid` and `result`.
    fn made(url: &str) -> Value {
        json!({"action": "createDeviceShareLink", "nodeid": NODE,
               "guestname": "Ada Admin (help desk)", "p": 2, "consent": 0,
               "start": 1_796_385_600_000_u64, "expire": 1_796_389_200_000_u64,
               "responseid": "hd-1", "tag": "hd-1", "url": url, "publicid": "Pub1icId",
               "result": "OK"})
    }

    #[test]
    fn a_share_is_one_view_of_one_device_for_the_lifetime_given() {
        assert_eq!(
            share_command(NODE, View::Terminal, "Ada Admin (help desk)", 60),
            json!({"action": "createDeviceShareLink", "nodeid": NODE,
                   "guestname": "Ada Admin (help desk)", "p": 1, "consent": 0, "expire": 60})
        );
        let p = |view| share_command(NODE, view, "x", 5)["p"].clone();
        assert_eq!(
            [p(View::Terminal), p(View::Desktop), p(View::Files)],
            [1, 2, 4]
        );
    }

    #[test]
    fn a_made_share_is_a_link_on_the_public_address_with_meshcentral_s_end_and_public_id() {
        let link = share_of(
            &made(&format!("https://meshcentral.test:443/sharing?c={COOKIE}")),
            "https://remote.example.com/desk/",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            link.url,
            format!("https://remote.example.com/desk/sharing?c={COOKIE}")
        );
        assert_eq!(link.id, "Pub1icId");
        // 2026-12-04 11:00:00 UTC, an hour after the start.
        assert_eq!(link.ends_at.unix_timestamp(), 1_796_389_200);
        // Of a domain without a name of its own, the same once public_url names the domain.
        let domain = share_of(
            &made(&format!(
                "https://meshcentral.test:443/branch/sharing?c={COOKIE}"
            )),
            "https://remote.example.com/branch/",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            domain.url,
            format!("https://remote.example.com/branch/sharing?c={COOKIE}")
        );
    }

    #[test]
    fn a_share_meshcentral_does_not_answer_says_what_it_may_come_from() {
        // Whatever ends first: the session's own timeout, here shorter than the add-on's
        // deadline for a link, or that deadline.
        let unanswered = unanswered_share(Duration::from_secs(5)).to_string();
        assert!(
            unanswered.contains("did not answer createDeviceShareLink within 5 seconds")
                && unanswered.contains("guestDeviceSharing to false"),
            "{unanswered}"
        );
    }

    #[test]
    fn a_share_meshcentral_refuses_is_a_refusal_or_an_error_that_says_why() {
        // MeshCentral answers these under the action deviceShares, with the command's id.
        let denied = json!({"action": "deviceShares", "responseid": "hd-1",
                            "result": "Access denied"});
        assert_eq!(share_of(&denied, PUBLIC).unwrap(), Err(Refusal::NoRights));
        let unknown = json!({"action": "deviceShares", "responseid": "hd-1",
                             "result": "Invalid node id"});
        assert_eq!(
            share_of(&unknown, PUBLIC).unwrap(),
            Err(Refusal::NotOffered)
        );
        let invalid = json!({"action": "createDeviceShareLink", "responseid": "hd-1",
                             "result": "Invalid guest name"});
        let failed = share_of(&invalid, PUBLIC).unwrap_err();
        assert_eq!(
            failed.to_string(),
            "MeshCentral answered what the add-on cannot read: createDeviceShareLink answered \
             \"Invalid guest name\""
        );
    }

    const PUBLIC: &str = "https://remote.example.com/";

    #[test]
    fn a_share_s_link_is_in_no_error_nor_in_the_link_s_debug() {
        let url = format!("https://meshcentral.test:443/sharing?c={COOKIE}");
        let mut broken = Vec::new();
        for missing in ["publicid", "expire", "url"] {
            let mut reply = made(&url);
            reply.as_object_mut().unwrap().remove(missing);
            broken.push(reply);
        }
        let mut not_a_link = made("sharing?c=");
        not_a_link["url"] = json!(format!("not a URL {COOKIE}"));
        broken.push(not_a_link);
        broken.push(made(&format!(
            "https://meshcentral.test:443/other?c={COOKIE}"
        )));
        broken.push(made("https://meshcentral.test:443/sharing?d=1"));
        for reply in broken {
            let failed = share_of(&reply, PUBLIC).unwrap_err();
            let shown = format!("{failed} {failed:?}");
            assert!(!shown.contains(COOKIE), "{shown}");
            assert!(shown.contains("createDeviceShareLink"), "{shown}");
        }
        let link = share_of(&made(&url), PUBLIC).unwrap().unwrap();
        assert!(!format!("{link:?}").contains(COOKIE));
    }

    #[test]
    fn a_removed_share_is_told_apart_from_one_that_was_gone() {
        // The first answer carries the share removed, its link included, or null.
        let removed = json!({"action": "removeDeviceShare", "responseid": "hd-1", "nodeid": NODE,
            "publicid": "Pub1icId", "removed": {"publicid": "Pub1icId", "guestName": "x",
            "url": format!("https://meshcentral.test:443/sharing?c={COOKIE}")}});
        assert_eq!(removal_of(&removed), Ok(true));
        let gone = json!({"action": "removeDeviceShare", "responseid": "hd-1", "nodeid": NODE,
                          "publicid": "Pub1icId", "removed": null});
        assert_eq!(removal_of(&gone), Ok(false));
        let denied = json!({"action": "deviceShares", "responseid": "hd-1",
                            "result": "Access denied"});
        assert_eq!(removal_of(&denied), Err("Access denied".to_owned()));
    }

    #[test]
    fn a_session_closed_later_says_so() {
        let closed = Error::Closed {
            cause: "expired".into(),
            msg: String::new(),
        };
        assert_eq!(
            closed.to_string(),
            "MeshCentral closed the session (expired)"
        );
    }
}
