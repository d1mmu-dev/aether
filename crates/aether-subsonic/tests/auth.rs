mod common;

use aether_db::PgPool;
use aether_db::users::{ROLE_ADMIN, ROLE_USER};
use axum_test::TestServer;
use common::{app_token, rest, server, ts_params, user};
use serde_json::{Value, json};

const HINT: &str = "Wrong username or password. Token authentication needs an app token from \
                    Settings > Native Apps; your account password cannot be used with it.";

async fn ping(server: &TestServer, params: &[(&str, &str)]) -> Value {
    rest(server, "ping", params).await
}

async fn ping_owned(server: &TestServer, params: &[(String, String)]) -> Value {
    let refs: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    ping(server, &refs).await
}

/// `u` plus the `t`/`s` pair for `secret`.
async fn ping_ts(server: &TestServer, u: &str, secret: &str) -> Value {
    let mut params = vec![("u".to_owned(), u.to_owned())];
    params.extend(ts_params(secret));
    ping_owned(server, &params).await
}

fn assert_ok(res: &Value) {
    assert_eq!(res["status"], "ok", "{res}");
}

fn assert_error(res: &Value, code: u16, message: &str) {
    assert_eq!(res["status"], "failed", "{res}");
    assert_eq!(res["error"]["code"], code, "{res}");
    assert_eq!(res["error"]["message"], message, "{res}");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_alone_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    assert_ok(&ping(&server, &[("apiKey", &token)]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_with_matching_u_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    assert_ok(&ping(&server, &[("apiKey", &token), ("u", "alice")]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_with_other_u_40(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    user(&state, "bob", "pw-bob", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    let res = ping(&server, &[("apiKey", &token), ("u", "bob")]).await;
    assert_error(&res, 40, "Wrong username or password");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_with_p_43(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    let res = ping(&server, &[("apiKey", &token), ("u", "alice"), ("p", "x")]).await;
    assert_error(
        &res,
        43,
        "Multiple conflicting authentication mechanisms provided",
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_with_t_43(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    let mut params = vec![
        ("apiKey".to_owned(), token.clone()),
        ("u".to_owned(), "alice".to_owned()),
    ];
    params.extend(ts_params(&token));
    let res = ping_owned(&server, &params).await;
    assert_eq!(res["error"]["code"], 43, "{res}");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_unknown_44(pool: PgPool) {
    let (server, _) = server(pool);
    let res = ping(&server, &[("apiKey", "nope")]).await;
    assert_error(&res, 44, "Invalid API key");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn missing_u_10(pool: PgPool) {
    let (server, _) = server(pool);
    let res = ping(&server, &[("p", "x")]).await;
    assert_error(&res, 10, "Required parameter is missing: u");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ts_with_app_token_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    app_token(&state, &alice, "other").await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    assert_ok(&ping_ts(&server, "alice", &token).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ts_wrong_40_with_hint_message(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    app_token(&state, &alice, "phone").await;
    assert_error(&ping_ts(&server, "alice", "not-a-token").await, 40, HINT);
    assert_error(&ping_ts(&server, "nobody", "not-a-token").await, 40, HINT);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ts_with_account_password_40(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    assert_error(&ping_ts(&server, "alice", "pw-alice").await, 40, HINT);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ts_missing_s_10(pool: PgPool) {
    let (server, _) = server(pool);
    let res = ping(
        &server,
        &[("u", "alice"), ("t", "26719a1196d2a940705a59634eb18eab")],
    )
    .await;
    assert_error(&res, 10, "Required parameter is missing: s");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn ts_bad_t_40(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    let res = ping(&server, &[("u", "alice"), ("t", "zz"), ("s", "abc")]).await;
    assert_eq!(res["error"]["code"], 40, "{res}");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn p_app_token_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &token)]).await);
    assert_eq!(state.password_permits_issued(), 0);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn p_enc_app_token_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    let enc = format!("enc:{}", hex::encode(&token));
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &enc)]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn p_other_users_token_40(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    let bob = user(&state, "bob", "pw-bob", ROLE_USER).await;
    let (_, token) = app_token(&state, &bob, "phone").await;
    let res = ping(&server, &[("u", "alice"), ("p", &token)]).await;
    assert_error(&res, 40, "Wrong username or password");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn p_password_ok(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    assert_ok(&ping(&server, &[("u", "alice"), ("p", "pw-alice")]).await);
    let enc = format!("enc:{}", hex::encode("pw-alice"));
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &enc)]).await);
}

/// D-391: Subsonic cannot ask for a second factor, so with 2FA on the password never signs in
/// here; an app token still does.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn two_factor_account_needs_an_app_token(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    sqlx::query("UPDATE users SET two_factor_secret = '\\x01' WHERE id = $1")
        .bind(alice.id)
        .execute(&state.pool)
        .await
        .unwrap();
    let res = ping(&server, &[("u", "alice"), ("p", "pw-alice")]).await;
    assert_eq!(res["error"]["code"], 40, "{res}");
    assert!(
        res["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("2FA is on")
    );
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &token)]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn p_neither_40(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    let wrong = "Wrong username or password";
    assert_error(
        &ping(&server, &[("u", "alice"), ("p", "x")]).await,
        40,
        wrong,
    );
    assert_error(
        &ping(&server, &[("u", "nobody"), ("p", "x")]).await,
        40,
        wrong,
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn nothing_usable_10(pool: PgPool) {
    let (server, _) = server(pool);
    let res = ping(&server, &[("u", "alice")]).await;
    assert_error(&res, 10, "Required parameter is missing: p, t or apiKey");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn password_cache_skips_argon2(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let params = [("u", "alice"), ("p", "pw-alice")];
    assert_ok(&ping(&server, &params).await);
    assert_eq!(state.password_permits_issued(), 1);
    assert_ok(&ping(&server, &params).await);
    assert_eq!(state.password_permits_issued(), 1, "cache hit adds none");
    aether_db::users::bump_token_version(&state.pool, alice.id)
        .await
        .unwrap();
    assert_ok(&ping(&server, &params).await);
    assert_eq!(state.password_permits_issued(), 2);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn limiter_blocks_sixth_p_with_41(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    for _ in 0..5 {
        let res = ping(&server, &[("u", "alice"), ("p", "wrong")]).await;
        assert_eq!(res["error"]["code"], 40, "{res}");
    }
    let permits = state.password_permits_issued();
    let res = ping(&server, &[("u", "alice"), ("p", "pw-alice")]).await;
    assert_eq!(res["error"]["code"], 41, "{res}");
    let message = res["error"]["message"].as_str().unwrap();
    let secs = message
        .strip_prefix("Too many failed sign-in attempts. Try again in ")
        .and_then(|rest| rest.strip_suffix(" seconds."))
        .and_then(|n| n.parse::<u32>().ok());
    assert!(secs.is_some_and(|n| n > 0), "{message}");
    assert_eq!(state.password_permits_issued(), permits, "no argon2 ran");
    // App tokens are never blocked.
    assert_ok(&ping(&server, &[("apiKey", &token)]).await);
    assert_ok(&ping_ts(&server, "alice", &token).await);
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &token)]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn username_case_insensitive(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    assert_ok(&ping_ts(&server, "Alice", &token).await);
    assert_ok(&ping(&server, &[("u", "Alice"), ("p", "pw-alice")]).await);
    assert_ok(&ping(&server, &[("apiKey", &token), ("u", "ALICE")]).await);

    for name in ["Alice", "Alice", "Alice", "alice", "alice"] {
        let res = ping(&server, &[("u", name), ("p", "wrong")]).await;
        assert_eq!(res["error"]["code"], 40, "{res}");
    }
    for name in ["Alice", "alice", "ALICE"] {
        let res = ping(&server, &[("u", name), ("p", "pw-alice")]).await;
        assert_eq!(res["error"]["code"], 41, "{name}: {res}");
    }
}

/// Five failures as `noisy`, then one ping with a **wrong** password as the username key
/// (D-390) of `noisy`, against a fresh limiter. The whole `subsonic-response` is what a client sees.
async fn fold_probe(pool: &PgPool, noisy: &str) -> Value {
    let (server, _state) = server(pool.clone());
    for _ in 0..5 {
        let res = ping(&server, &[("u", noisy), ("p", "wrong")]).await;
        assert_eq!(res["error"]["code"], 40, "{res}");
    }
    let fold = aether_db::users::username_key(noisy);
    ping(&server, &[("u", &fold), ("p", "wrong")]).await
}

/// Spec §5.7: the limiter reveals nothing about whether an account exists. `İvy` has the
/// username key `ivy` (D-390); failures as `İvy` must answer that key the same way whether or not
/// `ivy` exists (M2 final review I2).
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn fold_variant_failures_answer_the_same_for_known_and_unknown_names(pool: PgPool) {
    let unknown = fold_probe(&pool, "\u{130}vy").await;
    let (_, state) = server(pool.clone());
    user(&state, "ivy", "pw-ivy", ROLE_USER).await;
    let known = fold_probe(&pool, "\u{130}vy").await;
    assert_eq!(known, unknown, "the answer must not depend on existence");
    assert_eq!(known["error"]["code"], 41, "{known}");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn undecryptable_secret_fails_ts_only(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (id, token) = app_token(&state, &alice, "phone").await;
    let foreign = aether_core::app_token::seal(&aether_core::cipher::Cipher::random(), id, &token);
    sqlx::query("UPDATE api_keys SET secret_enc = $1 WHERE id = $2")
        .bind(foreign)
        .bind(id)
        .execute(&state.pool)
        .await
        .unwrap();
    assert_error(&ping_ts(&server, "alice", &token).await, 40, HINT);
    assert_ok(&ping(&server, &[("apiKey", &token)]).await);
    assert_ok(&ping(&server, &[("u", "alice"), ("p", &token)]).await);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn last_used_set_on_use(pool: PgPool) {
    let (server, state) = server(pool);
    let alice = user(&state, "alice", "pw-alice", ROLE_USER).await;
    let (_, token) = app_token(&state, &alice, "phone").await;
    let keys = aether_db::api_keys::list_for_profile(
        &state.pool,
        aether_core::profile::ProfileId::new(alice.id),
    )
    .await
    .unwrap();
    assert!(keys[0].last_used_at.is_none());
    assert_ok(&ping_ts(&server, "alice", &token).await);
    for _ in 0..50 {
        let keys = aether_db::api_keys::list_for_profile(
            &state.pool,
            aether_core::profile::ProfileId::new(alice.id),
        )
        .await
        .unwrap();
        if keys[0].last_used_at.is_some() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("last_used_at was never set");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn unknown_endpoint_after_auth(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    let res = rest(&server, "fooBar", &[("u", "alice"), ("p", "pw-alice")]).await;
    assert_error(&res, 0, "Not implemented: /fooBar.view");
    let res = rest(&server, "fooBar", &[]).await;
    assert_eq!(res["error"]["code"], 10, "{res}");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn get_license_and_music_folders(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_ADMIN).await;
    let auth = [("u", "alice"), ("p", "pw-alice")];
    let res = rest(&server, "getLicense", &auth).await;
    assert_eq!(
        res["license"],
        json!({"valid": true, "email": "aether@aether", "licenseExpires": "2099-12-31T23:59:59"})
    );
    let res = rest(&server, "getMusicFolders", &auth).await;
    assert_eq!(
        res["musicFolders"],
        json!({"musicFolder": [{"id": 1, "name": "Music"}]})
    );
    assert_eq!(rest(&server, "getLicense", &[]).await["error"]["code"], 10);
}

/// Audit quality A-6: a token signs in under the same folded name a password does.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_key_with_the_folded_username_ok(pool: PgPool) {
    let (server, state) = server(pool);
    let ivy = user(&state, "İvy", "pw-ivy", ROLE_USER).await;
    let (_, token) = app_token(&state, &ivy, "phone").await;
    assert_ok(&ping(&server, &[("apiKey", &token), ("u", "ivy")]).await);
    assert_ok(&ping(&server, &[("u", "ivy"), ("p", &token)]).await);
}

/// Audit quality A-5: a full argon2 queue asks the client to retry instead of failing as an
/// internal error.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_full_password_queue_asks_to_retry(pool: PgPool) {
    let (server, state) = server(pool);
    user(&state, "alice", "pw-alice", ROLE_USER).await;
    let mut held = Vec::new();
    while let Ok(permit) = state.password_work.clone().try_acquire_owned() {
        held.push(permit);
    }
    let mut waiting = Vec::new();
    for _ in 0..aether_api::state::MAX_PASSWORD_WAITING {
        let state = state.clone();
        waiting.push(tokio::spawn(async move {
            state.password_permit().await.map(drop)
        }));
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let res = ping(&server, &[("u", "alice"), ("p", "pw-alice")]).await;
    assert_error(&res, 0, "Too many sign-in attempts at once, try again");
    drop(held);
    for w in waiting {
        w.await.unwrap().unwrap();
    }
}
