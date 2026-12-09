//! The mood pages' song counts (audit D-10): each count ranks the whole library, five per
//! presets call, and they are the same for every profile. They are kept per mood-score
//! signature, and for at most [`TTL`] so a change the signature misses (a file going missing)
//! shows within a minute.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct MoodCounts(Mutex<Option<(String, Instant, Vec<usize>)>>);

impl MoodCounts {
    /// The counts stored under `key`, if younger than [`TTL`] at `now`.
    pub fn get(&self, key: &str, now: Instant) -> Option<Vec<usize>> {
        let slot = self.0.lock().unwrap();
        slot.as_ref()
            .filter(|(k, at, _)| k == key && now.saturating_duration_since(*at) < TTL)
            .map(|(_, _, counts)| counts.clone())
    }

    pub fn put(&self, key: String, now: Instant, counts: Vec<usize>) {
        *self.0.lock().unwrap() = Some((key, now, counts));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_last_for_their_key_and_the_ttl_only() {
        let cache = MoodCounts::default();
        let t = Instant::now();
        assert_eq!(cache.get("v1", t), None);
        cache.put("v1".into(), t, vec![3, 4]);
        assert_eq!(cache.get("v1", t + TTL / 2), Some(vec![3, 4]));
        assert_eq!(cache.get("v2", t), None, "new scores: recount");
        assert_eq!(cache.get("v1", t + TTL), None, "stale: recount");
    }
}
