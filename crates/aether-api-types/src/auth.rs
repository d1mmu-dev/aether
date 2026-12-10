//! `/api/auth/*` request and response shapes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::profiles::Profile;

/// A new password's length in characters (Unicode scalar values). Every place that sets a
/// password checks it (web forms, `/api`, Subsonic); existing passwords keep working.
pub const PASSWORD_CHARS: std::ops::RangeInclusive<usize> = 8..=256;

/// Whether `password` may be set as a new password.
pub fn password_length_ok(password: &str) -> bool {
    PASSWORD_CHARS.contains(&password.chars().count())
}

/// Body of `POST /auth/login` and `POST /onboarding/register`. Absent fields read as empty
/// strings; the server rejects those itself with its own message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// Sign-in only: the second-factor code (an authenticator code or a recovery code) for an
    /// account with 2FA on (D-391).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// The `user` object inside login and register responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSummary {
    pub id: Uuid,
    pub username: String,
    pub role: String,
    pub onboarding_complete: bool,
}

/// `POST /auth/login`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub token: String,
    pub refresh_token: String,
    pub user: UserSummary,
    /// The profile the tokens act as: the account's main profile (aether-only, D-242).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
}

/// `POST /auth/login` for an account with 2FA on, sent without a code: ask for one (D-391).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoFactorRequired {
    #[serde(rename = "requires2FA")]
    pub requires_2fa: bool,
}

/// Either answer of `POST /auth/login`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LoginReply {
    SignedIn(Box<LoginResponse>),
    CodeNeeded(TwoFactorRequired),
}

/// `GET /auth/2fa/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoFactorStatus {
    pub enabled: bool,
}

/// `POST /auth/2fa/setup`: the new secret as text and as a QR code (an SVG data URL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoFactorSetup {
    pub secret: String,
    pub qr_code: String,
}

/// Body of `POST /auth/2fa/enable` (`token` only), `/disable` and `/recovery-codes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoFactorProof {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub token: String,
}

/// `POST /auth/2fa/enable` and `/recovery-codes`: the codes, shown once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCodes {
    pub recovery_codes: Vec<String>,
    /// After turning 2FA on: this sign-in's new access token (every other sign-in has ended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// `POST /onboarding/register` (no refresh token is issued).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterResponse {
    pub token: String,
    pub user: UserSummary,
    /// The new account's main profile (aether-only, D-242).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
}

/// `GET /auth/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    pub id: Uuid,
    pub username: String,
    pub role: String,
    pub onboarding_complete: bool,
    /// RFC 3339 timestamp.
    pub created_at: String,
    /// The profile the session acts as (aether-only, D-242). `id`/`username` stay the account's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
}

/// Body of `POST /auth/change-password`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePassword {
    #[serde(default)]
    pub current_password: String,
    #[serde(default)]
    pub new_password: String,
}

/// Answer of `POST /auth/change-password`: the old tokens are revoked, these replace them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordResponse {
    pub message: String,
    /// The access token of the new password's version for this sign-in (its refresh token,
    /// in the cookie, stays valid; every other sign-in has ended).
    pub token: String,
}
