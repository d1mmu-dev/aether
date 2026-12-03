//! Home's query cache (upstream React Query on the Home sections): what a section answered is kept for the
//! document, so coming back to Home shows it at once.
//!
//! Upstream's rules: an answer is fresh for the query's `staleTime` (recently listened and recently added 2 min,
//! mixes and recommendations 5 min, the podcast chart 1 h): a visit within it asks nothing. A stale answer is
//! shown and asked again in the background; a failed background answer keeps what is shown. An answer nobody shows
//! is dropped 10 min after Home was left (`gcTime`), and the next visit starts from blanks. The cache lives in the
//! document: a profile switch or sign-out reloads the page and starts it empty.

use std::cell::RefCell;
use std::rc::Rc;

use aether_api_types::library::Artist;
use aether_api_types::mixes::Mix;
use aether_api_types::podcasts::DiscoveryItem;
use aether_api_types::recommendations::RecommendedArtist;

use crate::api::home::ListenedItem;

/// Upstream `useRecentlyListenedQuery` / `useRecentlyAddedQuery`.
pub const RECENT_STALE_MS: u64 = 2 * 60 * 1000;
/// Upstream `useMixesQuery` / `useRecommendationsQuery`.
pub const MIXES_STALE_MS: u64 = 5 * 60 * 1000;
/// Upstream `usePodcastChartQuery`.
pub const CHART_STALE_MS: u64 = 60 * 60 * 1000;
/// Upstream's default `gcTime`.
pub const GC_MS: u64 = 10 * 60 * 1000;

/// What a visit does with a section.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan<T> {
    /// Nothing kept: blanks, then the request.
    Fetch,
    /// A fresh answer: shown, nothing asked.
    Show(Rc<Vec<T>>),
    /// A stale answer: shown while it is asked again.
    ShowAndFetch(Rc<Vec<T>>),
}

struct Kept<T> {
    list: Rc<Vec<T>>,
    fetched_at: u64,
    /// When Home was last left while this was kept (each leave restarts the 10 min).
    left_at: Option<u64>,
}

/// One section's kept answer.
pub struct Slot<T>(Rc<RefCell<Option<Kept<T>>>>);

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Slot(self.0.clone())
    }
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot(Rc::default())
    }
}

impl<T> Slot<T> {
    /// What a visit at `now` does, for a query fresh for `stale_ms`.
    pub fn visit(&self, now: u64, stale_ms: u64) -> Plan<T> {
        let mut kept = self.0.borrow_mut();
        let Some(entry) = kept.as_mut() else {
            return Plan::Fetch;
        };
        if entry
            .left_at
            .is_some_and(|left| now.saturating_sub(left) >= GC_MS)
        {
            *kept = None;
            return Plan::Fetch;
        }
        if now.saturating_sub(entry.fetched_at) < stale_ms {
            Plan::Show(entry.list.clone())
        } else {
            Plan::ShowAndFetch(entry.list.clone())
        }
    }

    /// Keeps an answer that arrived at `now`.
    pub fn store(&self, list: Rc<Vec<T>>, now: u64) {
        *self.0.borrow_mut() = Some(Kept {
            list,
            fetched_at: now,
            left_at: None,
        });
    }

    /// Home was left at `now`: the answer starts its 10 min.
    pub fn leave(&self, now: u64) {
        if let Some(entry) = self.0.borrow_mut().as_mut() {
            entry.left_at = Some(now);
        }
    }
}

/// Last complete station row and covers for one page scope.
#[derive(Clone)]
pub struct RadioSnapshot {
    pub row: Rc<super::radio::data::RadioRow>,
    pub covers: super::radio::Covers,
    pub day: i64,
    pub zone: String,
    pub fetched: u64,
}

impl RadioSnapshot {
    pub fn fresh(&self, now: u64, offset: i32, zone: &str) -> bool {
        self.zone == zone
            && self.day == local_day(now, offset)
            && now.checked_sub(self.fetched).is_some_and(|age| age < GC_MS)
    }
}

pub fn local_day(now: u64, offset: i32) -> i64 {
    ((now / 1000) as i64 + i64::from(offset)).div_euclid(86400)
}

/// Every cached Home section, kept in the app context across visits.
#[derive(Clone, Default)]
pub struct Shared {
    pub radio: Rc<RefCell<Option<RadioSnapshot>>>,
    pub full_radio: Rc<RefCell<Option<RadioSnapshot>>>,
    pub listened: Slot<ListenedItem>,
    pub added: Slot<Artist>,
    pub mixes: Slot<Mix>,
    pub recommended: Slot<RecommendedArtist>,
    pub podcasts: Slot<DiscoveryItem>,
}

impl Shared {
    pub fn leave(&self, now: u64) {
        self.listened.leave(now);
        self.added.leave(now);
        self.mixes.leave(now);
        self.recommended.leave(now);
        self.podcasts.leave(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;

    #[test]
    fn radio_refreshes_at_local_midnight_zone_change_or_ten_minutes() {
        let now = 23 * 3600 * 1000 - 1;
        let snapshot = RadioSnapshot {
            row: Rc::default(),
            covers: Rc::default(),
            zone: "Europe/Warsaw".into(),
            fetched: now,
            day: local_day(now, 3600),
        };
        assert!(snapshot.fresh(now, 3600, "Europe/Warsaw"));
        assert!(!snapshot.fresh(now + 1, 3600, "Europe/Warsaw"));
        assert!(!snapshot.fresh(now, 3600, "Europe/Paris"));
        let snapshot = RadioSnapshot {
            fetched: 0,
            day: 0,
            ..snapshot
        };
        assert!(snapshot.fresh(GC_MS - 1, 3600, "Europe/Warsaw"));
        assert!(!snapshot.fresh(GC_MS, 3600, "Europe/Warsaw"));
    }

    fn shown(plan: Plan<u8>) -> (&'static str, Vec<u8>) {
        match plan {
            Plan::Fetch => ("fetch", vec![]),
            Plan::Show(list) => ("show", (*list).clone()),
            Plan::ShowAndFetch(list) => ("show+fetch", (*list).clone()),
        }
    }

    #[test]
    fn nothing_kept_means_blanks_and_a_request() {
        assert_eq!(
            shown(Slot::<u8>::default().visit(0, MIN)),
            ("fetch", vec![])
        );
    }

    #[test]
    fn a_fresh_answer_is_shown_without_asking_and_a_stale_one_is_asked_again() {
        let slot = Slot::default();
        slot.store(Rc::new(vec![1]), 10 * MIN);
        slot.leave(11 * MIN);
        assert_eq!(
            shown(slot.visit(11 * MIN + 59_999, 2 * MIN)),
            ("show", vec![1])
        );
        slot.leave(12 * MIN);
        assert_eq!(
            shown(slot.visit(12 * MIN, 2 * MIN)),
            ("show+fetch", vec![1])
        );
        // An empty answer is an answer too (the section stays hidden without asking).
        slot.store(Rc::new(vec![]), 13 * MIN);
        assert_eq!(shown(slot.visit(13 * MIN, 2 * MIN)), ("show", vec![]));
    }

    #[test]
    fn an_answer_left_unshown_for_ten_minutes_is_dropped() {
        let slot = Slot::default();
        slot.store(Rc::new(vec![7]), 0);
        slot.leave(MIN);
        assert_eq!(
            shown(slot.visit(MIN + GC_MS - 1, CHART_STALE_MS)),
            ("show", vec![7])
        );
        // Each leave restarts the clock.
        slot.leave(20 * MIN);
        assert_eq!(
            shown(slot.visit(20 * MIN + GC_MS, CHART_STALE_MS)),
            ("fetch", vec![])
        );
        assert_eq!(
            shown(slot.visit(40 * MIN, CHART_STALE_MS)),
            ("fetch", vec![])
        );
    }
}
