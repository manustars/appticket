//! The add-on's persistent session with MeshCentral, which serves only the cache of the devices'
//! live state ([`Cache`]): the catalog is read in rounds, each with a session of its own.
//!
//! Once signed in, it reads the state of every device its account sees (`nodes`, then
//! `lastconnects` for since when the offline ones are), and only then tells the cache it is up.
//! It reads them again after each round, which tells it the assets it supplies. In between it
//! takes MeshCentral's `nodeconnect` and `changenode` events, in the order they come, also while
//! it waits for a reply: MeshCentral replays nothing, so an event it skipped would be lost. A
//! `ping` every 30 seconds, one at a time, tells a connection that no longer answers.
//!
//! It also reads the system and network information of the devices the cache asks for
//! ([`Cache::next_read`]): when their agents connect, when MeshCentral says it changed, and, after
//! each read of the states, of those the cache has none of and MeshCentral did not say it has
//! nothing of. At most [`READS_AT_ONCE`] are under way, each given up after the session's timeout
//! and made again after the next round.
//!
//! When the session ends, the cache is down at once, so the live details are unavailable rather
//! than stale, and the session opens again:
//!
//! - after 1 second when MeshCentral cannot be reached or closes the session, then twice as long
//!   each time up to 5 minutes;
//! - when MeshCentral refuses the login, wants a second factor, or the domain is one the add-on
//!   does not work on, once the 15 minutes every session of the add-on waits out together end,
//!   or sooner when a round is let in ([`crate::gate`]);
//! - after 5 minutes when it answers what the add-on cannot read.
//!
//! The cache is down too when the session stops for good, at shutdown or on a panic.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::details::{Cache, Info, InfoRead, states_of};
use crate::meshcentral::{Error, MeshCentral, Session};
use crate::schedule::{Backoff, FIRST_BACKOFF, LONGEST_BACKOFF, Wait};

/// Time between two pings; one not answered by the next means the connection is lost.
const PING: Duration = Duration::from_secs(30);

/// The wait after MeshCentral answered what the add-on cannot read.
const AFTER_ANSWER: Duration = LONGEST_BACKOFF;

/// How many reads of the devices' system and network information may be under way at once, so
/// that a round's reads of every device neither crowd the session nor hold MeshCentral up.
const READS_AT_ONCE: usize = 4;

/// What the log says of a read MeshCentral did not answer in time.
const UNANSWERED: &str = "MeshCentral did not answer a read of a device's system or network \
                          information in time: its live details keep what was read before until \
                          it is read again, after the next round";

/// How a session ended.
#[derive(Debug)]
struct Ended {
    /// It read the devices' states and was up.
    was_up: bool,
    error: Error,
}

/// What to wait for before opening the session again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    For(Duration),
    /// Until a session may sign in, after a refusal ([`MeshCentral::login_allowed`]).
    LoginAllowed,
}

/// The pause after the session ended as `ended`, from `backoff`; a session that was up starts
/// the backoff over.
fn pause_after(ended: &Ended, backoff: &mut Backoff) -> Pause {
    if ended.was_up {
        backoff.reset();
    }
    let wait = Wait::after(Some(&ended.error));
    if wait != Wait::Backoff {
        backoff.reset();
    }
    match wait {
        Wait::Backoff => Pause::For(backoff.next()),
        Wait::Refusal | Wait::HeldBack(_) => Pause::LoginAllowed,
        Wait::Other => Pause::For(AFTER_ANSWER),
    }
}

/// Takes the cache down when dropped: when the session stops, at shutdown or on a panic.
struct DownWhenDropped(Arc<Cache>);

impl Drop for DownWhenDropped {
    fn drop(&mut self) {
        self.0.down();
    }
}

/// Keeps the session open, and the cache up to date through it, until `shutdown` comes.
pub async fn run_until(
    meshcentral: MeshCentral,
    cache: Arc<Cache>,
    shutdown: impl Future<Output = ()>,
) {
    let _down = DownWhenDropped(cache.clone());
    tokio::pin!(shutdown);
    let mut backoff = Backoff::default();
    loop {
        let ended = tokio::select! {
            ended = watch(&meshcentral, &cache) => ended,
            _ = &mut shutdown => return,
        };
        cache.down();
        let pause = pause_after(&ended, &mut backoff);
        match pause {
            Pause::For(wait) => tracing::warn!(
                error = format!("{:#}", ended.error),
                retry_seconds = wait.as_secs(),
                "the session that keeps the devices' live state ended: their live details are \
                 unavailable until it is open again"
            ),
            Pause::LoginAllowed => tracing::warn!(
                error = format!("{:#}", ended.error),
                "the session that keeps the devices' live state cannot sign in: their live \
                 details are unavailable until it may sign in again and does"
            ),
        }
        let waited = async {
            match pause {
                Pause::For(wait) => tokio::time::sleep(wait).await,
                Pause::LoginAllowed => {
                    // Never a busy loop, should the gate be open already.
                    tokio::time::sleep(FIRST_BACKOFF).await;
                    meshcentral.login_allowed().await;
                }
            }
        };
        tokio::select! {
            _ = waited => {}
            _ = &mut shutdown => return,
        }
    }
}

/// One session, from its login to its end.
async fn watch(meshcentral: &MeshCentral, cache: &Cache) -> Ended {
    let session = match meshcentral.connect().await {
        Ok(session) => session,
        Err(error) => {
            return Ended {
                was_up: false,
                error,
            };
        }
    };
    let mut watcher = Watcher {
        session,
        cache,
        ping_unanswered: false,
        reads: Reads::default(),
    };
    if let Err(error) = watcher.read_states().await {
        watcher.session.close().await;
        return Ended {
            was_up: false,
            error,
        };
    }
    cache.up();
    tracing::info!("keeping the devices' live state through a session with MeshCentral");
    let error = watcher.follow().await;
    watcher.session.close().await;
    Ended {
        was_up: true,
        error,
    }
}

struct Watcher<'a> {
    session: Session,
    cache: &'a Cache,
    /// A ping was sent and its pong has not come.
    ping_unanswered: bool,
    reads: Reads,
}

impl Watcher<'_> {
    /// Takes events and pings until the session ends, reads the states again after each round,
    /// and the system and network information the cache asks for.
    async fn follow(&mut self) -> Error {
        let mut next_ping = Instant::now() + PING;
        loop {
            if let Err(error) = self.start_reads().await {
                return error;
            }
            let give_up_at = self.reads.next_deadline();
            let give_up = give_up_at.unwrap_or(next_ping);
            tokio::select! {
                message = self.session.next() => match message {
                    Ok(message) => self.take(&message),
                    Err(error) => return error,
                },
                _ = tokio::time::sleep_until(next_ping) => {
                    if self.ping_unanswered {
                        return Error::Connection(anyhow::anyhow!(
                            "MeshCentral did not answer a ping within {} seconds",
                            PING.as_secs()
                        ));
                    }
                    if let Err(error) = self.session.send(&json!({"action": "ping"})).await {
                        return error;
                    }
                    self.ping_unanswered = true;
                    // From now: a read of the states may have held the tick back.
                    next_ping = Instant::now() + PING;
                }
                _ = self.cache.round_done.notified() => {
                    if let Err(error) = self.read_states().await {
                        return error;
                    }
                }
                _ = tokio::time::sleep_until(give_up), if give_up_at.is_some() => {
                    self.give_up_reads();
                }
            }
        }
    }

    /// Takes a message that is not the reply of a command waited for ([`take`]).
    fn take(&mut self, message: &Value) {
        take(
            self.cache,
            &mut self.ping_unanswered,
            &mut self.reads,
            message,
        );
    }

    /// Gives up the reads MeshCentral did not answer in time, which the next round makes again.
    fn give_up_reads(&mut self) {
        let seconds = self.session.timeout().as_secs();
        for read in self.reads.given_up(Instant::now()) {
            // The node's id alone: the reply may hold serial numbers. Once for each read until it
            // is answered, as a MeshCentral that never answers would otherwise say so of every
            // device at every round.
            let (node, action) = (&read.node, read.info.action());
            if self.reads.first_given_up(&read) {
                tracing::warn!(
                    node,
                    read = action,
                    timeout_seconds = seconds,
                    "{UNANSWERED}"
                );
            } else {
                tracing::debug!(
                    node,
                    read = action,
                    timeout_seconds = seconds,
                    "{UNANSWERED}"
                );
            }
            self.cache.unanswered(read);
        }
    }

    /// Sends the reads the cache asks for while fewer than [`READS_AT_ONCE`] are under way; one
    /// under way is held back until it ends.
    async fn start_reads(&mut self) -> Result<(), Error> {
        while self.reads.has_room() {
            let reads = &self.reads;
            let Some(read) = self.cache.next_read(|read| reads.is_under_way(read)) else {
                break;
            };
            self.session.send(&read.command()).await?;
            let give_up_at = Instant::now() + self.session.timeout();
            self.reads.started(read, give_up_at);
        }
        Ok(())
    }

    /// Reads the state of every device the account sees, then since when the offline ones are.
    async fn read_states(&mut self) -> Result<(), Error> {
        let timeout = self.session.timeout();
        let nodes = self
            .reply(json!({"action": "nodes"}))
            .await?
            .ok_or_else(|| {
                Error::Connection(anyhow::anyhow!(
                    "MeshCentral did not answer nodes within {} seconds",
                    timeout.as_secs()
                ))
            })?;
        self.cache.states(states_of(&nodes).map_err(Error::Answer)?);
        // MeshCentral 1.3.2 does not answer `lastconnects` when its database fails: the states
        // are then kept without since when the offline devices are, and a late answer is told
        // apart from the next one by its id.
        match self.reply(json!({"action": "lastconnects"})).await? {
            Some(times) => self.cache.last_connections(&times),
            None => tracing::warn!(
                timeout_seconds = timeout.as_secs(),
                "MeshCentral did not say in time since when the offline devices are"
            ),
        }
        Ok(())
    }

    /// Sends `command` and answers its reply, taking the events and pongs that come before it;
    /// none when it does not come within the session's timeout.
    async fn reply(&mut self, command: Value) -> Result<Option<Value>, Error> {
        let Watcher {
            session,
            cache,
            ping_unanswered,
            reads,
        } = self;
        session
            .request_taking(command, |message| {
                take(cache, ping_unanswered, reads, message)
            })
            .await
    }
}

/// An event goes to the cache, a pong answers the ping, and a device's system or network
/// information goes to the cache and ends its read; anything else is skipped.
fn take(cache: &Cache, ping_unanswered: &mut bool, reads: &mut Reads, message: &Value) {
    match message["action"].as_str() {
        Some("event") => cache.event(&message["event"], now()),
        Some("pong") => *ping_unanswered = false,
        Some(action) => {
            if let Some(info) = Info::of_action(action) {
                reads.answered(info, message);
                cache.reported(info, message);
            }
        }
        None => {}
    }
}

/// The reads of the devices' system and network information under way on the session, each with
/// when it is given up. MeshCentral 1.3.2 answers `getnetworkinfo` without the command's id
/// (`docs/research/meshcentral.md`, section 3): a reply is told by its action and the device it
/// names, which is why the same read is never under way twice.
#[derive(Debug, Default)]
struct Reads {
    under_way: HashMap<InfoRead, Instant>,
    /// The reads given up and not answered since, which the log has said so of.
    given_up_before: HashSet<InfoRead>,
}

impl Reads {
    /// Whether another may start.
    fn has_room(&self) -> bool {
        self.under_way.len() < READS_AT_ONCE
    }

    fn is_under_way(&self, read: &InfoRead) -> bool {
        self.under_way.contains_key(read)
    }

    /// `read` was sent, and is given up at `give_up_at`.
    fn started(&mut self, read: InfoRead, give_up_at: Instant) {
        self.under_way.insert(read, give_up_at);
    }

    /// MeshCentral's `reply` carrying `info` ends the read of the device it names, if under way.
    fn answered(&mut self, info: Info, reply: &Value) {
        if let Some(node) = reply["nodeid"].as_str() {
            let read = InfoRead::new(node, info);
            self.under_way.remove(&read);
            self.given_up_before.remove(&read);
        }
    }

    /// Whether `read`, just given up, is so for the first time since it was last answered.
    fn first_given_up(&mut self, read: &InfoRead) -> bool {
        self.given_up_before.insert(read.clone())
    }

    /// When the first read under way is to be given up; none when none is.
    fn next_deadline(&self) -> Option<Instant> {
        self.under_way.values().min().copied()
    }

    /// Ends the reads to be given up by `now`, and answers them, in the order of the devices' ids.
    fn given_up(&mut self, now: Instant) -> Vec<InfoRead> {
        let mut ended: Vec<InfoRead> = self
            .under_way
            .iter()
            .filter(|(_, give_up_at)| **give_up_at <= now)
            .map(|(read, _)| read.clone())
            .collect();
        for read in &ended {
            self.under_way.remove(read);
        }
        ended.sort_by(|a, b| (&a.node, a.info.action()).cmp(&(&b.node, b.info.action())));
        ended
    }
}

/// Now, in milliseconds since the Unix epoch, as MeshCentral writes times.
pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshcentral::Unsupported;

    fn ended(was_up: bool, error: Error) -> Ended {
        Ended { was_up, error }
    }

    fn unreachable() -> Error {
        Error::Connection(anyhow::anyhow!("connection refused"))
    }

    fn pauses(script: Vec<Ended>) -> Vec<Pause> {
        let mut backoff = Backoff::default();
        script
            .iter()
            .map(|e| pause_after(e, &mut backoff))
            .collect()
    }

    fn seconds(s: u64) -> Pause {
        Pause::For(Duration::from_secs(s))
    }

    #[test]
    fn out_of_reach_it_backs_off_from_1_second_doubling_up_to_5_minutes() {
        let mut script: Vec<Ended> = (0..10).map(|_| ended(false, unreachable())).collect();
        // Once up, a lost connection starts over.
        script.push(ended(true, unreachable()));
        assert_eq!(
            pauses(script),
            [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 1].map(seconds)
        );
    }

    #[test]
    fn a_session_meshcentral_closes_opens_again_with_the_backoff() {
        let closed = || Error::Closed {
            cause: "expired".into(),
            msg: String::new(),
        };
        assert_eq!(
            pauses(vec![
                ended(true, closed()),
                ended(false, closed()),
                ended(true, closed())
            ]),
            [1, 2, 1].map(seconds)
        );
    }

    #[test]
    fn after_a_refusal_it_waits_until_a_session_may_sign_in() {
        let script = vec![
            ended(false, unreachable()),
            ended(
                false,
                Error::Refused {
                    cause: "noauth".into(),
                    msg: String::new(),
                },
            ),
            ended(false, Error::Unsupported(Unsupported::Paging { max: 1 })),
            ended(true, Error::SecondFactorRequired),
            ended(
                false,
                Error::HeldBack {
                    until: Instant::now() + Duration::from_secs(60),
                    refusal: Box::new(Error::SecondFactorRequired),
                },
            ),
            ended(false, unreachable()),
        ];
        assert_eq!(
            pauses(script),
            [
                seconds(1),
                Pause::LoginAllowed,
                Pause::LoginAllowed,
                Pause::LoginAllowed,
                Pause::LoginAllowed,
                seconds(1)
            ]
        );
    }

    #[test]
    fn an_answer_it_cannot_read_waits_5_minutes() {
        assert_eq!(
            pauses(vec![ended(
                false,
                Error::Answer("nodes without a list".into())
            )]),
            [seconds(300)]
        );
    }

    fn read(node: &str, info: Info) -> InfoRead {
        InfoRead::new(node, info)
    }

    #[test]
    fn a_read_given_up_is_logged_once_until_it_is_answered() {
        let mut reads = Reads::default();
        let network = read("node//a", Info::Network);
        assert!(reads.first_given_up(&network));
        assert!(!reads.first_given_up(&network));
        assert!(reads.first_given_up(&read("node//b", Info::Network)));
        reads.answered(
            Info::Network,
            &json!({"action": "getnetworkinfo", "nodeid": "node//a"}),
        );
        assert!(reads.first_given_up(&network));
    }

    #[test]
    fn at_most_four_reads_are_under_way_each_until_answered_or_given_up() {
        let now = Instant::now();
        let mut reads = Reads::default();
        assert_eq!(reads.next_deadline(), None);
        for (n, node) in ["node//a", "node//b"].into_iter().enumerate() {
            let later = now + Duration::from_secs(10 + n as u64);
            reads.started(read(node, Info::System), later);
            reads.started(read(node, Info::Network), later);
        }
        assert!(!reads.has_room());
        assert!(reads.is_under_way(&read("node//a", Info::Network)));
        assert_eq!(reads.next_deadline(), Some(now + Duration::from_secs(10)));
        // A reply ends the read of the device it names, of what it carries; a refusal too.
        reads.answered(
            Info::System,
            &json!({"action": "getsysinfo", "nodeid": "node//a"}),
        );
        reads.answered(
            Info::Network,
            &json!({"action": "getnetworkinfo", "nodeid": "node//b", "noinfo": true}),
        );
        // A reply naming no device, or one not read, ends nothing.
        reads.answered(Info::Network, &json!({"action": "getnetworkinfo"}));
        reads.answered(
            Info::System,
            &json!({"action": "getsysinfo", "nodeid": "node//c"}),
        );
        assert!(reads.has_room());
        assert!(!reads.is_under_way(&read("node//a", Info::System)));
        assert!(reads.is_under_way(&read("node//a", Info::Network)));
        // Not before its time.
        assert_eq!(reads.given_up(now + Duration::from_secs(9)), []);
        assert_eq!(
            reads.given_up(now + Duration::from_secs(10)),
            [read("node//a", Info::Network)]
        );
        assert_eq!(
            reads.given_up(now + Duration::from_secs(60)),
            [read("node//b", Info::System)]
        );
        assert_eq!(reads.next_deadline(), None);
    }

    #[test]
    fn a_reply_of_system_or_network_information_goes_to_the_cache_and_ends_its_read() {
        let cache = Cache::new("https://remote.example.com/");
        cache.round(["node//x@y".to_owned()], []);
        cache.states([("node//x".to_owned(), crate::details::DeviceState::default())].into());
        cache.up();
        let mut reads = Reads::default();
        let give_up_at = Instant::now() + Duration::from_secs(10);
        reads.started(read("node//x", Info::System), give_up_at);
        let mut ping_unanswered = true;
        // Invented, in the shape of MeshCentral 1.3.2's.
        let reply = json!({"action": "getsysinfo", "nodeid": "node//x", "tag": "hd-3",
                           "time": 1_795_801_516_000_i64,
                           "hardware": {"windows": {"cpu": [{"Name": "Kestrel K3-2100"}]}}});
        take(&cache, &mut ping_unanswered, &mut reads, &reply);
        assert!(ping_unanswered);
        assert!(!reads.is_under_way(&read("node//x", Info::System)));
        let details = cache.details("node//x@y", now()).unwrap().unwrap();
        assert!(
            details
                .fields
                .iter()
                .any(|f| f.value["en"] == "Kestrel K3-2100"),
            "{details:?}"
        );
    }

    #[tokio::test]
    async fn the_cache_goes_down_when_the_session_stops() {
        let cache = Arc::new(Cache::new("https://remote.example.com/"));
        cache.round(["node//x@y".to_owned()], []);
        cache.states([("node//x".to_owned(), crate::details::DeviceState::default())].into());
        cache.up();
        assert!(
            cache
                .details("node//x@y", crate::watch::now())
                .unwrap()
                .is_some()
        );
        // Nothing answers there; the shutdown comes at once.
        let meshcentral = MeshCentral::new(
            "https://127.0.0.1:9/",
            None,
            crate::meshcentral::LoginToken {
                user: "~t:nobody".into(),
                password: "none".into(),
            },
            Duration::from_secs(1),
        )
        .unwrap();
        run_until(meshcentral, cache.clone(), async {}).await;
        assert!(cache.details("node//x@y", crate::watch::now()).is_err());
    }
}
