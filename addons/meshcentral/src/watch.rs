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
//! When the session ends, the cache is down at once, so the live details are unavailable rather
//! than stale, and the session opens again: after 1 second when MeshCentral cannot be reached,
//! then twice as long each time up to 5 minutes, and after 15 minutes when it refuses the login
//! or the domain is one the add-on does not work on, which every session of the add-on waits out
//! together ([`crate::gate`]).

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::details::{Cache, states_of};
use crate::meshcentral::{Error, MeshCentral, Session};
use crate::schedule::{AFTER_REFUSAL, FIRST_BACKOFF, LONGEST_BACKOFF};

/// Time between two pings; one not answered by the next means the connection is lost.
pub const PING: Duration = Duration::from_secs(30);

/// How a session ended.
#[derive(Debug)]
pub struct Ended {
    /// It read the devices' states and was up.
    pub was_up: bool,
    pub error: Error,
}

/// The wait before opening the session again after it ended with `error`, from `backoff`, the
/// wait after MeshCentral could not be reached the time before, if it could not then either; a
/// session that was up starts the backoff over.
pub fn wait_after(ended: &Ended, backoff: &mut Option<Duration>) -> Duration {
    if ended.was_up {
        *backoff = None;
    }
    match ended.error {
        Error::Connection(_) => {
            let wait = backoff.map_or(FIRST_BACKOFF, |last| (last * 2).min(LONGEST_BACKOFF));
            *backoff = Some(wait);
            wait
        }
        Error::Refused { .. }
        | Error::Unsupported(_)
        | Error::SecondFactorRequired
        | Error::Closed { .. } => {
            *backoff = None;
            AFTER_REFUSAL
        }
        Error::Answer(_) => {
            *backoff = None;
            LONGEST_BACKOFF
        }
    }
}

/// Keeps the session open, and the cache up to date through it, until `shutdown` comes.
pub async fn run_until(
    meshcentral: MeshCentral,
    cache: Arc<Cache>,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    let mut backoff = None;
    loop {
        let ended = tokio::select! {
            ended = watch(&meshcentral, &cache) => ended,
            _ = &mut shutdown => {
                cache.down();
                return;
            }
        };
        cache.down();
        let wait = wait_after(&ended, &mut backoff);
        tracing::warn!(
            error = format!("{:#}", ended.error),
            retry_seconds = wait.as_secs(),
            "the session that keeps the devices' live state ended: their live details are \
             unavailable until it is open again"
        );
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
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
}

impl Watcher<'_> {
    /// Takes events and pings until the session ends, and reads the states again after each
    /// round.
    async fn follow(&mut self) -> Error {
        let mut next_ping = Instant::now() + PING;
        loop {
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
            }
        }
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
        // are then kept without since when the offline devices are.
        match self.reply(json!({"action": "lastconnects"})).await? {
            Some(times) => self.cache.last_connections(&times),
            None => tracing::warn!(
                timeout_seconds = timeout.as_secs(),
                "MeshCentral did not say in time since when the offline devices are"
            ),
        }
        Ok(())
    }

    /// Sends `command` and answers its reply, the next message with its `action`, taking the
    /// events and pongs that come before it; none when it does not come within the session's
    /// timeout.
    async fn reply(&mut self, mut command: Value) -> Result<Option<Value>, Error> {
        command["responseid"] = json!("hd-live");
        let action = command["action"].as_str().unwrap_or_default().to_owned();
        self.session.send(&command).await?;
        let deadline = Instant::now() + self.session.timeout();
        loop {
            let Ok(message) = tokio::time::timeout_at(deadline, self.session.next()).await else {
                return Ok(None);
            };
            let message = message?;
            if message["action"]
                .as_str()
                .is_some_and(|got| got.eq_ignore_ascii_case(&action))
            {
                return Ok(Some(message));
            }
            self.take(&message);
        }
    }

    /// An event goes to the cache, a pong answers the ping; anything else is skipped.
    fn take(&mut self, message: &Value) {
        match message["action"].as_str() {
            Some("event") => self.cache.event(&message["event"], now()),
            Some("pong") => self.ping_unanswered = false,
            _ => {}
        }
    }
}

/// Now, in milliseconds since the Unix epoch, as MeshCentral writes times.
fn now() -> i64 {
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

    fn waits(script: Vec<Ended>) -> Vec<u64> {
        let mut backoff = None;
        script
            .iter()
            .map(|e| wait_after(e, &mut backoff).as_secs())
            .collect()
    }

    #[test]
    fn out_of_reach_it_backs_off_from_1_second_doubling_up_to_5_minutes() {
        let mut script: Vec<Ended> = (0..10).map(|_| ended(false, unreachable())).collect();
        // Once up, a lost connection starts over.
        script.push(ended(true, unreachable()));
        assert_eq!(waits(script), [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 1]);
    }

    #[test]
    fn a_refusal_or_an_unsupported_domain_waits_15_minutes() {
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
            ended(false, Error::SecondFactorRequired),
            ended(
                true,
                Error::Closed {
                    cause: "noauth".into(),
                    msg: String::new(),
                },
            ),
            ended(false, unreachable()),
        ];
        assert_eq!(waits(script), [1, 900, 900, 900, 900, 1]);
    }

    #[test]
    fn an_answer_it_cannot_read_waits_5_minutes() {
        assert_eq!(
            waits(vec![ended(
                false,
                Error::Answer("nodes without a list".into())
            )]),
            [300]
        );
    }
}
