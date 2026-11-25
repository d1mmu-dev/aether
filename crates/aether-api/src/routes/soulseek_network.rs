//! M7 (D-306): the Soulseek network state of the configured slskd instance and the explicit
//! connect/disconnect commands. Admin only (role admin on the main profile): the instance and
//! its network session are server-wide.
//!
//! - `GET /soulseek/network` reads one stored snapshot (switch, origin, key, generation) and asks
//!   that origin, with that key only, for its state. The answer is sanitized: a state, the
//!   logged-in account name, watchdog flags and a fixed problem code; never the address, key or
//!   slskd text. `searchReady` is true only while slskd is both connected and logged in.
//! - `POST /soulseek/network/{connect,disconnect}` with `{"generation": n}`: the generation the
//!   page last read. A different stored generation (the address or key changed since) is a 409
//!   and nothing is sent; otherwise exactly one request goes to the snapshot's origin with the
//!   snapshot's own key. A lost answer is reported as an unknown outcome and never repeated.
//!
//! Nothing here connects on its own: saving settings or reading the status never sends a
//! command. The Soulseek account (username/password) lives in the slskd instance's own
//! configuration; slskd 0.26.2 offers no API-key route to set it, so none is sent or read here.

use aether_db::settings_kv::{self, SlskdConnection};
use aether_net::slskd::network::{Command, CommandOutcome, NetworkState, StatusRead};
use aether_net::slskd::{SlskdApiKey, SlskdUrl};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/soulseek/network", get(status))
        .route("/soulseek/network/connect", post(connect))
        .route("/soulseek/network/disconnect", post(disconnect))
}

/// The usable origin and key of a snapshot: `None` while switched off or without an address.
fn target(live: &SlskdConnection) -> Option<(SlskdUrl, Option<SlskdApiKey>)> {
    let url = live
        .url
        .as_deref()
        .filter(|_| live.enabled)
        .and_then(|u| SlskdUrl::parse(u).ok())?;
    // The stored key belongs to the stored origin (D-291): it is only ever sent there.
    let key = live.api_key.as_deref().and_then(SlskdApiKey::new);
    Some((url, key))
}

fn state_name(state: NetworkState) -> &'static str {
    match state {
        NetworkState::Disconnected => "disconnected",
        NetworkState::Connecting => "connecting",
        NetworkState::Connected => "connected",
        NetworkState::LoggingIn => "loggingIn",
        NetworkState::LoggedIn => "loggedIn",
        NetworkState::Disconnecting => "disconnecting",
    }
}

async fn status(State(state): State<AppState>, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let live = settings_kv::slskd_connection(&state.pool, &state.cipher).await?;
    let mut body = json!({
        "configured": false,
        "generation": live.generation,
        "reachable": false,
        "problem": null,
        "state": null,
        "username": null,
        "retrying": false,
        "attempting": false,
        "pendingReconnect": false,
        "searchReady": false,
    });
    let Some((url, key)) = target(&live) else {
        return Ok(Json(body));
    };
    body["configured"] = json!(true);
    let problem = match state.net.slskd_network_status(&url, key.as_ref()).await {
        StatusRead::Status(s) => {
            body["reachable"] = json!(true);
            body["state"] = json!(state_name(s.state));
            body["username"] = json!(s.username);
            body["retrying"] = json!(s.retrying);
            body["attempting"] = json!(s.attempting);
            body["pendingReconnect"] = json!(s.pending_reconnect);
            body["searchReady"] = json!(s.state == NetworkState::LoggedIn);
            return Ok(Json(body));
        }
        StatusRead::Rejected => "keyRejected",
        StatusRead::NoAnswer => "noAnswer",
        StatusRead::Unexpected => "unexpected",
        StatusRead::Refused | StatusRead::Disabled => "outboundOff",
    };
    body["problem"] = json!(problem);
    Ok(Json(body))
}

fn refusal(status: StatusCode, code: &str, error: &str) -> Response {
    (status, Json(json!({ "error": error, "code": code }))).into_response()
}

async fn run(state: AppState, body: &[u8], command: Command) -> Result<Response, ApiError> {
    // An object with an integer `generation` only (no array form, no string or null).
    let wanted = serde_json::from_slice::<Value>(body)
        .ok()
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|o| o.get("generation"))
        .and_then(Value::as_i64)
        .ok_or_else(|| ApiError::BadRequest("generation is required".into()))?;
    // One snapshot: the origin, its key and the generation they belong to, under the slskd
    // settings lock held until the command is answered (D-307): no settings save or managed
    // account save runs meanwhile.
    let mut tx = state.pool.begin().await?;
    settings_kv::lock_slskd(&mut tx).await?;
    let live = settings_kv::slskd_connection_on(&mut tx, &state.cipher).await?;
    let Some((url, key)) = target(&live) else {
        return Ok(refusal(
            StatusCode::CONFLICT,
            "notConfigured",
            "slskd is not turned on with an address",
        ));
    };
    if live.generation != wanted {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({
                "error": "The slskd settings changed; read the status again",
                "code": "staleSettings",
                "generation": live.generation,
            })),
        )
            .into_response());
    }
    if command == Command::Connect
        && let Err(response) = super::soulseek_account::require_account_for_connect(&state, &live)
    {
        return Ok(response.response());
    }
    let outcome = state.net.slskd_command(&url, key.as_ref(), command).await;
    // Nothing changed in the database; this only releases the lock.
    let _ = tx.commit().await;
    tracing::info!(?command, ?outcome, "slskd network command");
    Ok(match outcome {
        CommandOutcome::Accepted => Json(json!({ "result": "accepted" })).into_response(),
        CommandOutcome::Restarted => Json(json!({ "result": "restarted" })).into_response(),
        CommandOutcome::Forbidden => refusal(
            StatusCode::BAD_GATEWAY,
            "adminKeyRequired",
            "slskd refused: its API key needs the administrator role",
        ),
        CommandOutcome::Rejected => refusal(
            StatusCode::BAD_GATEWAY,
            "keyRejected",
            "slskd rejected the API key",
        ),
        CommandOutcome::Unexpected => refusal(
            StatusCode::BAD_GATEWAY,
            "unexpected",
            "slskd answered unexpectedly",
        ),
        CommandOutcome::Unknown => refusal(
            StatusCode::GATEWAY_TIMEOUT,
            "unknownOutcome",
            "slskd did not answer; the command may or may not have been applied",
        ),
        CommandOutcome::Refused | CommandOutcome::Disabled => refusal(
            StatusCode::CONFLICT,
            "outboundOff",
            "Outbound connections are turned off",
        ),
    })
}

async fn connect(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    run(state, &body, Command::Connect).await
}

async fn disconnect(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    run(state, &body, Command::Disconnect).await
}
