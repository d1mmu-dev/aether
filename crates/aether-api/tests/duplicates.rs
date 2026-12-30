//! `GET /api/library/duplicates` (M15 S3, D-416): duplicate songs and albums with the copy to keep.

mod common;

use aether_db::PgPool;
use axum::http::StatusCode;
use serde_json::Value;
use uuid::Uuid;

/// A song to seed: everything the finder looks at.
struct Song<'a> {
    artist: &'a str,
    album: &'a str,
    title: &'a str,
    secs: i32,
    codec: &'a str,
    bitrate: Option<i32>,
    path: &'a str,
    mbid: Option<Uuid>,
}

impl<'a> Song<'a> {
    fn new(title: &'a str, secs: i32, path: &'a str) -> Self {
        Self {
            artist: "Bathory",
            album: "Blood Fire Death",
            title,
            secs,
            codec: "flac",
            bitrate: Some(900),
            path,
            mbid: None,
        }
    }
}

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

async fn album(pool: &PgPool, artist_name: &str, title: &str) -> Uuid {
    let a = artist(pool, artist_name).await;
    sqlx::query_scalar(
        "INSERT INTO albums (id, artist_id, title, title_key) VALUES ($1, $2, $3, lower($3))
         ON CONFLICT (artist_id, title_key) DO UPDATE SET title = albums.title RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(a)
    .bind(title)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn song(pool: &PgPool, s: Song<'_>) -> Uuid {
    let al = album(pool, s.artist, s.album).await;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO tracks (id, album_id, artist_name, title, duration_secs, codec, bitrate, path,
                             size, mtime, fingerprint, recording_mbid)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, now(), $9, $10)",
    )
    .bind(id)
    .bind(al)
    .bind(s.artist)
    .bind(s.title)
    .bind(s.secs)
    .bind(s.codec)
    .bind(s.bitrate)
    .bind(s.path)
    .bind(id.as_bytes().to_vec())
    .bind(s.mbid)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn plays(pool: &PgPool, track: Uuid, n: usize) {
    let owner: Uuid = sqlx::query_scalar("SELECT id FROM profiles LIMIT 1")
        .fetch_one(pool)
        .await
        .unwrap();
    for _ in 0..n {
        sqlx::query("INSERT INTO plays (id, profile_id, track_id) VALUES ($1, $2, $3)")
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(track)
            .execute(pool)
            .await
            .unwrap();
    }
}

async fn admin(pool: &PgPool) -> (axum_test::TestServer, String) {
    let state = common::state(pool.clone());
    let (_, token) = common::user_with_token(&state, "admin").await;
    (
        axum_test::TestServer::new(aether_api::router(state)).unwrap(),
        token,
    )
}

async fn get(server: &axum_test::TestServer, token: &str, query: &str) -> Value {
    let res = server
        .get(&format!("/api/library/duplicates{query}"))
        .authorization_bearer(token)
        .await;
    res.assert_status_ok();
    res.json()
}

/// The member ids of each group, in the order the server lists them (the kept copy first).
fn ids(page: &Value) -> Vec<Vec<String>> {
    page["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            g["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["id"].as_str().unwrap().to_owned())
                .collect()
        })
        .collect()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_admin_sees_duplicates(pool: PgPool) {
    let (server, _) = admin(&pool).await;
    server
        .get("/api/library/duplicates")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let state = common::state(pool.clone());
    let (_, member) = common::user_with_token(&state, "member").await;
    server
        .get("/api/library/duplicates")
        .authorization_bearer(&member)
        .await
        .assert_status(StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_unknown_kind_is_refused(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    server
        .get("/api/library/duplicates?kind=artists")
        .authorization_bearer(&token)
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn songs_group_by_recording_id(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    let rec = Uuid::now_v7();
    let a = song(
        &pool,
        Song {
            mbid: Some(rec),
            ..Song::new("Odens Ride Over Nordland", 180, "A/1.flac")
        },
    )
    .await;
    // Another title and length, the same recording.
    let b = song(
        &pool,
        Song {
            mbid: Some(rec),
            album: "Hammerheart",
            ..Song::new("Oden's ride", 240, "B/1.flac")
        },
    )
    .await;
    // The same name and length but another recording: not this group.
    song(
        &pool,
        Song {
            mbid: Some(Uuid::now_v7()),
            ..Song::new("Odens Ride Over Nordland", 180, "C/1.flac")
        },
    )
    .await;
    let page = get(&server, &token, "?kind=tracks").await;
    assert_eq!(page["kind"], "tracks");
    assert_eq!(page["total"], 1);
    let groups = ids(&page);
    assert_eq!(groups.len(), 1);
    let mut got = groups[0].clone();
    got.sort();
    let mut want = vec![a.to_string(), b.to_string()];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(page["groups"][0]["match"], "recording");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn songs_without_ids_group_by_normalized_name_and_length(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    let a = song(&pool, Song::new("Blood, Fire, Death", 600, "A/9.flac")).await;
    let b = song(
        &pool,
        Song {
            artist: "BATHORY",
            album: "Blood Fire Death (MP3)",
            ..Song::new("blood fire  death (Remastered 2003)", 603, "B/9.mp3")
        },
    )
    .await;
    // Same name, too long apart.
    song(&pool, Song::new("Blood Fire Death", 640, "C/9.flac")).await;
    // Same length, another artist.
    song(
        &pool,
        Song {
            artist: "Quorthon",
            ..Song::new("Blood Fire Death", 600, "D/9.flac")
        },
    )
    .await;
    let page = get(&server, &token, "").await;
    assert_eq!(page["kind"], "tracks", "tracks by default");
    let groups = ids(&page);
    assert_eq!(groups.len(), 1, "{page}");
    let mut got = groups[0].clone();
    got.sort();
    let mut want = vec![a.to_string(), b.to_string()];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(page["groups"][0]["match"], "name");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_copy_without_an_id_joins_the_recording_of_its_name(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    let rec = Uuid::now_v7();
    let flac = song(
        &pool,
        Song {
            mbid: Some(rec),
            ..Song::new("Dies Irae", 300, "A/1.flac")
        },
    )
    .await;
    // A transcode that lost its MusicBrainz tags.
    let mp3 = song(
        &pool,
        Song {
            codec: "mp3",
            bitrate: Some(320),
            ..Song::new("Dies Irae", 301, "A [MP3]/1.mp3")
        },
    )
    .await;
    // Two recordings share a name: a copy without an id stays out (ambiguous).
    for (p, id) in [
        ("B/1.flac", Some(Uuid::now_v7())),
        ("C/1.flac", Some(Uuid::now_v7())),
        ("D/1.mp3", None),
    ] {
        song(
            &pool,
            Song {
                mbid: id,
                ..Song::new("Twin", 300, p)
            },
        )
        .await;
    }
    let page = get(&server, &token, "?kind=tracks").await;
    assert_eq!(page["total"], 1, "{page}");
    assert_eq!(page["groups"][0]["match"], "recording");
    assert_eq!(ids(&page), [[flac.to_string(), mp3.to_string()]]);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn three_seconds_apart_is_the_limit(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    song(&pool, Song::new("Three", 200, "A/3.flac")).await;
    song(&pool, Song::new("Three", 203, "B/3.flac")).await;
    song(&pool, Song::new("Four", 200, "A/4.flac")).await;
    song(&pool, Song::new("Four", 204, "B/4.flac")).await;
    let page = get(&server, &token, "?kind=tracks").await;
    let groups = page["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{page}");
    assert_eq!(groups[0]["members"][0]["title"], "Three");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_copy_to_keep_is_lossless_then_better_then_played_then_older(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    // Lossless beats a lossy copy that was played more.
    let flac = song(&pool, Song::new("A", 100, "A/a.flac")).await;
    let mp3 = song(
        &pool,
        Song {
            codec: "mp3",
            bitrate: Some(320),
            ..Song::new("A", 100, "B/a.mp3")
        },
    )
    .await;
    plays(&pool, mp3, 5).await;
    // Higher bit rate beats more plays.
    let low = song(&pool, Song::new("B", 100, "A/b.flac")).await;
    let high = song(
        &pool,
        Song {
            bitrate: Some(1411),
            ..Song::new("B", 100, "B/b.flac")
        },
    )
    .await;
    plays(&pool, low, 3).await;
    // Same quality: more plays.
    let quiet = song(&pool, Song::new("C", 100, "A/c.flac")).await;
    let played = song(&pool, Song::new("C", 100, "B/c.flac")).await;
    plays(&pool, played, 1).await;
    // All equal: the one added first.
    let older = song(&pool, Song::new("D", 100, "B/d.flac")).await;
    let newer = song(&pool, Song::new("D", 100, "A/d.flac")).await;
    sqlx::query("UPDATE tracks SET created_at = now() - interval '1 day' WHERE id = $1")
        .bind(older)
        .execute(&pool)
        .await
        .unwrap();

    let page = get(&server, &token, "?kind=tracks").await;
    let want = [
        (flac, mp3, 0, 5),
        (high, low, 0, 3),
        (played, quiet, 1, 0),
        (older, newer, 0, 0),
    ];
    let groups = page["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 4, "{page}");
    for (g, (keep, other, keep_plays, other_plays)) in groups.iter().zip(want) {
        assert_eq!(g["suggestedKeep"], keep.to_string(), "{g}");
        assert_eq!(g["members"][0]["id"], keep.to_string(), "kept copy first");
        assert_eq!(g["members"][1]["id"], other.to_string());
        assert_eq!(g["members"][0]["plays"], keep_plays);
        assert_eq!(g["members"][1]["plays"], other_plays);
    }
    let m = &groups[0]["members"][1];
    assert_eq!(m["path"], "B/a.mp3");
    assert_eq!(m["codec"], "mp3");
    assert_eq!(m["lossless"], false);
    assert_eq!(m["bitrate"], 320);
    assert_eq!(m["duration"], 100);
    assert_eq!(m["album"]["title"], "Blood Fire Death");
    assert!(m["addedAt"].as_str().unwrap().contains('T'));
    assert_eq!(groups[0]["members"][0]["lossless"], true);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn missing_songs_and_lone_songs_are_not_duplicates(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    song(&pool, Song::new("Lone", 100, "A/l.flac")).await;
    song(&pool, Song::new("Gone", 100, "A/g.flac")).await;
    let gone = song(&pool, Song::new("Gone", 100, "B/g.flac")).await;
    common::library::mark_missing(&pool, gone).await;
    let page = get(&server, &token, "?kind=tracks").await;
    assert_eq!(page["total"], 0);
    assert_eq!(page["groups"], serde_json::json!([]));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn groups_are_paged(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    for (i, t) in ["A", "B", "C"].iter().enumerate() {
        song(&pool, Song::new(t, 100, &format!("A/{i}.flac"))).await;
        song(&pool, Song::new(t, 100, &format!("B/{i}.flac"))).await;
    }
    let page = get(&server, &token, "?kind=tracks&offset=1&limit=1").await;
    assert_eq!(page["total"], 3);
    assert_eq!(page["offset"], 1);
    assert_eq!(page["limit"], 1);
    let groups = page["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0]["members"][0]["title"], "B",
        "sorted by artist and title"
    );
    let past = get(&server, &token, "?kind=tracks&offset=9").await;
    assert_eq!(past["total"], 3);
    assert_eq!(past["groups"], serde_json::json!([]));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_album_without_ids_joins_the_release_group_of_its_name(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    for (album, path) in [
        ("Requiem", "R/1.flac"),
        ("Requiem (Remastered)", "R2/1.mp3"),
    ] {
        song(
            &pool,
            Song {
                album,
                ..Song::new("Requiem", 300, path)
            },
        )
        .await;
    }
    sqlx::query("UPDATE albums SET release_group_mbid = $1 WHERE title = 'Requiem'")
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
    let page = get(&server, &token, "?kind=albums").await;
    assert_eq!(page["total"], 1, "{page}");
    assert_eq!(page["groups"][0]["match"], "releaseGroup");
    assert_eq!(page["groups"][0]["members"].as_array().unwrap().len(), 2);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn albums_group_by_release_group_by_name_and_by_folder(pool: PgPool) {
    let (server, token) = admin(&pool).await;
    // Two album rows of one release group, the second with more songs.
    let rg = Uuid::now_v7();
    for (title, path) in [
        ("Hammerheart", "H1/1.flac"),
        ("Hammerheart (2003)", "H2/1.flac"),
        ("Hammerheart (2003)", "H2/2.flac"),
    ] {
        song(
            &pool,
            Song {
                album: title,
                ..Song::new(path, 300, path)
            },
        )
        .await;
    }
    sqlx::query("UPDATE albums SET release_group_mbid = $1 WHERE title LIKE 'Hammerheart%'")
        .bind(rg)
        .execute(&pool)
        .await
        .unwrap();
    // Two album rows whose names differ only by case, punctuation and a remaster note.
    song(
        &pool,
        Song {
            album: "Under the Sign of the Black Mark",
            ..Song::new("u1", 300, "U1/1.flac")
        },
    )
    .await;
    song(
        &pool,
        Song {
            album: "Under The Sign Of The Black Mark (Remastered)",
            codec: "mp3",
            bitrate: Some(320),
            ..Song::new("u2", 300, "U2/1.mp3")
        },
    )
    .await;
    // One album row in two folders (another format): its folders are its copies.
    song(
        &pool,
        Song {
            album: "Twilight",
            ..Song::new("t1", 300, "Bathory/Twilight/1.flac")
        },
    )
    .await;
    song(
        &pool,
        Song {
            album: "Twilight",
            codec: "mp3",
            bitrate: Some(256),
            ..Song::new("t2", 300, "Bathory/Twilight [MP3]/1.mp3")
        },
    )
    .await;
    // Discs in their own folders are one copy.
    for p in ["Bathory/Nordland/CD1/1.flac", "Bathory/Nordland/CD2/1.flac"] {
        song(
            &pool,
            Song {
                album: "Nordland",
                ..Song::new(p, 300, p)
            },
        )
        .await;
    }

    let page = get(&server, &token, "?kind=albums").await;
    assert_eq!(page["kind"], "albums");
    assert_eq!(page["total"], 3, "{page}");
    let groups = page["groups"].as_array().unwrap();
    let by_title = |t: &str| {
        groups
            .iter()
            .find(|g| g["members"][0]["title"].as_str().unwrap().starts_with(t))
            .unwrap_or_else(|| panic!("{t}: {page}"))
    };
    let h = by_title("Hammerheart");
    assert_eq!(h["match"], "releaseGroup");
    assert_eq!(
        h["members"][0]["title"], "Hammerheart (2003)",
        "more songs first"
    );
    assert_eq!(h["members"][0]["tracks"], 2);
    assert_eq!(h["members"][0]["wholeAlbum"], true);
    assert_eq!(h["suggestedKeep"], h["members"][0]["id"]);
    assert_eq!(h["members"][0]["id"], h["members"][0]["albumId"]);

    let u = by_title("Under");
    assert_eq!(u["match"], "name");
    assert_eq!(
        u["members"][0]["title"], "Under the Sign of the Black Mark",
        "lossless first"
    );
    assert_eq!(u["members"][0]["folder"], "U1");
    assert_eq!(u["members"][1]["codecs"], serde_json::json!(["mp3"]));

    let t = by_title("Twilight");
    let m = t["members"].as_array().unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!(m[0]["albumId"], m[1]["albumId"]);
    assert_eq!(m[0]["folder"], "Bathory/Twilight");
    assert_eq!(m[1]["folder"], "Bathory/Twilight [MP3]");
    assert_eq!(m[1]["wholeAlbum"], false);
    assert_eq!(m[1]["trackIds"].as_array().unwrap().len(), 1);
    assert_ne!(m[0]["id"], m[1]["id"]);
}
