//! One wait after a refusal for every session the add-on opens. Its rounds and its persistent
//! session each sign in to MeshCentral, which blocks a whole address range after 10 failed logins
//! in 10 minutes (`docs/research/meshcentral.md`, section 1): once MeshCentral refuses the login,
//! lets the account in without the second factor the domain requires, or the domain is one the
//! add-on does not work on, no session signs in again for 15 minutes, whichever of them asks.
//! Each is answered that it is held back, until when and by what refusal, and can wait for the
//! gate to open: at that time, or as soon as a session is let in.

use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tokio::time::Instant;

use crate::meshcentral::{Error, Unsupported};
use crate::schedule::AFTER_REFUSAL;

/// What holds the sessions back.
#[derive(Debug, Clone)]
enum Refusal {
    Refused { cause: String, msg: String },
    SecondFactorRequired,
    Unsupported(Unsupported),
}

impl Refusal {
    fn of(error: &Error) -> Option<Refusal> {
        match error {
            Error::Refused { cause, msg } => Some(Refusal::Refused {
                cause: cause.clone(),
                msg: msg.clone(),
            }),
            Error::SecondFactorRequired => Some(Refusal::SecondFactorRequired),
            Error::Unsupported(setting) => Some(Refusal::Unsupported(*setting)),
            _ => None,
        }
    }

    fn error(&self) -> Error {
        match self {
            Refusal::Refused { cause, msg } => Error::Refused {
                cause: cause.clone(),
                msg: msg.clone(),
            },
            Refusal::SecondFactorRequired => Error::SecondFactorRequired,
            Refusal::Unsupported(setting) => Error::Unsupported(*setting),
        }
    }
}

/// Shared by every copy of a [`MeshCentral`](crate::meshcentral::MeshCentral) and its sessions.
#[derive(Debug, Clone, Default)]
pub struct LoginGate {
    closed: Arc<Mutex<Option<(Instant, Refusal)>>>,
    /// Told when a session is let in, which opens the gate.
    opened: Arc<Notify>,
}

impl LoginGate {
    fn held(&self) -> std::sync::MutexGuard<'_, Option<(Instant, Refusal)>> {
        self.closed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Until when, and by what refusal, a new session is held back, for 15 minutes after
    /// MeshCentral answered it ([`Error::HeldBack`]); none when a session may sign in.
    pub fn closed(&self) -> Option<Error> {
        let held = self.held();
        match &*held {
            Some((until, refusal)) if Instant::now() < *until => Some(Error::HeldBack {
                until: *until,
                refusal: Box::new(refusal.error()),
            }),
            _ => None,
        }
    }

    /// How an attempt to open a session ended: a refusal closes the gate for 15 minutes, a
    /// session opens it, and anything else, such as MeshCentral out of reach, leaves it as it is.
    pub fn attempted<T>(&self, ended: &Result<T, Error>) {
        match ended {
            Ok(_) => {
                *self.held() = None;
                self.opened.notify_waiters();
            }
            Err(error) => self.refused(error),
        }
    }

    /// MeshCentral answered `error`: when it is a refusal, such as a missing second factor
    /// that a session learns of only after its login, the gate closes for 15 minutes.
    pub fn refused(&self, error: &Error) {
        if let Some(refusal) = Refusal::of(error) {
            *self.held() = Some((Instant::now() + AFTER_REFUSAL, refusal));
        }
    }

    /// Until the gate is open: at once when it is, else when its 15 minutes end or a session is
    /// let in, whichever comes first.
    pub async fn open(&self) {
        loop {
            let opened = self.opened.notified();
            tokio::pin!(opened);
            // Told from now on, so that a session let in after the look below is not missed.
            opened.as_mut().enable();
            let until = match &*self.held() {
                Some((until, _)) if Instant::now() < *until => *until,
                _ => return,
            };
            tokio::select! {
                _ = tokio::time::sleep_until(until) => return,
                _ = &mut opened => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn refused() -> Result<(), Error> {
        Err(Error::Refused {
            cause: "noauth".into(),
            msg: "noauth-2d".into(),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_holds_every_session_back_for_15_minutes() {
        let gate = LoginGate::default();
        let other = gate.clone();
        assert!(gate.closed().is_none());
        gate.attempted(&refused());
        let closed_at = Instant::now();
        tokio::time::advance(Duration::from_secs(15 * 60 - 1)).await;
        let Some(Error::HeldBack { until, refusal }) = other.closed() else {
            panic!("held back");
        };
        assert_eq!(until, closed_at + AFTER_REFUSAL);
        assert_eq!(refusal.to_string(), refused().unwrap_err().to_string());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(other.closed().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn an_unsupported_domain_or_a_missing_second_factor_holds_sessions_back_too() {
        for error in [
            Error::Unsupported(Unsupported::UrlKey),
            Error::SecondFactorRequired,
        ] {
            let gate = LoginGate::default();
            let shown = error.to_string();
            gate.refused(&error);
            let Some(Error::HeldBack { refusal, .. }) = gate.closed() else {
                panic!("held back by {shown}");
            };
            assert_eq!(refusal.to_string(), shown);
            gate.attempted(&Ok(()));
            assert!(gate.closed().is_none());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn meshcentral_out_of_reach_or_a_session_closed_holds_nothing_back() {
        let gate = LoginGate::default();
        let unreachable = Error::Connection(anyhow::anyhow!("refused"));
        gate.refused(&unreachable);
        gate.refused(&Error::Closed {
            cause: "expired".into(),
            msg: String::new(),
        });
        assert!(gate.closed().is_none());
        // Nor does it end a refusal's wait.
        gate.attempted(&refused());
        gate.attempted::<()>(&Err(unreachable));
        assert!(gate.closed().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_the_gate_ends_when_its_15_minutes_do() {
        let gate = LoginGate::default();
        let started = Instant::now();
        gate.open().await;
        assert_eq!(started.elapsed(), Duration::ZERO);
        gate.attempted(&refused());
        gate.open().await;
        assert_eq!(started.elapsed(), AFTER_REFUSAL);
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_the_gate_ends_as_soon_as_a_session_is_let_in() {
        let gate = LoginGate::default();
        gate.attempted(&refused());
        let started = Instant::now();
        let waiting = tokio::spawn({
            let gate = gate.clone();
            async move { gate.open().await }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        gate.attempted(&Ok(()));
        waiting.await.unwrap();
        assert_eq!(started.elapsed(), Duration::from_secs(60));
    }
}
