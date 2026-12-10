//! Failed-login limiter (spec §5.7), keyed by (TCP peer IP, lower-cased username).
//!
//! Failures 1-4 are free. From the 5th consecutive failure on, the key is blocked for
//! `min(2^(f-4), 900)` seconds (2 s, 4 s, 8 s, ... up to 15 minutes). A success clears the key,
//! and a key with no failure for 15 minutes is forgotten.
//!
//! Every name also has a budget across all addresses (security review TM-003/TM-004), so many
//! addresses cannot guess faster than one: 20 free failures, then the same backoff. A profile
//! PIN (`pin:<account>`) gets 10 free failures and blocks of up to a day, forgotten a day after
//! the block ends, so a 4-digit PIN takes years, not weeks. All methods take an explicit `now`
//! where time matters, so tests need no sleeping.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const FREE_FAILURES: u32 = 5;
pub const MAX_BLOCK: Duration = Duration::from_secs(900);
pub const FORGET_AFTER: Duration = Duration::from_secs(900);
pub const MAX_KEYS: usize = 100_000;

/// When a key blocks and for how long.
#[derive(Debug, Clone, Copy)]
struct Policy {
    free: u32,
    max_block: Duration,
    forget_after: Duration,
}

const PER_ADDRESS: Policy = Policy {
    free: FREE_FAILURES,
    max_block: MAX_BLOCK,
    forget_after: FORGET_AFTER,
};
pub const ACCOUNT_FREE_FAILURES: u32 = 20;
const PER_NAME: Policy = Policy {
    free: ACCOUNT_FREE_FAILURES,
    max_block: MAX_BLOCK,
    forget_after: FORGET_AFTER,
};
pub const PIN_FREE_FAILURES: u32 = 10;
pub const PIN_MAX_BLOCK: Duration = Duration::from_secs(24 * 3600);
const PER_PIN: Policy = Policy {
    free: PIN_FREE_FAILURES,
    max_block: PIN_MAX_BLOCK,
    forget_after: PIN_MAX_BLOCK,
};

/// A refused attempt: try again after `retry_after`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blocked {
    pub retry_after: Duration,
}

impl Blocked {
    /// Whole seconds, rounded up, at least 1.
    pub fn retry_after_secs(&self) -> u64 {
        let secs = self.retry_after.as_secs() + u64::from(self.retry_after.subsec_nanos() > 0);
        secs.max(1)
    }
}

struct Entry {
    failures: u32,
    last_failure: Instant,
    blocked_until: Option<Instant>,
}

impl Entry {
    /// Idle for `forget_after`, counted from the later of the last failure and the end of the
    /// block, so a maximum block is always served in full before the count can restart.
    fn forgotten(&self, now: Instant, forget_after: Duration) -> bool {
        let since = self
            .blocked_until
            .map_or(self.last_failure, |until| until.max(self.last_failure));
        now.saturating_duration_since(since) >= forget_after
    }
}

type Key = (IpAddr, String);

/// The two budgets of one attempt: (address, name) and the name across all addresses.
#[derive(Clone, PartialEq)]
enum Slot {
    Address(Key),
    Name(String),
}

impl Slot {
    fn policy(&self) -> Policy {
        match self {
            Slot::Address(_) => PER_ADDRESS,
            Slot::Name(name) if name.starts_with("pin:") => PER_PIN,
            Slot::Name(_) => PER_NAME,
        }
    }
}

#[derive(Default)]
struct Tables {
    by_address: HashMap<Key, Entry>,
    by_name: HashMap<String, Entry>,
}

pub struct LoginLimiter {
    max_keys: usize,
    tables: Mutex<Tables>,
}
impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl LoginLimiter {
    pub fn new() -> Self {
        Self::with_capacity(MAX_KEYS)
    }

    pub fn with_capacity(max_keys: usize) -> Self {
        Self {
            max_keys: max_keys.max(1),
            tables: Mutex::new(Tables::default()),
        }
    }

    /// IPv6 peers share one key per /64 (a host can rotate through its whole prefix), and an
    /// IPv4-mapped IPv6 address is its IPv4 form.
    fn network(ip: IpAddr) -> IpAddr {
        match ip {
            IpAddr::V4(_) => ip,
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => IpAddr::V4(v4),
                None => {
                    let s = v6.segments();
                    IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
                }
            },
        }
    }

    fn key(ip: IpAddr, username: &str) -> Key {
        (Self::network(ip), username.to_lowercase())
    }

    /// Both budgets an attempt on `key` is counted in.
    fn slots(key: &Key) -> [Slot; 2] {
        [Slot::Address(key.clone()), Slot::Name(key.1.clone())]
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Tables> {
        self.tables
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn entry<'t>(tables: &'t mut Tables, slot: &Slot) -> Option<&'t mut Entry> {
        match slot {
            Slot::Address(key) => tables.by_address.get_mut(key),
            Slot::Name(name) => tables.by_name.get_mut(name),
        }
    }

    fn remove(tables: &mut Tables, slot: &Slot) {
        match slot {
            Slot::Address(key) => tables.by_address.remove(key),
            Slot::Name(name) => tables.by_name.remove(name),
        };
    }

    /// The block on `slot` now, dropping a forgotten entry.
    fn blocked(tables: &mut Tables, slot: &Slot, now: Instant) -> Option<Blocked> {
        let policy = slot.policy();
        let entry = Self::entry(tables, slot)?;
        if entry.forgotten(now, policy.forget_after) {
            Self::remove(tables, slot);
            return None;
        }
        entry
            .blocked_until
            .filter(|until| *until > now)
            .map(|until| Blocked {
                retry_after: until - now,
            })
    }

    /// The longest block over `slots`, if any.
    fn longest(tables: &mut Tables, slots: &[Slot], now: Instant) -> Option<Blocked> {
        slots
            .iter()
            .filter_map(|slot| Self::blocked(tables, slot, now))
            .max_by_key(|b| b.retry_after)
    }

    /// Counts one failure on `slot`. A full table first evicts its oldest failure: making
    /// blocked keys permanent would let junk keys fill the store and disable the limiter.
    fn charge(&self, tables: &mut Tables, slot: &Slot, now: Instant) {
        let policy = slot.policy();
        let max_keys = self.max_keys;
        fn bump<K: Clone + Eq + std::hash::Hash>(
            map: &mut HashMap<K, Entry>,
            key: &K,
            max_keys: usize,
            policy: Policy,
            now: Instant,
        ) {
            if !map.contains_key(key) && map.len() >= max_keys {
                let oldest = map
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_failure)
                    .map(|(key, _)| key.clone());
                if let Some(oldest) = oldest {
                    map.remove(&oldest);
                }
            }
            let entry = map.entry(key.clone()).or_insert(Entry {
                failures: 0,
                last_failure: now,
                blocked_until: None,
            });
            entry.failures = entry.failures.saturating_add(1);
            entry.last_failure = now;
            if entry.failures >= policy.free {
                let exponent = (entry.failures - (policy.free - 1)).min(20);
                let block = Duration::from_secs(1u64 << exponent).min(policy.max_block);
                entry.blocked_until = Some(now + block);
            }
        }
        match slot {
            Slot::Address(key) => bump(&mut tables.by_address, key, max_keys, policy, now),
            Slot::Name(name) => bump(&mut tables.by_name, name, max_keys, policy, now),
        }
    }

    /// Whether an attempt may go ahead. Never extends a block.
    pub fn check(&self, ip: IpAddr, username: &str, now: Instant) -> Result<(), Blocked> {
        let slots = Self::slots(&Self::key(ip, username));
        match Self::longest(&mut self.lock(), &slots, now) {
            Some(blocked) => Err(blocked),
            None => Ok(()),
        }
    }

    /// Starts one password attempt. Under a single lock it refuses a blocked key, and otherwise
    /// counts the attempt as a failure right away, so parallel or abandoned guesses cannot
    /// slip past the backoff. Call [`Attempt::success`] when the password was right; dropping
    /// the attempt (wrong password, client hang-up, error) leaves the failure counted.
    pub fn begin(&self, ip: IpAddr, username: &str, now: Instant) -> Result<Attempt<'_>, Blocked> {
        self.begin_all(ip, &[username], now)
            .map(|mut all| all.pop().expect("one name gives one attempt"))
    }

    /// Starts one attempt on the typed name plus further keys (the database's fold of it).
    /// Every distinct key is checked first, in both budgets; when any is blocked the longest
    /// block is returned and nothing is charged. Otherwise each distinct key is charged once.
    pub fn begin_all(
        &self,
        ip: IpAddr,
        names: &[&str],
        now: Instant,
    ) -> Result<Vec<Attempt<'_>>, Blocked> {
        let mut keys: Vec<Key> = Vec::with_capacity(names.len());
        for name in names {
            let key = Self::key(ip, name);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        let slots: Vec<Slot> = keys.iter().flat_map(Self::slots).collect();
        let mut tables = self.lock();
        if let Some(blocked) = Self::longest(&mut tables, &slots, now) {
            return Err(blocked);
        }
        for slot in &slots {
            self.charge(&mut tables, slot, now);
        }
        Ok(keys
            .iter()
            .map(|key| Attempt {
                limiter: self,
                slots: Self::slots(key),
            })
            .collect())
    }
}

/// One counted password attempt (see [`LoginLimiter::begin`]).
#[must_use = "call success() when the password was right"]
pub struct Attempt<'a> {
    limiter: &'a LoginLimiter,
    slots: [Slot; 2],
}

impl Attempt<'_> {
    /// The password was right: forget the key in both budgets.
    pub fn success(self) {
        let mut tables = self.limiter.lock();
        for slot in &self.slots {
            LoginLimiter::remove(&mut tables, slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    const OTHER_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

    /// Fails `times` attempts, waiting out any block in between. Returns the time of the last.
    fn fail(limiter: &LoginLimiter, user: &str, times: u32, mut now: Instant) -> Instant {
        for _ in 0..times {
            if let Err(blocked) = limiter.check(IP, user, now) {
                now += blocked.retry_after;
            }
            drop(limiter.begin(IP, user, now).unwrap());
        }
        now
    }

    fn secs(limiter: &LoginLimiter, user: &str, now: Instant) -> Option<u64> {
        limiter
            .check(IP, user, now)
            .err()
            .map(|blocked| blocked.retry_after.as_secs())
    }

    fn blocked_five(limiter: &LoginLimiter, user: &str, now: Instant) {
        fail(limiter, user, 5, now);
        assert!(limiter.check(IP, user, now).is_err());
    }

    #[test]
    fn begin_all_blocked_second_key_charges_nothing() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        blocked_five(&limiter, "b", now);
        for _ in 0..10 {
            assert!(limiter.begin_all(IP, &["a", "b"], now).is_err());
        }
        fail(&limiter, "a", 4, now);
        assert!(limiter.check(IP, "a", now).is_ok());
    }

    #[test]
    fn begin_all_blocked_first_key_charges_nothing() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        blocked_five(&limiter, "b", now);
        for _ in 0..10 {
            assert!(limiter.begin_all(IP, &["b", "a"], now).is_err());
        }
        fail(&limiter, "a", 4, now);
        assert!(limiter.check(IP, "a", now).is_ok());
    }

    #[test]
    fn begin_all_charges_each_distinct_key_once() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        drop(limiter.begin_all(IP, &["a", "a"], now).unwrap());
        // One failure counted: three more stay free, the fifth blocks.
        fail(&limiter, "a", 3, now);
        assert!(limiter.check(IP, "a", now).is_ok());
        drop(limiter.begin(IP, "a", now).unwrap());
        assert!(limiter.check(IP, "a", now).is_err());
    }

    #[test]
    fn five_failures_are_free() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        for _ in 0..4 {
            drop(limiter.begin(IP, "alice", now).unwrap());
            assert!(limiter.check(IP, "alice", now).is_ok());
        }
        // The 5th attempt still goes ahead, but the key is blocked from then on.
        drop(limiter.begin(IP, "alice", now).unwrap());
        let blocked = limiter.check(IP, "alice", now).unwrap_err();
        assert_eq!(blocked.retry_after, Duration::from_secs(2));
        assert_eq!(blocked.retry_after_secs(), 2);
        assert!(limiter.begin(IP, "alice", now).is_err(), "6th is refused");
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let now = Instant::now();
        for (failures, expected) in [(5, 2), (6, 4), (7, 8), (13, 512), (14, 900), (40, 900)] {
            let limiter = LoginLimiter::new();
            let last = fail(&limiter, "alice", failures, now);
            assert_eq!(
                secs(&limiter, "alice", last),
                Some(expected),
                "f={failures}"
            );
        }
    }

    #[test]
    fn block_expires() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        let now = fail(&limiter, "alice", 5, now);
        let blocked = limiter.check(IP, "alice", now).unwrap_err();
        assert!(
            limiter
                .check(IP, "alice", now + blocked.retry_after)
                .is_ok()
        );
    }

    #[test]
    fn blocked_begin_does_not_extend_or_count() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        let now = fail(&limiter, "alice", 5, now);
        for _ in 0..50 {
            assert!(limiter.begin(IP, "alice", now).is_err());
            assert!(limiter.check(IP, "alice", now).is_err());
        }
        let later = now + Duration::from_millis(1500);
        let blocked = limiter.check(IP, "alice", later).unwrap_err();
        assert_eq!(blocked.retry_after, Duration::from_millis(500));
        assert_eq!(blocked.retry_after_secs(), 1);
        // The next attempt is the 6th failure (4 s), so the 50 refused ones were not counted.
        let after = now + Duration::from_secs(2);
        drop(limiter.begin(IP, "alice", after).unwrap());
        assert_eq!(secs(&limiter, "alice", after), Some(4));
    }

    #[test]
    fn cap_holds_when_retried_right_after_the_block() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        let last = fail(&limiter, "alice", 14, now);
        assert_eq!(secs(&limiter, "alice", last), Some(900));
        // Retrying the instant the block ends: not reset, and the next block is the cap again.
        let retry = last + MAX_BLOCK;
        assert!(limiter.check(IP, "alice", retry).is_ok());
        drop(limiter.begin(IP, "alice", retry).unwrap());
        assert_eq!(secs(&limiter, "alice", retry), Some(900));
        // Forgotten only 900 s after the block ends.
        assert!(
            limiter
                .check(IP, "alice", retry + MAX_BLOCK + FORGET_AFTER)
                .is_ok()
        );
        drop(
            limiter
                .begin(IP, "alice", retry + MAX_BLOCK + FORGET_AFTER)
                .unwrap(),
        );
        assert!(
            limiter
                .check(IP, "alice", retry + MAX_BLOCK + FORGET_AFTER)
                .is_ok()
        );
    }

    #[test]
    fn success_clears() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        fail(&limiter, "alice", 4, now);
        limiter.begin(IP, "alice", now).unwrap().success();
        assert!(limiter.check(IP, "alice", now).is_ok());
        fail(&limiter, "alice", 4, now);
        assert!(limiter.check(IP, "alice", now).is_ok());
    }

    #[test]
    fn other_ip_and_other_user_unaffected() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        fail(&limiter, "alice", 5, now);
        assert!(limiter.begin(OTHER_IP, "alice", now).is_ok());
        assert!(limiter.begin(IP, "bob", now).is_ok());
    }

    #[test]
    fn ipv6_peers_share_a_key_per_64() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let same_64: IpAddr = "2001:db8:1:2:ffff:eeee:dddd:cccc".parse().unwrap();
        let other_64: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        for _ in 0..5 {
            drop(limiter.begin(a, "alice", now).unwrap());
        }
        assert!(limiter.begin(same_64, "alice", now).is_err());
        assert!(limiter.begin(other_64, "alice", now).is_ok());
    }

    #[test]
    fn mapped_ipv4_equals_plain_ipv4() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        let mapped: IpAddr = "::ffff:10.0.0.1".parse().unwrap();
        fail(&limiter, "alice", 5, now);
        assert!(limiter.begin(mapped, "alice", now).is_err());
        let other_mapped: IpAddr = "::ffff:10.0.0.2".parse().unwrap();
        assert!(limiter.begin(other_mapped, "alice", now).is_ok());
    }

    #[test]
    fn username_is_case_insensitive() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        fail(&limiter, "Alice", 5, now);
        assert!(limiter.begin(IP, "alice", now).is_err());
        assert!(limiter.begin(IP, "ALICE", now).is_err());
    }

    #[test]
    fn idle_key_forgotten() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        fail(&limiter, "alice", 5, now);
        let later = now + Duration::from_secs(903);
        assert!(limiter.check(IP, "alice", later).is_ok());
        drop(limiter.begin(IP, "alice", later).unwrap());
        assert!(limiter.check(IP, "alice", later).is_ok(), "count restarted");
    }

    #[test]
    fn full_store_evicts_oldest_failure() {
        let (limiter, now) = (LoginLimiter::with_capacity(3), Instant::now());
        let ms = Duration::from_millis;
        fail(&limiter, "a", 5, now + ms(100));
        fail(&limiter, "b", 5, now);
        fail(&limiter, "c", 5, now + ms(200));
        fail(&limiter, "d", 5, now + ms(300));
        let at = now + ms(300);
        assert!(limiter.check(IP, "b", at).is_ok(), "oldest evicted");
        for kept in ["a", "c", "d"] {
            assert!(limiter.check(IP, kept, at).is_err(), "{kept} kept");
        }
    }

    fn ip(n: u32) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n))
    }

    #[test]
    fn many_addresses_share_one_budget_per_name() {
        let (limiter, now) = (LoginLimiter::new(), Instant::now());
        for n in 0..ACCOUNT_FREE_FAILURES {
            drop(limiter.begin(ip(n), "alice", now).unwrap());
        }
        // A fresh address, under its own 5 free failures, is still refused for this name.
        let blocked = limiter.begin(ip(999), "alice", now).err().unwrap();
        assert_eq!(blocked.retry_after, Duration::from_secs(2));
        assert!(limiter.begin(ip(999), "bob", now).is_ok());
        // The right password clears the name's budget too.
        let later = now + blocked.retry_after;
        limiter.begin(ip(999), "alice", later).unwrap().success();
        assert!(limiter.check(ip(1000), "alice", later).is_ok());
    }

    #[test]
    fn a_pin_is_blocked_for_up_to_a_day_from_any_address() {
        let (limiter, mut now) = (LoginLimiter::new(), Instant::now());
        let pin = "pin:0190-account";
        for n in 0..40 {
            if let Err(blocked) = limiter.check(ip(n), pin, now) {
                now += blocked.retry_after;
            }
            drop(limiter.begin(ip(n), pin, now).unwrap());
        }
        let blocked = limiter.check(ip(500), pin, now).unwrap_err();
        assert_eq!(blocked.retry_after, PIN_MAX_BLOCK);
        // Not forgotten a quarter of an hour after the block ends, unlike a password key.
        let after = now + PIN_MAX_BLOCK + FORGET_AFTER;
        drop(limiter.begin(ip(501), pin, after).unwrap());
        assert_eq!(
            limiter.check(ip(502), pin, after).unwrap_err().retry_after,
            PIN_MAX_BLOCK
        );
    }
}
