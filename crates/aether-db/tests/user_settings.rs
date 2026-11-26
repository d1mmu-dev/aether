use aether_core::profile::ProfileId;
use aether_db::PgPool;
use aether_db::user_settings::{self, Patch, UserSettings};
use aether_db::users::{self, Registration};
use uuid::Uuid;

async fn user(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query("UPDATE system_settings SET registration_open = true")
        .execute(pool)
        .await
        .unwrap();
    let Registration::Created(user) = users::register(pool, Uuid::now_v7(), name, "hash")
        .await
        .unwrap()
    else {
        panic!("registration failed")
    };
    user.id
}

async fn rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM user_settings")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn get_defaults_without_writing(pool: PgPool) {
    let id = user(&pool, "ana").await;
    assert_eq!(
        user_settings::get(&pool, ProfileId::new(id)).await.unwrap(),
        UserSettings::defaults(ProfileId::new(id))
    );
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn upsert_creates_then_merges(pool: PgPool) {
    let id = user(&pool, "ana").await;
    let a = user_settings::upsert(
        &pool,
        ProfileId::new(id),
        Patch {
            wifi_only: Some(true),
            max_cache_size_mb: Some(5),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert!(a.wifi_only);
    assert_eq!(a.max_cache_size_mb, 5);
    assert_eq!(a.playback_quality, "original");
    let b = user_settings::upsert(
        &pool,
        ProfileId::new(id),
        Patch {
            playback_quality: Some("low".into()),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert!(b.wifi_only);
    assert_eq!(b.max_cache_size_mb, 5);
    assert_eq!(b.playback_quality, "low");
    assert_eq!(rows(&pool).await, 1);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn checks_reject_bad_values(pool: PgPool) {
    let id = user(&pool, "ana").await;
    let bad_quality = user_settings::upsert(
        &pool,
        ProfileId::new(id),
        Patch {
            playback_quality: Some("ultra".into()),
            ..Patch::default()
        },
    )
    .await;
    assert!(bad_quality.is_err());
    let bad_size = user_settings::upsert(
        &pool,
        ProfileId::new(id),
        Patch {
            max_cache_size_mb: Some(-1),
            ..Patch::default()
        },
    )
    .await;
    assert!(bad_size.is_err());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn row_cascades_with_user(pool: PgPool) {
    let id = user(&pool, "ana").await;
    user_settings::upsert(&pool, ProfileId::new(id), Patch::default())
        .await
        .unwrap();
    assert_eq!(rows(&pool).await, 1);
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn podcast_chart_country_is_set_kept_and_cleared(pool: PgPool) {
    let id = ProfileId::new(user(&pool, "ana").await);
    assert_eq!(
        user_settings::get(&pool, id)
            .await
            .unwrap()
            .podcast_chart_country,
        None
    );
    let set = user_settings::upsert(
        &pool,
        id,
        Patch {
            podcast_chart_country: Some(Some("pl".into())),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(set.podcast_chart_country.as_deref(), Some("pl"));
    let kept = user_settings::upsert(
        &pool,
        id,
        Patch {
            wifi_only: Some(true),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(kept.podcast_chart_country.as_deref(), Some("pl"));
    let cleared = user_settings::upsert(
        &pool,
        id,
        Patch {
            podcast_chart_country: Some(None),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(cleared.podcast_chart_country, None);
    assert!(cleared.wifi_only);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn podcast_chart_country_column_takes_only_two_lowercase_letters(pool: PgPool) {
    let id = ProfileId::new(user(&pool, "ana").await);
    for bad in ["PL", "p", "pol", "p1", " pl", ""] {
        let res = user_settings::upsert(
            &pool,
            id,
            Patch {
                podcast_chart_country: Some(Some(bad.into())),
                ..Patch::default()
            },
        )
        .await;
        assert!(res.is_err(), "{bad:?} stored");
    }
    assert_eq!(rows(&pool).await, 0);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn effective_chart_country_prefers_the_profile_then_the_server(pool: PgPool) {
    use aether_db::podcasts::chart_country_for;
    let a = ProfileId::new(user(&pool, "ana").await);
    let b = ProfileId::new(user(&pool, "ben").await);
    assert_eq!(chart_country_for(&pool, a).await.unwrap(), None);
    sqlx::query("INSERT INTO settings_kv (key, value) VALUES ('podcastChartCountry', '\"de\"')")
        .execute(&pool)
        .await
        .unwrap();
    user_settings::upsert(
        &pool,
        a,
        Patch {
            podcast_chart_country: Some(Some("pl".into())),
            ..Patch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        chart_country_for(&pool, a).await.unwrap().as_deref(),
        Some("pl")
    );
    assert_eq!(
        chart_country_for(&pool, b).await.unwrap().as_deref(),
        Some("de")
    );
}
