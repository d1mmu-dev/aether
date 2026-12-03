//! Pure presentation of the changelog (upstream `app/changelog/page.tsx`, `components/whats-new/ReleaseBody.tsx`
//! and `ReleaseLinks.tsx`), kept free of DOM so it is tested natively. Every text the server sends stays text:
//! nothing here produces markup.

use std::collections::BTreeSet;

use aether_api_types::releases::{ChangelogItem, ChangelogReply};

/// One block of an item's or a note's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(String),
    /// A block whose every line starts with `- `: the lines without that marker.
    List(Vec<String>),
}

/// Upstream `ReleaseBody`: blank lines separate blocks; a block of lines that each start with `- ` is a list,
/// any other block one paragraph (kept as received, single line breaks included).
pub fn body_blocks(text: &str) -> Vec<Block> {
    text.split("\n\n")
        .map(|block| {
            let lines: Vec<&str> = block.split('\n').collect();
            if lines.iter().all(|l| l.starts_with("- ")) {
                Block::List(lines.iter().map(|l| l[2..].to_owned()).collect())
            } else {
                Block::Paragraph(block.to_owned())
            }
        })
        .collect()
}

/// The chip beside an item (upstream `StateChip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    /// A tracked action still owed.
    Open,
    /// An action the server saw done.
    Done,
    /// A choice's recorded answer; `explicit` when the listener said it, not when closing the window did.
    Said { enabled: bool, explicit: bool },
}

pub fn item_state(item: &ChangelogItem) -> Option<ItemState> {
    if item.open == Some(true) {
        return Some(ItemState::Open);
    }
    if item.done == Some(true) {
        return Some(ItemState::Done);
    }
    item.answer.as_ref().map(|a| ItemState::Said {
        enabled: a.enabled,
        explicit: a.decided_by == "EXPLICIT",
    })
}

/// One row of the "still open" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRow {
    pub version: String,
    pub key: String,
    pub title: String,
}

/// Every open item, release by release (newest first), in item order.
pub fn open_items(reply: &ChangelogReply) -> Vec<OpenRow> {
    reply
        .releases
        .iter()
        .flat_map(|r| {
            r.items
                .iter()
                .filter(|i| i.open == Some(true))
                .map(|i| OpenRow {
                    version: r.version.clone(),
                    key: i.key.clone(),
                    title: i.title.clone(),
                })
        })
        .collect()
}

/// The newest release the listener has not closed yet: its date line says so.
pub fn unread(reply: &ChangelogReply, index: usize) -> bool {
    index == 0 && reply.releases.first().is_some_and(|r| !r.dismissed)
}

/// Upstream `shortVersion`: major.minor.
pub fn short_version(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// Where an item's link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// An http or https address, opened in a new tab.
    External(String),
    /// A page of this app (`/path`), followed in place.
    Internal(String),
}

/// Upstream `ReleaseLinks` opens http(s) addresses in a new tab and everything else as an in-app link. Here only
/// a same-origin path counts as in-app; any other scheme (`javascript:`, `data:`), a protocol-relative `//host`
/// or a backslash form a browser may read as one is dropped.
pub fn link_target(href: &str) -> Option<LinkTarget> {
    if href
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    match rest {
        Some(host) if !host.is_empty() && !host.starts_with('/') => {
            Some(LinkTarget::External(href.to_owned()))
        }
        Some(_) => None,
        None if href.starts_with('/') && !href.starts_with("//") => {
            Some(LinkTarget::Internal(href.to_owned()))
        }
        None => None,
    }
}

/// The items a deep link (`/changelog#<version>`) opens: every item of that release.
pub fn linked_keys(reply: &ChangelogReply, version: &str) -> BTreeSet<String> {
    reply
        .releases
        .iter()
        .find(|r| r.version == version)
        .map(|r| r.items.iter().map(|i| i.key.clone()).collect())
        .unwrap_or_default()
}

/// The release a location hash names (`#1.11.0`, percent-encoded or not); `None` for no hash, an empty one or
/// a malformed escape (upstream's `decodeURIComponent` would throw there).
pub fn fragment(hash: &str) -> Option<String> {
    let raw = hash.strip_prefix('#').unwrap_or(hash).as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes).ok().filter(|s| !s.is_empty())
}

/// The in-page address of a release (`/changelog#1.11.0`): anything but unreserved URL characters is
/// percent-encoded, so a version can never end the fragment or reach another page.
pub fn release_href(version: &str) -> String {
    let mut href = String::from("/changelog#");
    for b in version.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            href.push(char::from(b));
        } else {
            href.push_str(&format!("%{b:02X}"));
        }
    }
    href
}

/// The open items after the listener opens or closes `key`: the first choice starts from what the deep link
/// opened (upstream `toggle`).
pub fn toggled(
    chosen: Option<&BTreeSet<String>>,
    linked: &BTreeSet<String>,
    key: &str,
) -> BTreeSet<String> {
    let mut next = chosen.unwrap_or(linked).clone();
    if !next.remove(key) {
        next.insert(key.to_owned());
    }
    next
}

/// The open items after following an open item's link: it is opened, nothing is closed.
pub fn opened(
    chosen: Option<&BTreeSet<String>>,
    linked: &BTreeSet<String>,
    key: &str,
) -> BTreeSet<String> {
    let mut next = chosen.unwrap_or(linked).clone();
    next.insert(key.to_owned());
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::whats_new::tests::{EMPTY, ONE_RELEASE, through};
    use aether_api_types::releases::{ChangelogRelease, ChoiceAnswer};

    fn item(key: &str) -> ChangelogItem {
        ChangelogItem {
            key: key.into(),
            kind: "action".into(),
            title: format!("Title {key}"),
            summary: "s".into(),
            body: "b".into(),
            ..Default::default()
        }
    }

    fn release(version: &str, dismissed: bool, items: Vec<ChangelogItem>) -> ChangelogRelease {
        ChangelogRelease {
            version: version.into(),
            title: format!("Aether {version}"),
            summary: "s".into(),
            date: "2026-11-01".into(),
            note: None,
            dismissed,
            items,
        }
    }

    fn reply(releases: Vec<ChangelogRelease>) -> ChangelogReply {
        ChangelogReply {
            releases,
            open_count: 0,
        }
    }

    fn set(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|k| (*k).to_owned()).collect()
    }

    #[test]
    fn a_body_splits_into_paragraphs_and_dash_lists() {
        let text = "First line\nsame paragraph.\n\n- one\n- two <b>\n\n- mixed\nnot a list";
        assert_eq!(
            body_blocks(text),
            vec![
                Block::Paragraph("First line\nsame paragraph.".into()),
                Block::List(vec!["one".into(), "two <b>".into()]),
                Block::Paragraph("- mixed\nnot a list".into()),
            ]
        );
        assert_eq!(
            body_blocks("Synthetic text."),
            vec![Block::Paragraph("Synthetic text.".into())]
        );
        // Markup and entities are text, kept exactly as received.
        assert_eq!(
            body_blocks("<script>alert(1)</script> &amp;"),
            vec![Block::Paragraph("<script>alert(1)</script> &amp;".into())]
        );
        // `-` without the space is no list marker.
        assert_eq!(body_blocks("-x"), vec![Block::Paragraph("-x".into())]);
    }

    #[test]
    fn the_state_chip_prefers_open_then_done_then_the_answer() {
        let mut i = item("a");
        assert_eq!(item_state(&i), None);
        i.answer = Some(ChoiceAnswer {
            enabled: false,
            decided_by: "DISMISSED".into(),
        });
        assert_eq!(
            item_state(&i),
            Some(ItemState::Said {
                enabled: false,
                explicit: false
            })
        );
        i.answer = Some(ChoiceAnswer {
            enabled: true,
            decided_by: "EXPLICIT".into(),
        });
        assert_eq!(
            item_state(&i),
            Some(ItemState::Said {
                enabled: true,
                explicit: true
            })
        );
        i.done = Some(true);
        assert_eq!(item_state(&i), Some(ItemState::Done));
        i.open = Some(true);
        assert_eq!(item_state(&i), Some(ItemState::Open));
        // `false` flags say nothing.
        let mut j = item("b");
        j.done = Some(false);
        j.open = Some(false);
        assert_eq!(item_state(&j), None);
    }

    #[test]
    fn the_captured_choice_reads_as_said_on() {
        let r = through(ONE_RELEASE);
        assert_eq!(item_state(&r.releases[0].items[0]), None);
        assert_eq!(
            item_state(&r.releases[0].items[1]),
            Some(ItemState::Said {
                enabled: true,
                explicit: true
            })
        );
    }

    #[test]
    fn open_items_are_listed_release_by_release() {
        let mut a = item("a");
        a.open = Some(true);
        let b = item("b");
        let mut c = item("c");
        c.open = Some(true);
        let r = reply(vec![
            release("1.2.0", false, vec![a, b]),
            release("1.1.0", true, vec![c]),
        ]);
        assert_eq!(
            open_items(&r),
            vec![
                OpenRow {
                    version: "1.2.0".into(),
                    key: "a".into(),
                    title: "Title a".into()
                },
                OpenRow {
                    version: "1.1.0".into(),
                    key: "c".into(),
                    title: "Title c".into()
                },
            ]
        );
        assert!(open_items(&through(EMPTY)).is_empty());
        assert!(open_items(&through(ONE_RELEASE)).is_empty());
    }

    #[test]
    fn only_the_newest_undismissed_release_is_unread() {
        let r = reply(vec![
            release("1.2.0", false, vec![]),
            release("1.1.0", false, vec![]),
        ]);
        assert!(unread(&r, 0));
        assert!(!unread(&r, 1), "older releases never say unread");
        let r = reply(vec![release("1.2.0", true, vec![])]);
        assert!(!unread(&r, 0));
        assert!(!unread(&r, 5), "out of range");
    }

    #[test]
    fn short_versions_keep_major_and_minor() {
        assert_eq!(short_version("1.11.0"), "1.11");
        assert_eq!(short_version("0.2.0"), "0.2");
        assert_eq!(short_version("2"), "2");
        assert_eq!(short_version("1.2.3-beta.1"), "1.2");
    }

    #[test]
    fn only_web_addresses_and_app_paths_are_links() {
        assert_eq!(
            link_target("https://example.org/notes"),
            Some(LinkTarget::External("https://example.org/notes".into()))
        );
        assert_eq!(
            link_target("HTTP://example.org"),
            Some(LinkTarget::External("HTTP://example.org".into()))
        );
        assert_eq!(
            link_target("/settings"),
            Some(LinkTarget::Internal("/settings".into()))
        );
        assert_eq!(
            link_target("/changelog#1.11.0"),
            Some(LinkTarget::Internal("/changelog#1.11.0".into()))
        );
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,x",
            "//evil.example",
            "/\\evil.example",
            "\\\\evil.example",
            "settings",
            "",
            "https://",
            "https://a b",
            "/a\nb",
            " https://example.org",
            "ftp://example.org",
        ] {
            assert_eq!(link_target(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_deep_link_opens_every_item_of_its_release() {
        let r = reply(vec![
            release("1.2.0", false, vec![item("a"), item("b")]),
            release("1.1.0", false, vec![item("c")]),
        ]);
        assert_eq!(linked_keys(&r, "1.2.0"), set(&["a", "b"]));
        assert_eq!(linked_keys(&r, "1.1.0"), set(&["c"]));
        assert!(linked_keys(&r, "9.9.9").is_empty());
        assert!(linked_keys(&r, "").is_empty());
    }

    #[test]
    fn the_hash_is_decoded_like_decode_uri_component() {
        assert_eq!(fragment("#1.11.0").as_deref(), Some("1.11.0"));
        assert_eq!(fragment("1.11.0").as_deref(), Some("1.11.0"));
        assert_eq!(
            fragment("#za%C5%BC%C3%B3%C5%82%C4%87").as_deref(),
            Some("zażółć")
        );
        assert_eq!(fragment("#a%20b").as_deref(), Some("a b"));
        for none in ["", "#", "#%E0", "#%zz", "#%"] {
            assert_eq!(fragment(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_release_address_stays_in_the_page() {
        assert_eq!(release_href("1.11.0"), "/changelog#1.11.0");
        assert_eq!(release_href("1.2.3-beta_1~x"), "/changelog#1.2.3-beta_1~x");
        assert_eq!(release_href("a b/\"<#?"), "/changelog#a%20b%2F%22%3C%23%3F");
        assert_eq!(
            release_href("zażółć"),
            "/changelog#za%C5%BC%C3%B3%C5%82%C4%87"
        );
        // What the page's own deep-link reading decodes back.
        for v in ["1.11.0", "a b/\"<#?", "zażółć"] {
            let href = release_href(v);
            let hash = href.strip_prefix("/changelog").unwrap();
            assert_eq!(fragment(hash).as_deref(), Some(v));
        }
    }

    #[test]
    fn opening_and_closing_starts_from_the_deep_link() {
        let linked = set(&["a", "b"]);
        // First choice: from what the deep link opened.
        assert_eq!(toggled(None, &linked, "a"), set(&["b"]));
        assert_eq!(toggled(None, &linked, "c"), set(&["a", "b", "c"]));
        // Afterwards: from the reader's own choice; the deep link no longer counts.
        let chosen = set(&["c"]);
        assert_eq!(toggled(Some(&chosen), &linked, "c"), set(&[]));
        assert_eq!(toggled(Some(&chosen), &linked, "a"), set(&["a", "c"]));
        // Following an open item's link only ever opens it.
        assert_eq!(opened(None, &linked, "a"), set(&["a", "b"]));
        assert_eq!(opened(Some(&chosen), &linked, "d"), set(&["c", "d"]));
        assert_eq!(opened(Some(&chosen), &linked, "c"), set(&["c"]));
    }
}
