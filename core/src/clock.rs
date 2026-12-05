//! The time that limits are measured by: the system's, or in tests one that moves only when told
//! to, so that limits of minutes and hours are tested without waiting.

use std::time::Duration;

use time::OffsetDateTime;

/// The time that failed sign-ins and sessions are measured by, and how a slowed sign-in waits;
/// remote sessions are recorded and read by it too.
#[derive(Clone)]
pub struct Clock(ClockKind);

#[derive(Clone)]
enum ClockKind {
    System,
    #[cfg(test)]
    Test(std::sync::Arc<std::sync::Mutex<TestTime>>),
    /// The system's time moved on by what the test says has passed.
    #[cfg(test)]
    Shifted(std::sync::Arc<std::sync::Mutex<time::Duration>>),
}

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
            ClockKind::Test(time) => time.lock().unwrap().now,
            #[cfg(test)]
            ClockKind::Shifted(by) => OffsetDateTime::now_utc() + *by.lock().unwrap(),
        }
    }

    pub async fn sleep(&self, duration: Duration) {
        match &self.0 {
            ClockKind::System => tokio::time::sleep(duration).await,
            #[cfg(test)]
            ClockKind::Test(time) => {
                let mut time = time.lock().unwrap();
                time.now += duration;
                time.sleeps.push(duration);
            }
            #[cfg(test)]
            ClockKind::Shifted(_) => self.advance(duration),
        }
    }
}

#[cfg(test)]
impl Clock {
    /// A clock that starts at a fixed time and moves only when told to or when an attempt waits;
    /// waiting takes no real time.
    pub fn test() -> Clock {
        Clock(ClockKind::Test(std::sync::Arc::new(std::sync::Mutex::new(
            TestTime {
                now: time::OffsetDateTime::from_unix_timestamp(1_772_442_000).unwrap(),
                sleeps: Vec::new(),
            },
        ))))
    }

    /// A clock that keeps the system's time until told that some has passed, which takes no real
    /// time: for what the database's own clock also measures.
    pub fn shifted() -> Clock {
        Clock(ClockKind::Shifted(Default::default()))
    }

    fn test_time(&self) -> std::sync::MutexGuard<'_, TestTime> {
        match &self.0 {
            ClockKind::Test(time) => time.lock().unwrap(),
            _ => panic!("not a test clock that starts at a fixed time"),
        }
    }

    pub fn advance(&self, by: Duration) {
        match &self.0 {
            ClockKind::Shifted(shift) => *shift.lock().unwrap() += by,
            _ => self.test_time().now += by,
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
