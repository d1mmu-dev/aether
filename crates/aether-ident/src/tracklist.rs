//! The tracklist pass (D-402): each library album's MusicBrainz tracklist, stored so the album
//! page shows the tracks the library lacks. The release asked is the album's own (release, else
//! release group via `musicbrainz::catalogue`); an album without either takes the release group
//! of its artist's stored discography with the same edition-less title.

use aether_db::tracklist::{self, Due, Entry};
use aether_net::Outcome;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::musicbrainz::{self, Release};
use crate::stages::BatchReport;
use crate::text::editionless_key;
use crate::{IdentCtx, Mbid};

/// Albums the pass claims at a time.
pub const BATCH: i64 = 10;

/// The release's tracks as stored rows.
pub fn entries(release: &Release) -> Vec<Entry> {
    release
        .media
        .iter()
        .flat_map(|m| {
            m.tracks.iter().map(move |t| Entry {
                disc: m.position.max(1) as i32,
                number: t.position as i32,
                title: if t.title.is_empty() {
                    t.recording.title.clone()
                } else {
                    t.title.clone()
                },
                length_secs: t
                    .length
                    .or(t.recording.length)
                    .map(|ms| ((ms + 500) / 1000) as i32),
                recording_mbid: Some(t.recording.id.0),
            })
        })
        .filter(|e| e.number > 0)
        .collect()
}

/// The release group of `album` in its artist's stored discography (same edition-less title).
async fn discography_group(ctx: &IdentCtx, album: &Due) -> sqlx::Result<Option<Mbid>> {
    let key = editionless_key(&album.title);
    Ok(
        aether_db::discography::of_artist(&ctx.pool, album.artist_id)
            .await?
            .into_iter()
            .find(|e| editionless_key(&e.title) == key)
            .map(|e| Mbid(e.release_group_mbid)),
    )
}

/// Asks MusicBrainz for the tracklists of up to [`BATCH`] claimed albums.
pub async fn run_batch(ctx: &IdentCtx, cancel: &CancellationToken) -> sqlx::Result<BatchReport> {
    let claimed = tracklist::claim(&ctx.pool, BATCH).await?;
    let mut report = BatchReport {
        claimed: claimed.len(),
        ..BatchReport::default()
    };
    for album in claimed {
        if cancel.is_cancelled() {
            break;
        }
        let rg = match album.release_group_mbid {
            Some(rg) => Some(Mbid(rg)),
            None if album.release_mbid.is_none() => discography_group(ctx, &album).await?,
            None => None,
        };
        let release = match (album.release_mbid.map(Mbid), rg) {
            (tagged, Some(rg)) => musicbrainz::catalogue(&ctx.net, rg, tagged)
                .await
                .map(|c| c.release),
            (Some(id), None) => musicbrainz::release(&ctx.net, id).await,
            // Nothing to ask by: answered as no tracklist, asked again after the refresh.
            (None, None) => Outcome::Absent(aether_net::Evidence(serde_json::Value::Null)),
        };
        let found = match release {
            Outcome::Answered(r) => entries(&r),
            Outcome::Absent(_) => Vec::new(),
            _ => {
                debug!(album = %album.id, "MusicBrainz did not answer the tracklist; asked again later");
                tracklist::unanswered(&ctx.pool, album.id).await?;
                report.failed += 1;
                continue;
            }
        };
        tracklist::save(&ctx.pool, album.id, album.source(), &found).await?;
        report.done += 1;
    }
    Ok(report)
}
