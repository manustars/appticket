//! One wait after a refusal for every session the add-on opens. Its rounds and its persistent
//! session each sign in to MeshCentral, which blocks a whole address range after 10 failed logins
//! in 10 minutes (`docs/research/meshcentral.md`, section 1): once MeshCentral refuses the login
//! or the domain is one the add-on does not work on, no session tries again for 15 minutes,
//! whichever of them asks, and each is answered the refusal that holds them back.

use std::sync::{Arc, Mutex};

use tokio::time::Instant;

use crate::meshcentral::{Error, Unsupported};
use crate::schedule::AFTER_REFUSAL;

/// What holds the sessions back.
#[derive(Debug, Clone)]
enum Refusal {
    Refused { cause: String, msg: String },
    Unsupported(Unsupported),
}

impl Refusal {
    fn of(error: &Error) -> Option<Refusal> {
        match error {
            Error::Refused { cause, msg } => Some(Refusal::Refused {
                cause: cause.clone(),
                msg: msg.clone(),
            }),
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
            Refusal::Unsupported(setting) => Error::Unsupported(*setting),
        }
    }
}

/// Shared by every copy of a [`MeshCentral`](crate::meshcentral::MeshCentral).
#[derive(Debug, Clone, Default)]
pub struct LoginGate(Arc<Mutex<Option<(Instant, Refusal)>>>);

impl LoginGate {
    fn held(&self) -> std::sync::MutexGuard<'_, Option<(Instant, Refusal)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The refusal that holds a new session back, for 15 minutes after MeshCentral answered it;
    /// none when a session may sign in.
    pub fn closed(&self) -> Option<Error> {
        let held = self.held();
        match &*held {
            Some((until, refusal)) if Instant::now() < *until => Some(refusal.error()),
            _ => None,
        }
    }

    /// How an attempt to open a session ended: a refusal closes the gate for 15 minutes, a
    /// session opens it, and anything else, such as MeshCentral out of reach, leaves it as it is.
    pub fn attempted<T>(&self, ended: &Result<T, Error>) {
        match ended {
            Ok(_) => *self.held() = None,
            Err(error) => {
                if let Some(refusal) = Refusal::of(error) {
                    *self.held() = Some((Instant::now() + AFTER_REFUSAL, refusal));
                }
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
        tokio::time::advance(Duration::from_secs(15 * 60 - 1)).await;
        let held = other.closed().expect("held back");
        assert_eq!(
            held.to_string(),
            Error::Refused {
                cause: "noauth".into(),
                msg: "noauth-2d".into(),
            }
            .to_string()
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(other.closed().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn an_unsupported_domain_holds_sessions_back_too_and_a_session_opens_the_gate() {
        let gate = LoginGate::default();
        gate.attempted::<()>(&Err(Error::Unsupported(Unsupported::UrlKey)));
        assert!(matches!(
            gate.closed(),
            Some(Error::Unsupported(Unsupported::UrlKey))
        ));
        gate.attempted(&Ok(()));
        assert!(gate.closed().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn meshcentral_out_of_reach_holds_nothing_back() {
        let gate = LoginGate::default();
        gate.attempted::<()>(&Err(Error::Connection(anyhow::anyhow!("refused"))));
        assert!(gate.closed().is_none());
        // Nor does it end a refusal's wait.
        gate.attempted(&refused());
        gate.attempted::<()>(&Err(Error::Connection(anyhow::anyhow!("refused"))));
        assert!(gate.closed().is_some());
    }
}
