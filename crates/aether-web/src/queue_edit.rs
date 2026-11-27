//! Queue edits behind the up-next panel (upstream `lib/queue-edit.ts`): where an added track goes, what a
//! removal does to the playing index and the insert cursor, and which rows may move.
//!
//! Aether's shuffle picks a random next track and keeps no shuffled order (D-282), so upstream's
//! `shuffleIndices` bookkeeping has no counterpart here.

/// Inserts `item` at the up-next `cursor` (clamped to the end) and returns the cursor for the next add:
/// right after it, so several adds keep their order (upstream `insertTrack`).
pub fn insert<T>(queue: &mut Vec<T>, cursor: usize, item: T) -> usize {
    let at = cursor.min(queue.len());
    queue.insert(at, item);
    at + 1
}

/// The playing index and the insert cursor after a removal (upstream `removeTrack`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub current: usize,
    pub cursor: usize,
}

/// Removes `index`; `None` when it is out of range. Entries before the playing one shift it back; removing
/// the playing entry keeps its place (the next entry plays there), or wraps to the start past the end.
pub fn remove<T>(
    queue: &mut Vec<T>,
    current: usize,
    cursor: usize,
    index: usize,
) -> Option<Removed> {
    if index >= queue.len() {
        return None;
    }
    queue.remove(index);
    let cursor = if index < cursor { cursor - 1 } else { cursor };
    let current = if index < current {
        current - 1
    } else if index == current && index >= queue.len() {
        0
    } else {
        current
    };
    Some(Removed { current, cursor })
}

/// Swaps an upcoming entry with its neighbour above (`up`) or below. Only what is still to play moves: both
/// entries must come after the playing one. `false` when the move is not allowed.
pub fn move_upcoming<T>(queue: &mut [T], current: usize, index: usize, up: bool) -> bool {
    if !can_move(queue.len(), current, index, up) {
        return false;
    }
    let other = if up { index - 1 } else { index + 1 };
    queue.swap(index, other);
    true
}

/// Whether the upcoming entry `index` can move up / down (the panel disables the other buttons).
pub fn can_move(len: usize, current: usize, index: usize, up: bool) -> bool {
    let upcoming = index > current && index < len;
    if up {
        upcoming && index > current + 1
    } else {
        upcoming && index + 1 < len
    }
}

/// How many entries come after the playing one (upstream's "up next" count).
pub fn up_next(len: usize, current: usize) -> usize {
    len.saturating_sub(current + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(ids: &[&'static str]) -> Vec<&'static str> {
        ids.to_vec()
    }

    #[test]
    fn adds_go_right_after_the_playing_track_and_keep_their_order() {
        let mut queue = q(&["a", "b", "c"]);
        // Playing "a": the cursor starts right after it.
        let cursor = insert(&mut queue, 1, "x");
        assert_eq!(queue, ["a", "x", "b", "c"]);
        assert_eq!(cursor, 2);
        let cursor = insert(&mut queue, cursor, "y");
        assert_eq!(queue, ["a", "x", "y", "b", "c"]);
        assert_eq!(cursor, 3);
    }

    #[test]
    fn an_add_past_the_end_appends() {
        let mut queue = q(&["a"]);
        assert_eq!(insert(&mut queue, 9, "x"), 2);
        assert_eq!(queue, ["a", "x"]);
    }

    #[test]
    fn removing_an_upcoming_entry_keeps_the_playing_index() {
        let mut queue = q(&["a", "b", "c", "d"]);
        let r = remove(&mut queue, 1, 3, 2).unwrap();
        assert_eq!(queue, ["a", "b", "d"]);
        assert_eq!(
            r,
            Removed {
                current: 1,
                cursor: 2
            }
        );
    }

    #[test]
    fn removing_after_the_cursor_leaves_the_cursor() {
        let mut queue = q(&["a", "b", "c", "d"]);
        let r = remove(&mut queue, 0, 1, 3).unwrap();
        assert_eq!(queue, ["a", "b", "c"]);
        assert_eq!(
            r,
            Removed {
                current: 0,
                cursor: 1
            }
        );
    }

    #[test]
    fn removing_a_played_entry_shifts_the_playing_index_back() {
        let mut queue = q(&["a", "b", "c"]);
        let r = remove(&mut queue, 2, 3, 0).unwrap();
        assert_eq!(queue, ["b", "c"]);
        assert_eq!(
            r,
            Removed {
                current: 1,
                cursor: 2
            }
        );
        assert_eq!(queue[r.current], "c");
    }

    #[test]
    fn removing_the_playing_entry_plays_the_next_in_its_place_or_wraps() {
        let mut queue = q(&["a", "b", "c"]);
        let r = remove(&mut queue, 1, 2, 1).unwrap();
        assert_eq!((queue.clone(), r.current), (vec!["a", "c"], 1));
        let r = remove(&mut queue, 1, 2, 1).unwrap();
        assert_eq!((queue.clone(), r.current), (vec!["a"], 0));
    }

    #[test]
    fn removing_out_of_range_changes_nothing() {
        let mut queue = q(&["a"]);
        assert_eq!(remove(&mut queue, 0, 1, 5), None);
        assert_eq!(queue, ["a"]);
    }

    #[test]
    fn only_upcoming_entries_move_and_never_past_the_playing_one() {
        let mut queue = q(&["a", "b", "c", "d"]);
        // Playing "b": "d" moves up over "c".
        assert!(move_upcoming(&mut queue, 1, 3, true));
        assert_eq!(queue, ["a", "b", "d", "c"]);
        // The first upcoming entry cannot move above the playing one.
        assert!(!move_upcoming(&mut queue, 1, 2, true));
        // The last entry cannot move down.
        assert!(!move_upcoming(&mut queue, 1, 3, false));
        // A played entry does not move.
        assert!(!move_upcoming(&mut queue, 1, 0, false));
        assert!(move_upcoming(&mut queue, 1, 2, false));
        assert_eq!(queue, ["a", "b", "c", "d"]);
    }

    #[test]
    fn move_buttons_are_enabled_like_upstream() {
        // len 4, playing 1: rows 2 and 3 are upcoming.
        assert!(!can_move(4, 1, 2, true));
        assert!(can_move(4, 1, 2, false));
        assert!(can_move(4, 1, 3, true));
        assert!(!can_move(4, 1, 3, false));
        assert!(!can_move(4, 1, 1, false));
    }

    #[test]
    fn up_next_counts_what_follows_the_playing_entry() {
        assert_eq!(up_next(0, 0), 0);
        assert_eq!(up_next(1, 0), 0);
        assert_eq!(up_next(5, 1), 3);
        assert_eq!(up_next(3, 7), 0);
    }
}
