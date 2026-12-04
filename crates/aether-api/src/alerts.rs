//! Administrator alerts the server raises on its own (M8, D-393; upstream `syncEnrichmentFailureAlert`,
//! `encryptedFields.sendNotice`): what enrichment could not finish, and stored secrets the current
//! key cannot open. Checked first after a minute, then every five; an alert that did not change is
//! not raised again, and one whose cause is gone is removed.

use std::time::Duration;

use aether_db::notifications::New;
use aether_db::settings_kv::{self, Key};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::routes::notifications::{notify_admins, resolve};
use crate::state::AppState;

const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(300);
pub const ENRICHMENT_FAILURES_KEY: &str = "enrichment-failures";

pub fn spawn(state: AppState, shutdown: CancellationToken) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut wait = FIRST;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
            }
            check(&state).await;
            wait = EVERY;
        }
    })
}

/// One pass of every check.
pub async fn check(state: &AppState) {
    enrichment_failures(state).await;
    unreadable_secrets(state).await;
    remote_ml(state).await;
}

/// The group key of a remote machine-learning server's alert.
pub fn remote_ml_key(url: &str) -> String {
    format!("remote-ml:{url}")
}

/// One alert per listed server that cannot be used (D-395); analysis then runs locally.
async fn remote_ml(state: &AppState) {
    use aether_ident::remote_ml::Health;
    let ctx = state.ident_ctx();
    let statuses = ctx.embedding_runtime.remote_ml.statuses();
    // Alerts of servers no longer listed, or healthy again, go.
    let open = aether_db::notifications::group_keys(&state.pool, "remote-ml:")
        .await
        .unwrap_or_default();
    for key in open {
        let still_down = statuses
            .iter()
            .any(|s| s.health == Health::Error && remote_ml_key(&s.url) == key);
        if !still_down {
            resolve(state, &key).await;
        }
    }
    for server in statuses.iter().filter(|s| s.health == Health::Error) {
        let error = server.error.clone().unwrap_or_default();
        let alert = New {
            kind: "error".into(),
            title: "Machine learning server unavailable".into(),
            message: Some(format!(
                "{}: {error}. Audio analysis runs on this server until it answers again.",
                server.url
            )),
            metadata: Some(json!({
                "href": "/settings#library",
                "remoteMl": server.url,
                "error": error,
            })),
            group_key: Some(remote_ml_key(&server.url)),
            renotify: false,
        };
        notify_admins(state, &alert).await;
    }
}

fn count(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

async fn enrichment_failures(state: &AppState) {
    let c = match aether_db::enrichment::failure_counts(&state.pool).await {
        Ok(c) => c,
        Err(e) => return tracing::warn!(error = %e, "could not count enrichment failures"),
    };
    if c.total == 0 {
        return resolve(state, ENRICHMENT_FAILURES_KEY).await;
    }
    let parts: Vec<String> = [
        (c.artist, "artist", "artists"),
        (c.track, "track", "tracks"),
        (c.audio, "audio analysis", "audio analyses"),
        (c.vibe, "vibe embedding", "vibe embeddings"),
        (c.scan, "fingerprint", "fingerprints"),
        (c.podcast, "podcast", "podcasts"),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| count(n, one, many))
    .collect();
    let alert = New {
        kind: "error".into(),
        title: "Enrichment failures".into(),
        message: Some(format!(
            "{} could not be enriched: {}.",
            count(c.total, "item", "items"),
            parts.join(", ")
        )),
        metadata: Some(json!({
            "href": "/settings#library",
            "counts": { "artist": c.artist, "track": c.track, "audio": c.audio, "vibe": c.vibe,
                        "scan": c.scan, "podcast": c.podcast, "total": c.total },
        })),
        group_key: Some(ENRICHMENT_FAILURES_KEY.into()),
        renotify: false,
    };
    notify_admins(state, &alert).await;
}

fn label(key: Key) -> &'static str {
    match key {
        Key::AcoustidApiKey => "The AcoustID API key",
        Key::FanartApiKey => "The fanart.tv API key",
        Key::SlskdApiKey => "The slskd API key",
        Key::MachineLearningApiKey => "The machine learning API key",
        _ => "A stored secret",
    }
}

async fn unreadable_secrets(state: &AppState) {
    let secrets = match settings_kv::secrets_readable(&state.pool, &state.cipher).await {
        Ok(s) => s,
        Err(e) => return tracing::warn!(error = %e, "could not read the stored secrets"),
    };
    for (key, readable) in secrets {
        let group = format!("unreadable-credential:{}", key.name());
        if readable {
            resolve(state, &group).await;
            continue;
        }
        let alert = New {
            kind: "system".into(),
            title: format!("{} cannot be read", label(key)),
            message: Some(
                "The stored value could not be decrypted, so it counts as not set. Restore the \
                 server's settings key, or enter the value again in Settings."
                    .into(),
            ),
            metadata: Some(json!({
                "href": if key == Key::SlskdApiKey { "/settings#sources" } else { "/settings#server" },
                "secret": key.name(),
            })),
            group_key: Some(group),
            renotify: false,
        };
        notify_admins(state, &alert).await;
    }
}
