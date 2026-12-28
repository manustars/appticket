//! The what-ifs of the SLAs being edited, which are asked again at each pause in the typing: how many
//! the core counts at once, for how long, and only while somebody waits for the answer.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::time::timeout;

use super::ApiError;
use crate::error::Result;
use crate::statistics::GivenUp;

/// The turns that what-ifs take: few, so that the other requests find connections to the database and
/// threads to count on.
#[derive(Clone)]
pub struct WhatIfs {
    turns: Arc<Semaphore>,
    limits: Limits,
}

#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// How many are counted at once.
    pub(super) at_once: usize,
    /// How long one waits for its turn.
    pub(super) wait: Duration,
    /// How long counting one may take, a database that no longer answers included.
    pub(super) counted: Duration,
}

impl Default for WhatIfs {
    fn default() -> WhatIfs {
        WhatIfs::with(Limits {
            at_once: 2,
            wait: Duration::from_secs(10),
            counted: Duration::from_secs(20),
        })
    }
}

/// Says that a count is of no use any more when it is dropped: with the request, when who asked has
/// gone away, or when the count took too long.
struct GivesUp(GivenUp);

impl Drop for GivesUp {
    fn drop(&mut self) {
        self.0.give_up();
    }
}

impl WhatIfs {
    pub(super) fn with(limits: Limits) -> WhatIfs {
        WhatIfs {
            turns: Arc::new(Semaphore::new(limits.at_once)),
            limits,
        }
    }

    /// What `counting` ends with, once its turn comes. It is given how long the database may take over
    /// a query, less than the whole, so that one ends there before nobody waits for it; and what tells
    /// it that it is given up, at which it is to end with nothing.
    ///
    /// The turn lasts as long as the counting, also when the request has gone away: the database goes on
    /// with a query of one, and those nobody waits for would add up.
    pub(super) async fn count<T, F>(
        &self,
        counting: impl FnOnce(Duration, GivenUp) -> F,
    ) -> std::result::Result<T, ApiError>
    where
        T: Send + 'static,
        F: Future<Output = Result<Option<T>>> + Send + 'static,
    {
        let Limits { wait, counted, .. } = self.limits;
        // Before a connection to the database, which it would keep from the others while it waits.
        let Ok(turn) = timeout(wait, self.turns.clone().acquire_owned()).await else {
            return Err(ApiError::TooManyWhatIfs);
        };
        let turn = turn?;
        let given_up = GivenUp::default();
        let _with_the_request = GivesUp(given_up.clone());
        let counting = counting(counted * 9 / 10, given_up.clone());
        let answer = tokio::spawn(async move {
            let _turn = turn;
            let _with_the_count = GivesUp(given_up);
            timeout(counted, counting).await
        });
        match answer.await? {
            Ok(answer) => answer?.ok_or(ApiError::WhatIfTooLong),
            Err(_) => Err(ApiError::WhatIfTooLong),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(600);

    fn one_at_once(counted: Duration) -> WhatIfs {
        WhatIfs::with(Limits {
            at_once: 1,
            wait: Duration::ZERO,
            counted,
        })
    }

    /// Whether a count finds a turn at once.
    async fn has_a_turn(what_ifs: &WhatIfs) -> bool {
        match what_ifs.count(async |_, _| Ok(Some(()))).await {
            Ok(()) => true,
            Err(ApiError::TooManyWhatIfs) => false,
            Err(_) => panic!("a count ended in another error"),
        }
    }

    /// Who asked goes away: the count is told, and until it ends its turn is taken.
    #[tokio::test]
    async fn a_count_nobody_waits_for_is_told_and_keeps_its_turn_until_it_ends() {
        let what_ifs = one_at_once(LONG);
        let (tell, told) = tokio::sync::oneshot::channel();
        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let asked = what_ifs.count(async move |_, given_up| {
            let _ = tell.send(given_up);
            let _ = ended.await;
            Ok(Some(()))
        });
        let given_up = tokio::select! {
            _ = asked => panic!("the count has not ended"),
            given_up = told => given_up.unwrap(),
        };
        assert!(given_up.is_given_up());
        assert!(!has_a_turn(&what_ifs).await);
        end.send(()).unwrap();
        while !has_a_turn(&what_ifs).await {
            tokio::task::yield_now().await;
        }
    }

    /// As when the database's host is gone, and nothing says so.
    #[tokio::test]
    async fn a_count_that_never_ends_is_given_up() {
        let what_ifs = one_at_once(Duration::from_millis(10));
        let (tell, told) = tokio::sync::oneshot::channel();
        let answer = what_ifs
            .count(async move |_, given_up| {
                let _ = tell.send(given_up);
                std::future::pending::<Result<Option<()>>>().await
            })
            .await;
        assert!(matches!(answer, Err(ApiError::WhatIfTooLong)));
        assert!(told.await.unwrap().is_given_up());
        assert!(has_a_turn(&what_ifs).await);
    }
}
