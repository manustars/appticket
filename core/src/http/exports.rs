//! The files the core makes for agents to save, which are held whole in memory: how many there are at
//! once, and for how long one waits for its reader.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use futures_util::stream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::timeout;

use super::ApiError;
use crate::error::Result;
use crate::statistics::took_too_long;

/// The bytes handed over at a time.
const PIECE: usize = 64 * 1024;

/// The turns that exports take: few, so that the core stays within the memory it is given and the other
/// requests find connections to the database.
#[derive(Clone)]
pub struct Exports {
    turns: Arc<Semaphore>,
    limits: Limits,
}

#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// How many exports are made or read at once.
    pub(super) at_once: usize,
    /// How long one waits for its turn.
    pub(super) wait: Duration,
    /// How long making one may take, a database that no longer answers included.
    pub(super) made: Duration,
    /// How long the reader may take none of the file, and how long all of it may take, before the turn
    /// goes to another.
    pub(super) stalled: Duration,
    pub(super) whole: Duration,
}

impl Default for Exports {
    fn default() -> Exports {
        Exports::with(Limits {
            at_once: 2,
            wait: Duration::from_secs(30),
            made: Duration::from_secs(3 * 60),
            stalled: Duration::from_secs(30),
            whole: Duration::from_secs(5 * 60),
        })
    }
}

impl Exports {
    pub(super) fn with(limits: Limits) -> Exports {
        Exports {
            turns: Arc::new(Semaphore::new(limits.at_once)),
            limits,
        }
    }

    /// Waits for a turn, to be taken before anything else the export needs.
    pub(super) async fn turn(&self) -> std::result::Result<Turn, ApiError> {
        match timeout(self.limits.wait, self.turns.clone().acquire_owned()).await {
            Ok(turn) => Ok(Turn {
                _turn: turn?,
                limits: self.limits,
            }),
            Err(_) => Err(ApiError::TooManyExports),
        }
    }
}

/// An export's turn, which ends when this is dropped.
pub(super) struct Turn {
    _turn: OwnedSemaphorePermit,
    limits: Limits,
}

impl Turn {
    /// How long the database may take over the file: less than the making as a whole, so that its query
    /// ends there before nobody waits for it any more.
    pub(super) fn for_the_database(&self) -> Duration {
        self.limits.made * 9 / 10
    }

    /// The file that `making` ends with, unless it takes too long, whatever it waits for.
    pub(super) async fn make<T>(&self, making: impl Future<Output = Result<T>>) -> Result<T> {
        match timeout(self.limits.made, making).await {
            Ok(made) => made,
            Err(_) => took_too_long(),
        }
    }

    /// The body that hands `file` over. The turn ends with the last of it, when the reader goes away, or
    /// when they take too long: the body then ends in an error, never as if it were whole.
    pub(super) fn hand_over(self, file: Vec<u8>) -> Body {
        let (pieces, taken) = mpsc::channel(1);
        let left = file.len();
        tokio::spawn(async move {
            let limits = self.limits;
            let all = async {
                for piece in file.chunks(PIECE) {
                    // A copy, so that a piece nobody takes keeps no more than itself.
                    let sent = pieces.send(Bytes::copy_from_slice(piece));
                    if !matches!(timeout(limits.stalled, sent).await, Ok(Ok(()))) {
                        return;
                    }
                }
            };
            // Either way what is left of the file goes with the turn.
            let _ = timeout(limits.whole, all).await;
            drop(self);
        });
        Body::from_stream(stream::try_unfold(
            (taken, left),
            |(mut taken, left)| async move {
                match taken.recv().await {
                    Some(piece) => {
                        let left = left - piece.len();
                        Ok(Some((piece, (taken, left))))
                    }
                    None if left == 0 => Ok(None),
                    None => Err(io::Error::other("the file was not read in time")),
                }
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As when the database's host is gone, and nothing says so.
    #[tokio::test]
    async fn making_that_never_ends_is_given_up() {
        let exports = Exports::with(Limits {
            at_once: 1,
            wait: Duration::ZERO,
            made: Duration::from_millis(10),
            stalled: Duration::from_secs(600),
            whole: Duration::from_secs(600),
        });
        let turn = exports.turn().await.ok().unwrap();
        let made = turn.make(std::future::pending::<Result<()>>()).await;
        let why = made.unwrap_err().to_string();
        assert!(why.starts_with("the file took longer to make"), "{why}");
        drop(turn);
        assert!(exports.turn().await.is_ok());
    }
}
