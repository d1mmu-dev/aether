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
const BLOKI: &str = "00000000-0000-4000-8000-000000000002";
const OFFICIAL: &str = "0f2c0a11-3333-4333-8333-333333333333";
const BOOTLEG: &str = "0f2c0a11-4444-4444-8444-444444444444";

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
            "/release-group?query=%2B%28releasegroup%3Amrozu%5E3%20OR%20artist%3Amrozu%29%20%2B%28releasegroup%3Az%C5%82ote%5E3%20OR%20artist%3Az%C5%82ote%29&limit=25&fmt=json",
            json!({"release-groups": [
                {"id": "00000000-0000-4000-8000-000000000004", "title": "Live w Stodole", "primary-type": "Album",
                 "secondary-types": ["Live"], "first-release-date": "2020-01-01",
                 "artist-credit": [{"name": "Mrozu", "joinphrase": "", "artist": {"id": MROZU, "name": "Mrozu"}}]},
                {"id": BLOKI, "title": "Złote bloki", "primary-type": "Album", "first-release-date": "2019-11-08",
                 "artist-credit": [{"name": "Mrozu", "joinphrase": "", "artist": {"id": MROZU, "name": "Mrozu"}}]}
            ]}),
        ),
        reply(
            "/recording?query=%2B%28recording%3Amrozu%5E3%20OR%20artist%3Amrozu%20OR%20release%3Amrozu%29%20%2B%28recording%3Az%C5%82ote%5E3%20OR%20artist%3Az%C5%82ote%20OR%20release%3Az%C5%82ote%29&limit=50&fmt=json",
            json!({"recordings": [
                {"id": "0f2c0a11-6666-4666-8666-000000000001", "title": "Złote bloki", "length": 201000,
                 "artist-credit": [{"name": "Mrozu", "joinphrase": "", "artist": {"id": MROZU, "name": "Mrozu"}}],
                 "releases": [
                    {"id": BOOTLEG, "title": "Hity", "status": "Bootleg", "date": "2019-01-01",
                     "release-group": {"id": "00000000-0000-4000-8000-000000000009", "primary-type": "Album"}},
                    {"id": OFFICIAL, "title": "Złote bloki", "status": "Official", "date": "2019-11-08",
                     "release-group": {"id": BLOKI, "primary-type": "Album"}}
                 ]},
                {"id": "0f2c0a11-6666-4666-8666-000000000009", "title": "Złote Bloki", "length": 200000,
                 "artist-credit": [{"name": "Mrozu", "joinphrase": "", "artist": {"id": MROZU, "name": "Mrozu"}}],
                 "releases": [{"id": OFFICIAL, "title": "Złote bloki", "status": "Official", "date": "2019-11-08",
                     "release-group": {"id": BLOKI, "primary-type": "Album"}}]},
                {"id": "0f2c0a11-6666-4666-8666-000000000008", "title": "Bez wydania", "releases": []}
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
        reply(
            &format!("/release-group/{BLOKI}?inc=releases+artist-credits&fmt=json"),
            json!({"id": BLOKI, "title": "Złote bloki", "primary-type": "Album",
            "first-release-date": "2019-11-08",
            "artist-credit": [{"name": "Mrozu", "joinphrase": "", "artist": {"id": MROZU, "name": "Mrozu"}}],
            "releases": [
                {"id": BOOTLEG, "status": "Bootleg", "date": "2019-01-01"},
                {"id": OFFICIAL, "status": "Official", "date": "2019-11-08"}
            ]}),
        ),
        reply(
            &format!(
                "/release/{OFFICIAL}?inc=recordings%2Bartist-credits%2Brelease-groups%2Blabels%2Bisrcs%2Bmedia%2Bgenres&fmt=json"
            ),
            json!({"id": OFFICIAL, "title": "Złote bloki", "media": [{"position": 1, "tracks": [
                {"id": "0f2c0a11-5555-4555-8555-000000000001", "position": 1, "title": "Złote bloki", "length": 201000,
                 "recording": {"id": "0f2c0a11-6666-4666-8666-000000000001", "title": "Złote bloki"}},
                {"id": "0f2c0a11-5555-4555-8555-000000000002", "position": 2, "title": "", "length": null,
                 "recording": {"id": "0f2c0a11-6666-4666-8666-000000000002", "title": "Nic do stracenia"}}
            ]}]}),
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

/// D-410: albums and songs outside the library, plain albums first, one song per title.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_search_lists_musicbrainz_albums_and_songs(pool: PgPool) {
    let (_, album) = library_mrozu(&pool).await;
    sqlx::query("UPDATE albums SET release_group_mbid = $1 WHERE id = $2")
        .bind(Uuid::parse_str(BLOKI).unwrap())
        .bind(album)
        .execute(&pool)
        .await
        .unwrap();
    let (server, token, _replay) = env(pool).await;
    let get = |kind: &'static str| {
        let (server, token) = (&server, &token);
        async move {
            let body: Value = server
                .get(&format!(
                    "/api/search/discover?q=Mrozu%20z%C5%82ote&type={kind}"
                ))
                .authorization_bearer(token)
                .await
                .json();
            body["results"].as_array().unwrap().clone()
        }
    };
    let albums = get("albums").await;
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0]["type"], "album");
    assert_eq!(albums[0]["title"], "Złote bloki");
    assert_eq!(albums[0]["artist"], "Mrozu");
    assert_eq!(albums[0]["year"], 2019);
    assert_eq!(albums[0]["libraryAlbumId"], json!(album));
    assert_eq!(albums[1]["title"], "Live w Stodole");
    assert_eq!(albums[1]["libraryAlbumId"], Value::Null);
    let songs = get("songs").await;
    assert_eq!(songs.len(), 1, "{songs:?}");
    assert_eq!(songs[0]["type"], "song");
    assert_eq!(songs[0]["title"], "Złote bloki");
    assert_eq!(songs[0]["album"], "Złote bloki");
    assert_eq!(songs[0]["rgMbid"], BLOKI);
    assert_eq!(songs[0]["durationSecs"], 201);
    assert_eq!(songs[0]["libraryTrackId"], Value::Null);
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

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_album_page_lists_the_official_release_tracks(pool: PgPool) {
    let (artist, _) = library_mrozu(&pool).await;
    let (server, token, _replay) = env(pool).await;
    let body: Value = server
        .get(&format!("/api/discover/albums/{BLOKI}"))
        .authorization_bearer(&token)
        .await
        .json();
    assert_eq!(body["title"], "Złote bloki");
    assert_eq!(body["year"], 2019);
    assert_eq!(body["artist"]["name"], "Mrozu");
    assert_eq!(body["artist"]["libraryId"], json!(artist));
    assert_eq!(body["libraryAlbumId"], Value::Null);
    assert_eq!(
        body["tracks"],
        json!([
            {"discNumber": 1, "trackNumber": 1, "title": "Złote bloki", "durationSecs": 201},
            {"discNumber": 1, "trackNumber": 2, "title": "Nic do stracenia", "durationSecs": null}
        ])
    );
    let res = server
        .get("/api/discover/albums/nope")
        .authorization_bearer(&token)
        .await;
    assert_eq!(res.status_code(), axum::http::StatusCode::NOT_FOUND);
}
