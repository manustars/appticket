//! Reading the help desk's mailbox over IMAP, with TLS (`imaps://`) or, on the local machine only,
//! without it (`imap://`).

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Poll, ready};
use std::time::Duration;

use anyhow::{Context, bail};
use async_imap::Session;
use async_imap::imap_proto::{AttributeValue, Response, Status};
use sqlx::PgPool;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{Instant, Sleep};
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::{self, ClientConfig, RootCertStore};

use crate::clock::Clock;
use crate::mail::{self, HeadersOnly};

/// The largest message read whole unless HD_MAIL_MAX_MESSAGE_BYTES says otherwise: 25 MiB, what
/// mail servers commonly accept.
pub const DEFAULT_MAX_MESSAGE_BYTES: u64 = 25 * 1024 * 1024;

/// The highest limit HD_MAIL_MAX_MESSAGE_BYTES may set, 256 MiB: a message is held in memory while
/// it is stored, and one of 512 MiB is more than the IMAP client takes in.
const HIGHEST_MAX_MESSAGE_BYTES: u64 = 256 * 1024 * 1024;

/// The most read of the headers of a message over the limit, which can be of any size too. Those
/// that tell the sender, the subject and the ticket fit in far less.
const MAX_HEADER_BYTES: usize = 256 * 1024;

/// The slowest a message may arrive, besides the time of a step: at 8 KiB a second one of 25 MiB
/// takes less than an hour, so that a slow line still gets it through.
const SLOWEST_BYTES_PER_SECOND: u64 = 8 * 1024;

/// The limit HD_MAIL_MAX_MESSAGE_BYTES sets, in bytes.
pub fn parse_max_message_bytes(text: &str) -> Result<u64, String> {
    text.trim()
        .parse()
        .ok()
        .filter(|bytes| (1..=HIGHEST_MAX_MESSAGE_BYTES).contains(bytes))
        .ok_or_else(|| {
            format!(
                "HD_MAIL_MAX_MESSAGE_BYTES must be a positive number of bytes, at most \
                 {HIGHEST_MAX_MESSAGE_BYTES}, such as {DEFAULT_MAX_MESSAGE_BYTES}"
            )
        })
}

/// How long reading the mailbox waits for the mail server.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// To connect, and again to agree on TLS.
    pub connect: Duration,
    /// With no byte coming or going, in any step: what a server that stopped answering takes.
    pub silence: Duration,
    /// For a whole step, such as logging in or listing the new messages, however busy the server
    /// looks; a message gets the time its size takes at the slowest rate on top.
    pub step: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            connect: Duration::from_secs(30),
            // Servers may take a while to open a large mailbox before they say anything.
            silence: Duration::from_secs(60),
            // The first read of a large mailbox lists every message in it.
            step: Duration::from_secs(600),
        }
    }
}

/// Connection details of the mailbox the help desk reads.
#[derive(Debug, Clone)]
pub struct MailboxConfig {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub user: String,
    pub password: String,
    pub mailbox: String,
    /// Extra certificate authorities to trust (PEM), for servers with a private CA.
    pub ca_file: Option<PathBuf>,
    /// Whether the first read imports the mail already in the mailbox; otherwise only mail that
    /// arrives afterwards is read.
    pub import_existing: bool,
    /// The largest message read whole, in bytes; of a larger one only the headers are.
    pub max_message_bytes: u64,
    pub timeouts: Timeouts,
}

impl MailboxConfig {
    /// Parses `imaps://user:password@host[:port]/MAILBOX` (TLS, port 993 by default) or
    /// `imap://…` (no TLS, port 143 by default, accepted only for a host on this machine).
    pub fn from_url(raw: &str, ca_file: Option<PathBuf>) -> anyhow::Result<MailboxConfig> {
        let url = url::Url::parse(raw).context("HD_IMAP_URL is not a valid URL")?;
        let host = url
            .host_str()
            .context("HD_IMAP_URL has no host")?
            .to_owned();
        let (tls, default_port) = match url.scheme() {
            "imaps" => (true, 993),
            "imap" if is_local(&host) => (false, 143),
            "imap" => {
                bail!("HD_IMAP_URL must use imaps:// for a server that is not on this machine")
            }
            other => bail!("HD_IMAP_URL has an unknown scheme {other}://"),
        };
        let decode = |s: &str| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .into_owned()
        };
        let mailbox = decode(url.path().trim_start_matches('/'));
        Ok(MailboxConfig {
            host,
            port: url.port().unwrap_or(default_port),
            tls,
            user: decode(url.username()),
            password: decode(url.password().unwrap_or_default()),
            mailbox: if mailbox.is_empty() {
                "INBOX".into()
            } else {
                mailbox
            },
            ca_file,
            import_existing: false,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            timeouts: Timeouts::default(),
        })
    }
}

pub fn is_local(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Reads the mailbox every `interval`, forever. Errors are logged and retried on the next round.
pub async fn poll(
    db: PgPool,
    config: MailboxConfig,
    interval: Duration,
    status: crate::mail_status::Tracker,
    clock: Clock,
) {
    let tls = match config
        .tls
        .then(|| tls_connector(config.ca_file.as_ref()))
        .transpose()
    {
        Ok(tls) => tls,
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "cannot read mail: TLS setup failed"
            );
            status.failed(&error.context("cannot read mail: TLS setup failed"));
            return;
        }
    };
    loop {
        match read_new(&db, &clock, &config, tls.as_ref()).await {
            Ok(n) => {
                status.succeeded();
                if n > 0 {
                    tracing::info!(messages = n, "read new mail");
                }
            }
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "reading mail failed");
                status.failed(&error);
            }
        }
        tokio::time::sleep(interval).await;
    }
}

/// Trusts the public web PKI plus, when given, the authorities in `ca_file`.
fn tls_connector(ca_file: Option<&PathBuf>) -> anyhow::Result<TlsConnector> {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(path) = ca_file {
        let mut added = 0;
        for cert in CertificateDer::pem_file_iter(path)
            .with_context(|| format!("reading {}", path.display()))?
        {
            roots
                .add(cert.with_context(|| format!("parsing {}", path.display()))?)
                .with_context(|| format!("trusting a certificate in {}", path.display()))?;
            added += 1;
        }
        if added == 0 {
            bail!("{} holds no PEM certificate", path.display());
        }
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Reads the messages that arrived since the last run and routes them. Returns how many.
async fn read_new(
    db: &PgPool,
    clock: &Clock,
    config: &MailboxConfig,
    tls: Option<&TlsConnector>,
) -> anyhow::Result<usize> {
    let connect = config.timeouts.connect;
    let tcp = step(
        "connecting to the IMAP server",
        connect,
        TcpStream::connect((config.host.as_str(), config.port)),
    )
    .await?;
    match tls {
        Some(tls) => {
            let name = ServerName::try_from(config.host.clone())
                .context("the IMAP host is not a valid TLS server name")?;
            let handshake = tls.connect(name, tcp);
            let stream = step("TLS handshake with the IMAP server", connect, handshake).await?;
            read_mailbox(db, clock, config, stream).await
        }
        None => read_mailbox(db, clock, config, tcp).await,
    }
}

/// A connection to the mail server, with TLS or without.
trait Connection: AsyncRead + AsyncWrite + Unpin + Send + Debug {}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + Debug> Connection for S {}

/// Does `work`, a step of reading the mailbox, within `limit`; an error says which step it was.
async fn step<T, E>(
    name: &'static str,
    limit: Duration,
    work: impl Future<Output = Result<T, E>>,
) -> anyhow::Result<T>
where
    E: Into<anyhow::Error>,
{
    match tokio::time::timeout(limit, work).await {
        Ok(done) => done.map_err(Into::into),
        Err(_) => Err(anyhow::anyhow!("timed out: not done after {limit:?}")),
    }
    .context(name)
}

/// Reads the new messages one at a time: each is stored, and the cursor moved past it, before the
/// next is fetched, so that no more than one is in memory and an error keeps those before it.
async fn read_mailbox<S: Connection>(
    db: &PgPool,
    clock: &Clock,
    config: &MailboxConfig,
    stream: S,
) -> anyhow::Result<usize> {
    let limit = config.timeouts.step;
    let client = async_imap::Client::new(Impatient::new(stream, config.timeouts.silence));
    let login = async {
        client
            .login(&config.user, &config.password)
            .await
            .map_err(|(error, _)| error)
    };
    let mut session = step("logging in to the IMAP server", limit, login).await?;
    let mailbox = step(
        "selecting the mailbox",
        limit,
        session.select(&config.mailbox),
    )
    .await?;
    let uidvalidity = i64::from(mailbox.uid_validity.context("server sent no UIDVALIDITY")?);

    let cursor: Option<(i64, i64)> =
        sqlx::query_as("SELECT uidvalidity, last_uid FROM mailbox_cursors WHERE mailbox = $1")
            .bind(&config.mailbox)
            .fetch_optional(db)
            .await?;
    // A changed UIDVALIDITY means the old UIDs are meaningless: read everything again and let
    // the Message-ID check skip what is already stored.
    let last_uid = match cursor {
        Some((validity, last)) if validity == uidvalidity => last,
        Some(_) => 0,
        None if config.import_existing => 0,
        None => {
            // First contact: start after the newest message already there.
            let next = i64::from(mailbox.uid_next.context("server sent no UIDNEXT")?);
            log_out(session, limit).await;
            start_after(db, &config.mailbox, uidvalidity, next - 1).await?;
            return Ok(0);
        }
    };

    let mut read = 0;
    let new = list_after(&mut session, last_uid);
    for (uid, size) in step("listing the new messages", limit, new).await? {
        let Some(message) = fetch_message(&mut session, config, uid, size).await? else {
            tracing::warn!(uid, "a message was gone before it was read; skipped");
            continue;
        };
        let mut tx = db.begin().await?;
        match message {
            Fetched::Whole(raw) => mail::store(&mut tx, clock, uid, &raw).await?,
            Fetched::Headers(headers, why) => {
                tracing::warn!(uid, ?why, "a message kept without its body");
                mail::store_headers(&mut tx, clock, uid, &headers, why).await?;
            }
        }
        sqlx::query(
            "INSERT INTO mailbox_cursors (mailbox, uidvalidity, last_uid) VALUES ($1, $2, $3)
             ON CONFLICT (mailbox) DO UPDATE SET uidvalidity = $2, last_uid = $3",
        )
        .bind(&config.mailbox)
        .bind(uidvalidity)
        .bind(uid)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        read += 1;
    }
    log_out(session, limit).await;
    Ok(read)
}

/// Starts the cursor of a mailbox read for the first time after `last_uid`.
async fn start_after(
    db: &PgPool,
    mailbox: &str,
    uidvalidity: i64,
    last_uid: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO mailbox_cursors (mailbox, uidvalidity, last_uid) VALUES ($1, $2, $3)
         ON CONFLICT (mailbox) DO NOTHING",
    )
    .bind(mailbox)
    .bind(uidvalidity)
    .bind(last_uid)
    .execute(db)
    .await?;
    tracing::info!(
        mailbox,
        last_uid,
        "first read: mail already in the mailbox is left alone (set HD_IMAP_IMPORT_EXISTING to import it)"
    );
    Ok(())
}

/// Logs out. The mail is read by then, so a server that does not answer is only left.
async fn log_out<S: Connection>(mut session: Session<S>, limit: Duration) {
    if let Err(error) = step("logging out of the IMAP server", limit, session.logout()).await {
        tracing::debug!(error = format!("{error:#}"), "the mailbox is read");
    }
}

/// The messages after `last_uid`, as (UID, size in bytes), oldest first; without a size when the
/// server gave none.
async fn list_after<S: Connection>(
    session: &mut Session<S>,
    last_uid: i64,
) -> anyhow::Result<Vec<(i64, Option<u64>)>> {
    // By UID, since a server may speak of a message more than once.
    let mut messages: BTreeMap<i64, Option<u64>> = BTreeMap::new();
    let query = format!("{}:* (UID RFC822.SIZE)", last_uid + 1);
    uid_fetch(session, &query, |attributes| {
        let mut uid = None;
        let mut size = None;
        for attribute in attributes {
            match attribute {
                AttributeValue::Uid(n) => uid = Some(i64::from(*n)),
                AttributeValue::Rfc822Size(n) => size = Some(u64::from(*n)),
                _ => {}
            }
        }
        if let Some(uid) = uid {
            let listed = messages.entry(uid).or_default();
            *listed = size.or(*listed);
        }
    })
    .await?;
    // `N:*` always returns the newest message, even when its UID is below N.
    Ok(messages.split_off(&(last_uid + 1)).into_iter().collect())
}

/// What was fetched of a message.
enum Fetched {
    Whole(Vec<u8>),
    /// Its headers only, empty when the server did not give them either, and why.
    Headers(Vec<u8>, HeadersOnly),
}

/// Fetches the message `uid` of `size` bytes, or only its headers when it is over the limit, its
/// size is unknown or the server does not give it whole; none when it is gone.
async fn fetch_message<S: Connection>(
    session: &mut Session<S>,
    config: &MailboxConfig,
    uid: i64,
    size: Option<u64>,
) -> anyhow::Result<Option<Fetched>> {
    let limit = config.timeouts.step;
    let why = match size {
        Some(size) if size > config.max_message_bytes => HeadersOnly::TooLarge { size },
        Some(size) => {
            let limit = limit + Duration::from_secs(size / SLOWEST_BYTES_PER_SECOND);
            let whole = fetch_part(session, uid, "BODY.PEEK[]");
            match step("fetching a message", limit, whole).await? {
                Part::Given(raw) => return Ok(Some(Fetched::Whole(raw))),
                Part::Gone => return Ok(None),
                Part::NotGiven => HeadersOnly::NotGiven,
            }
        }
        None => HeadersOnly::NotGiven,
    };
    let part = format!("BODY.PEEK[HEADER]<0.{MAX_HEADER_BYTES}>");
    let headers = fetch_part(session, uid, &part);
    let headers = match step("fetching the headers of a message", limit, headers).await? {
        Part::Given(headers) => whole_headers(headers),
        Part::Gone => return Ok(None),
        Part::NotGiven => Vec::new(),
    };
    Ok(Some(Fetched::Headers(headers, why)))
}

/// `headers` without the last one when they reach [`MAX_HEADER_BYTES`], where it may go on beyond
/// them: a part of a header is no value of it.
fn whole_headers(mut headers: Vec<u8>) -> Vec<u8> {
    if headers.len() >= MAX_HEADER_BYTES {
        headers.truncate(MAX_HEADER_BYTES);
        // A header starts a line; one that starts with a space or a tab goes on with the header.
        let last = headers
            .windows(2)
            .rposition(|pair| pair[0] == b'\n' && !matches!(pair[1], b' ' | b'\t'));
        headers.truncate(last.map_or(0, |newline| newline + 1));
    }
    headers
}

/// The server's answer to a fetch of a part of a message.
enum Part {
    Given(Vec<u8>),
    /// Refused, or answered with nothing.
    NotGiven,
    /// The message is gone.
    Gone,
}

/// Fetches `part` of the message `uid`. A refusal that the server calls temporary is an error, as
/// a lost connection is: the message is asked for again at the next read.
async fn fetch_part<S: Connection>(
    session: &mut Session<S>,
    uid: i64,
    part: &str,
) -> anyhow::Result<Part> {
    let mut answer = Part::Gone;
    let query = format!("{uid} (UID {part})");
    let done = uid_fetch(session, &query, |attributes| {
        for attribute in attributes {
            if let AttributeValue::BodySection { data, .. } = attribute {
                answer = match data {
                    Some(data) => Part::Given(data.to_vec()),
                    None => Part::NotGiven,
                };
            }
        }
    })
    .await;
    match done {
        Ok(()) => Ok(answer),
        Err(error) => match error.downcast_ref::<Refused>() {
            Some(refused) if !refused.is_temporary() => {
                tracing::warn!(uid, part, %error, "a message was not given");
                Ok(Part::NotGiven)
            }
            _ => Err(error),
        },
    }
}

/// The mail server's refusal of a command, with its reason.
#[derive(Debug)]
struct Refused(String);

impl Refused {
    /// Whether the server says that it may do it later (RFC 5530). The IMAP client leaves a code
    /// it does not know at the start of the reason.
    fn is_temporary(&self) -> bool {
        self.0.to_ascii_uppercase().starts_with("[UNAVAILABLE]")
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the IMAP server refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// Runs `UID FETCH` with `query`, handing the attributes of each message to `each`. Fails with
/// [`Refused`] when the server refuses, which the client's own `uid_fetch` does not tell from
/// finding no message.
async fn uid_fetch<S: Connection>(
    session: &mut Session<S>,
    query: &str,
    mut each: impl FnMut(&[AttributeValue<'_>]),
) -> anyhow::Result<()> {
    let command = session.run_command(format!("UID FETCH {query}")).await?;
    loop {
        let answer = session
            .read_response()
            .await?
            .context("the IMAP server closed the connection")?;
        match answer.parsed() {
            Response::Fetch(_, attributes) => each(attributes),
            Response::Done {
                tag,
                status,
                outcome,
            } if *tag == command => {
                if *status == Status::Ok {
                    return Ok(());
                }
                let why = outcome.information.as_deref().unwrap_or("no reason given");
                return Err(Refused(why.to_owned()).into());
            }
            _ => {}
        }
    }
}

/// A connection whose reads and writes fail once nothing has come or gone for `silence`: it bounds
/// how long a server says nothing, not how long a message takes to arrive.
#[derive(Debug)]
struct Impatient<S> {
    stream: S,
    silence: Duration,
    /// When the wait under way ends.
    deadline: Pin<Box<Sleep>>,
    waiting: bool,
}

impl<S> Impatient<S> {
    fn new(stream: S, silence: Duration) -> Impatient<S> {
        Impatient {
            stream,
            silence,
            deadline: Box::pin(tokio::time::sleep(silence)),
            waiting: false,
        }
    }

    /// What the stream answered, `polled`, or an error when it has kept waiting for too long.
    fn or_timed_out<T>(
        &mut self,
        cx: &mut std::task::Context<'_>,
        polled: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if polled.is_ready() {
            self.waiting = false;
            return polled;
        }
        if !self.waiting {
            self.waiting = true;
            self.deadline.as_mut().reset(Instant::now() + self.silence);
        }
        ready!(self.deadline.as_mut().poll(cx));
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("timed out: no answer for {:?}", self.silence),
        )))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Impatient<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.stream).poll_read(cx, buf);
        self.or_timed_out(cx, polled)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Impatient<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.or_timed_out(cx, polled)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.stream).poll_flush(cx);
        self.or_timed_out(cx, polled)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.or_timed_out(cx, polled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_imap_is_only_for_this_machine() {
        assert!(MailboxConfig::from_url("imap://u:p@127.0.0.1:25143/INBOX", None).is_ok());
        assert!(MailboxConfig::from_url("imap://u:p@localhost/INBOX", None).is_ok());
        assert!(MailboxConfig::from_url("imap://u:p@[::1]/INBOX", None).is_ok());
        assert!(MailboxConfig::from_url("imap://u:p@mail.example.com/INBOX", None).is_err());
        assert!(MailboxConfig::from_url("pop3://u:p@localhost/", None).is_err());
    }

    #[test]
    fn imaps_defaults_to_port_993_and_decodes_credentials() {
        let c = MailboxConfig::from_url("imaps://help%40example.com:p%2Fw@mail.example.com", None)
            .unwrap();
        assert!(c.tls);
        assert_eq!((c.port, c.mailbox.as_str()), (993, "INBOX"));
        assert_eq!(
            (c.user.as_str(), c.password.as_str()),
            ("help@example.com", "p/w")
        );
    }

    /// The first read of a mailbox leaves the mail already there alone and starts after it.
    #[sqlx::test]
    #[ignore = "needs the local test mail server (podman compose up -d)"]
    async fn the_first_read_skips_existing_mail(db: PgPool) {
        let config =
            MailboxConfig::from_url("imap://helpdesk:helpdesk@127.0.0.1:25143/INBOX", None)
                .unwrap();
        assert_eq!(
            read_new(&db, &Clock::system(), &config, None)
                .await
                .unwrap(),
            0
        );
        let messages: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
            .fetch_one(&db)
            .await
            .unwrap();
        let cursors: i64 = sqlx::query_scalar("SELECT count(*) FROM mailbox_cursors")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!((messages, cursors), (0, 1));
    }

    /// Puts a TLS terminator with a freshly made certificate in front of the local test mail
    /// server, then reads it over `imaps://`: once trusting that certificate (works) and once
    /// without it (refused).
    #[sqlx::test]
    #[ignore = "needs the local test mail server (podman compose up -d)"]
    async fn reads_over_tls_and_refuses_an_untrusted_certificate(db: PgPool) {
        use tokio_rustls::TlsAcceptor;
        use tokio_rustls::rustls::ServerConfig;
        use tokio_rustls::rustls::pki_types::PrivateKeyDer;

        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let ca = std::env::temp_dir().join(format!("hd-test-ca-{}.pem", uuid::Uuid::new_v4()));
        std::fs::write(&ca, made.cert.pem()).unwrap();
        let server =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![made.cert.der().clone()],
                    PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap(),
                )
                .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(server));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (client, _) = listener.accept().await.unwrap();
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(client).await else {
                        return;
                    };
                    let mut upstream = TcpStream::connect("127.0.0.1:25143").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut tls, &mut upstream).await;
                });
            }
        });

        let url = format!("imaps://helpdesk:helpdesk@localhost:{port}/INBOX");
        let mut trusted = MailboxConfig::from_url(&url, Some(ca.clone())).unwrap();
        trusted.import_existing = true;
        let connector = tls_connector(trusted.ca_file.as_ref()).unwrap();
        read_new(&db, &Clock::system(), &trusted, Some(&connector))
            .await
            .expect("reading over TLS");

        let untrusted = MailboxConfig::from_url(&url, None).unwrap();
        let connector = tls_connector(None).unwrap();
        let error = read_new(&db, &Clock::system(), &untrusted, Some(&connector))
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("TLS handshake"), "{error:#}");
        std::fs::remove_file(ca).ok();
    }
}
