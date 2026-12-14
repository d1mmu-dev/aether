//! D-403: the search's MusicBrainz artists and the discovery page of an artist, library or
//! not, over a replayed MusicBrainz. `AETHER_NET_DENY_REAL=1`.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use aether_api::AppState;
use aether_core::identify::IdentifySwitch;
use aether_db::PgPool;
use aether_net::record::{Entry, Recording};
use aether_net::testing::Replay;
use aether_net::{Bases, Net, NetConfig};
use axum_test::TestServer;
use serde_json::{Value, json};
use uuid::Uuid;

const MROZU: &str = "0f2c0a11-1111-4111-8111-111111111111";
const OTHER: &str = "0f2c0a11-2222-4222-8222-222222222222";

fn reply(url: &str, body: Value) -> Entry {
    Entry {
        method: "GET".into(),
        url: url.into(),
        status: 200,
        headers: BTreeMap::new(),
        body,
        body_base64: None,
        request_body_sha256: None,
    }
}

fn rg(n: u32, title: &str, kind: &str, secondary: &[&str], date: &str) -> Value {
    json!({"id": format!("00000000-0000-4000-8000-{n:012}"), "title": title, "primary-type": kind,
           "secondary-types": secondary, "first-release-date": date})
}

fn musicbrainz() -> Recording {
    Recording(vec![
        reply(
            "/artist?query=mrozu&limit=10&fmt=json",
            json!({"artists": [
                {"id": MROZU, "name": "Mrozu", "disambiguation": "Polish singer", "country": "PL", "type": "Person"},
                {"id": OTHER, "name": "Mrozu Band"}
            ]}),
        ),
        reply(
            &format!("/artist/{MROZU}?fmt=json"),
            json!({"id": MROZU, "name": "Mrozu", "country": "PL"}),
        ),
        reply(
            &format!(
                "/release-group?artist={MROZU}&type=album|ep|single&limit=100&offset=0&fmt=json"
            ),
            json!({"release-group-count": 4, "release-groups": [
                rg(1, "Rollercoaster", "Album", &[], "2013-03-12"),
                rg(2, "Złote bloki", "Album", &[], "2019-11-08"),
                rg(3, "Aura", "Single", &[], "2016-01-01"),
                rg(4, "Live w Stodole", "Album", &["Live"], "2020-01-01"),
            ]}),
        ),
    ])
}

async fn env(pool: PgPool) -> (TestServer, String, Replay) {
    let replay = Replay::start(musicbrainz()).await;
    let net = Arc::new(Net::new(
        NetConfig::for_tests(Bases::all(&replay.url())),
        pool.clone(),
        IdentifySwitch::new(false, false),
    ));
    let state: AppState = common::state(pool).with_net(net);
    let token = common::user_with_token(&state, "finder").await.1;
    (
        TestServer::new(aether_api::router(state)).unwrap(),
        token,
        replay,
    )
}

/// A library artist "Mrozu" holding "Rollercoaster (Deluxe)"; answers (artist, album).
async fn library_mrozu(pool: &PgPool) -> (Uuid, Uuid) {
    let (artist, album) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO artists (id, name, name_key, mbid) VALUES ($1, 'Mrozu', 'mrozu', $2)")
        .bind(artist)
        .bind(Uuid::parse_str(MROZU).unwrap())
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO albums (id, artist_id, title, title_key) VALUES ($1, $2, 'Rollercoaster (Deluxe)', 'rollercoaster (deluxe)')",
    )
    .bind(album)
    .bind(artist)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, album_id, artist_name, title, codec, path, size, mtime, fingerprint, duration_secs) \
         VALUES ($1, $2, 'Mrozu', 't', 'flac', 'm/r/1.flac', 1, now(), '\\x00', 30)",
    )
    .bind(Uuid::now_v7())
    .bind(album)
    .execute(pool)
    .await
    .unwrap();
    (artist, album)
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_search_lists_musicbrainz_artists_and_marks_the_library_one(pool: PgPool) {
    let (artist, _) = library_mrozu(&pool).await;
    let (server, token, _replay) = env(pool).await;
    let body: Value = server
        .get("/api/search/discover?q=mrozu&type=music")
        .authorization_bearer(&token)
        .await
        .json();
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["type"], "music");
    assert_eq!(results[0]["name"], "Mrozu");
    assert_eq!(results[0]["disambiguation"], "Polish singer");
    assert_eq!(results[0]["libraryId"], json!(artist));
    assert_eq!(results[1]["libraryId"], Value::Null);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_artist_page_lists_albums_and_eps_newest_first_with_the_held_ones(pool: PgPool) {
    let (artist, album) = library_mrozu(&pool).await;
    let (server, token, replay) = env(pool).await;
    let get = || {
        server
            .get(&format!("/api/discover/artists/{MROZU}"))
            .authorization_bearer(&token)
    };
    let body: Value = get().await.json();
    assert_eq!(body["name"], "Mrozu");
    assert_eq!(body["libraryId"], json!(artist));
    let albums: Vec<(String, Value)> = body["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["title"].as_str().unwrap().to_string(),
                a["libraryAlbumId"].clone(),
            )
        })
        .collect();
    assert_eq!(
        albums,
        [
            ("Złote bloki".to_string(), Value::Null),
            ("Rollercoaster".to_string(), json!(album))
        ]
    );
    assert_eq!(body["albums"][0]["year"], 2019);
    // A second view is answered from the cache.
    let asked = replay.asked().len();
    get().await.assert_status_ok();
    assert_eq!(replay.asked().len(), asked);
    // Not an MBID: 404, nothing asked.
    let res = server
        .get("/api/discover/artists/nope")
        .authorization_bearer(&token)
        .await;
    assert_eq!(res.status_code(), axum::http::StatusCode::NOT_FOUND);
}
