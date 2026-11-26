//! The Apple podcast chart country (D-319): two lowercase ASCII letters, as Apple's chart paths
//! name it (`/{country}/rss/toppodcasts/...`). Each profile may choose one; the server-wide
//! `podcastChartCountry` is the default, else [`Country::US`].

use std::fmt;

/// A chart country code, always two lowercase ASCII letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Country([u8; 2]);

impl Country {
    /// Apple's default store and the fallback when nothing valid is stored.
    pub const US: Country = Country(*b"us");

    /// `raw` trimmed and lowercased, if it is then exactly two ASCII letters.
    pub fn parse(raw: &str) -> Option<Country> {
        match raw.trim().as_bytes() {
            &[a, b] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
                Some(Country([a.to_ascii_lowercase(), b.to_ascii_lowercase()]))
            }
            _ => None,
        }
    }

    pub fn as_str(&self) -> &str {
        // Both bytes are ASCII letters by construction.
        std::str::from_utf8(&self.0).unwrap_or("us")
    }
}

impl fmt::Display for Country {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_letters_trimmed_and_lowercased() {
        assert_eq!(
            Country::parse("pl").map(|c| c.to_string()).as_deref(),
            Some("pl")
        );
        assert_eq!(Country::parse(" DE ").unwrap().as_str(), "de");
        assert_eq!(Country::parse("Gb").unwrap(), Country::parse("gb").unwrap());
        assert_eq!(Country::parse("us"), Some(Country::US));
    }

    #[test]
    fn refuses_anything_else() {
        for bad in [
            "", " ", "u", "usa", "1a", "a1", "p-", "éé", "ü", "ßs", "p l",
        ] {
            assert_eq!(Country::parse(bad), None, "{bad:?}");
        }
    }
}
