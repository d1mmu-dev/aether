//! Library health (M15 S4, D-417): `GET /api/library/health`, `GET /api/library/health/{issue}`
//! and `POST /api/library/health/covers/{album}`.

mod common;

use aether_db::PgPool;
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

async fn artist(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO artists (id, name, name_key) VALUES ($1, $2, lower($2))
         ON CONFLICT (name_key) DO UPDATE SET name = artists.name RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// An album with `songs` present tracks under `dir`; returns the album and its track ids.
async fn album(pool: &PgPool, artist_name: &str, title: &str, songs: usize) -> (Uuid, Vec<Uuid>) {
    let a = artist(pool, artist_name).await;
    let al: Uuid = sqlx::query_scalar(
        "INSERT INTO albums (id, artist_id, title, title_key, year) VALUES ($1, $2, $3, lower($3), 1988)
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(a)
    .bind(title)
    .fetch_one(pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for n in 1..=songs {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO tracks (id, album_id, artist_name, title, track_no, duration_secs, codec, path,
                                 size, mtime, fingerprint)
             VALUES ($1, $2, $3, $4, $5, 200, 'flac', $6, 1, now(), $7)",
        )
        .bind(id)
        .bind(al)
        .bind(artist_name)
        .bind(format!("Song {n}"))
        .bind(n as i32)
        .bind(format!("{artist_name}/{title}/{n:02}.flac"))
        .bind(id.as_bytes().to_vec())
        .execute(pool)
        .await
        .unwrap();
        ids.push(id);
    }
    (al, ids)
}

async fn set(pool: &PgPool, sql: &str, id: Uuid) {
    sqlx::query(sql).bind(id).execute(pool).await.unwrap();
}

async fn lyrics(pool: &PgPool, track: Uuid, source: &str, text: Option<&str>) {
    sqlx::query("INSERT INTO track_lyrics (track_id, plain_lyrics, source) VALUES ($1, $2, $3)")
        .bind(track)
        .bind(text)
        .bind(source)
        .execute(pool)
        .await
        .unwrap();
}

async fn admin(pool: &PgPool) -> (axum_test::TestServer, String) {
    let state = common::state(pool.clone());
    let (_, token) = common::user_with_token(&state, "admin").await;
    (
        axum_test::TestServer::new(aether_api::router(state)).unwrap(),
        token,
    )
}

async fn get(server: &axum_test::TestServer, token: &str, path: &str) -> Value {
    let res = server.get(path).authorization_bearer(token).await;
    res.assert_status_ok();
    res.json()
}

/// The album ids an issue list names, in order.
fn albums(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["albumId"].as_str().unwrap().to_owned())
        .collect()
}

/// Seeds one library with every issue:
/// - Abigor "Verwüstung": cover found, release MBID, 2 songs both with lyrics → healthy;
/// - Bathory "Blood Fire Death": no cover found, no MBID, 3 songs, one with embedded lyrics, one
///   with an LRCLIB "none" row → no cover, no lyrics (1 of 3), no MBID;
/// - Bathory "Hammerheart": stored image, MBID, 2 songs without lyrics, plus one missing song;
/// - one unreadable file.
struct Seeded {
    healthy: Uuid,
    bfd: Uuid,
    bfd_tracks: Vec<Uuid>,
    hammer: Uuid,
    gone: Uuid,
}

async fn seed(pool: &PgPool) -> Seeded {
    let (healthy, h) = album(pool, "Abigor", "Verwüstung", 2).await;
    set(
        pool,
        "UPDATE albums SET art_found = true, release_mbid = gen_random_uuid() WHERE id = $1",
        healthy,
    )
    .await;
    for t in &h {
        lyrics(pool, *t, "lrclib", Some("la la")).await;
    }
    let (bfd, bfd_tracks) = album(pool, "Bathory", "Blood Fire Death", 3).await;
    set(
        pool,
        "UPDATE albums SET art_found = false WHERE id = $1",
        bfd,
    )
    .await;
    lyrics(pool, bfd_tracks[0], "embedded", Some("Oden")).await;
    lyrics(pool, bfd_tracks[1], "none", None).await;
    let (hammer, ht) = album(pool, "Bathory", "Hammerheart", 3).await;
    set(
        pool,
        "UPDATE albums SET art_found = false, image_path = 'x.jpg', image_source = 'deezer',
                release_mbid = gen_random_uuid() WHERE id = $1",
        hammer,
    )
    .await;
    let gone = ht[2];
    set(
        pool,
        "UPDATE tracks SET missing_since = now() WHERE id = $1",
        gone,
    )
    .await;
    aether_db::unreadable::replace(pool, &[("X/bad.flac".into(), "not audio".into())])
        .await
        .unwrap();
    Seeded {
        healthy,
        bfd,
        bfd_tracks,
        hammer,
        gone,
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_admin_sees_library_health(pool: PgPool) {
    let (server, _) = admin(&pool).await;
    let state = common::state(pool.clone());
    let (_, member) = common::user_with_token(&state, "member").await;
    let album = Uuid::now_v7();
    for path in [
        "/api/library/health".to_owned(),
        "/api/library/health/noCover".to_owned(),
    ] {
        server
            .get(&path)
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
        server
            .get(&path)
            .authorization_bearer(&member)
            .await
            .assert_status(StatusCode::FORBIDDEN);
    }
    let cover = format!("/api/library/health/covers/{album}");
    server
        .post(&cover)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .post(&cover)
        .authorization_bearer(&member)
        .await
        .assert_status(StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn counts_name_every_issue(pool: PgPool) {
    seed(&pool).await;
    let (server, token) = admin(&pool).await;
    let body = get(&server, &token, "/api/library/health").await;
    assert_eq!(
        body,
        json!({
            "albums": 3,
            "tracks": 7,
            "tracksWithLyrics": 3,
            "issues": {
                "noCover": 1,
                "noLyrics": 2,
                "noMbid": 1,
                "missing": 1,
                "unreadable": 1,
            },
        })
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_empty_library_is_healthy(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    let body = get(&server, &token, "/api/library/health").await;
    assert_eq!(body["albums"], 0);
    assert_eq!(body["tracks"], 0);
    assert_eq!(body["issues"]["noLyrics"], 0);
    let page = get(&server, &token, "/api/library/health/noCover").await;
    assert_eq!(page["total"], 0);
    assert_eq!(page["items"], json!([]));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn album_lists_name_the_albums_with_the_issue(pool: PgPool) {
    let s = seed(&pool).await;
    let (server, token) = admin(&pool).await;

    let page = get(&server, &token, "/api/library/health/noCover").await;
    assert_eq!(page["issue"], "noCover");
    assert_eq!(page["total"], 1);
    assert_eq!(albums(&page), [s.bfd.to_string()]);
    let item = &page["items"][0];
    assert_eq!(item["title"], "Blood Fire Death");
    assert_eq!(item["artist"], "Bathory");
    assert_eq!(item["year"], 1988);
    assert_eq!(item["tracks"], 3);
    assert_eq!(item["withLyrics"], 1);

    let page = get(&server, &token, "/api/library/health/noMbid").await;
    assert_eq!(albums(&page), [s.bfd.to_string()]);

    // Artist, then album title: Bathory's two albums, the healthy Abigor album left out.
    let page = get(&server, &token, "/api/library/health/noLyrics").await;
    assert_eq!(page["total"], 2);
    assert_eq!(albums(&page), [s.bfd.to_string(), s.hammer.to_string()]);
    // The songs still without stored lyrics, so the page can ask LRCLIB for each.
    let want: Vec<String> = s.bfd_tracks[1..].iter().map(Uuid::to_string).collect();
    assert_eq!(page["items"][0]["withoutLyrics"], json!(want));
    assert_eq!(
        page["items"][1]["tracks"], 2,
        "the missing song is not counted"
    );
    assert!(!albums(&page).contains(&s.healthy.to_string()));

    let page = get(
        &server,
        &token,
        "/api/library/health/noLyrics?offset=1&limit=1",
    )
    .await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["offset"], 1);
    assert_eq!(page["limit"], 1);
    assert_eq!(albums(&page), [s.hammer.to_string()]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn missing_files_are_listed_with_their_album(pool: PgPool) {
    let s = seed(&pool).await;
    let (server, token) = admin(&pool).await;
    let page = get(&server, &token, "/api/library/health/missing").await;
    assert_eq!(page["total"], 1);
    let item = &page["items"][0];
    assert_eq!(item["albumId"], s.hammer.to_string());
    assert_eq!(item["trackId"], s.gone.to_string());
    assert_eq!(item["title"], "Hammerheart");
    assert_eq!(item["track"], "Song 3");
    assert_eq!(item["path"], "Bathory/Hammerheart/03.flac");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_unknown_issue_is_refused(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    for issue in ["smallCover", "unreadable", "x"] {
        server
            .get(&format!("/api/library/health/{issue}"))
            .authorization_bearer(&token)
            .await
            .assert_status(StatusCode::BAD_REQUEST);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn fetch_cover_reopens_the_album_artist(pool: PgPool) {
    let s = seed(&pool).await;
    let (server, token) = admin(&pool).await;
    let artist: Uuid = sqlx::query_scalar("SELECT artist_id FROM albums WHERE id = $1")
        .bind(s.bfd)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE artists SET enrichment_status = 'completed', cover_deferrals = 3 WHERE id = $1",
    )
    .bind(artist)
    .execute(&pool)
    .await
    .unwrap();
    let path = format!("/api/library/health/covers/{}", s.bfd);
    let res = server.post(&path).authorization_bearer(&token).await;
    res.assert_status_ok();
    assert_eq!(res.json::<Value>(), json!({ "queued": true }));
    let (status, deferrals): (String, i16) =
        sqlx::query_as("SELECT enrichment_status, cover_deferrals FROM artists WHERE id = $1")
            .bind(artist)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), deferrals), ("pending", 0));

    // Already waiting for enrichment: still queued, nothing changes.
    let res = server.post(&path).authorization_bearer(&token).await;
    assert_eq!(res.json::<Value>(), json!({ "queued": true }));

    // An artist enrichment gave up on is not reopened from here.
    sqlx::query("UPDATE artists SET enrichment_status = 'unresolvable' WHERE id = $1")
        .bind(artist)
        .execute(&pool)
        .await
        .unwrap();
    let res = server.post(&path).authorization_bearer(&token).await;
    assert_eq!(res.json::<Value>(), json!({ "queued": false }));

    for bad in [Uuid::now_v7().to_string(), "nope".to_owned()] {
        server
            .post(&format!("/api/library/health/covers/{bad}"))
            .authorization_bearer(&token)
            .await
            .assert_status(StatusCode::NOT_FOUND);
    }
}
