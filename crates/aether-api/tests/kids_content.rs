//! Kids profiles (D-246 follow-up): explicit music is hidden everywhere, and a parent's
//! approvals limit a kids profile to them. Enforced by one layer (`aether_api::kids`).

mod common;

use aether_test_support::profiles::seed_account;
use axum::http::StatusCode;
use axum_test::TestServer;
use common::library::{Seed, seed};
use serde_json::Value;
use sqlx::PgPool;

fn ids(body: &Value, key: &str) -> Vec<String> {
    body[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn kids_see_no_explicit_music_and_only_what_a_parent_approved(pool: PgPool) {
    let state = common::state(pool.clone());
    let ana = seed_account(&pool, &state.cipher, "ana", aether_db::users::ROLE_ADMIN).await;
    let clean = seed(&pool, Seed::new("Clean Band", "Good Album", None, "Song")).await;
    let rude = seed(&pool, Seed::new("Rude Band", "Bad Album", None, "Swear")).await;
    let other = seed(&pool, Seed::new("Other Band", "Other Album", None, "Tune")).await;
    sqlx::query("UPDATE tracks SET explicit = true WHERE id = $1")
        .bind(rude.track)
        .execute(&pool)
        .await
        .unwrap();
    let parent = common::session_token(&state, &ana.user, ana.main.id).await;
    let kid = common::session_token(&state, &ana.user, ana.kids.id).await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let get = |token: &str, path: &str| {
        let (server, token, path) = (&server, token.to_owned(), path.to_owned());
        async move { server.get(&path).authorization_bearer(&token).await }
    };

    let tracks = |token: &str| {
        let token = token.to_owned();
        let get = &get;
        async move {
            ids(
                &get(&token, "/api/library/tracks").await.json::<Value>(),
                "tracks",
            )
        }
    };
    assert_eq!(tracks(&parent).await.len(), 3);
    let seen = tracks(&kid).await;
    assert!(
        !seen.contains(&rude.track.to_string()),
        "explicit is hidden"
    );
    assert_eq!(seen.len(), 2);
    for path in [
        format!("/api/library/albums/{}", rude.album),
        format!("/api/library/tracks/{}/stream", rude.track),
    ] {
        get(&kid, &path).await.assert_status(StatusCode::NOT_FOUND);
    }

    // A parent approves one album: the kid then has only that.
    let approve = format!(
        "/api/profiles/{}/allowed/album/{}",
        ana.kids.id, clean.album
    );
    server
        .put(&approve)
        .authorization_bearer(&kid)
        .await
        .assert_status(StatusCode::FORBIDDEN);
    server
        .put(&approve)
        .authorization_bearer(&parent)
        .await
        .assert_status_ok();
    assert_eq!(tracks(&kid).await, vec![clean.track.to_string()]);
    get(&kid, &format!("/api/library/albums/{}", other.album))
        .await
        .assert_status(StatusCode::NOT_FOUND);
    let listed: Value = get(&parent, &format!("/api/profiles/{}/allowed", ana.kids.id))
        .await
        .json();
    assert_eq!(listed["items"][0]["name"], "Good Album");
    assert_eq!(tracks(&parent).await.len(), 3, "the parent sees everything");

    server
        .delete(&approve)
        .authorization_bearer(&parent)
        .await
        .assert_status_ok();
    assert_eq!(tracks(&kid).await.len(), 2);
}
