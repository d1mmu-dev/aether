mod common;

use std::sync::Arc;

use aether_core::identify::IdentifySwitch;
use aether_db::PgPool;
use aether_db::genres::{self, GenreSource};
use aether_net::testing::{Recording, Replay};
use aether_net::{Bases, Net, NetConfig};
use axum::http::StatusCode;
use axum_test::TestServer;
use common::library::{Seed, mark_missing, seed};
use serde_json::{Value, json};
use uuid::Uuid;

struct Env {
    server: TestServer,
    admin: String,
    user: String,
}

async fn env(pool: PgPool) -> Env {
    let state = common::state(pool);
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let (_, user) = common::user_with_token(&state, "bob").await;
    Env {
        server: TestServer::new(aether_api::router(state)).unwrap(),
        admin,
        user,
    }
}

async fn get(e: &Env, path: &str) -> Value {
    let res = e.server.get(path).authorization_bearer(&e.user).await;
    res.assert_status_ok();
    res.json()
}

fn has_keys(v: &Value, keys: &[&str]) {
    for k in keys {
        assert!(v.get(*k).is_some(), "missing key {k} in {v}");
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artists_list_has_frontend_keys(pool: PgPool) {
    let a = seed(&pool, Seed::new("Beta", "B1", Some(2000), "s1")).await;
    seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s2").at(1, 2)).await;
    seed(&pool, Seed::new("Alpha", "A2", Some(2001), "s3")).await;
    let e = env(pool).await;

    let v = get(&e, "/api/library/artists").await;
    has_keys(&v, &["artists", "total", "offset", "limit", "nextCursor"]);
    assert_eq!(v["total"], 2);
    assert_eq!(v["limit"], 50);
    let first = &v["artists"][0];
    has_keys(
        first,
        &[
            "id",
            "mbid",
            "name",
            "heroUrl",
            "coverArt",
            "albumCount",
            "trackCount",
        ],
    );
    assert_eq!(first["name"], "Alpha");
    assert_eq!(first["albumCount"], 2);
    assert_eq!(first["trackCount"], 3 - 1);
    assert_eq!(v["artists"][1]["id"], a.artist.to_string());

    let v = get(&e, "/api/library/artists?sortBy=name-desc").await;
    assert_eq!(v["artists"][0]["name"], "Beta");
    let v = get(&e, "/api/library/artists?query=alp").await;
    assert_eq!(v["total"], 1);
    let v = get(&e, "/api/library/artists?query=%25").await;
    assert_eq!(v["total"], 0, "wildcards in the query match themselves");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_detail_has_frontend_keys(pool: PgPool) {
    let s = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", s.artist)).await;
    has_keys(
        &v,
        &[
            "id",
            "name",
            "mbid",
            "coverArt",
            "bio",
            "genres",
            "albums",
            "topTracks",
            "similarArtists",
        ],
    );
    let album = &v["albums"][0];
    has_keys(
        album,
        &[
            "id",
            "title",
            "year",
            "coverArt",
            "trackCount",
            "tracks",
            "owned",
        ],
    );
    has_keys(
        &album["tracks"][0],
        &["id", "title", "duration", "trackNo", "album"],
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_page_albums_sorted_by_year(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "Late", Some(2010), "s1")).await;
    seed(&pool, Seed::new("Alpha", "Zeta", Some(1990), "s2")).await;
    seed(&pool, Seed::new("Alpha", "Early", Some(1990), "s3")).await;
    seed(&pool, Seed::new("Alpha", "Undated", None, "s4")).await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", a.artist)).await;
    let titles: Vec<&str> = v["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Early", "Zeta", "Late", "Undated"]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn albums_list_and_detail_have_frontend_keys(pool: PgPool) {
    let a = seed(
        &pool,
        Seed::new("Alpha", "A1", Some(1999), "second").at(1, 2),
    )
    .await;
    seed(
        &pool,
        Seed::new("Alpha", "A1", Some(1999), "disc2").at(2, 1),
    )
    .await;
    seed(
        &pool,
        Seed::new("Alpha", "A1", Some(1999), "first").at(1, 1),
    )
    .await;
    seed(&pool, Seed::new("Beta", "B1", None, "x")).await;
    let e = env(pool).await;

    let v = get(&e, "/api/library/albums").await;
    has_keys(&v, &["albums", "total", "offset", "limit"]);
    assert_eq!(v["total"], 2);
    assert_eq!(v["limit"], 500);
    has_keys(
        &v["albums"][0],
        &[
            "id",
            "title",
            "year",
            "coverArt",
            "coverUrl",
            "artist",
            "trackCount",
        ],
    );
    assert_eq!(v["albums"][0]["artist"]["name"], "Alpha");
    assert_eq!(
        v["albums"][0]["coverArt"],
        a.album.to_string(),
        "the bare id api.getCoverArtUrl turns into /api/library/cover-art/<id>"
    );

    let v = get(&e, &format!("/api/library/albums?artistId={}", a.artist)).await;
    assert_eq!(v["total"], 1);
    let v = get(&e, "/api/library/albums?artistId=nope").await;
    assert_eq!(v["total"], 0);

    let v = get(&e, &format!("/api/library/albums/{}", a.album)).await;
    has_keys(
        &v,
        &[
            "id",
            "title",
            "artist",
            "year",
            "coverArt",
            "owned",
            "tracks",
            "missingTracks",
        ],
    );
    let titles: Vec<&str> = v["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["first", "second", "disc2"],
        "disc, then track number"
    );
    has_keys(
        &v["tracks"][0],
        &[
            "id",
            "title",
            "duration",
            "trackNo",
            "discNumber",
            "artist",
            "album",
        ],
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn tracks_list_shuffle_and_detail(pool: PgPool) {
    let a = seed(
        &pool,
        Seed::new("Alpha", "A1", Some(1999), "bravo").at(1, 2),
    )
    .await;
    seed(
        &pool,
        Seed::new("Alpha", "A1", Some(1999), "alpha").at(1, 1),
    )
    .await;
    let e = env(pool).await;

    let v = get(&e, "/api/library/tracks").await;
    has_keys(&v, &["tracks", "total", "offset", "limit"]);
    assert_eq!(v["limit"], 100);
    assert_eq!(v["tracks"][0]["title"], "alpha");
    has_keys(
        &v["tracks"][0],
        &[
            "id",
            "title",
            "duration",
            "trackNumber",
            "discNumber",
            "album",
        ],
    );
    has_keys(
        &v["tracks"][0]["album"],
        &["id", "title", "coverArt", "artist"],
    );
    let v = get(&e, "/api/library/tracks?sortBy=name-desc").await;
    assert_eq!(v["tracks"][0]["title"], "bravo");
    let v = get(&e, &format!("/api/library/tracks?albumId={}", a.album)).await;
    assert_eq!(
        v["tracks"][0]["title"], "alpha",
        "an album's tracks go by track number"
    );

    let v = get(&e, "/api/library/tracks/shuffle?limit=1").await;
    assert_eq!(v["total"], 2);
    assert_eq!(v["tracks"].as_array().unwrap().len(), 1);
    has_keys(&v["tracks"][0], &["id", "title", "duration", "album"]);

    let v = get(&e, &format!("/api/library/tracks/{}", a.track)).await;
    has_keys(&v, &["id", "title", "artist", "album", "duration"]);
    assert_eq!(v["artist"]["name"], "Alpha");
    assert_eq!(v["album"]["id"], a.album.to_string());
    assert_eq!(v["duration"], 180);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recently_added_lists_artists_newest_first(pool: PgPool) {
    seed(&pool, Seed::new("Old", "O1", Some(1990), "s1")).await;
    seed(&pool, Seed::new("New", "N1", Some(2020), "s2")).await;
    let e = env(pool).await;
    let v = get(&e, "/api/library/recently-added?limit=10").await;
    let artists = v["artists"].as_array().unwrap();
    assert_eq!(artists.len(), 2);
    assert_eq!(artists[0]["name"], "New");
    has_keys(
        &artists[0],
        &["id", "name", "mbid", "coverArt", "heroUrl", "albumCount"],
    );
    let v = get(&e, "/api/library/recently-added?limit=1").await;
    assert_eq!(v["artists"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn missing_tracks_hidden(pool: PgPool) {
    let gone = seed(&pool, Seed::new("Ghost", "G1", Some(2000), "only")).await;
    let kept = seed(&pool, Seed::new("Alpha", "A1", Some(2000), "kept").at(1, 1)).await;
    let hidden = seed(
        &pool,
        Seed::new("Alpha", "A1", Some(2000), "hidden").at(1, 2),
    )
    .await;
    mark_missing(&pool, gone.track).await;
    mark_missing(&pool, hidden.track).await;
    let e = env(pool).await;

    let v = get(&e, "/api/library/artists").await;
    assert_eq!(v["total"], 1);
    assert_eq!(v["artists"][0]["trackCount"], 1);
    assert_eq!(get(&e, "/api/library/albums").await["total"], 1);
    assert_eq!(get(&e, "/api/library/tracks").await["total"], 1);
    let v = get(&e, "/api/library/tracks/shuffle").await;
    assert_eq!(v["total"], 1);
    assert_eq!(v["tracks"][0]["id"], kept.track.to_string());
    let v = get(&e, "/api/library/recently-added").await;
    assert_eq!(v["artists"].as_array().unwrap().len(), 1);
    let v = get(&e, &format!("/api/library/albums/{}", kept.album)).await;
    assert_eq!(v["tracks"].as_array().unwrap().len(), 1);
    for path in [
        format!("/api/library/artists/{}", gone.artist),
        format!("/api/library/albums/{}", gone.album),
        format!("/api/library/tracks/{}", hidden.track),
    ] {
        e.server
            .get(&path)
            .authorization_bearer(&e.user)
            .await
            .assert_status(StatusCode::NOT_FOUND);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn paging_limits_and_offsets(pool: PgPool) {
    for i in 1..=5 {
        seed(
            &pool,
            Seed::new("Alpha", "A1", Some(2000), &format!("t{i}")).at(1, i),
        )
        .await;
    }
    let e = env(pool).await;
    let v = get(&e, "/api/library/tracks?limit=2&offset=1").await;
    assert_eq!(v["total"], 5);
    assert_eq!(v["limit"], 2);
    assert_eq!(v["offset"], 1);
    let titles: Vec<&str> = v["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["t2", "t3"]);
    // As upstream: junk takes the default, a huge limit is capped at 10000.
    let v = get(&e, "/api/library/tracks?limit=abc&offset=-3").await;
    assert_eq!(v["limit"], 100);
    assert_eq!(v["offset"], 0);
    let v = get(&e, "/api/library/tracks?limit=999999").await;
    assert_eq!(v["limit"], 10000);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn scan_requires_admin(pool: PgPool) {
    let e = env(pool.clone()).await;
    e.server
        .post("/api/library/scan")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let res = e
        .server
        .post("/api/library/scan")
        .authorization_bearer(&e.user)
        .await;
    res.assert_status(StatusCode::FORBIDDEN);
    res.assert_json(&serde_json::json!({"error": "Admin access required"}));

    let res = e
        .server
        .post("/api/library/scan")
        .authorization_bearer(&e.admin)
        .await;
    res.assert_status_ok();
    let body: Value = res.json();
    let id = body["jobId"].as_str().unwrap().to_string();
    let payload: Value =
        sqlx::query_scalar("SELECT payload FROM jobs WHERE id = $1 AND queue = 'library'")
            .bind(id.parse::<Uuid>().unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(payload, serde_json::json!({"kind": "reconcile"}));

    // A second click while the first is pending returns the same job.
    let again: Value = e
        .server
        .post("/api/library/scan")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_eq!(again["jobId"], body["jobId"]);
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(jobs, 1);

    // Status follows the job table.
    let v = get(&e, &format!("/api/library/scan/status/{id}")).await;
    assert_eq!(v["status"], "waiting");
    for (state, status, progress) in [("running", "active", 0), ("done", "completed", 100)] {
        sqlx::query("UPDATE jobs SET state = $1")
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        let v = get(&e, &format!("/api/library/scan/status/{id}")).await;
        assert_eq!(v["status"], status);
        assert_eq!(v["progress"], progress);
    }
    sqlx::query("UPDATE jobs SET state = 'failed'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        get(&e, &format!("/api/library/scan/status/{id}")).await["status"],
        "failed"
    );
    // Once it is done a new click starts a new job.
    sqlx::query("UPDATE jobs SET state = 'done'")
        .execute(&pool)
        .await
        .unwrap();
    let next: Value = e
        .server
        .post("/api/library/scan")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_ne!(next["jobId"], body["jobId"]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn refile_is_admin_only_and_one_at_a_time(pool: PgPool) {
    let e = env(pool.clone()).await;
    e.server
        .post("/api/library/refile")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    e.server
        .post("/api/library/refile")
        .authorization_bearer(&e.user)
        .await
        .assert_status(StatusCode::FORBIDDEN);
    let first = e
        .server
        .post("/api/library/refile")
        .authorization_bearer(&e.admin)
        .await;
    first.assert_status(StatusCode::ACCEPTED);
    assert_eq!(
        first.json::<Value>()["message"],
        "Re-filing albums by their tags"
    );
    let payload: Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE queue = 'library'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(payload, serde_json::json!({"kind": "reread_all"}));
    for state in ["queued", "running"] {
        sqlx::query("UPDATE jobs SET state = $1")
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        let res = e
            .server
            .post("/api/library/refile")
            .authorization_bearer(&e.admin)
            .await;
        res.assert_status(StatusCode::CONFLICT);
        assert!(
            res.json::<Value>()["error"]
                .as_str()
                .unwrap()
                .contains("already being re-filed")
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    sqlx::query("UPDATE jobs SET state = 'done'")
        .execute(&pool)
        .await
        .unwrap();
    e.server
        .post("/api/library/refile")
        .authorization_bearer(&e.admin)
        .await
        .assert_status(StatusCode::ACCEPTED);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn unknown_id_404(pool: PgPool) {
    let e = env(pool).await;
    let missing = Uuid::now_v7();
    for path in [
        format!("/api/library/artists/{missing}"),
        format!("/api/library/albums/{missing}"),
        format!("/api/library/tracks/{missing}"),
        format!("/api/library/scan/status/{missing}"),
        "/api/library/artists/not-a-uuid".to_string(),
        "/api/library/albums/not-a-uuid".to_string(),
        "/api/library/tracks/not-a-uuid".to_string(),
        "/api/library/scan/status/not-a-uuid".to_string(),
    ] {
        let res = e.server.get(&path).authorization_bearer(&e.user).await;
        res.assert_status(StatusCode::NOT_FOUND);
        assert!(res.json::<Value>()["error"].is_string(), "{path}");
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn browse_requires_login(pool: PgPool) {
    let e = env(pool).await;
    for path in [
        "/api/library/artists",
        "/api/library/albums",
        "/api/library/tracks",
    ] {
        e.server
            .get(path)
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
}

// ---- M3a: identity, genres, images and similar artists on the detail pages (spec §16.1) ----

const MBID_A: &str = "a74b1b7f-71a5-4011-9441-d0b5e4122711";
const MBID_B: &str = "0383dadf-2a4e-4d10-a46a-e9e041da8eb3";

async fn exec(pool: &PgPool, sql: &str, id: Uuid) {
    sqlx::query(sql).bind(id).execute(pool).await.unwrap();
}

async fn set_similar(pool: &PgPool, artist: Uuid, similar: Value) {
    sqlx::query("UPDATE artists SET \"similar\" = $2 WHERE id = $1")
        .bind(artist)
        .bind(similar)
        .execute(pool)
        .await
        .unwrap();
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

async fn artist_genres(pool: &PgPool, artist: Uuid, source: GenreSource, g: &[&str]) {
    let mut conn = pool.acquire().await.unwrap();
    genres::replace_artist_genres(&mut conn, artist, source, &names(g))
        .await
        .unwrap();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_detail_filled(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    let b = seed(&pool, Seed::new("Beta", "B1", Some(2001), "s2")).await;
    sqlx::query(
        "UPDATE artists SET mbid = $2, mbid_source = 'tag', bio = 'From Wikipedia.',
                image_path = 'x.jpg', image_source = 'wikidata', display_name = 'ALPHA',
                user_genres = '{Shoegaze}'
         WHERE id = $1",
    )
    .bind(a.artist)
    .bind(Uuid::parse_str(MBID_A).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    artist_genres(
        &pool,
        a.artist,
        GenreSource::MusicBrainz,
        &["rock", "indie"],
    )
    .await;
    artist_genres(&pool, a.artist, GenreSource::File, &["pop"]).await;
    set_similar(
        &pool,
        a.artist,
        json!([{"name": "Beta", "mbid": null, "match": 0.9}]),
    )
    .await;
    let e = env(pool).await;

    let v = get(&e, &format!("/api/library/artists/{}", a.artist)).await;
    let id = a.artist.to_string();
    assert_eq!(v["mbid"], MBID_A);
    assert_eq!(v["bio"], "From Wikipedia.");
    assert_eq!(v["summary"], "From Wikipedia.");
    assert_eq!(v["userSummary"], Value::Null);
    assert_eq!(v["coverArt"], id);
    assert_eq!(v["image"], id);
    assert_eq!(v["heroUrl"], id);
    assert_eq!(v["userHeroUrl"], Value::Null);
    // D-166: a person's list replaces the enriched one.
    assert_eq!(v["genres"], json!(["Shoegaze"]));
    assert_eq!(v["userGenres"], json!(["Shoegaze"]));
    assert_eq!(v["tags"], json!(["rock", "indie"]));
    assert_eq!(v["displayName"], "ALPHA");
    assert_eq!(
        v["name"], "Alpha",
        "the display name does not rename the artist"
    );
    assert_eq!(v["hasUserOverrides"], true);
    assert_eq!(v["topTracks"], json!([]), "topTracks stay as M1 (D-048)");
    assert_eq!(v["listeners"], 0);
    assert_eq!(
        v["similarArtists"],
        json!([{
            "id": b.artist.to_string(),
            "name": "Beta",
            "mbid": null,
            "coverArt": null,
            "albumCount": 0,
            "ownedAlbumCount": 1,
            "weight": 0.9,
            "inLibrary": true,
        }])
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_bio_prefers_user_summary(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    exec(
        &pool,
        "UPDATE artists SET bio = 'wiki', user_bio = 'mine' WHERE id = $1",
        a.artist,
    )
    .await;
    // No MusicBrainz genres: the effective genres are the file's, and `tags` is empty.
    artist_genres(&pool, a.artist, GenreSource::File, &["jazz"]).await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", a.artist)).await;
    assert_eq!(v["bio"], "mine");
    assert_eq!(v["summary"], "wiki");
    assert_eq!(v["userSummary"], "mine");
    assert_eq!(v["hasUserOverrides"], true);
    assert_eq!(v["genres"], json!(["jazz"]));
    assert_eq!(v["tags"], json!([]));
    assert_eq!(v["userGenres"], json!([]));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_cover_art_is_id_only_with_image(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    let e = env(pool.clone()).await;
    let path = format!("/api/library/artists/{}", a.artist);
    let v = get(&e, &path).await;
    for k in ["coverArt", "image", "heroUrl", "userHeroUrl"] {
        assert_eq!(v[k], Value::Null, "{k} without an image");
    }
    exec(
        &pool,
        "UPDATE artists SET image_path = 'x.jpg', image_source = 'local' WHERE id = $1",
        a.artist,
    )
    .await;
    let v = get(&e, &path).await;
    for k in ["coverArt", "image", "heroUrl"] {
        assert_eq!(v[k], a.artist.to_string(), "{k} with an image");
    }
    assert_eq!(v["userHeroUrl"], Value::Null);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artists_list_cover_art(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    seed(&pool, Seed::new("Beta", "B1", Some(1999), "s2")).await;
    exec(
        &pool,
        "UPDATE artists SET image_path = 'x.jpg', image_source = 'deezer', mbid = gen_random_uuid()
         WHERE id = $1",
        a.artist,
    )
    .await;
    let e = env(pool).await;
    let v = get(&e, "/api/library/artists").await;
    let alpha = &v["artists"][0];
    assert_eq!(alpha["name"], "Alpha");
    assert_eq!(alpha["coverArt"], a.artist.to_string());
    assert_eq!(alpha["heroUrl"], a.artist.to_string());
    assert!(alpha["mbid"].is_string());
    let beta = &v["artists"][1];
    assert_eq!(beta["coverArt"], Value::Null);
    assert_eq!(beta["heroUrl"], Value::Null);
    assert_eq!(beta["mbid"], Value::Null);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn similar_resolved_by_mbid_then_name(pool: PgPool) {
    let me = seed(&pool, Seed::new("Alpha", "A1", None, "s1")).await;
    let beyonce = seed(&pool, Seed::new("Beyonce", "B1", None, "s2")).await;
    seed(&pool, Seed::new("Beyonce", "B2", None, "s3")).await;
    let gamma = seed(&pool, Seed::new("Gamma", "G1", None, "s4")).await;
    exec(
        &pool,
        &format!("UPDATE artists SET mbid = '{MBID_B}' WHERE id = $1"),
        gamma.artist,
    )
    .await;
    set_similar(
        &pool,
        me.artist,
        json!([
            {"name": "Gamma (renamed)", "mbid": MBID_B, "match": 0.95},
            {"name": "Beyoncé", "mbid": null, "match": 0.8},
            // The MBID wins over a name that would match another library artist.
            {"name": "Beyonce", "mbid": MBID_B, "match": 0.7},
            {"name": "Nobody Here", "mbid": MBID_A, "match": 0.6},
        ]),
    )
    .await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", me.artist)).await;
    let s = v["similarArtists"].as_array().unwrap();
    assert_eq!(s.len(), 4);
    assert_eq!(s[0]["id"], gamma.artist.to_string());
    assert_eq!(s[0]["name"], "Gamma (renamed)");
    assert_eq!(s[0]["mbid"], MBID_B);
    assert_eq!(s[0]["inLibrary"], true);
    assert_eq!(s[0]["ownedAlbumCount"], 1);
    assert_eq!(s[1]["id"], beyonce.artist.to_string());
    assert_eq!(s[1]["name"], "Beyoncé");
    assert_eq!(s[1]["inLibrary"], true);
    assert_eq!(s[1]["ownedAlbumCount"], 2);
    assert_eq!(s[1]["weight"], 0.8);
    assert_eq!(s[2]["id"], gamma.artist.to_string());
    assert_eq!(s[3]["id"], "Nobody Here");
    assert_eq!(s[3]["mbid"], MBID_A);
    assert_eq!(s[3]["inLibrary"], false);
    assert_eq!(s[3]["ownedAlbumCount"], 0);
    assert_eq!(s[3]["albumCount"], 0);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn similar_outside_library_has_no_image(pool: PgPool) {
    let me = seed(&pool, Seed::new("Alpha", "A1", None, "s1")).await;
    let pictured = seed(&pool, Seed::new("Pictured", "P1", None, "s2")).await;
    seed(&pool, Seed::new("Plain", "P2", None, "s3")).await;
    exec(
        &pool,
        "UPDATE artists SET image_path = 'x.jpg', image_source = 'wikidata' WHERE id = $1",
        pictured.artist,
    )
    .await;
    set_similar(
        &pool,
        me.artist,
        json!([
            {"name": "Pictured", "mbid": null, "match": 0.9},
            {"name": "Plain", "mbid": null, "match": 0.8},
            {"name": "Elsewhere", "mbid": MBID_A, "match": 0.7},
        ]),
    )
    .await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", me.artist)).await;
    let s = &v["similarArtists"];
    assert_eq!(s[0]["coverArt"], pictured.artist.to_string());
    assert_eq!(s[1]["coverArt"], Value::Null, "in the library, no image");
    assert_eq!(
        s[2]["coverArt"],
        Value::Null,
        "outside the library: no image"
    );
    assert_eq!(s[2]["inLibrary"], false);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn similar_first_10(pool: PgPool) {
    let me = seed(&pool, Seed::new("Alpha", "A1", None, "s1")).await;
    let list: Vec<Value> = (0..15)
        .map(|i| json!({"name": format!("Other {i}"), "mbid": null, "match": 0.9 - f64::from(i) * 0.01}))
        .collect();
    set_similar(&pool, me.artist, Value::Array(list)).await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", me.artist)).await;
    let s = v["similarArtists"].as_array().unwrap();
    assert_eq!(s.len(), 10);
    for (i, x) in s.iter().enumerate() {
        assert_eq!(x["name"], format!("Other {i}"));
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn page_view_makes_no_request(pool: PgPool) {
    let s = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    let replay = Replay::start(Recording(Vec::new())).await;
    let net = Net::new(
        NetConfig::for_tests(Bases::all(&replay.url())),
        pool.clone(),
        IdentifySwitch::new(false, true),
    );
    let state = common::state(pool.clone())
        .with_identify(IdentifySwitch::new(false, true))
        .with_net(Arc::new(net));
    let (_, token) = common::user_with_token(&state, "bob").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    for path in [
        format!("/api/library/artists/{}", s.artist),
        "/api/library/artists".to_owned(),
        format!("/api/library/albums/{}", s.album),
        format!("/api/library/tracks/{}", s.track),
    ] {
        let res = server.get(&path).authorization_bearer(&token).await;
        res.assert_status_ok();
        if path.contains("/artists/") {
            let v: Value = res.json();
            assert_eq!(v["similarArtists"], json!([]));
            assert_eq!(v["coverArt"], Value::Null);
            assert_eq!(v["hasUserOverrides"], false);
        }
    }
    assert!(replay.asked().is_empty(), "asked {:?}", replay.asked());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn album_detail_filled(pool: PgPool) {
    let s = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    sqlx::query(
        "UPDATE albums SET release_mbid = $2, release_group_mbid = $3, label = 'Factory',
                display_title = 'A One', display_year = 2001, user_genres = '{Dream Pop}'
         WHERE id = $1",
    )
    .bind(s.album)
    .bind(Uuid::parse_str(MBID_A).unwrap())
    .bind(Uuid::parse_str(MBID_B).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    {
        let mut conn = pool.acquire().await.unwrap();
        genres::replace_album_genres(
            &mut conn,
            s.album,
            GenreSource::MusicBrainz,
            &names(&["post-punk"]),
        )
        .await
        .unwrap();
        genres::replace_album_genres(&mut conn, s.album, GenreSource::File, &names(&["rock"]))
            .await
            .unwrap();
    }
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/albums/{}", s.album)).await;
    assert_eq!(v["mbid"], MBID_A);
    assert_eq!(v["rgMbid"], MBID_B);
    assert_eq!(v["label"], "Factory");
    assert_eq!(v["displayTitle"], "A One");
    assert_eq!(v["displayYear"], 2001);
    assert_eq!(v["title"], "A1");
    assert_eq!(v["year"], 1999);
    // D-166: a person's list replaces the enriched one.
    assert_eq!(v["genres"], json!(["Dream Pop"]));
    assert_eq!(v["userGenres"], json!(["Dream Pop"]));
    assert_eq!(v["userCoverUrl"], Value::Null);
    assert_eq!(v["hasUserOverrides"], true);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn track_detail_has_recording_isrc_genres(pool: PgPool) {
    let s = seed(&pool, Seed::new("Alpha", "A1", Some(1999), "s1")).await;
    sqlx::query(
        "UPDATE tracks SET recording_mbid = $2, recording_source = 'isrc',
                isrc = 'USABC1234567', isrc_source = 'id3'
         WHERE id = $1",
    )
    .bind(s.track)
    .bind(Uuid::parse_str(MBID_A).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    {
        let mut conn = pool.acquire().await.unwrap();
        genres::replace_track_genres(
            &mut conn,
            s.track,
            GenreSource::File,
            &names(&["rock", "pop"]),
        )
        .await
        .unwrap();
    }
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/tracks/{}", s.track)).await;
    assert_eq!(v["recordingMbid"], MBID_A);
    assert_eq!(v["isrc"], "USABC1234567");
    assert_eq!(v["genres"], json!(["rock", "pop"]));
    // Track lists carry the identity too.
    let v = get(&e, &format!("/api/library/albums/{}", s.album)).await;
    assert_eq!(v["tracks"][0]["recordingMbid"], MBID_A);
    assert_eq!(v["tracks"][0]["isrc"], "USABC1234567");
    let v = get(&e, "/api/library/tracks").await;
    assert_eq!(v["tracks"][0]["recordingMbid"], MBID_A);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn similar_names_fold_ampersand_and_punctuation(pool: PgPool) {
    let me = seed(&pool, Seed::new("Alpha", "A1", None, "s1")).await;
    let hall = seed(&pool, Seed::new("Hall & Oates", "H1", None, "s2")).await;
    let bangs = seed(&pool, Seed::new("!!!", "X1", None, "s3")).await;
    let sigur = seed(&pool, Seed::new("Sigur Rós", "S1", None, "s4")).await;
    let gone = seed(&pool, Seed::new("Gone", "G1", None, "s5")).await;
    mark_missing(&pool, gone.track).await;
    set_similar(
        &pool,
        me.artist,
        json!([
            {"name": "Hall and Oates", "mbid": null, "match": 0.9},
            {"name": "!!!", "mbid": null, "match": 0.8},
            {"name": "  SIGUR ROS ", "mbid": null, "match": 0.7},
            // An artist with no present track is not in the library.
            {"name": "Gone", "mbid": null, "match": 0.6},
            // Unreadable items are skipped; a bad MBID reads as none.
            {"name": "", "mbid": null, "match": 0.5},
            {"mbid": null, "match": 0.5},
            {"name": "Odd", "mbid": "not-an-mbid", "match": 0.4},
            "junk",
        ]),
    )
    .await;
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", me.artist)).await;
    let s = v["similarArtists"].as_array().unwrap();
    let ids: Vec<&str> = s.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            hall.artist.to_string().as_str(),
            bangs.artist.to_string().as_str(),
            sigur.artist.to_string().as_str(),
            "Gone",
            "Odd",
        ]
    );
    assert_eq!(s[3]["inLibrary"], false);
    assert_eq!(s[4]["mbid"], Value::Null);
}

// ---- M-SYNC Task 5: GET /api/library/removals (D-161) ----

async fn log_removal(pool: &PgPool, path: &str, minutes_ago: i32, reason: &str) {
    sqlx::query(
        "INSERT INTO removal_log (id, file_path, title, artist_name, album_title, reason, artifacts, removed_at)
         VALUES ($1, $2, 't', 'a', 'b', $3, '[{\"table\":\"transcodes\",\"path\":\"/c/x.mp3\"}]',
                 now() - make_interval(mins => $4))",
    )
    .bind(Uuid::now_v7())
    .bind(path)
    .bind(reason)
    .bind(minutes_ago)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn removals_route_is_admin_only_and_newest_first(pool: PgPool) {
    log_removal(&pool, "old", 30, "file-missing-grace").await;
    log_removal(&pool, "new", 1, "replaced-by-another-file").await;
    let e = env(pool).await;
    let res = e
        .server
        .get("/api/library/removals")
        .authorization_bearer(&e.user)
        .await;
    res.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(res.json::<Value>()["error"], "Admin access required");
    e.server
        .get("/api/library/removals")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    let res = e
        .server
        .get("/api/library/removals")
        .authorization_bearer(&e.admin)
        .await;
    res.assert_status_ok();
    let v: Value = res.json();
    assert_eq!(v["count"], 2);
    let rows = v["removals"].as_array().unwrap();
    assert_eq!(rows[0]["filePath"], "new");
    assert_eq!(rows[0]["reason"], "replaced-by-another-file");
    assert_eq!(rows[1]["filePath"], "old");
    has_keys(
        &rows[0],
        &[
            "id",
            "filePath",
            "title",
            "artistName",
            "albumTitle",
            "reason",
            "artifacts",
            "removedAt",
        ],
    );
    assert_eq!(rows[0]["artifacts"][0]["table"], "transcodes");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn removals_paging_clamps(pool: PgPool) {
    for i in 0..3 {
        log_removal(&pool, &format!("f{i}"), i, "file-missing-grace").await;
    }
    let e = env(pool).await;
    let page = |q: &'static str| {
        let e = &e;
        async move {
            let res = e
                .server
                .get(&format!("/api/library/removals{q}"))
                .authorization_bearer(&e.admin)
                .await;
            res.assert_status_ok();
            let v: Value = res.json();
            (
                v["count"].as_i64().unwrap(),
                v["removals"].as_array().unwrap().len(),
            )
        }
    };
    assert_eq!(page("?limit=1").await, (3, 1));
    assert_eq!(page("?limit=1&offset=2").await, (3, 1));
    assert_eq!(page("?limit=1&offset=3").await, (3, 0));
    // Garbled or negative values take the defaults, never a 500.
    assert_eq!(page("?limit=abc&offset=zzz").await, (3, 3));
    assert_eq!(page("?limit=-5&offset=-9").await, (3, 3));
    assert_eq!(page("?limit=0").await, (3, 3));
    assert_eq!(page("?limit=999999999999999999999").await, (3, 3));
}

/// Backdates an album: its `created_at` is how recently it was added.
async fn added_minutes_ago(pool: &PgPool, album: Uuid, minutes: i32) {
    sqlx::query("UPDATE albums SET created_at = now() - make_interval(mins => $2) WHERE id = $1")
        .bind(album)
        .bind(minutes)
        .execute(pool)
        .await
        .unwrap();
}

async fn recent_names(e: &Env, query: &str) -> Vec<String> {
    let v = get(e, &format!("/api/library/recently-added{query}")).await;
    v["artists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_string())
        .collect()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recent_added_each_artist_carries_its_library_album_count(pool: PgPool) {
    let a1 = seed(&pool, Seed::new("Many", "M1", Some(2001), "s1")).await;
    let a2 = seed(&pool, Seed::new("Many", "M2", Some(2002), "s2")).await;
    let b = seed(&pool, Seed::new("One", "O1", Some(2003), "s3")).await;
    added_minutes_ago(&pool, a1.album, 5).await;
    added_minutes_ago(&pool, a2.album, 1).await;
    added_minutes_ago(&pool, b.album, 10).await;
    let e = env(pool).await;
    let v = get(&e, "/api/library/recently-added?limit=2").await;
    let counts: Vec<_> = v["artists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["name"].as_str().unwrap(),
                a["albumCount"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(counts, [("Many", 2), ("One", 1)]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recent_added_leaves_out_various_artists_and_unknown_artist(pool: PgPool) {
    let real = seed(&pool, Seed::new("Real", "R1", Some(2000), "s1")).await;
    let va = seed(&pool, Seed::new("Various Artists", "V1", Some(2000), "s2")).await;
    let unknown = seed(&pool, Seed::new("Unknown Artist", "U1", None, "s3")).await;
    // The placeholders' albums are the newest of all, yet name no one.
    added_minutes_ago(&pool, real.album, 30).await;
    added_minutes_ago(&pool, va.album, 2).await;
    added_minutes_ago(&pool, unknown.album, 1).await;
    let e = env(pool).await;
    assert_eq!(recent_names(&e, "?limit=10").await, ["Real"]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recent_added_fills_its_row_past_one_artists_albums(pool: PgPool) {
    // One artist added 25 albums most recently; four others one each, older.
    for n in 0..25 {
        let title = format!("P{n:02}");
        let s = seed(
            &pool,
            Seed::new("Prolific", &title, Some(2000), &format!("t{n}")),
        )
        .await;
        added_minutes_ago(&pool, s.album, n).await;
    }
    for (i, name) in ["B", "C", "D", "E"].iter().enumerate() {
        let s = seed(&pool, Seed::new(name, "Solo", Some(2000), "t")).await;
        added_minutes_ago(&pool, s.album, 100 + i as i32).await;
    }
    let e = env(pool).await;
    assert_eq!(
        recent_names(&e, "?limit=5").await,
        ["Prolific", "B", "C", "D", "E"]
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recent_added_clamps_limit(pool: PgPool) {
    for n in 0..12 {
        let s = seed(
            &pool,
            Seed::new(&format!("Artist {n:02}"), "A", Some(2000), "t"),
        )
        .await;
        added_minutes_ago(&pool, s.album, n).await;
    }
    let e = env(pool).await;
    // As upstream's `parseLimit(raw, 10, 100)`: 0 and junk take the default of 10, a negative
    // number the smallest page, a huge one the largest.
    assert_eq!(recent_names(&e, "").await.len(), 10);
    assert_eq!(recent_names(&e, "?limit=0").await.len(), 10);
    assert_eq!(recent_names(&e, "?limit=abc").await.len(), 10);
    assert_eq!(recent_names(&e, "?limit=-3").await, ["Artist 00"]);
    assert_eq!(recent_names(&e, "?limit=3x").await.len(), 3);
    assert_eq!(recent_names(&e, "?limit=500").await.len(), 12);
}

/// M-SYNC Task 10 (upstream `95e50b87`, `pagingOffsets.route.test.ts`): a negative or garbled
/// `offset` or `limit` is the first page or the default, never a database error answered as 500.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn paging_junk_never_500(pool: PgPool) {
    seed(&pool, Seed::new("Alpha", "A1", Some(2000), "s1")).await;
    seed(&pool, Seed::new("Beta", "B1", Some(2001), "s2")).await;
    let e = env(pool).await;
    for path in [
        "/api/library/albums",
        "/api/library/artists",
        "/api/library/tracks",
    ] {
        let first = get(&e, path).await;
        for junk in [
            "offset=-5",
            "offset=abc",
            "offset=",
            "limit=abc",
            "limit=-3",
            "limit=",
            "offset=-5&limit=abc",
        ] {
            let res = e
                .server
                .get(&format!("{path}?{junk}"))
                .authorization_bearer(&e.user)
                .await;
            assert!(
                res.status_code().is_success(),
                "{path}?{junk}: {}",
                res.status_code()
            );
            if junk.starts_with("offset") || junk == "limit=abc" || junk == "limit=" {
                assert_eq!(res.json::<Value>(), first, "{path}?{junk}");
            }
        }
    }
}

/// D-382: deletes are admin only, queue a library job (files kept unless asked) and 404 an
/// unknown id; exclusions list and restore (which queues the file for reading).
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn library_delete_routes(pool: PgPool) {
    let e = env(pool.clone()).await;
    let s = seed(&pool, Seed::new("A", "X", None, "One")).await;
    let path = format!("/api/library/albums/{}", s.album);
    e.server
        .delete(&path)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    e.server
        .delete(&path)
        .authorization_bearer(&e.user)
        .await
        .assert_status(StatusCode::FORBIDDEN);
    e.server
        .delete(&format!("/api/library/artists/{}", Uuid::now_v7()))
        .authorization_bearer(&e.admin)
        .await
        .assert_status(StatusCode::NOT_FOUND);
    e.server
        .delete("/api/library/tracks/nope")
        .authorization_bearer(&e.admin)
        .await
        .assert_status(StatusCode::NOT_FOUND);

    let payload = |id: Value| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Value>(
                "SELECT payload FROM jobs WHERE id = $1 AND queue = 'library'",
            )
            .bind(id.as_str().unwrap().parse::<Uuid>().unwrap())
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let res = e.server.delete(&path).authorization_bearer(&e.admin).await;
    res.assert_status(StatusCode::ACCEPTED);
    let body: Value = res.json();
    assert_eq!(body["deleteFiles"], false);
    assert_eq!(
        payload(body["jobId"].clone()).await,
        json!({"kind": "delete", "target": "album", "id": s.album, "keepFiles": true})
    );
    let res = e
        .server
        .delete(&format!("/api/library/tracks/{}?deleteFiles=true", s.track))
        .authorization_bearer(&e.admin)
        .await;
    res.assert_status(StatusCode::ACCEPTED);
    let body: Value = res.json();
    assert_eq!(
        payload(body["jobId"].clone()).await,
        json!({"kind": "delete", "target": "track", "id": s.track, "keepFiles": false})
    );
    assert_eq!(
        get(
            &e,
            &format!(
                "/api/library/scan/status/{}",
                body["jobId"].as_str().unwrap()
            )
        )
        .await["status"],
        "waiting"
    );

    // Exclusions.
    e.server
        .get("/api/library/exclusions")
        .authorization_bearer(&e.user)
        .await
        .assert_status(StatusCode::FORBIDDEN);
    aether_db::library::delete(
        &pool,
        aether_db::library::Target::Artist(s.artist),
        true,
        None,
    )
    .await
    .unwrap();
    let res = e
        .server
        .get("/api/library/exclusions")
        .authorization_bearer(&e.admin)
        .await;
    res.assert_status_ok();
    let list: Value = res.json();
    let items = list["exclusions"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0]["title"].as_str(), items[0]["artistName"].as_str()),
        (Some("One"), Some("A"))
    );
    let excluded = items[0]["path"].clone();
    let restore = |p: Value| {
        e.server
            .post("/api/library/exclusions/restore")
            .authorization_bearer(&e.admin)
            .json(&json!({"path": p}))
    };
    restore(excluded.clone()).await.assert_status_ok();
    restore(excluded.clone())
        .await
        .assert_status(StatusCode::NOT_FOUND);
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE payload = $1")
        .bind(json!({"kind": "path", "path": excluded}))
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(queued, 1);
}

/// D-383 / D-253: cache clearing, the analysis worker setting and the unreadable list are admin only.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn library_maintenance_routes(pool: PgPool) {
    let e = env(pool.clone()).await;
    for (method, path) in [
        ("POST", "/api/system-settings/clear-caches"),
        ("GET", "/api/analysis/workers"),
        ("GET", "/api/library/unreadable"),
    ] {
        let req = if method == "POST" {
            e.server.post(path)
        } else {
            e.server.get(path)
        };
        req.authorization_bearer(&e.user)
            .await
            .assert_status(StatusCode::FORBIDDEN);
    }

    sqlx::query("INSERT INTO http_cache (key, source, request, outcome, body, expires_at) VALUES ('mb:1', 'musicbrainz', 'r', 'answered', '{}', now() + interval '1 day')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO source_pauses (source, paused_until, reason) VALUES ('musicbrainz', now() + interval '1 hour', 'HTTP 503')")
        .execute(&pool)
        .await
        .unwrap();
    let res = e
        .server
        .post("/api/system-settings/clear-caches")
        .authorization_bearer(&e.admin)
        .await;
    res.assert_status_ok();
    let body: Value = res.json();
    assert_eq!(
        (body["responses"].as_u64(), body["clearedKeys"].as_u64()),
        (Some(1), Some(1))
    );
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM http_cache), (SELECT count(*) FROM source_pauses)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        left,
        (0, 1),
        "the response cache goes, a source pause stays"
    );

    let w: Value = e
        .server
        .get("/api/analysis/workers")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_eq!(w["workers"], 2);
    let max = w["maxWorkers"].as_u64().unwrap();
    assert!((1..=20).contains(&max));
    e.server
        .put("/api/analysis/workers")
        .authorization_bearer(&e.admin)
        .json(&json!({"workers": 0}))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    e.server
        .put("/api/analysis/workers")
        .authorization_bearer(&e.admin)
        .json(&json!({"workers": max + 1}))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    let w: Value = e
        .server
        .put("/api/analysis/workers")
        .authorization_bearer(&e.admin)
        .json(&json!({"workers": 1}))
        .await
        .json();
    assert_eq!(w["workers"], 1);
    let w: Value = e
        .server
        .get("/api/analysis/workers")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_eq!(w["workers"], 1);

    aether_db::unreadable::replace(&pool, &[("A/bad.flac".into(), "not audio".into())])
        .await
        .unwrap();
    let u: Value = e
        .server
        .get("/api/library/unreadable")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_eq!(u["count"], 1);
    assert_eq!(
        (
            u["files"][0]["path"].as_str(),
            u["files"][0]["reason"].as_str()
        ),
        (Some("A/bad.flac"), Some("not audio"))
    );
    let r: Value = e
        .server
        .post("/api/library/unreadable/retry")
        .authorization_bearer(&e.admin)
        .json(&json!({"path": "A/bad.flac"}))
        .await
        .json();
    assert_eq!(r["queued"], true);
    aether_db::unreadable::set(&pool, "A/bad.flac", None)
        .await
        .unwrap();
    aether_db::unreadable::set(&pool, "B/x.mp3", Some("truncated"))
        .await
        .unwrap();
    let u: Value = e
        .server
        .get("/api/library/unreadable")
        .authorization_bearer(&e.admin)
        .await
        .json();
    assert_eq!(u["files"][0]["path"], "B/x.mp3");
}

/// The page lists the stored MusicBrainz albums the library lacks (D-399): not the release group
/// of a library album, nor its title without the edition; covers go through the proxy's exact
/// Cover Art Archive shape.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn artist_page_lists_the_albums_the_library_lacks(pool: PgPool) {
    let a = seed(
        &pool,
        Seed::new("Alpha", "Owned (Deluxe Edition)", Some(2001), "s1"),
    )
    .await;
    let tagged = Uuid::from_u128(1);
    sqlx::query("UPDATE albums SET release_group_mbid = $2 WHERE artist_id = $1")
        .bind(a.artist)
        .bind(Uuid::from_u128(2))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE artists SET mbid = $2 WHERE id = $1")
        .bind(a.artist)
        .bind(tagged)
        .execute(&pool)
        .await
        .unwrap();
    let entry =
        |n: u128, title: &str, kind: &str, date: Option<&str>| aether_db::discography::Entry {
            release_group_mbid: Uuid::from_u128(n),
            title: title.into(),
            primary_type: kind.into(),
            first_release_date: date.map(Into::into),
        };
    let stored = [
        entry(2, "Owned by its group", "Album", Some("2001")),
        entry(3, "Owned", "Album", Some("2001-05-01")),
        entry(4, "Missing", "Album", Some("2005-03-01")),
        entry(5, "Missing EP", "EP", None),
    ];
    assert!(
        aether_db::discography::save(&pool, a.artist, tagged, &stored)
            .await
            .unwrap()
    );
    let e = env(pool).await;
    let v = get(&e, &format!("/api/library/artists/{}", a.artist)).await;
    let rg4 = Uuid::from_u128(4);
    assert_eq!(
        v["availableAlbums"],
        json!([
            {"rgMbid": rg4, "title": "Missing", "type": "Album", "year": 2005,
             "coverUrl": format!("https://coverartarchive.org/release-group/{rg4}/front-250")},
            {"rgMbid": Uuid::from_u128(5), "title": "Missing EP", "type": "EP", "year": null,
             "coverUrl": format!("https://coverartarchive.org/release-group/{}/front-250", Uuid::from_u128(5))},
        ])
    );
}

/// D-402: the album page lists the stored MusicBrainz tracks no present track stands for (by
/// recording or title), and nothing when none of them matches a present track.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn album_page_lists_the_tracks_the_library_lacks(pool: PgPool) {
    let a = seed(&pool, Seed::new("Alpha", "Owned", Some(2001), "s1")).await;
    let album: Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE artist_id = $1")
        .bind(a.artist)
        .fetch_one(&pool)
        .await
        .unwrap();
    let present: String =
        sqlx::query_scalar("SELECT title FROM tracks WHERE album_id = $1 LIMIT 1")
            .bind(album)
            .fetch_one(&pool)
            .await
            .unwrap();
    let e = |number: i32, title: &str| aether_db::tracklist::Entry {
        disc: 1,
        number,
        title: title.into(),
        length_secs: Some(200),
        recording_mbid: None,
    };
    let shouted = present.to_uppercase();
    assert!(
        aether_db::tracklist::save(&pool, album, None, &[e(1, &shouted), e(2, "Gone")])
            .await
            .unwrap()
    );
    let env = env(pool.clone()).await;
    let v = get(&env, &format!("/api/library/albums/{album}")).await;
    assert_eq!(
        v["missingTracks"],
        json!([{"title": "Gone", "trackNumber": 2, "discNumber": 1, "durationSecs": 200,
                "previewUrl": null}])
    );
    assert!(
        aether_db::tracklist::save(&pool, album, None, &[e(1, "Other"), e(2, "Gone")])
            .await
            .unwrap()
    );
    let v = get(&env, &format!("/api/library/albums/{album}")).await;
    assert_eq!(v["missingTracks"], json!([]));
}
