//! Migration 0068: album identity is (artist, title key), no longer the year. Albums that only
//! the year kept apart merge into one canonical row; every reference moves or is archived in
//! `album_merge_archive`, the files' rows keep their data, and the identity index drops the year.
use aether_db::PgPool;
use serde_json::{Value, json};
use sqlx::migrate::Migrator;
use std::borrow::Cow;
use uuid::Uuid;

const VERSION: i64 = 68;

fn migrator_upto(last: i64) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            aether_db::MIGRATOR
                .iter()
                .filter(|m| m.version <= last)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

async fn exec(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(pool).await.unwrap();
}

async fn scalar<T>(pool: &PgPool, sql: &str) -> T
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// Ordered JSON rows of a query.
async fn rows(pool: &PgPool, sql: &str) -> Value {
    sqlx::query_scalar(&format!(
        "SELECT COALESCE(jsonb_agg(r ORDER BY r::text), '[]'::jsonb) FROM ({sql}) r"
    ))
    .fetch_one(pool)
    .await
    .unwrap()
}

fn id(n: u32) -> Uuid {
    Uuid::from_u128(0x1000_0000_0000_4000_8000_0000_0000_0000 + u128::from(n))
}

/// Everything about a track row except what the merge may change (its album, the year
/// conflict flag, its search vector and `updated_at`).
// `explicit`: a later migration (0081) adds the column after the seed.
const TRACK_FILE_DATA: &str = "SELECT to_jsonb(t) - 'album_id' - 'search' - 'updated_at'
                                       - 'guessed' - 'explicit' AS r, t.guessed - 'yearConflict' AS g
                                FROM tracks t";

/// The pre-0068 library: two duplicate groups and their references, plus look-alikes that are
/// not duplicates. Ids are fixed (`id(n)`) so the expectations can name them.
async fn seed(pool: &PgPool) {
    let sql = format!(
        r#"
        INSERT INTO users (id, username, password_hash) VALUES ('{u1}', 'owner', 'x'), ('{u2}', 'other', 'x');
        INSERT INTO profiles (id, user_id, name, kind) VALUES ('{u1}', '{u1}', 'Owner', 'main'),
            ('{u2}', '{u2}', 'Other', 'main'), ('{p3}', '{u1}', 'Extra', 'standard')
            ON CONFLICT DO NOTHING;
        INSERT INTO artists (id, name, name_key) VALUES ('{ar_a}', 'LTE', 'lte'), ('{ar_b}', 'B', 'b'),
            ('{ar_c}', 'C', 'c');
        -- Group 1: two scan albums, the 2013 one older; the 1999 one has a person's edits.
        INSERT INTO albums (id, artist_id, title, title_key, year, created_at, release_mbid,
                            release_mbid_source, release_group_mbid, release_group_mbid_source,
                            label, image_path, image_source)
            VALUES ('{x1}', '{ar_a}', 'Liquid Tension Experiment 2', 'liquid tension experiment 2',
                    2013, '2026-01-01', '{rel}', 'tag', '{rg}', 'tag', 'Magna Carta', 'x1.jpg',
                    'coverartarchive');
        INSERT INTO albums (id, artist_id, title, title_key, year, created_at, image_path,
                            image_source, display_title, user_genres, is_compilation)
            VALUES ('{x2}', '{ar_a}', 'Liquid Tension Experiment 2', 'liquid tension experiment 2',
                    1999, '2026-02-01', 'x2.jpg', 'deezer', 'LTE 2 (mine)', '{{metal}}', true);
        -- Not duplicates: an edition title, another artist, another album.
        INSERT INTO albums (id, artist_id, title, title_key, year) VALUES
            ('{deluxe}', '{ar_a}', 'Liquid Tension Experiment 2 (Deluxe)',
             'liquid tension experiment 2 (deluxe)', 2013),
            ('{cx}', '{ar_c}', 'Liquid Tension Experiment 2', 'liquid tension experiment 2', 1999),
            ('{solo}', '{ar_a}', 'Other', 'other', NULL);
        -- Group 2: an older scan row and a newer autotagged row (with its run): the autotag row
        -- stays, keeping its applied year.
        INSERT INTO albums (id, artist_id, title, title_key, year, created_at) VALUES
            ('{y1}', '{ar_b}', 'Same', 'same', 1990, '2025-01-01');
        INSERT INTO albums (id, artist_id, title, title_key, year, created_at, identity_source,
                            applied_identity) VALUES
            ('{y2}', '{ar_b}', 'Same', 'same', 2001, '2026-01-01', 'autotag',
             '{{"artistKey": "b", "titleKey": "same", "year": 2001}}');
        INSERT INTO autotag_runs (id, album_id, target, state) VALUES ('{run}', '{y2}', 'db', 'done');

        INSERT INTO tracks (id, album_id, artist_name, title, year, codec, path, size, mtime,
                            fingerprint, guessed, tag_release_mbid, tag_release_group_mbid)
        VALUES
            ('{t1}', '{x1}', 'LTE', 'Acid Rain', 2013, 'mp3', 'LTE/Acid Rain/01.mp3', 10,
             '2026-01-01', '\x01', '{{"yearConflict": false, "credit": {{"x": 1}}}}', '{rel}', '{rg}'),
            ('{t2}', '{x2}', 'LTE', '914', 1999, 'flac', 'LTE/LTE2 (1999)/03.flac', 20,
             '2026-01-02', '\x02', '{{"yearConflict": false}}', NULL, NULL),
            ('{t3}', '{x2}', 'LTE', 'Gone', 1999, 'flac', 'LTE/LTE2 (1999)/04.flac', 30,
             '2026-01-03', '\x03', '{{"yearConflict": false}}', NULL, NULL),
            ('{t4}', '{deluxe}', 'LTE', 'Bonus', 2013, 'flac', 'LTE/Deluxe/01.flac', 40,
             '2026-01-04', '\x04', '{{}}', NULL, NULL),
            ('{t5}', '{cx}', 'C', 'C1', 1999, 'flac', 'C/1.flac', 50, '2026-01-05', '\x05', '{{}}',
             NULL, NULL),
            ('{t6}', '{y1}', 'B', 'S1', 1990, 'flac', 'B/old/1.flac', 60, '2026-01-06', '\x06',
             '{{"yearConflict": true}}', NULL, NULL),
            ('{t7}', '{y2}', 'B', 'S2', 2001, 'flac', 'B/new/1.flac', 70, '2026-01-07', '\x07',
             '{{"yearConflict": false}}', NULL, NULL),
            ('{t8}', '{solo}', 'LTE', 'Lone', NULL, 'flac', 'LTE/Other/1.flac', 80, '2026-01-08',
             '\x08', '{{}}', NULL, NULL);
        UPDATE tracks SET missing_since = '2026-03-01' WHERE id = '{t3}';

        INSERT INTO genres (id, name, key) VALUES ('{g_prog}', 'Prog', 'prog'),
            ('{g_metal}', 'Metal', 'metal'), ('{g_jazz}', 'Jazz', 'jazz');
        INSERT INTO track_genres (track_id, genre_id, source, rank) VALUES
            ('{t1}', '{g_prog}', 'file', 0), ('{t2}', '{g_jazz}', 'file', 0),
            ('{t3}', '{g_metal}', 'file', 0);
        INSERT INTO album_genres (album_id, genre_id, source, rank) VALUES
            ('{x1}', '{g_prog}', 'musicbrainz', 0), ('{x1}', '{g_prog}', 'file', 0),
            ('{x2}', '{g_metal}', 'musicbrainz', 0), ('{x2}', '{g_jazz}', 'file', 0),
            ('{x2}', '{g_metal}', 'file', 1);

        INSERT INTO stars (id, profile_id, album_id, starred_at) VALUES
            ('{s1}', '{u1}', '{x1}', '2026-05-02'), ('{s2}', '{u1}', '{x2}', '2026-05-01'),
            ('{s3}', '{u2}', '{x2}', '2026-05-03'), ('{s4}', '{p3}', '{y1}', '2026-05-04');
        INSERT INTO ratings (id, profile_id, album_id, rating, rated_at) VALUES
            ('{r1}', '{u1}', '{x1}', 2, '2026-05-01'), ('{r2}', '{u1}', '{x2}', 5, '2026-05-02'),
            ('{r3}', '{u2}', '{x2}', 4, '2026-05-03');

        INSERT INTO autotag_candidates (id, album_id, release_mbid, release_group_mbid, origin,
                                        distance, recommendation, penalties, mapping, extra_tracks,
                                        missing_tracks, release, release_group)
            VALUES ('{cand}', '{x2}', '{rel}', '{rg}', 'search', 0.1, 'strong', '{{}}', '[]', '[]',
                    '[]', '{{}}', '{{}}'),
                   ('{cand_y1}', '{y1}', '{rel}', '{rg}', 'search', 0.2, 'medium', '{{}}', '[]',
                    '[]', '[]', '{{}}', '{{}}');
        INSERT INTO autotag_albums (album_id, state, recommendation, best_candidate) VALUES
            ('{x2}', 'proposed', 'strong', '{cand}'), ('{y1}', 'proposed', 'medium', '{cand_y1}'),
            ('{y2}', 'applied', 'strong', NULL);
        INSERT INTO jobs (id, queue, payload, state) VALUES
            ('{job_q}', 'autotag', '{{"albumId": "{x2}", "kind": "search"}}', 'queued'),
            ('{job_d}', 'autotag', '{{"albumId": "{x2}", "kind": "search"}}', 'done');
        INSERT INTO album_votes (album_id, signature, verdict, expires_at) VALUES
            ('{x1}', 's1', '{{"v": 1}}', '2027-01-01'), ('{x2}', 's2', '{{"v": 2}}', '2027-01-01'),
            ('{y1}', 's3', '{{"v": 3}}', '2027-01-01');
        INSERT INTO organizer_runs (id, mode, source_root, target_root, album_ids) VALUES
            ('{org1}', 'copy', '/a', '/b', ARRAY['{x2}', '{solo}']::uuid[]),
            ('{org2}', 'copy', '/a', '/b', ARRAY['{x1}', '{x2}', '{y1}']::uuid[]);
        "#,
        u1 = id(1),
        u2 = id(2),
        p3 = id(3),
        ar_a = id(10),
        ar_b = id(11),
        ar_c = id(12),
        x1 = id(20),
        x2 = id(21),
        deluxe = id(22),
        cx = id(23),
        solo = id(24),
        y1 = id(25),
        y2 = id(26),
        run = id(27),
        t1 = id(31),
        t2 = id(32),
        t3 = id(33),
        t4 = id(34),
        t5 = id(35),
        t6 = id(36),
        t7 = id(37),
        t8 = id(38),
        g_prog = id(40),
        g_metal = id(41),
        g_jazz = id(42),
        s1 = id(51),
        s2 = id(52),
        s3 = id(53),
        s4 = id(54),
        r1 = id(61),
        r2 = id(62),
        r3 = id(63),
        cand = id(70),
        cand_y1 = id(71),
        job_q = id(72),
        job_d = id(73),
        org1 = id(80),
        org2 = id(81),
        rel = id(90),
        rg = id(91),
    );
    exec(pool, &sql).await;
}

#[sqlx::test(migrations = false)]
async fn upgrade_merges_year_split_albums_and_keeps_every_reference(pool: PgPool) {
    assert!(
        aether_db::MIGRATOR.iter().any(|m| m.version == VERSION),
        "0068 exists"
    );
    migrator_upto(VERSION - 1).run(&pool).await.unwrap();
    seed(&pool).await;
    let files_before = rows(&pool, TRACK_FILE_DATA).await;
    let tracks_before: i64 = scalar(&pool, "SELECT count(*) FROM tracks").await;
    let x2_row: Value = scalar(
        &pool,
        &format!(
            "SELECT to_jsonb(a) - 'search' FROM albums a WHERE id = '{}'",
            id(21)
        ),
    )
    .await;

    aether_db::MIGRATOR.run(&pool).await.unwrap();

    // The identity index is artist and title only.
    let def: String = scalar(
        &pool,
        "SELECT indexdef FROM pg_indexes WHERE indexname = 'albums_identity_key'",
    )
    .await;
    assert!(
        def.starts_with("CREATE UNIQUE INDEX") && def.ends_with("(artist_id, title_key)"),
        "{def}"
    );
    // The merged rows are gone; the canonical ones and every look-alike stay.
    let albums: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM albums ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(albums, vec![id(20), id(22), id(23), id(24), id(26)]);

    // Tracks: none lost, file data unchanged, re-parented, flags against the album year.
    assert_eq!(
        scalar::<i64>(&pool, "SELECT count(*) FROM tracks").await,
        tracks_before
    );
    assert_eq!(rows(&pool, TRACK_FILE_DATA).await, files_before);
    let placed = rows(
        &pool,
        "SELECT id, album_id, (guessed ->> 'yearConflict')::boolean AS c FROM tracks",
    )
    .await;
    let expect = |t: u32, a: u32, c: Option<bool>| json!({"id": id(t), "album_id": id(a), "c": c});
    let mut want = vec![
        expect(31, 20, Some(true)),
        expect(32, 20, Some(false)),
        expect(33, 20, Some(false)),
        expect(34, 22, None),
        expect(35, 23, None),
        expect(36, 26, Some(true)),
        expect(37, 26, Some(false)),
        expect(38, 24, None),
    ];
    want.sort_by_key(|v| v.to_string());
    let mut placed = placed.as_array().unwrap().clone();
    placed.sort_by_key(|v| v.to_string());
    assert_eq!(placed, want);

    // The canonical album: its own values kept, empty fields filled from the merged row, tag
    // MBIDs from the files, the year the most common one among present tracks (a tie takes the
    // earliest).
    let x1 = rows(
        &pool,
        &format!(
            "SELECT title, year, release_mbid, release_mbid_source, release_group_mbid,
                    release_group_mbid_source, label, image_path, image_source, display_title,
                    user_genres, is_compilation, identity_source FROM albums WHERE id = '{}'",
            id(20)
        ),
    )
    .await;
    assert_eq!(
        x1,
        json!([{"title": "Liquid Tension Experiment 2", "year": 1999, "release_mbid": id(90),
                "release_mbid_source": "tag", "release_group_mbid": id(91),
                "release_group_mbid_source": "tag", "label": "Magna Carta",
                "image_path": "x1.jpg", "image_source": "coverartarchive",
                "display_title": "LTE 2 (mine)", "user_genres": ["metal"],
                "is_compilation": true, "identity_source": "scan"}])
    );
    // The autotagged row keeps its applied year and run.
    assert_eq!(
        scalar::<Option<i32>>(
            &pool,
            &format!("SELECT year FROM albums WHERE id = '{}'", id(26))
        )
        .await,
        Some(2001)
    );
    assert_eq!(
        scalar::<Uuid>(
            &pool,
            &format!("SELECT album_id FROM autotag_runs WHERE id = '{}'", id(27))
        )
        .await,
        id(26)
    );

    // Stars: one per profile, the earliest time; ratings: the latest one.
    assert_eq!(
        rows(&pool, "SELECT id, profile_id, album_id, starred_at FROM stars").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, '{}'::uuid, '{}'::uuid, '2026-05-01'::timestamptz),
                                       ('{}', '{}', '{}', '2026-05-03'), ('{}', '{}', '{}', '2026-05-04'))
                   AS v(id, profile_id, album_id, starred_at)",
                id(51), id(1), id(20), id(53), id(2), id(20), id(54), id(3), id(26)
            )
        )
        .await
    );
    assert_eq!(
        rows(&pool, "SELECT profile_id, album_id, rating FROM ratings").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, '{}'::uuid, 5::smallint), ('{}', '{}', 4))
                   AS v(profile_id, album_id, rating)",
                id(1),
                id(20),
                id(2),
                id(20)
            )
        )
        .await
    );

    // Genres: MusicBrainz genres of the canonical row stay; file genres recomputed from
    // present tracks.
    assert_eq!(
        rows(
            &pool,
            &format!(
                "SELECT g.name, ag.source, ag.rank FROM album_genres ag JOIN genres g ON g.id = ag.genre_id
                 WHERE ag.album_id = '{}'",
                id(20)
            )
        )
        .await,
        json!([{"name": "Jazz", "rank": 0, "source": "file"},
               {"name": "Prog", "rank": 1, "source": "file"},
               {"name": "Prog", "rank": 0, "source": "musicbrainz"}])
    );

    // Autotag state: X2's moved (the canonical had none), with its candidate and queued job;
    // Y1's archived (the canonical has its own).
    assert_eq!(
        rows(&pool, "SELECT album_id, state, best_candidate FROM autotag_albums").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, 'proposed', '{}'::uuid), ('{}', 'applied', NULL))
                   AS v(album_id, state, best_candidate)",
                id(20), id(70), id(26)
            )
        )
        .await
    );
    assert_eq!(
        rows(&pool, "SELECT id, album_id FROM autotag_candidates").await,
        json!([{"album_id": id(20), "id": id(70)}])
    );
    assert_eq!(
        rows(&pool, "SELECT id, payload ->> 'albumId' AS a FROM jobs").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, '{}'), ('{}'::uuid, '{}')) AS v(id, a)",
                id(72),
                id(20),
                id(73),
                id(21)
            )
        )
        .await
    );
    // Album-artist votes: the canonical row's, else the first merged row's moves.
    assert_eq!(
        rows(&pool, "SELECT album_id, signature FROM album_votes").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, 's1'), ('{}'::uuid, 's3')) AS v(album_id, signature)",
                id(20), id(26)
            )
        )
        .await
    );
    assert_eq!(
        rows(&pool, "SELECT id, album_ids FROM organizer_runs").await,
        rows(
            &pool,
            &format!(
                "SELECT * FROM (VALUES ('{}'::uuid, ARRAY['{}', '{}']::uuid[]),
                                       ('{}'::uuid, ARRAY['{}', '{}']::uuid[])) AS v(id, album_ids)",
                id(80), id(20), id(24), id(81), id(20), id(26)
            )
        )
        .await
    );

    // The archive: one row per merged album, its full row and what could not move.
    let archive = rows(
        &pool,
        "SELECT merged_album_id, canonical_album_id, album, displaced FROM album_merge_archive",
    )
    .await;
    let archive = archive.as_array().unwrap();
    assert_eq!(archive.len(), 2, "{archive:?}");
    let x2 = archive
        .iter()
        .find(|a| a["merged_album_id"] == json!(id(21)))
        .unwrap();
    assert_eq!(x2["canonical_album_id"], json!(id(20)));
    assert_eq!(x2["album"], x2_row);
    let d = &x2["displaced"];
    assert_eq!(d["stars"][0]["id"], json!(id(52)));
    assert_eq!(
        d["ratings"][0]["id"],
        json!(id(61)),
        "the older rating is archived"
    );
    assert_eq!(d["album_votes"][0]["signature"], "s2");
    assert_eq!(d["album_genres"].as_array().unwrap().len(), 3, "{d}");
    let y1 = archive
        .iter()
        .find(|a| a["merged_album_id"] == json!(id(25)))
        .unwrap();
    assert_eq!(y1["canonical_album_id"], json!(id(26)));
    assert_eq!(
        y1["displaced"]["autotag_albums"][0]["best_candidate"],
        json!(id(71))
    );
    assert_eq!(
        y1["displaced"]["autotag_candidates"][0]["id"],
        json!(id(71))
    );
    assert!(y1["displaced"].get("album_votes").is_none(), "{y1}");
}

#[sqlx::test(migrations = false)]
async fn upgrade_preserves_canonical_autotag_decisions_from_merged_jobs(pool: PgPool) {
    migrator_upto(VERSION - 1).run(&pool).await.unwrap();
    seed(&pool).await;
    exec(
        &pool,
        &format!(
            "INSERT INTO autotag_albums (album_id, state) VALUES ('{}', 'skipped');
         INSERT INTO jobs (id, queue, payload, state, locked_until)
         VALUES ('{}', 'library', '{{\"albumId\":\"{}\"}}', 'running', now() + interval '1 hour');",
            id(20),
            id(74),
            id(21)
        ),
    )
    .await;
    let original_jobs = rows(
        &pool,
        &format!(
            "SELECT * FROM jobs WHERE id IN ('{}', '{}')",
            id(72),
            id(74)
        ),
    )
    .await;
    aether_db::MIGRATOR.run(&pool).await.unwrap();
    assert_eq!(
        scalar::<String>(
            &pool,
            &format!(
                "SELECT state FROM autotag_albums WHERE album_id = '{}'",
                id(20)
            )
        )
        .await,
        "skipped"
    );
    assert_eq!(
        scalar::<i64>(
            &pool,
            &format!(
                "SELECT count(*) FROM jobs WHERE id IN ('{}', '{}') AND state = 'failed'
         AND finished_at IS NOT NULL AND locked_until IS NULL
         AND last_error = 'album merged by migration 0068'
         AND payload ->> 'albumId' = '{}'",
                id(72),
                id(74),
                id(21)
            )
        )
        .await,
        2,
        "discarded jobs must not run against the canonical album"
    );
    let archived: Value = scalar(
        &pool,
        &format!(
            "SELECT displaced -> 'jobs' FROM album_merge_archive WHERE merged_album_id = '{}'",
            id(21)
        ),
    )
    .await;
    let mut expected = original_jobs.as_array().unwrap().clone();
    expected.sort_by_key(Value::to_string);
    let mut actual = archived.as_array().unwrap().clone();
    actual.sort_by_key(Value::to_string);
    assert_eq!(
        actual, expected,
        "archive preserves jobs before cancellation"
    );
}

#[sqlx::test(migrations = false)]
async fn upgrade_archives_canonical_metadata_before_overwriting_it(pool: PgPool) {
    migrator_upto(VERSION - 1).run(&pool).await.unwrap();
    seed(&pool).await;
    exec(
        &pool,
        &format!(
            "UPDATE albums SET image_source = 'user' WHERE id = '{}'",
            id(21)
        ),
    )
    .await;
    let before: Value = scalar(
        &pool,
        &format!(
            "SELECT to_jsonb(a) - 'search' FROM albums a WHERE id = '{}'",
            id(20)
        ),
    )
    .await;
    aether_db::MIGRATOR.run(&pool).await.unwrap();
    assert_eq!(
        scalar::<String>(
            &pool,
            &format!("SELECT image_path FROM albums WHERE id = '{}'", id(20))
        )
        .await,
        "x2.jpg",
        "user cover wins over the derived canonical cover"
    );
    let archived: Value = scalar(
        &pool,
        &format!(
            "SELECT COALESCE(displaced -> 'canonical_before', '[]'::jsonb)
         FROM album_merge_archive WHERE merged_album_id = '{}'",
            id(21)
        ),
    )
    .await;
    assert_eq!(
        archived,
        json!([before]),
        "keep the original canonical cover, year and metadata"
    );
}

#[sqlx::test(migrations = false)]
async fn upgrade_refuses_two_autotagged_albums_of_one_identity(pool: PgPool) {
    migrator_upto(VERSION - 1).run(&pool).await.unwrap();
    let sql = format!(
        r#"INSERT INTO artists (id, name, name_key) VALUES ('{a}', 'A', 'a');
           INSERT INTO albums (id, artist_id, title, title_key, year, identity_source, applied_identity)
           VALUES ('{b1}', '{a}', 'T', 't', 1999, 'autotag', '{{"artistKey":"a","titleKey":"t","year":1999}}'),
                  ('{b2}', '{a}', 'T', 't', 2013, 'scan', NULL);
           INSERT INTO autotag_runs (id, album_id, target, state) VALUES ('{r}', '{b2}', 'db', 'undone');"#,
        a = id(1),
        b1 = id(2),
        b2 = id(3),
        r = id(4)
    );
    exec(&pool, &sql).await;
    let err = aether_db::MIGRATOR
        .run(&pool)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("autotag"), "{err}");
    assert!(
        err.contains(&id(2).to_string()) && err.contains(&id(3).to_string()),
        "{err}"
    );
    // Nothing changed: both rows, the old index, 0068 not recorded.
    assert_eq!(scalar::<i64>(&pool, "SELECT count(*) FROM albums").await, 2);
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM _sqlx_migrations WHERE version = 68"
        )
        .await,
        0
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn fresh_install_refuses_a_second_year_of_one_album(pool: PgPool) {
    let sql = format!(
        "INSERT INTO artists (id, name, name_key) VALUES ('{a}', 'A', 'a');
         INSERT INTO albums (id, artist_id, title, title_key, year) VALUES ('{b1}', '{a}', 'T', 't', 1999);",
        a = id(1),
        b1 = id(2)
    );
    exec(&pool, &sql).await;
    for year in ["2013", "NULL"] {
        let err = sqlx::raw_sql(&format!(
            "INSERT INTO albums (id, artist_id, title, title_key, year)
             VALUES (gen_random_uuid(), '{}', 'T', 't', {year})",
            id(1)
        ))
        .execute(&pool)
        .await
        .unwrap_err();
        assert!(err.to_string().contains("albums_identity_key"), "{err}");
    }
}
