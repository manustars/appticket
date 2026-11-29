//! When the add-on runs its rounds. After a round that ends well, or fails on something other
//! than MeshCentral, the next comes after the interval. When MeshCentral cannot be reached, or
//! closes a session it had let in, the add-on tries again after 1 second, then twice as long each
//! time, up to 5 minutes. When it refuses the login, lets the account in without the second
//! factor the domain requires, or the domain is one the add-on does not work on, the add-on tries
//! again only after 15 minutes: MeshCentral blocks a whole address range after 10 failed logins
//! in 10 minutes (`docs/research/meshcentral.md`, section 1), which would lock out every client
//! at the add-on's address. That wait is one for the rounds and the persistent session together
//! ([`crate::gate`]): a round held back by a refusal the session met waits until it ends. Each
//! round opens its own session, which is where an unsupported domain is told apart, so no round
//! of any kind runs against one. [`Wait::after`] tells these waits apart for the rounds and the
//! persistent session alike.

use std::future::Future;
use std::time::Duration;

use futures_util::FutureExt;
use tokio::time::Instant;

use crate::meshcentral::Error;
use crate::sync::Round;

/// The wait after MeshCentral refused the add-on.
pub const AFTER_REFUSAL: Duration = Duration::from_secs(15 * 60);
/// The first wait after MeshCentral could not be reached.
pub const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait after MeshCentral could not be reached.
pub const LONGEST_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// What a failure calls for before MeshCentral is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    /// MeshCentral cannot be reached, or closed a session it had let in: the backoff.
    Backoff,
    /// It refused the login, wants a second factor, or the domain is unsupported: 15 minutes.
    Refusal,
    /// An earlier refusal holds every session back until then.
    HeldBack(Instant),
    /// It answered what the add-on cannot read, or the failure is not MeshCentral's.
    Other,
}

impl Wait {
    /// What `error`, of a round or of the persistent session, calls for.
    pub(crate) fn after(error: Option<&Error>) -> Wait {
        match error {
            Some(Error::Connection(_) | Error::Closed { .. }) => Wait::Backoff,
            Some(Error::Refused { .. } | Error::SecondFactorRequired | Error::Unsupported(_)) => {
                Wait::Refusal
            }
            Some(Error::HeldBack { until, .. }) => Wait::HeldBack(*until),
            Some(Error::Answer(_)) | None => Wait::Other,
        }
    }
}

/// The waits after MeshCentral could not be reached, one after the other: 1 second, then twice
/// as long each time, up to 5 minutes, until [`Backoff::reset`].
#[derive(Debug, Default)]
pub(crate) struct Backoff(Option<Duration>);

impl Backoff {
    pub(crate) fn next(&mut self) -> Duration {
        let wait = self
            .0
            .map_or(FIRST_BACKOFF, |last| (last * 2).min(LONGEST_BACKOFF));
        self.0 = Some(wait);
        wait
    }

    pub(crate) fn reset(&mut self) {
        self.0 = None;
    }
}

/// Runs the rounds as [`run`] does until `shutdown` comes: a round in progress finishes, and the
/// shutdown ends only the waits between rounds, the interval, the backoff and the wait after a
/// refusal alike. The interval counts from the end of a round.
pub async fn run_until<R, RF>(interval: Duration, round: R, shutdown: impl Future<Output = ()>)
where
    R: FnMut() -> RF,
    RF: Future<Output = anyhow::Result<Round>>,
{
    let shutdown = shutdown.boxed_local().shared();
    run(interval, round, |wait| {
        let shutdown = shutdown.clone();
        async move {
            tokio::select! {
                _ = tokio::time::sleep(wait) => true,
                _ = shutdown => false,
            }
        }
    })
    .await;
}

/// Runs `round` now and again, logging how each ended, with the waits above in between, each
/// through `sleep`, which answers whether to go on.
pub async fn run<R, RF, S, SF>(interval: Duration, mut round: R, mut sleep: S)
where
    R: FnMut() -> RF,
    RF: Future<Output = anyhow::Result<Round>>,
    S: FnMut(Duration) -> SF,
    SF: Future<Output = bool>,
{
    let refusal_minutes = AFTER_REFUSAL.as_secs() / 60;
    let mut backoff = Backoff::default();
    loop {
        let ended = round().await;
        let wait = match &ended {
            Ok(round) => {
                backoff.reset();
                tracing::info!(?round, "round done");
                interval
            }
            Err(e) => {
                let error = e.downcast_ref::<Error>();
                let wait = Wait::after(error);
                if wait != Wait::Backoff {
                    backoff.reset();
                }
                match wait {
                    Wait::Backoff => {
                        let wait = backoff.next();
                        tracing::error!(
                            error = format!("{e:#}"),
                            retry_seconds = wait.as_secs(),
                            "MeshCentral cannot be reached; the name list, the assets and the \
                             conflicts stay as they were"
                        );
                        wait
                    }
                    Wait::Refusal if matches!(error, Some(Error::Unsupported(_))) => {
                        tracing::error!(
                            error = format!("{e:#}"),
                            "the MeshCentral domain is unsupported: no round runs until it \
                             changes; the add-on looks again in {refusal_minutes} minutes"
                        );
                        AFTER_REFUSAL
                    }
                    Wait::Refusal => {
                        tracing::error!(
                            error = format!("{e:#}"),
                            "MeshCentral refused the add-on: fix what the error says; it tries \
                             again in {refusal_minutes} minutes, no sooner, since MeshCentral \
                             blocks an address after too many failed logins"
                        );
                        AFTER_REFUSAL
                    }
                    Wait::HeldBack(until) => {
                        let wait = until.saturating_duration_since(Instant::now());
                        tracing::error!(
                            error = format!("{e:#}"),
                            retry_seconds = wait.as_secs(),
                            "MeshCentral refused the add-on a short while ago: no round runs \
                             until the add-on may sign in again"
                        );
                        wait
                    }
                    Wait::Other => {
                        tracing::error!(
                            error = format!("{e:#}"),
                            "round stopped before retiring any asset"
                        );
                        interval
                    }
                }
            }
        };
        if !sleep(wait).await {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use anyhow::Context;

    use super::*;
    use crate::meshcentral::Unsupported;

    const INTERVAL: Duration = Duration::from_secs(5 * 60);

    /// What each round ends with.
    #[derive(Clone, Copy)]
    enum Ends {
        Done,
        Refused(&'static str),
        SecondFactor,
        Unsupported,
        Closed,
        /// Held back by a refusal, for another 10 minutes.
        HeldBack,
        Unreachable,
        Unreadable,
    }

    fn ended(ends: Ends) -> anyhow::Result<Round> {
        let error = match ends {
            Ends::Done => return Ok(Round::default()),
            Ends::Refused(cause) => Error::Refused {
                cause: cause.into(),
                msg: String::new(),
            },
            Ends::SecondFactor => Error::SecondFactorRequired,
            Ends::Unsupported => Error::Unsupported(Unsupported::UrlKey),
            Ends::Closed => Error::Closed {
                cause: "noauth".into(),
                msg: String::new(),
            },
            Ends::HeldBack => Error::HeldBack {
                until: tokio::time::Instant::now() + Duration::from_secs(600),
                refusal: Box::new(Error::Refused {
                    cause: "noauth".into(),
                    msg: String::new(),
                }),
            },
            Ends::Unreachable => Error::Connection(anyhow::anyhow!("connection refused")),
            Ends::Unreadable => Error::Answer("meshes without a list".into()),
        };
        // As the round gives it, with what it was doing around it.
        Err(error).context("reading MeshCentral's device groups")
    }

    /// The waits between the rounds, which end as `script` says, one after the other.
    async fn waits(script: &[Ends]) -> Vec<u64> {
        let script = RefCell::new(script.iter().copied().collect::<VecDeque<_>>());
        let waits = RefCell::new(Vec::new());
        run(
            INTERVAL,
            || {
                let ends = script.borrow_mut().pop_front().expect("a round too many");
                async move { ended(ends) }
            },
            |wait| {
                waits.borrow_mut().push(wait.as_secs());
                let more = !script.borrow().is_empty();
                async move { more }
            },
        )
        .await;
        waits.into_inner()
    }

    #[tokio::test]
    async fn after_a_round_done_the_next_comes_after_the_interval() {
        assert_eq!(waits(&[Ends::Done, Ends::Done]).await, [300, 300]);
    }

    #[tokio::test]
    async fn a_refused_login_is_tried_again_no_sooner_than_15_minutes_later() {
        let refusals = [
            Ends::Refused("noauth"),
            Ends::Refused("banned"),
            Ends::Refused("notools"),
            Ends::Refused("expired"),
            Ends::Refused("a cause of a later version"),
            Ends::SecondFactor,
            Ends::Done,
        ];
        assert_eq!(waits(&refusals).await, [900, 900, 900, 900, 900, 900, 300]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_round_held_back_by_an_earlier_refusal_waits_only_until_it_ends() {
        assert_eq!(waits(&[Ends::HeldBack, Ends::Done]).await, [600, 300]);
    }

    #[tokio::test]
    async fn a_session_meshcentral_closed_is_tried_again_with_the_backoff() {
        assert_eq!(
            waits(&[Ends::Closed, Ends::Closed, Ends::Done]).await,
            [1, 2, 300]
        );
    }

    #[tokio::test]
    async fn on_an_unsupported_domain_no_round_runs_but_one_attempt_every_15_minutes() {
        assert_eq!(
            waits(&[Ends::Unsupported, Ends::Unsupported]).await,
            [900, 900]
        );
    }

    #[tokio::test]
    async fn network_errors_back_off_from_1_second_doubling_up_to_5_minutes() {
        let mut script = vec![Ends::Unreachable; 11];
        script.extend([Ends::Done, Ends::Unreachable]);
        assert_eq!(
            waits(&script).await,
            [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300, 300, 1]
        );
    }

    #[tokio::test]
    async fn a_refusal_or_another_failure_starts_the_backoff_over() {
        let script = [
            Ends::Unreachable,
            Ends::Unreachable,
            Ends::Refused("noauth"),
            Ends::Unreachable,
            Ends::Unreachable,
            Ends::Unreadable,
            Ends::Unreachable,
        ];
        assert_eq!(waits(&script).await, [1, 2, 900, 1, 2, 300, 1]);
    }

    /// Runs rounds that each take `takes` and end as `ends`, until a shutdown `after` the start;
    /// answers how many rounds started and finished, and when it returned.
    async fn shut_down(takes: u64, ends: Ends, after: u64) -> (u32, u32, Duration) {
        let started = Cell::new(0);
        let finished = Cell::new(0);
        let begun = tokio::time::Instant::now();
        run_until(
            INTERVAL,
            || {
                started.set(started.get() + 1);
                let finished = &finished;
                async move {
                    tokio::time::sleep(Duration::from_secs(takes)).await;
                    finished.set(finished.get() + 1);
                    ended(ends)
                }
            },
            tokio::time::sleep(Duration::from_secs(after)),
        )
        .await;
        (started.get(), finished.get(), begun.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_shutdown_lets_the_round_in_progress_finish_then_ends_the_wait() {
        assert_eq!(
            shut_down(10, Ends::Done, 5).await,
            (1, 1, Duration::from_secs(10))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_shutdown_ends_the_wait_after_a_refusal_or_a_network_error() {
        assert_eq!(
            shut_down(0, Ends::Refused("noauth"), 60).await,
            (1, 1, Duration::from_secs(60))
        );
        // Waits of 1, 2 and 4 seconds after the first three; the shutdown comes in the fourth.
        assert_eq!(
            shut_down(0, Ends::Unreachable, 10).await,
            (4, 4, Duration::from_secs(10))
        );
    }
}
