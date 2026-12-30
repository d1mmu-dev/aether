//! The discography pass (D-399): each library artist's MusicBrainz albums and EPs, stored so the
//! artist page lists the ones the library lacks without a lookup on a page view. Same filter as
//! upstream's artist page (`routes/library/artists.ts`): studio albums and EPs, no live,
//! compilation, soundtrack, remix, DJ-mix, mixtape, demo, interview or spoken-word groups.

use aether_db::discography::{self, Entry};
use aether_net::Outcome;
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::musicbrainz::{self, ReleaseGroup};
use crate::stages::BatchReport;
use crate::{IdentCtx, Mbid};

/// Artists the pass claims at a time.
pub const BATCH: i64 = 10;

/// Secondary types that keep a group off the page (upstream's `excludedSecondaryTypes`).
const EXCLUDED: [&str; 11] = [
    "Live",
    "Compilation",
    "Soundtrack",
    "Remix",
    "DJ-mix",
    "Mixtape/Street",
    "Demo",
    "Interview",
    "Audio drama",
    "Audiobook",
    "Spokenword",
];

/// The groups the page offers: albums and EPs without an excluded secondary type.
pub fn shown(groups: Vec<ReleaseGroup>) -> Vec<Entry> {
    groups
        .into_iter()
        .filter_map(|g| {
            let kind = g.primary_type.filter(|t| t == "Album" || t == "EP")?;
            if g.secondary_types
                .iter()
                .any(|t| EXCLUDED.contains(&t.as_str()))
            {
                return None;
            }
            Some(Entry {
                release_group_mbid: g.id.0,
                title: g.title,
                primary_type: kind,
                first_release_date: g.first_release_date.filter(|d| !d.is_empty()),
            })
        })
        .collect()
}

/// Asks MusicBrainz for the discographies of up to [`BATCH`] claimed artists.
pub async fn run_batch(ctx: &IdentCtx, cancel: &CancellationToken) -> sqlx::Result<BatchReport> {
    let claimed = discography::claim(&ctx.pool, BATCH).await?;
    let mut report = BatchReport {
        claimed: claimed.len(),
        ..BatchReport::default()
    };
    for a in claimed {
        if cancel.is_cancelled() {
            // The claim lapses on its own.
            break;
        }
        let entries = match musicbrainz::all_artist_release_groups(&ctx.net, Mbid(a.mbid)).await {
            Outcome::Answered(groups) => shown(groups),
            Outcome::Absent(_) => Vec::new(),
            _ => {
                debug!(artist = %a.id, "MusicBrainz did not answer the discography; asked again later");
                discography::unanswered(&ctx.pool, a.id).await?;
                report.failed += 1;
                continue;
            }
        };
        discography::save(&ctx.pool, a.id, a.mbid, &entries).await?;
        report.done += 1;
    }
    Ok(report)
}
