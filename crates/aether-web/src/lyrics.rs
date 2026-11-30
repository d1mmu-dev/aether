//! LRC presentation. Times are integer milliseconds, as in the reference frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub at: u64,
    pub text: String,
}

pub fn parse(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let raw = raw.trim();
        let Some((stamp, text)) = raw.strip_prefix('[').and_then(|s| s.split_once(']')) else {
            continue;
        };
        let Some((minutes, seconds)) = stamp.split_once(':') else {
            continue;
        };
        if minutes.len() != 2 || !minutes.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let (seconds, fraction) = seconds.split_once(['.', ':']).unwrap_or((seconds, ""));
        if seconds.len() != 2 || !seconds.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let fraction = match fraction.len() {
            0 => 0,
            2 | 3 if fraction.bytes().all(|b| b.is_ascii_digit()) => {
                let value: u64 = fraction.parse().unwrap_or(0);
                if fraction.len() == 2 {
                    value * 10
                } else {
                    value
                }
            }
            _ => continue,
        };
        let text = text.trim_start();
        let minutes: u64 = minutes.parse().unwrap_or(0);
        let seconds: u64 = seconds.parse().unwrap_or(0);
        lines.push(Line {
            at: minutes * 60_000 + seconds * 1000 + fraction,
            text: text.into(),
        });
    }
    lines.sort_by_key(|line| line.at);
    lines
}

pub fn active(lines: &[Line], seconds: f64) -> Option<usize> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let at = seconds * 1000.0;
    lines
        .partition_point(|line| line.at as f64 <= at)
        .checked_sub(1)
        .filter(|&i| !lines[i].text.is_empty())
}

/// Manual navigation suspends automatic centering for three seconds after the last interaction.
#[derive(Default)]
pub struct Follow {
    until: u64,
    centered: Option<usize>,
    pointer: Option<i32>,
}

impl Follow {
    pub fn manual(&mut self, now: u64) {
        self.until = now.saturating_add(3000);
        self.centered = None;
    }
    pub fn hold(&mut self, pointer: i32, now: u64) {
        self.pointer = Some(pointer);
        self.manual(now);
    }
    pub fn release(&mut self, pointer: i32, now: u64) {
        if self.pointer == Some(pointer) {
            self.pointer = None;
            self.manual(now);
        }
    }
    pub fn scrolled(&mut self, now: u64) {
        // Wheel momentum and native touch scrolling continue after pointer-up/cancel.
        // Our own centering has no preceding manual gesture, so it never extends the pause.
        if self.pointer.is_some() || now < self.until {
            self.manual(now);
        }
    }
    pub fn target(&mut self, now: u64, active: Option<usize>) -> Option<usize> {
        if self.pointer.is_some() || now < self.until || self.centered == active {
            return None;
        }
        self.centered = active;
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamped_empty_lines_end_the_previous_vocal_phrase() {
        let lines = parse(
            "[00:47.97]I could magically heal you\n[00:51.17] \n[01:04.48]You are far beyond\n[01:10.31]Next verse\n[01:14.00] ",
        );
        assert_eq!(active(&lines, 50.0), Some(0));
        assert_eq!(active(&lines, 51.17), None);
        assert_eq!(active(&lines, 60.0), None);
        assert_eq!(active(&lines, 68.0), Some(2));
        assert_eq!(active(&lines, 75.0), None);
    }

    #[test]
    fn follow_centers_the_current_verse_on_open_and_when_it_changes() {
        let mut f = Follow::default();
        assert_eq!(f.target(0, Some(17)), Some(17));
        assert_eq!(f.target(100, Some(17)), None);
        assert_eq!(f.target(200, Some(18)), Some(18));
        assert_eq!(f.target(300, None), None);
        assert_eq!(f.target(400, Some(18)), Some(18));
    }

    #[test]
    fn manual_navigation_resumes_after_three_seconds_even_on_the_same_verse() {
        let mut f = Follow::default();
        f.target(0, Some(17));
        f.manual(1000);
        assert_eq!(f.target(3999, Some(17)), None);
        assert_eq!(f.target(4000, Some(17)), Some(17));
        f.manual(4100);
        f.manual(6000);
        assert_eq!(f.target(8999, Some(19)), None);
        assert_eq!(f.target(9000, Some(19)), Some(19));
    }

    #[test]
    fn dragging_and_inertial_scroll_extend_manual_navigation_but_auto_scroll_does_not() {
        let mut f = Follow::default();
        f.hold(7, 0);
        assert_eq!(f.target(10_000, Some(4)), None);
        f.release(8, 10_000);
        assert_eq!(f.target(11_000, Some(4)), None);
        f.release(7, 12_000);
        f.scrolled(14_000);
        assert_eq!(f.target(16_999, Some(6)), None);
        assert_eq!(f.target(17_000, Some(6)), Some(6));
        f.scrolled(17_010);
        assert_eq!(
            f.target(17_020, Some(6)),
            None,
            "programmatic scroll must not create a follow loop"
        );
        assert_eq!(f.target(17_030, Some(7)), Some(7));
    }

    #[test]
    fn active_line_follows_seek_in_both_directions_and_uses_the_last_equal_timestamp() {
        let lines = parse("[00:01]A\n[00:02]B\n[00:02]C\n[00:04]D");
        assert_eq!(active(&lines, 0.9), None);
        assert_eq!(active(&lines, 1.0), Some(0));
        assert_eq!(active(&lines, 2.0), Some(2));
        assert_eq!(active(&lines, 99.0), Some(3));
        assert_eq!(active(&lines, 1.5), Some(0));
        assert_eq!(active(&lines, f64::NAN), None);
        assert_eq!(active(&lines, f64::INFINITY), None);
        assert_eq!(active(&[], 10.0), None);
    }

    #[test]
    fn lrc_timestamps_are_sorted_and_metadata_and_invalid_lines_are_ignored() {
        assert_eq!(
            parse(
                "[ar:AC/DC]\n[00:12.345]Second\n[00:01.20]First\n[00:03:45]Colon\n[99:xx]broken\n[00:02]\nplain"
            ),
            vec![
                Line {
                    at: 1200,
                    text: "First".into()
                },
                Line {
                    at: 2000,
                    text: String::new()
                },
                Line {
                    at: 3450,
                    text: "Colon".into()
                },
                Line {
                    at: 12345,
                    text: "Second".into()
                },
            ]
        );
    }
}
