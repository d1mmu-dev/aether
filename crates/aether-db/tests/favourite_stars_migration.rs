//! Migration 0086 (D-400): a starred song is a song in the profile's favourites playlist. Song
//! stars made before the upgrade move into the favourites (created when missing), oldest first,
//! after the songs already there, keeping their star time; album and artist stars stay.
use aether_db::PgPool;
use serde_json::{Value, json};
use sqlx::migrate::Migrator;
use std::borrow::Cow;
use uuid::Uuid;

const VERSION: i64 = 86;

/// Every migration up to `last` (all lower versions, so none is missing when a longer set runs).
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

fn id(n: u32) -> Uuid {
    Uuid::from_u128(0x1000_0000_0000_4000_8000_0000_0000_0000 + u128::from(n))
}

async fn rows(pool: &PgPool, sql: &str) -> Value {
    sqlx::query_scalar(&format!(
        "SELECT COALESCE(jsonb_agg(r), '[]'::jsonb) FROM ({sql}) r"
    ))
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn song_stars_move_into_the_favourites(pool: PgPool) {
    migrator_upto(VERSION - 1).run(&pool).await.unwrap();
    // Each user's main profile (made with the user, same id). Owner already has favourites with track 1; Other has none. Owner starred tracks 1 (already
    // a favourite), 3 and 2 (in that order) and the album; Other starred track 2.
    let sql = format!(
        r#"INSERT INTO users (id, username, password_hash) VALUES ('{u1}', 'owner', 'x'), ('{u2}', 'other', 'x');
           INSERT INTO artists (id, name, name_key) VALUES ('{ar}', 'A', 'a');
           INSERT INTO albums (id, artist_id, title, title_key) VALUES ('{al}', '{ar}', 'T', 't');
           INSERT INTO tracks (id, album_id, artist_name, title, codec, path, size, mtime, fingerprint) VALUES
               ('{t1}', '{al}', 'A', 'One', 'mp3', 'A/1.mp3', 1, '2026-01-01', '\x01'),
               ('{t2}', '{al}', 'A', 'Two', 'mp3', 'A/2.mp3', 1, '2026-01-01', '\x02'),
               ('{t3}', '{al}', 'A', 'Three', 'mp3', 'A/3.mp3', 1, '2026-01-01', '\x03');
           INSERT INTO playlists (id, profile_id, name, is_favorites) VALUES ('{fav}', '{u1}', 'Favourites', true);
           INSERT INTO playlist_items (id, playlist_id, track_id, sort) VALUES ('{i1}', '{fav}', '{t1}', 0);
           INSERT INTO stars (id, profile_id, track_id, album_id, starred_at) VALUES
               ('{s1}', '{u1}', '{t1}', NULL, '2026-01-01T01:00:00Z'),
               ('{s2}', '{u1}', '{t3}', NULL, '2026-01-01T02:00:00Z'),
               ('{s3}', '{u1}', '{t2}', NULL, '2026-01-01T03:00:00Z'),
               ('{s4}', '{u1}', NULL, '{al}', '2026-01-01T04:00:00Z'),
               ('{s5}', '{u2}', '{t2}', NULL, '2026-01-01T05:00:00Z');"#,
        u1 = id(1),
        u2 = id(2),
        ar = id(3),
        al = id(4),
        t1 = id(5),
        t2 = id(6),
        t3 = id(7),
        fav = id(8),
        i1 = id(9),
        s1 = id(10),
        s2 = id(11),
        s3 = id(12),
        s4 = id(13),
        s5 = id(14),
    );
    sqlx::raw_sql(&sql).execute(&pool).await.unwrap();

    aether_db::MIGRATOR.run(&pool).await.unwrap();

    let items = rows(
        &pool,
        "SELECT p.profile_id, p.name, pi.track_id, pi.sort,
                to_char(pi.added_at AT TIME ZONE 'UTC', 'HH24:MI') AS added
           FROM playlist_items pi JOIN playlists p ON p.id = pi.playlist_id AND p.is_favorites
          ORDER BY p.profile_id, pi.sort",
    )
    .await;
    let owner = id(1).to_string();
    let other = id(2).to_string();
    let first = &items[0]["added"];
    assert_eq!(
        items,
        json!([
            {"profile_id": owner, "name": "Favourites", "track_id": id(5).to_string(), "sort": 0, "added": first},
            {"profile_id": owner, "name": "Favourites", "track_id": id(7).to_string(), "sort": 1, "added": "02:00"},
            {"profile_id": owner, "name": "Favourites", "track_id": id(6).to_string(), "sort": 2, "added": "03:00"},
            {"profile_id": other, "name": "Favourites", "track_id": id(6).to_string(), "sort": 0, "added": "05:00"},
        ])
    );
    // Only the album star is left in `stars`.
    assert_eq!(
        rows(&pool, "SELECT album_id FROM stars").await,
        json!([{"album_id": id(4).to_string()}])
    );
}
