//! Limits on failed sign-ins (docs/domain-rules.md, "Signing in"): repeated failures for an
//! account or from an address are slowed, then refused for a while. Requests for links to sign in
//! to the portal are limited the same way, with the same settings, but counted apart; and the links
//! they send to addresses of a registered domain that lead to no requester yet are limited per
//! domain (docs/domain-rules.md, "Portal").

use std::future::Future;
use std::net::IpAddr;
use std::time::Duration;

use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::advisory_locks;
use crate::clock::Clock;

/// The limits, with the clock they are measured by.
#[derive(Clone)]
pub struct SignInLimits {
    /// Failures within the window after which attempts are slowed.
    failures: u32,
    window: time::Duration,
    /// Links to sign in to the portal sent within the window to addresses of one registered domain
    /// that lead to no requester yet, after which no more are sent.
    links_per_domain: u32,
    clock: Clock,
}

/// Links sent within the window to addresses of one registered domain that lead to no requester
/// yet, by default (HD_SIGN_IN_LINKS_PER_DOMAIN). More than the nine requests one address may
/// make, as a customer's people sign in for the first time together on the day the portal opens;
/// few enough that a flood of made-up addresses brings the customer's mailbox at most 30 e-mails
/// every 15 minutes with the default window.
pub const DEFAULT_LINKS_PER_DOMAIN: u32 = 30;

/// What became of an attempt.
#[derive(Debug, PartialEq)]
pub enum Guarded<T> {
    /// The check passed, with what it returned.
    Passed(T),
    /// The check failed: a wrong password, or an account nobody has.
    Failed,
    /// Too many failures: the check was not run. Retrying makes sense after `retry_after`.
    Refused { retry_after: Duration },
}

impl SignInLimits {
    pub fn new(failures: u32, window: Duration, links_per_domain: u32) -> SignInLimits {
        SignInLimits::with_clock(failures, window, links_per_domain, Clock::system())
    }

    fn with_clock(
        failures: u32,
        window: Duration,
        links_per_domain: u32,
        clock: Clock,
    ) -> SignInLimits {
        SignInLimits {
            failures,
            window: time::Duration::try_from(window)
                .expect("the window is at most a day (HD_SIGN_IN_WINDOW_SECONDS, 1 to 86400)"),
            links_per_domain,
            clock,
        }
    }

    /// Runs `check`, the password check of a sign-in as `account` from `address` or of a change of
    /// the account's own password, within the limits. `check` gives `None` when the password is
    /// wrong or the account unknown.
    pub async fn guard<T>(
        &self,
        db: &PgPool,
        account: &str,
        address: IpAddr,
        check: impl Future<Output = anyhow::Result<Option<T>>>,
    ) -> anyhow::Result<Guarded<T>> {
        let account = AccountKey::new(account);
        let attempt = match self.admit(db, Counted::Password, &account, address).await? {
            Reserved::Refused { retry_after } => return Ok(Guarded::Refused { retry_after }),
            Reserved::Allowed { attempt, .. } => attempt,
        };
        let checked = match check.await {
            Ok(checked) => checked,
            Err(error) => {
                // The password could not be checked: that was no guess.
                withdraw(db, attempt).await?;
                return Err(error);
            }
        };
        match checked {
            Some(value) => {
                // The account's earlier failures were the person's own: the account forgets
                // them. The address keeps them, as they may be someone else's guesses, and
                // requests for links to the account's address are no failures of theirs.
                let mut tx = db.begin().await?;
                // Of two attempts that succeed together one forgets them after the other: each
                // clears the other's attempt too.
                advisory_locks::take_turn(&mut tx, advisory_locks::SIGN_INS_OF_ACCOUNT, &account.0)
                    .await?;
                withdraw(&mut *tx, attempt).await?;
                sqlx::query(
                    "UPDATE sign_in_failures SET account = NULL
                     WHERE counted_as = $1 AND account = $2",
                )
                .bind(Counted::Password)
                .bind(&account.0)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok(Guarded::Passed(value))
            }
            None => Ok(Guarded::Failed),
        }
    }

    /// Counts a request for a link to sign in to the portal, sent to `account` and asked from
    /// `address`, whatever it then finds: past the limits it waits first, then is refused. It is
    /// counted with the other requests for links, apart from failed sign-ins. Whether it may go
    /// on: false when refused, and then it is not counted.
    pub async fn count_link_request(
        &self,
        db: &PgPool,
        account: &str,
        address: IpAddr,
    ) -> anyhow::Result<bool> {
        let account = AccountKey::new(account);
        Ok(matches!(
            self.admit(db, Counted::LinkRequest, &account, address)
                .await?,
            Reserved::Allowed { .. }
        ))
    }

    /// Counts a link to sign in to the portal about to be sent, within `tx`, the transaction that
    /// sends it, to an address of `domain`, a registered domain, that leads to no requester yet:
    /// whether it may be sent. At most the limit's links go to such addresses of one domain within
    /// a window; past it the link is not sent, nor counted, so that one goes out again as soon as
    /// the oldest has left the window. Nothing is slowed, as the request has been answered
    /// already. Links to addresses of one domain take their turn until `tx` ends.
    pub(crate) async fn count_domain_link(
        &self,
        tx: &mut PgConnection,
        domain: &str,
    ) -> anyhow::Result<bool> {
        let now = self.clock.now();
        advisory_locks::take_turn(tx, advisory_locks::PORTAL_LINKS_TO_DOMAIN, domain).await?;
        // A domain keeps only its links within the window, so at most the limit's.
        sqlx::query("DELETE FROM portal_links_by_domain WHERE domain = $1 AND sent_at <= $2")
            .bind(domain)
            .bind(now - self.window)
            .execute(&mut *tx)
            .await?;
        let sent: i64 =
            sqlx::query_scalar("SELECT count(*) FROM portal_links_by_domain WHERE domain = $1")
                .bind(domain)
                .fetch_one(&mut *tx)
                .await?;
        let limit = i64::from(self.links_per_domain);
        if sent >= limit {
            return Ok(false);
        }
        sqlx::query("INSERT INTO portal_links_by_domain (domain, sent_at) VALUES ($1, $2)")
            .bind(domain)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        if sent + 1 == limit {
            // When the domain fills up, not for every link held back, so that a flood does not
            // flood the log too. The domain is the customer's, no one's address.
            tracing::warn!(
                domain,
                "links to new addresses of the domain reached HD_SIGN_IN_LINKS_PER_DOMAIN: the \
                 next ones are not sent until the oldest has left the window"
            );
        }
        Ok(true)
    }

    /// Records an attempt for `account` from `address` as a failure, unless it is refused, and
    /// waits as long as the limits say before it goes on.
    async fn admit(
        &self,
        db: &PgPool,
        counted: Counted,
        account: &AccountKey,
        address: IpAddr,
    ) -> anyhow::Result<Reserved> {
        let reserved = self
            .reserve(db, counted, account, &AddressKey::new(address))
            .await?;
        if let Reserved::Allowed { delay, .. } = &reserved
            && !delay.is_zero()
        {
            self.clock.sleep(*delay).await;
        }
        Ok(reserved)
    }

    /// Records the attempt as `counted`, unless it is refused, and says how long it waits first.
    /// Attempts counted alike for the same account or from the same address take their turn, so
    /// that attempts sent at once cannot all pass before any is counted.
    async fn reserve(
        &self,
        db: &PgPool,
        counted: Counted,
        account: &AccountKey,
        address: &AddressKey,
    ) -> anyhow::Result<Reserved> {
        let now = self.clock.now();
        self.forget_old_failures(db, now).await;
        let mut tx = db.begin().await?;
        // Always the account before the address, so that two attempts never wait for each other.
        let by_account = self
            .newest_failures(&mut tx, counted, CountedFor::Account(account))
            .await?;
        let by_address = self
            .newest_failures(&mut tx, counted, CountedFor::Address(address))
            .await?;
        let reserved = match self
            .verdict(&by_account, now)
            .stricter(self.verdict(&by_address, now))
        {
            Verdict::Refused { retry_after } => Reserved::Refused { retry_after },
            Verdict::Allowed { delay } => {
                let attempt = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO sign_in_failures (id, counted_as, account, address, failed_at)
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(attempt)
                .bind(counted)
                .bind(&account.0)
                .bind(&address.0)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                Reserved::Allowed { attempt, delay }
            }
        };
        tx.commit().await?;
        Ok(reserved)
    }

    /// Deletes failures that can no longer slow or refuse an attempt: a refusal rests on failures
    /// up to a window before the last one, itself within the window. Outside the attempt's
    /// transaction and skipping rows another statement holds, it never waits for a lock, so it
    /// cannot deadlock; rows it leaves go with a later attempt. Keeping a few rows too long is
    /// harmless, so a failure here only goes to the log.
    async fn forget_old_failures(&self, db: &PgPool, now: OffsetDateTime) {
        let deleted = sqlx::query(
            "DELETE FROM sign_in_failures WHERE id IN (
                 SELECT id FROM sign_in_failures WHERE failed_at <= $1
                 LIMIT 1000 FOR UPDATE SKIP LOCKED)",
        )
        .bind(now - 2 * self.window)
        .execute(db)
        .await;
        if let Err(error) = deleted {
            tracing::warn!(%error, "deleting old failed sign-ins");
        }
    }

    /// Takes the turn of the account or the address for attempts counted as `counted` until `tx`
    /// ends, and gives their newest, as many as can refuse an attempt.
    async fn newest_failures(
        &self,
        tx: &mut PgConnection,
        counted: Counted,
        counted_for: CountedFor<'_>,
    ) -> anyhow::Result<Vec<OffsetDateTime>> {
        // Classes of their own, so that requests for links never wait for agents' sign-ins nor the
        // reverse.
        let (lock_class, key, query) = match (counted_for, counted) {
            (CountedFor::Account(account), Counted::Password) => {
                (advisory_locks::SIGN_INS_OF_ACCOUNT, &account.0, BY_ACCOUNT)
            }
            (CountedFor::Address(address), Counted::Password) => (
                advisory_locks::SIGN_INS_FROM_ADDRESS,
                &address.0,
                BY_ADDRESS,
            ),
            (CountedFor::Account(account), Counted::LinkRequest) => (
                advisory_locks::LINK_REQUESTS_OF_ACCOUNT,
                &account.0,
                BY_ACCOUNT,
            ),
            (CountedFor::Address(address), Counted::LinkRequest) => (
                advisory_locks::LINK_REQUESTS_FROM_ADDRESS,
                &address.0,
                BY_ADDRESS,
            ),
        };
        advisory_locks::take_turn(tx, lock_class, key).await?;
        Ok(sqlx::query_scalar(query)
            .bind(counted)
            .bind(key)
            .bind(i64::from(self.most_checked()))
            .fetch_all(&mut *tx)
            .await?)
    }

    /// The most failures within a window: those answered at once, then the slowed ones.
    fn most_checked(&self) -> u32 {
        self.failures + SLOWED_ATTEMPTS
    }

    /// What the failures of one account or address, newest first, allow now.
    fn verdict(&self, newest_first: &[OffsetDateTime], now: OffsetDateTime) -> Verdict {
        let window = self.window;
        let Some(&last) = newest_first.first() else {
            return Verdict::Allowed {
                delay: Duration::ZERO,
            };
        };
        // Once the most failures fall within one window, attempts are refused until a whole
        // window has passed since the last of them; then none of them counts any more.
        let up_to_last = newest_first
            .iter()
            .take_while(|&&at| last - at < window)
            .count() as u32;
        if up_to_last >= self.most_checked() && now - last < window {
            let retry_after = (last + window - now).try_into().unwrap_or(Duration::ZERO);
            return Verdict::Refused { retry_after };
        }
        let in_window = newest_first
            .iter()
            .take_while(|&&at| now - at < window)
            .count() as u32;
        let delay = match in_window.checked_sub(self.failures) {
            Some(past) => FIRST_DELAY * 2u32.pow(past),
            None => Duration::ZERO,
        };
        Verdict::Allowed { delay }
    }
}

/// The newest attempts counted as $1 for the account $2, at most $3.
const BY_ACCOUNT: &str = "SELECT failed_at FROM sign_in_failures
     WHERE counted_as = $1 AND account = $2 ORDER BY failed_at DESC LIMIT $3";
/// The newest attempts counted as $1 from the address $2, at most $3.
const BY_ADDRESS: &str = "SELECT failed_at FROM sign_in_failures
     WHERE counted_as = $1 AND address = $2 ORDER BY failed_at DESC LIMIT $3";

/// How many attempts past the limit are slowed before attempts are refused.
const SLOWED_ATTEMPTS: u32 = 4;
/// How long the first slowed attempt waits; each one after waits twice as long as the last.
const FIRST_DELAY: Duration = Duration::from_secs(1);

/// What the failures of an account or an address allow.
enum Verdict {
    Allowed { delay: Duration },
    Refused { retry_after: Duration },
}

impl Verdict {
    /// The stricter of the account's and the address's verdicts.
    fn stricter(self, other: Verdict) -> Verdict {
        match (self, other) {
            (Verdict::Refused { retry_after: a }, Verdict::Refused { retry_after: b }) => {
                Verdict::Refused {
                    retry_after: a.max(b),
                }
            }
            (refused @ Verdict::Refused { .. }, _) | (_, refused @ Verdict::Refused { .. }) => {
                refused
            }
            (Verdict::Allowed { delay: a }, Verdict::Allowed { delay: b }) => {
                Verdict::Allowed { delay: a.max(b) }
            }
        }
    }
}

enum Reserved {
    /// The attempt is recorded as `attempt`, and waits `delay` before its password is checked.
    Allowed {
        attempt: Uuid,
        delay: Duration,
    },
    Refused {
        retry_after: Duration,
    },
}

/// The account an attempt counts for, as stored.
struct AccountKey(String);

impl AccountKey {
    /// What was typed in, trimmed and in lower case, as agents are looked up by their e-mail.
    /// Longer than any e-mail, it is kept as its SHA-256, which fits the table's index.
    fn new(account: &str) -> AccountKey {
        let account = account.trim().to_lowercase();
        if account.len() <= 254 {
            return AccountKey(account);
        }
        use sha2::Digest;
        AccountKey(format!(
            "sha256:{}",
            hex::encode(sha2::Sha256::digest(account.as_bytes()))
        ))
    }
}

/// The address an attempt counts for, as stored.
pub(crate) struct AddressKey(pub(crate) String);

/// What an attempt is counted as: each is limited apart from the other, with the same settings.
#[derive(Clone, Copy, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
enum Counted {
    /// A password sign-in, counted until its password turns out right.
    Password,
    /// A request for a link to sign in to the portal.
    LinkRequest,
}

/// What failures are counted for.
enum CountedFor<'a> {
    Account(&'a AccountKey),
    Address(&'a AddressKey),
}

/// Forgets the attempt recorded as `attempt`.
async fn withdraw(db: impl PgExecutor<'_>, attempt: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM sign_in_failures WHERE id = $1")
        .bind(attempt)
        .execute(db)
        .await?;
    Ok(())
}

impl AddressKey {
    /// An IPv4 address (also when mapped into IPv6), or the /64 network of an IPv6 address, as
    /// one client usually holds a whole /64.
    pub(crate) fn new(address: IpAddr) -> AddressKey {
        AddressKey(match address.to_canonical() {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => ipnet::Ipv6Net::new_assert(v6, 64).trunc().to_string(),
        })
    }
}

#[cfg(test)]
impl SignInLimits {
    /// The limits measured by a test clock.
    pub fn for_tests(failures: u32, window: Duration) -> SignInLimits {
        SignInLimits::with_clock(failures, window, DEFAULT_LINKS_PER_DOMAIN, Clock::test())
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn secs(list: &[u64]) -> Vec<Duration> {
        list.iter().copied().map(Duration::from_secs).collect()
    }

    /// A sign-in with a wrong password.
    async fn wrong(db: &PgPool, limits: &SignInLimits, account: &str, from: &str) -> Guarded<()> {
        limits
            .guard(db, account, address(from), async { Ok(None) })
            .await
            .unwrap()
    }

    /// A sign-in with the right password.
    async fn right(db: &PgPool, limits: &SignInLimits, account: &str, from: &str) -> Guarded<()> {
        limits
            .guard(db, account, address(from), async { Ok(Some(())) })
            .await
            .unwrap()
    }

    /// Guesses sent all at once cannot pass before the ones ahead of them are counted.
    #[sqlx::test]
    async fn attempts_sent_at_once_check_no_more_passwords_than_the_limits_allow(db: PgPool) {
        // Open the pool's connections first, so that the attempts run side by side rather than
        // one after the other while connections are being opened.
        let mut open = Vec::new();
        for _ in 0..db.options().get_max_connections() {
            open.push(db.acquire().await.unwrap());
        }
        drop(open);
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        let checked = std::sync::atomic::AtomicUsize::new(0);
        let attempts = (0..20).map(|_| {
            limits.guard(&db, "ada@example.com", address("203.0.113.7"), async {
                checked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(None::<()>)
            })
        });
        let outcomes = futures_util::future::join_all(attempts).await;
        let refused = outcomes
            .iter()
            .filter(|o| matches!(o.as_ref().unwrap(), Guarded::Refused { .. }))
            .count();
        assert_eq!(checked.load(std::sync::atomic::Ordering::SeqCst), 9);
        assert_eq!(refused, 11);
    }

    /// Links to one domain counted all at once cannot pass before the ones ahead of them are
    /// counted; another domain has a count of its own.
    #[sqlx::test]
    async fn links_to_one_domain_counted_at_once_pass_no_more_than_the_limit(db: PgPool) {
        let mut open = Vec::new();
        for _ in 0..db.options().get_max_connections() {
            open.push(db.acquire().await.unwrap());
        }
        drop(open);
        let limits = SignInLimits::with_clock(5, 15 * MINUTE, 3, Clock::test());
        let count = |domain: &'static str| {
            let (db, limits) = (&db, &limits);
            async move {
                let mut tx = db.begin().await.unwrap();
                let passed = limits.count_domain_link(&mut tx, domain).await.unwrap();
                tx.commit().await.unwrap();
                passed
            }
        };
        let outcomes = futures_util::future::join_all((0..12).map(|_| count("oakmont.test"))).await;
        assert_eq!(outcomes.iter().filter(|&&passed| passed).count(), 3);
        assert!(count("ashby.test").await);
    }

    /// A check that could not be made, such as a directory that does not answer, is no guess.
    #[sqlx::test]
    async fn a_check_that_fails_with_an_error_is_not_counted(db: PgPool) {
        let limits = SignInLimits::for_tests(1, 15 * MINUTE);
        let broken = limits
            .guard(&db, "ada@example.com", address("203.0.113.7"), async {
                Err::<Option<()>, _>(anyhow::anyhow!("the directory does not answer"))
            })
            .await;
        assert!(broken.is_err());
        wrong(&db, &limits, "ada@example.com", "203.0.113.7").await;
        // That was the first failure: only the attempt after it waits.
        assert_eq!(limits.clock().sleeps(), secs(&[]));
    }

    /// A single IPv6 client usually holds a whole /64 network; an IPv4 client may connect over
    /// IPv6 as a mapped address.
    #[sqlx::test]
    async fn ipv6_addresses_count_by_their_64_network(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for n in 1..=9 {
            let from = format!("2001:db8:7:1::{n:x}");
            wrong(&db, &limits, &format!("guess{n}@example.com"), &from).await;
        }
        assert!(matches!(
            wrong(&db, &limits, "ada@example.com", "2001:db8:7:1:ffff::1").await,
            Guarded::Refused { .. }
        ));
        assert_eq!(
            wrong(&db, &limits, "ada@example.com", "2001:db8:7:2::1").await,
            Guarded::Failed
        );

        for n in 1..=9 {
            wrong(&db, &limits, &format!("try{n}@example.com"), "203.0.113.7").await;
        }
        assert!(matches!(
            wrong(&db, &limits, "bo@example.com", "::ffff:203.0.113.7").await,
            Guarded::Refused { .. }
        ));
    }

    /// Whatever is typed in as the e-mail, however long, is counted like any other account.
    #[sqlx::test]
    async fn an_overlong_account_is_counted_too(db: PgPool) {
        let limits = SignInLimits::for_tests(1, 15 * MINUTE);
        // Text that does not compress, as a repeated one would.
        let mut seed: u32 = 27;
        let noise: String = (0..9000)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                char::from(b'a' + ((seed >> 16) % 26) as u8)
            })
            .collect();
        let long = format!("{noise}@Example.com");
        for n in 1..=5 {
            let from = format!("203.0.113.{n}");
            assert_eq!(wrong(&db, &limits, &long, &from).await, Guarded::Failed);
        }
        assert!(matches!(
            wrong(&db, &limits, &long.to_lowercase(), "198.51.100.4").await,
            Guarded::Refused { .. }
        ));
    }

    #[sqlx::test]
    async fn failures_older_than_the_window_are_deleted(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        wrong(&db, &limits, "ada@example.com", "203.0.113.7").await;
        wrong(&db, &limits, "bo@example.com", "198.51.100.4").await;
        // A refusal can rest on failures up to a window before the last one: they are kept for
        // two windows.
        limits.clock().advance(29 * MINUTE);
        wrong(&db, &limits, "cy@example.com", "192.0.2.9").await;
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM sign_in_failures")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(kept, 3);
        limits.clock().advance(MINUTE);
        wrong(&db, &limits, "cy@example.com", "192.0.2.9").await;
        let kept: Vec<String> = sqlx::query_scalar("SELECT account FROM sign_in_failures")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(kept, ["cy@example.com", "cy@example.com"]);
    }

    /// Signing in proves the person knows the account's password, not that nobody at their
    /// address is guessing at others.
    #[sqlx::test]
    async fn signing_in_clears_the_accounts_failures_but_not_the_addresss(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for _ in 0..4 {
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await;
        }
        assert_eq!(
            right(&db, &limits, "ada@example.com", "203.0.113.7").await,
            Guarded::Passed(())
        );
        for _ in 0..5 {
            wrong(&db, &limits, "ada@example.com", "198.51.100.4").await;
        }
        assert_eq!(limits.clock().sleeps(), secs(&[]));
        // The address still has its four failures: one more, and the next attempt waits.
        wrong(&db, &limits, "bo@example.com", "203.0.113.7").await;
        wrong(&db, &limits, "bo@example.com", "203.0.113.7").await;
        assert_eq!(limits.clock().sleeps(), secs(&[1]));
    }

    #[sqlx::test]
    async fn failures_past_the_limit_are_slowed_then_refused(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for _ in 0..9 {
            assert_eq!(
                wrong(&db, &limits, "ada@example.com", "203.0.113.7").await,
                Guarded::Failed
            );
        }
        // The first five are answered at once; each one after waits twice as long as the last.
        assert_eq!(limits.clock().sleeps(), secs(&[1, 2, 4, 8]));
        assert!(matches!(
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await,
            Guarded::Refused { .. }
        ));
    }

    /// Nine failures, the most within a window with the default limit.
    async fn nine_failures(db: &PgPool, limits: &SignInLimits, account: &str, from: &str) {
        for _ in 0..9 {
            assert_eq!(wrong(db, limits, account, from).await, Guarded::Failed);
        }
    }

    #[sqlx::test]
    async fn a_refused_attempt_does_not_check_the_password(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        nine_failures(&db, &limits, "ada@example.com", "203.0.113.7").await;
        let checked = std::sync::atomic::AtomicBool::new(false);
        let right = limits
            .guard(&db, "ada@example.com", address("203.0.113.7"), async {
                checked.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(Some("session"))
            })
            .await
            .unwrap();
        // The last failure waited 8 seconds after it was counted; a window from it is left.
        assert_eq!(
            right,
            Guarded::Refused {
                retry_after: Duration::from_secs(15 * 60 - 8)
            }
        );
        assert!(!checked.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[sqlx::test]
    async fn attempts_are_refused_until_a_window_has_passed_since_the_last_failure(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for _ in 0..5 {
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await;
        }
        limits.clock().advance(10 * MINUTE);
        for _ in 0..4 {
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await;
        }
        // The first five failures leave the window, the last four keep it refused.
        limits.clock().advance(6 * MINUTE);
        assert!(matches!(
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await,
            Guarded::Refused { .. }
        ));
        limits.clock().advance(9 * MINUTE);
        assert_eq!(
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await,
            Guarded::Failed
        );
        // Nothing counts any more: that failure was answered at once.
        assert_eq!(limits.clock().sleeps(), secs(&[1, 2, 4, 8]));
    }

    /// Accounts are counted whether or not an agent has them, whatever the case and the spaces
    /// around them.
    #[sqlx::test]
    async fn failures_count_for_the_account_from_any_address(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for n in 0..9 {
            let account = if n % 2 == 0 {
                " Ada@Example.com"
            } else {
                "ada@example.com"
            };
            let from = format!("203.0.113.{}", n + 1);
            assert_eq!(wrong(&db, &limits, account, &from).await, Guarded::Failed);
        }
        assert!(matches!(
            wrong(&db, &limits, "ADA@example.com ", "198.51.100.4").await,
            Guarded::Refused { .. }
        ));
        assert_eq!(
            wrong(&db, &limits, "bo@example.com", "198.51.100.4").await,
            Guarded::Failed
        );
    }

    #[sqlx::test]
    async fn failures_count_for_the_address_for_any_account(db: PgPool) {
        let limits = SignInLimits::for_tests(5, 15 * MINUTE);
        for n in 0..9 {
            let account = format!("guess{n}@example.com");
            assert_eq!(
                wrong(&db, &limits, &account, "203.0.113.7").await,
                Guarded::Failed
            );
        }
        assert!(matches!(
            wrong(&db, &limits, "ada@example.com", "203.0.113.7").await,
            Guarded::Refused { .. }
        ));
        assert_eq!(
            wrong(&db, &limits, "ada@example.com", "198.51.100.4").await,
            Guarded::Failed
        );
    }
}
