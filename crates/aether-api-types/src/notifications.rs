//! `/api/notifications` (M8, D-393).

use serde::{Deserialize, Serialize};

/// One alert of the tray (`GET /api/notifications`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: uuid::Uuid,
    /// `download_complete`, `download_failed`, `error`, `system`, ...
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
    pub read: bool,
    #[serde(default)]
    pub group_key: Option<String>,
    /// RFC 3339, UTC.
    pub created_at: String,
}

/// `GET /api/notifications/unread-count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCount {
    pub count: i64,
}
