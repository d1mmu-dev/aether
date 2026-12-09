//! Notifications (M8, D-393; upstream `routes/notifications.ts`): a profile's tray. Every change
//! is announced on the profile's event streams (`notification`, `notification:read`,
//! `notification:cleared`), so open devices refetch.

use aether_core::events::Event;
use aether_core::profile::ProfileId;
use aether_db::notifications::{self, New, Notification};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(list).post(record))
        .route("/notifications/unread-count", get(unread_count))
        .route("/notifications/read-all", post(read_all))
        .route("/notifications/clear-all", post(clear_all))
        .route("/notifications/{id}/read", post(read_one))
        .route("/notifications/{id}/clear", post(clear_one))
}

fn announce(state: &AppState, profile: ProfileId, data: Value) {
    state.events.publish(Event::for_profile(profile, data));
}

/// Stores an alert for one profile and tells its open devices. A failure is logged, never
/// passed on: an alert must not fail the work it reports.
pub async fn notify(state: &AppState, profile: ProfileId, alert: &New) -> Option<Notification> {
    match notifications::create(&state.pool, profile.into_uuid(), alert).await {
        Ok(Some(row)) => {
            announce(
                state,
                profile,
                json!({
                    "type": "notification",
                    "id": row.id,
                    "notificationType": row.kind,
                    "title": row.title,
                    "message": row.message,
                }),
            );
            Some(row)
        }
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(error = %e, title = %alert.title, "could not store a notification");
            None
        }
    }
}

/// The same alert for the main profile of every admin account.
pub async fn notify_admins(state: &AppState, alert: &New) {
    match notifications::admin_profiles(&state.pool).await {
        Ok(admins) => {
            for profile in admins {
                notify(state, profile, alert).await;
            }
        }
        Err(e) => tracing::warn!(error = %e, "could not find the admins to notify"),
    }
}

/// Deletes every profile's alert under `key`: its cause is gone.
pub async fn resolve(state: &AppState, key: &str) {
    match notifications::resolve(&state.pool, key).await {
        Ok(rows) => {
            for (profile, id) in rows {
                announce(
                    state,
                    profile,
                    json!({ "type": "notification:cleared", "id": id }),
                );
            }
        }
        Err(e) => tracing::warn!(error = %e, key, "could not resolve a notification"),
    }
}

async fn list(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Vec<Notification>>, ApiError> {
    Ok(Json(
        notifications::list(&state.pool, user.profile.into_uuid()).await?,
    ))
}

async fn unread_count(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let count = notifications::unread_count(&state.pool, user.profile.into_uuid()).await?;
    Ok(Json(json!({ "count": count })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientAlert {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    title: String,
    message: Option<String>,
    href: Option<String>,
    group_key: Option<String>,
}

/// Rows a browser may keep per profile (upstream `CLIENT_ROWS_PER_USER`).
const CLIENT_ROWS: i64 = 50;

/// An in-app path: `/` then not `/` or `\`, so never another site. Browsers drop tabs and
/// newlines from URLs (`/\t/host` becomes `//host`), so no control character is allowed (F-6).
fn in_app(href: &str) -> bool {
    let mut chars = href.chars();
    chars.next() == Some('/')
        && chars.next().is_some_and(|c| c != '/' && c != '\\')
        && !href.chars().any(char::is_control)
}

/// `POST /notifications`: an outcome the browser saw. Checked as upstream's schema: type
/// `error` or `system`, title 1–120 characters, message up to 500, an in-app `href` up to 200,
/// group key 1–120 (the title when none). Stored under `client:` so it never reaches a
/// server alert's row; the newest 50 keys are kept.
async fn record(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(body): ApiJson<ClientAlert>,
) -> Result<Response, ApiError> {
    let title = body.title.trim().to_owned();
    let message = body.message.map(|m| m.trim().to_owned());
    let group_key = body.group_key.map(|g| g.trim().to_owned());
    let chars = |s: &str| s.chars().count();
    let valid = matches!(body.kind.as_str(), "error" | "system")
        && (1..=120).contains(&chars(&title))
        && message.as_deref().is_none_or(|m| chars(m) <= 500)
        && body
            .href
            .as_deref()
            .is_none_or(|h| chars(h) <= 200 && in_app(h))
        && group_key
            .as_deref()
            .is_none_or(|g| (1..=120).contains(&chars(g)));
    if !valid {
        return Err(ApiError::BadRequest("Invalid request".into()));
    }
    let profile = user.profile;
    let alert = New {
        kind: body.kind,
        group_key: Some(format!("client:{}", group_key.as_deref().unwrap_or(&title))),
        title,
        message,
        metadata: body.href.map(|href| json!({ "href": href })),
        renotify: true,
    };
    let row = notify(&state, profile, &alert)
        .await
        .ok_or_else(|| anyhow::anyhow!("the notification was not stored"))?;
    for id in
        notifications::trim_group(&state.pool, profile.into_uuid(), "client:", CLIENT_ROWS).await?
    {
        announce(
            &state,
            profile,
            json!({ "type": "notification:cleared", "id": id }),
        );
    }
    Ok((StatusCode::CREATED, Json(row)).into_response())
}

fn parse(id: &str) -> Option<Uuid> {
    Uuid::parse_str(id).ok()
}

async fn read_one(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let profile = user.profile;
    // An unknown or someone else's id changes nothing, as upstream (`updateMany`).
    if let Some(id) = parse(&id) {
        notifications::mark_read(&state.pool, profile.into_uuid(), Some(id)).await?;
        announce(
            &state,
            profile,
            json!({ "type": "notification:read", "id": id }),
        );
    }
    Ok(Json(json!({ "success": true })))
}

async fn read_all(State(state): State<AppState>, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let profile = user.profile;
    notifications::mark_read(&state.pool, profile.into_uuid(), None).await?;
    announce(&state, profile, json!({ "type": "notification:read" }));
    Ok(Json(json!({ "success": true })))
}

async fn clear_one(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let profile = user.profile;
    if let Some(id) = parse(&id) {
        notifications::clear(&state.pool, profile.into_uuid(), Some(id)).await?;
        announce(
            &state,
            profile,
            json!({ "type": "notification:cleared", "id": id }),
        );
    }
    Ok(Json(json!({ "success": true })))
}

async fn clear_all(State(state): State<AppState>, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let profile = user.profile;
    notifications::clear(&state.pool, profile.into_uuid(), None).await?;
    announce(&state, profile, json!({ "type": "notification:cleared" }));
    Ok(Json(json!({ "success": true })))
}

#[cfg(test)]
mod href_tests {
    #[test]
    fn in_app_paths_only() {
        for ok in ["/settings#library", "/a/b?c=d"] {
            assert!(super::in_app(ok), "{ok}");
        }
        for bad in [
            "//evil.example",
            "/\\evil.example",
            "/\t/evil.example",
            "/\n/x",
            "https://x",
            "",
            "/",
        ] {
            assert!(!super::in_app(bad), "{bad:?}");
        }
    }
}
