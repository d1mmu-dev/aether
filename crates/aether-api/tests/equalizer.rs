//! `GET`/`PUT /api/settings/equalizer` (D-418): each profile's own equalizer.

mod common;

use aether_api_types::equalizer::{CUSTOM, Equalizer, FREQUENCIES};
use aether_db::PgPool;
use aether_test_support::profiles::seed_two_accounts;
use serde_json::{Value, json};

const PATH: &str = "/api/settings/equalizer";

fn body(enabled: bool, preset: &str, preamp: f32, gains: [f32; 10]) -> Value {
    serde_json::to_value(Equalizer::from_gains(enabled, preset, preamp, gains)).unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn requires_auth(pool: PgPool) {
    let server = common::server(pool);
    server.get(PATH).await.assert_status_unauthorized();
    server
        .put(PATH)
        .json(&body(true, "flat", 0.0, [0.0; 10]))
        .await
        .assert_status_unauthorized();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn off_and_flat_until_saved_then_round_trips(pool: PgPool) {
    let state = common::state(pool.clone());
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();

    let first: Value = server.get(PATH).authorization_bearer(&token).await.json();
    assert_eq!(first, body(false, "flat", 0.0, [0.0; 10]));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_equalizer")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0, "GET must not write");

    let gains = [6.0, 4.5, 3.0, 0.0, -1.5, 0.0, 1.0, 2.0, 3.5, -12.0];
    let saved = body(true, CUSTOM, -4.5, gains);
    let answer: Value = server
        .put(PATH)
        .authorization_bearer(&token)
        .json(&saved)
        .await
        .json();
    assert_eq!(answer, saved);
    let again: Value = server.get(PATH).authorization_bearer(&token).await.json();
    assert_eq!(again, saved);
    assert_eq!(again["bands"][9]["frequency"], FREQUENCIES[9]);

    // A second save replaces the first.
    let flat = body(
        false,
        "rock",
        0.0,
        [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 1.0, 2.0, 3.0, 4.0],
    );
    server
        .put(PATH)
        .authorization_bearer(&token)
        .json(&flat)
        .await
        .assert_status_ok();
    let last: Value = server.get(PATH).authorization_bearer(&token).await.json();
    // ... but not the hand-set gains, which a body without them leaves stored.
    let mut expected = flat;
    expected["custom"] = json!(gains);
    assert_eq!(last, expected);

    // Sent along with a preset, they are stored in the same save.
    let mut with_custom = expected.clone();
    with_custom["custom"] = json!(vec![1.5; 10]);
    let answer: Value = server
        .put(PATH)
        .authorization_bearer(&token)
        .json(&with_custom)
        .await
        .json();
    assert_eq!(answer, with_custom);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn refuses_what_it_must_not_store(pool: PgPool) {
    let state = common::state(pool.clone());
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    let good = body(true, CUSTOM, 0.0, [0.0; 10]);
    let mut bad = Vec::new();
    for (key, value) in [
        ("preset", json!("metal")),
        ("preamp", json!(13.0)),
        ("enabled", json!("yes")),
    ] {
        let mut b = good.clone();
        b[key] = value;
        bad.push(b);
    }
    let mut b = good.clone();
    b["bands"][2]["gain"] = json!(12.5);
    bad.push(b);
    let mut b = good.clone();
    b["bands"][2]["frequency"] = json!(130);
    bad.push(b);
    let mut b = good.clone();
    b["bands"].as_array_mut().unwrap().pop();
    bad.push(b);
    let mut b = good.clone();
    b["preset"] = json!("flat");
    b["custom"] = json!([0.0, 1.0]);
    bad.push(b);
    let mut b = good.clone();
    b.as_object_mut().unwrap().remove("bands");
    bad.push(b);
    for b in bad {
        let res = server.put(PATH).authorization_bearer(&token).json(&b).await;
        assert!(
            res.status_code().is_client_error(),
            "{b}: {}",
            res.status_code()
        );
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_equalizer")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0, "a refused body stores nothing");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn each_profile_has_its_own(pool: PgPool) {
    let state = common::state(pool.clone());
    let accounts = seed_two_accounts(&pool, &state.cipher).await;
    let a = &accounts.a;
    let kids = common::session_token(&state, &a.user, a.kids.id).await;
    let main = common::session_token(&state, &a.user, a.main.id).await;
    let other = common::session_token(&state, &accounts.b.user, accounts.b.main.id).await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();

    let bass = body(
        true,
        "bass",
        -6.0,
        [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    );
    server
        .put(PATH)
        .authorization_bearer(&kids)
        .json(&bass)
        .await
        .assert_status_ok();
    let seen: Value = server.get(PATH).authorization_bearer(&kids).await.json();
    assert_eq!(seen, bass);
    for token in [&main, &other] {
        let seen: Value = server.get(PATH).authorization_bearer(token).await.json();
        assert_eq!(seen, body(false, "flat", 0.0, [0.0; 10]));
    }
}
