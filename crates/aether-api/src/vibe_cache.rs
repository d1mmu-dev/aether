//! One compressed map per content hash, shared by requests and profiles (library data only).
use axum::body::Bytes;
use base64::Engine;
use flate2::{Compression, write::GzEncoder};
use sha1::{Digest as _, Sha1};
use sha2::{Digest, Sha256};
use std::io::Write;
use tokio::sync::Mutex;

/// Express 4 `etag` 1.8.1's weak form: `W/"<length hex>-<SHA-1 base64, 27 chars>"`, computed over
/// the exact bytes of one representation (D-185). Not a content-addressed cache key: two
/// representations of the same content (identity vs gzip) get different validators on purpose.
pub(crate) fn weak_etag(bytes: &[u8]) -> String {
    let digest = Sha1::digest(bytes);
    let hash = base64::engine::general_purpose::STANDARD.encode(digest);
    format!("W/\"{:x}-{}\"", bytes.len(), &hash[..27])
}

/// Upstream `fresh` 0.5.2's `If-None-Match`: compared weakly (a bare and a `W/`-prefixed form of
/// the same tag both match), `*` always matches, and a list of tags is tried in order.
pub(crate) fn if_none_match(header: Option<&str>, etag: &str) -> bool {
    let Some(header) = header else {
        return false;
    };
    let bare = etag.strip_prefix("W/").unwrap_or(etag);
    header
        .split(',')
        .map(str::trim)
        .any(|token| token == "*" || token.strip_prefix("W/").unwrap_or(token) == bare)
}

/// Upstream `fresh` 0.5.2's full freshness check. We never send `Last-Modified`, so an
/// `If-Modified-Since` header always counts as stale here (there is nothing to compare it to) —
/// matching `fresh`'s own behaviour when the response carries no `last-modified`.
pub(crate) fn fresh(
    none_match_header: Option<&str>,
    cache_control_header: Option<&str>,
    modified_since_header: Option<&str>,
    etag: &str,
) -> bool {
    if none_match_header.is_none() && modified_since_header.is_none() {
        return false;
    }
    let no_cache = cache_control_header.is_some_and(|value| {
        value
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("no-cache"))
    });
    if no_cache {
        return false;
    }
    if let Some(none_match) = none_match_header
        && none_match.trim() != "*"
        && !if_none_match(Some(none_match), etag)
    {
        return false;
    }
    // `If-Modified-Since` with no `Last-Modified` to compare against is always stale.
    modified_since_header.is_none()
}

type Entry = ([u8; 32], Bytes);
#[derive(Default)]
pub struct VibeMapCache {
    entry: Mutex<Option<Entry>>,
}

impl VibeMapCache {
    pub(crate) async fn gzip(&self, json: Vec<u8>) -> anyhow::Result<Bytes> {
        // Hash the actual response: albums/artists lack updated_at, so a version-only key
        // cannot observe every title/cover/name edit. SHA-256 instead of upstream SHA-1.
        let (key, json) = tokio::task::spawn_blocking(move || {
            let key: [u8; 32] = Sha256::digest(&json).into();
            (key, json)
        })
        .await?;
        let mut entry = self.entry.lock().await;
        if let Some((prior, body)) = entry.as_ref()
            && *prior == key
        {
            return Ok(body.clone());
        }
        let body = tokio::task::spawn_blocking(move || -> std::io::Result<Bytes> {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(&json)?;
            encoder.finish().map(Bytes::from)
        })
        .await??;
        *entry = Some((key, body.clone()));
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn identical_content_reuses_allocation_and_changed_content_replaces_it() {
        let cache = VibeMapCache::default();
        let first = cache.gzip(b"map-version-one".to_vec()).await.unwrap();
        let same = cache.gzip(b"map-version-one".to_vec()).await.unwrap();
        assert_eq!(first.as_ptr(), same.as_ptr());
        let changed = cache.gzip(b"map-version-two".to_vec()).await.unwrap();
        assert_ne!(first, changed);
        let again = cache.gzip(b"map-version-two".to_vec()).await.unwrap();
        assert_eq!(changed.as_ptr(), again.as_ptr());
    }

    #[test]
    fn weak_etag_matches_express_etag_1_8_1() {
        // node: `createHash('sha1').update(entity,'utf8').digest('base64').substring(0,27)`.
        assert_eq!(
            weak_etag(br#"{"computing":true}"#),
            "W/\"12-01nyK7ccFq4YSQ339mOKoKcOqPM\""
        );
        assert_eq!(weak_etag(b"a"), "W/\"1-hvfkN/qlp/zhXR3cuerq6jd2Z7g\"");
    }

    #[test]
    fn if_none_match_is_weak_star_and_lists() {
        let tag = weak_etag(b"content");
        let strong = tag.trim_start_matches("W/");
        assert!(if_none_match(Some(&tag), &tag));
        assert!(if_none_match(Some(strong), &tag));
        assert!(if_none_match(Some("*"), &tag));
        assert!(if_none_match(Some(&format!("\"x\", {tag}")), &tag));
        assert!(!if_none_match(Some("\"other\""), &tag));
        assert!(!if_none_match(None, &tag));
        // A gzip validator never satisfies an identity request's tag, or the reverse.
        let other = weak_etag(b"different content");
        assert!(!if_none_match(Some(&other), &tag));
    }

    #[test]
    fn fresh_follows_the_fresh_0_5_2_algorithm() {
        let tag = weak_etag(b"content");
        // Unconditional: never fresh.
        assert!(!fresh(None, None, None, &tag));
        // A matching If-None-Match alone is fresh.
        assert!(fresh(Some(&tag), None, None, &tag));
        assert!(fresh(Some("*"), None, None, &tag));
        // Cache-Control: no-cache forces staleness even over a matching tag.
        assert!(!fresh(Some(&tag), Some("no-cache"), None, &tag));
        assert!(!fresh(Some(&tag), Some("max-age=0, no-cache"), None, &tag));
        // A mismatched tag is stale regardless of anything else.
        assert!(!fresh(Some("\"other\""), None, None, &tag));
        // We never send Last-Modified, so If-Modified-Since always counts as stale, with or
        // without a matching If-None-Match alongside it.
        assert!(!fresh(
            None,
            None,
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            &tag
        ));
        assert!(!fresh(
            Some(&tag),
            None,
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            &tag
        ));
    }
}
