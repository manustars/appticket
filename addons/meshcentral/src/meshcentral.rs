//! MeshCentral's control channel (`docs/research/meshcentral.md`, sections 1 and 3): a WebSocket
//! to `<domain URL>control.ashx`, opened with the `x-meshauth` header and a login token of the
//! add-on's own account, over TLS that trusts the public roots and, when given, the certificates
//! of a CA file, such as MeshCentral's own root. Never the server login key: it signs in as any
//! account.
//!
//! After the login MeshCentral sends `serverinfo` and `userinfo`; each command then gets one reply
//! with the same `action`, and the add-on sends the next only once it has it, skipping whatever
//! else arrives (events, `traceinfo`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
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
    /// MeshCentral refused the login, such as with `noauth` for a wrong, revoked or expired token.
    Refused { cause: String, msg: String },
    /// MeshCentral closed a session it had let in, saying why.
    Closed { cause: String, msg: String },
    /// MeshCentral could not be reached, the TLS or WebSocket handshake failed, or it did not
    /// answer in time.
    Connection(anyhow::Error),
    /// It answered something the add-on cannot read.
    Answer(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused { cause, msg } => {
                write!(f, "MeshCentral refused the login token ")?;
                why(f, cause, msg)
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

/// The account a session is signed in as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Such as `user//hd-addon`.
    pub id: String,
    pub name: String,
}

/// A device group the account sees.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Group {
    /// Such as `mesh//<base64>`.
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
}

/// A device of a group, by id and by the name MeshCentral shows.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Device {
    /// Such as `node//<base64>`.
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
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
        })
    }

    /// Opens a session, signed in with the login token.
    pub async fn connect(&self) -> Result<Session, Error> {
        tokio::time::timeout(self.timeout, self.open())
            .await
            .unwrap_or_else(|_| {
                Err(Error::Connection(anyhow::anyhow!(
                    "MeshCentral at {} did not let the add-on in within {} seconds",
                    self.control,
                    self.timeout.as_secs()
                )))
            })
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
            account: Account {
                id: String::new(),
                name: String::new(),
            },
        };
        // `serverinfo` comes first, then `userinfo`, once signed in.
        let info = session.reply("userinfo").await?;
        let user = &info["userinfo"];
        session.account = Account {
            id: user["_id"].as_str().unwrap_or_default().to_owned(),
            name: user["name"].as_str().unwrap_or_default().to_owned(),
        };
        session.signed_in = true;
        Ok(session)
    }
}

impl Session {
    /// Sends `command`, an object with an `action`, and answers MeshCentral's reply, the next
    /// message with the same `action` (ignoring case).
    pub async fn request(&mut self, command: Value) -> Result<Value, Error> {
        let action = command["action"]
            .as_str()
            .ok_or_else(|| Error::Answer("a command without an action".into()))?
            .to_owned();
        let sent = tokio::time::timeout(
            self.timeout,
            self.socket.send(Message::text(command.to_string())),
        )
        .await;
        match sent {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(lost(e)),
            Err(_) => return Err(late(&action, self.timeout)),
        }
        let timeout = self.timeout;
        tokio::time::timeout(timeout, self.reply(&action))
            .await
            .unwrap_or_else(|_| Err(late(&action, timeout)))
    }

    /// The next message whose `action` is `action`, ignoring case; a `close` is the refusal of
    /// the login it says, or once signed in the reason the session ends.
    async fn reply(&mut self, action: &str) -> Result<Value, Error> {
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
                } else {
                    Error::Refused { cause, msg }
                });
            }
            if got.eq_ignore_ascii_case(action) {
                return Ok(value);
            }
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
            .request(json!({"action": "nodes", "meshid": group, "responseid": "hd"}))
            .await?;
        if let Some(result) = reply["result"].as_str() {
            return Err(Error::Answer(format!(
                "the devices of the group {group}: {result}"
            )));
        }
        let mut devices = Vec::new();
        if let Some(by_group) = reply["nodes"].as_object() {
            for nodes in by_group.values() {
                let nodes: Vec<Device> = serde_json::from_value(nodes.clone())
                    .map_err(|e| Error::Answer(format!("the devices of the group {group}: {e}")))?;
                devices.extend(nodes);
            }
        }
        Ok(devices)
    }

    /// Ends the session.
    pub async fn close(mut self) {
        let _ = tokio::time::timeout(self.timeout, self.socket.close(None)).await;
    }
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

    #[test]
    fn a_refused_login_and_a_session_closed_later_say_different_things() {
        let refused = Error::Refused {
            cause: "noauth".into(),
            msg: "noauth-2d".into(),
        };
        assert_eq!(
            refused.to_string(),
            "MeshCentral refused the login token (noauth: noauth-2d)"
        );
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
