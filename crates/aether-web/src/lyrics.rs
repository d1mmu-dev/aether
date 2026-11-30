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
        if text.is_empty() {
            continue;
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
