//! The core's clock, which limits are measured by and what happens on tickets is dated by: the
//! system's, or in tests one that moves only when told to, so that minutes, hours and days are
//! tested without waiting.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use time::OffsetDateTime;

/// The time that failed sign-ins and sessions are measured by, and how a slowed sign-in waits;
/// remote sessions are recorded and read by it too, and reads of live details end by it. So are
/// dated the opening of a ticket, what is written on it and its changes
/// (`ticket_history::instant_on`).
#[derive(Clone)]
pub struct Clock(ClockKind);

#[derive(Clone)]
enum ClockKind {
    System,
    #[cfg(test)]
    Test(std::sync::Arc<std::sync::Mutex<TestTime>>, Moved),
    /// The system's time moved on by what the test says has passed.
    #[cfg(test)]
    Shifted(std::sync::Arc<std::sync::Mutex<time::Duration>>, Moved),
}

/// Told each time a test moves its clock on, so that a deadline on it can pass.
#[cfg(test)]
type Moved = std::sync::Arc<tokio::sync::Notify>;

#[cfg(test)]
struct TestTime {
    now: time::OffsetDateTime,
    sleeps: Vec<Duration>,
}

impl Clock {
    pub fn system() -> Clock {
        Clock(ClockKind::System)
    }

    pub fn now(&self) -> OffsetDateTime {
        match &self.0 {
            ClockKind::System => OffsetDateTime::now_utc(),
            #[cfg(test)]
            ClockKind::Test(time, _) => time.lock().unwrap().now,
            #[cfg(test)]
            ClockKind::Shifted(by, _) => OffsetDateTime::now_utc() + *by.lock().unwrap(),
        }
    }

    /// Passes once `after` has passed by this clock from now: as the system's time goes by, or, on
    /// a test clock, once the test has moved it on that far, without waiting.
    pub fn deadline(&self, after: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        match &self.0 {
            ClockKind::System => Box::pin(tokio::time::sleep(after)),
            #[cfg(test)]
            ClockKind::Test(..) | ClockKind::Shifted(..) => {
                let (clock, at) = (self.clone(), self.now() + after);
                Box::pin(async move { clock.reaches(at).await })
            }
        }
    }

    pub async fn sleep(&self, duration: Duration) {
        match &self.0 {
            ClockKind::System => tokio::time::sleep(duration).await,
            #[cfg(test)]
            ClockKind::Test(time, moved) => {
                {
                    let mut time = time.lock().unwrap();
                    time.now += duration;
                    time.sleeps.push(duration);
                }
                moved.notify_waiters();
            }
            #[cfg(test)]
            ClockKind::Shifted(..) => self.advance(duration),
        }
    }
}

#[cfg(test)]
impl Clock {
    /// A clock that starts at a fixed time and moves only when told to or when an attempt waits;
    /// waiting takes no real time.
    pub fn test() -> Clock {
        Clock(ClockKind::Test(
            std::sync::Arc::new(std::sync::Mutex::new(TestTime {
                now: time::OffsetDateTime::from_unix_timestamp(1_772_442_000).unwrap(),
                sleeps: Vec::new(),
            })),
            Moved::default(),
        ))
    }

    /// A clock that keeps the system's time until told that some has passed, which takes no real
    /// time: for what the database's own clock also measures.
    pub fn shifted() -> Clock {
        Clock(ClockKind::Shifted(Default::default(), Moved::default()))
    }

    fn test_time(&self) -> std::sync::MutexGuard<'_, TestTime> {
        match &self.0 {
            ClockKind::Test(time, _) => time.lock().unwrap(),
            _ => panic!("not a test clock that starts at a fixed time"),
        }
    }

    pub fn advance(&self, by: Duration) {
        match &self.0 {
            ClockKind::Shifted(shift, _) => *shift.lock().unwrap() += by,
            _ => self.test_time().now += by,
        }
        if let ClockKind::Test(_, moved) | ClockKind::Shifted(_, moved) = &self.0 {
            moved.notify_waiters();
        }
    }

    /// Passes once this clock reads `at` or later: a test clock only when the test moves it on, a
    /// shifted one also as the system's time goes by.
    async fn reaches(&self, at: OffsetDateTime) {
        let (ClockKind::Test(_, moved) | ClockKind::Shifted(_, moved)) = &self.0 else {
            unreachable!("the system's clock waits with tokio")
        };
        loop {
            // Listening before reading the time, so that a move in between is not missed.
            let told = moved.notified();
            tokio::pin!(told);
            told.as_mut().enable();
            let left = at - self.now();
            if !left.is_positive() {
                return;
            }
            match &self.0 {
                ClockKind::Shifted(..) => {
                    tokio::select! {
                        () = told => {}
                        () = tokio::time::sleep(left.unsigned_abs()) => {}
                    }
                }
                _ => told.await,
            }
        }
    }

    /// Moves a clock that starts at a fixed time back, as when the system's clock is corrected.
    pub fn set_back(&self, by: Duration) {
        self.test_time().now -= by;
    }

    /// How long each slowed attempt waited, in order.
    pub fn sleeps(&self) -> Vec<Duration> {
        self.test_time().sleeps.clone()
    }
}
