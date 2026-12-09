//! A per-key "once per interval" gate, shared by `/api` and `/rest` for app-token use records.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

/// How often an app token's `last_used_at` is written at most.
pub const TOUCH_INTERVAL: Duration = Duration::from_secs(60);

/// Lets something through once per interval per key.
pub struct Throttle {
    interval: Duration,
    last: Mutex<HashMap<Uuid, Instant>>,
}

impl Throttle {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: Mutex::new(HashMap::new()),
        }
    }

    pub fn allow(&self, key: Uuid, now: Instant) -> bool {
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = last.get(&key)
            && now.saturating_duration_since(*at) < self.interval
        {
            return false;
        }
        if last.len() >= 10_000 {
            let interval = self.interval;
            last.retain(|_, at| now.saturating_duration_since(*at) < interval);
        }
        last.insert(key, now);
        true
    }
}
