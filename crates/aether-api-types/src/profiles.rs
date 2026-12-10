//! Profiles of an account (M-PROF, D-240, D-242, D-243): the `profile` object that login,
//! register and `/auth/me` add to their answers, and the bodies of `/api/profiles*`.

use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

/// What a profile is. A kind this client does not know (a newer server) reads as `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileKind {
    Main,
    Kids,
    Standard,
    #[serde(other)]
    Unknown,
}

/// A profile as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: Uuid,
    pub name: String,
    pub kind: ProfileKind,
    /// A preset key; `null` = initial on a colour derived from the id.
    pub avatar: Option<String>,
    pub is_main: bool,
    /// RFC 3339 timestamp.
    pub created_at: String,
}

/// The avatar keys a profile may carry (owner answer Q1: presets, no upload). The client draws
/// each one as an icon on a colour derived from the profile id; `null` is the profile's initial
/// on that colour. Keys only ever get added, so a stored key stays valid.
pub const AVATAR_PRESETS: [&str; 12] = [
    "cat", "dog", "fox", "owl", "bear", "panda", "rabbit", "penguin", "robot", "rocket", "star",
    "music",
];

/// Whether `key` is one of [`AVATAR_PRESETS`].
pub fn is_avatar_preset(key: &str) -> bool {
    AVATAR_PRESETS.contains(&key)
}

/// One thing a parent approved for a kids profile (`GET /api/profiles/{id}/allowed`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KidsAllowed {
    /// `artist`, `album` or `playlist`.
    pub kind: String,
    pub id: Uuid,
    pub name: String,
    /// An album's artist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A kids profile's approvals; empty: the whole library except explicit music.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KidsAllowedResponse {
    pub items: Vec<KidsAllowed>,
}

/// `GET /api/profiles`: the account's profiles (main first, then by creation), the one the
/// session acts as, and how many the account may hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesResponse {
    pub profiles: Vec<Profile>,
    pub current: Uuid,
    pub max: u32,
    /// Whether the account has a profile PIN: a locked switch ([`switch_is_locked`]) then asks
    /// for it, else for the account password. Sent only when set, so the list keeps its shape.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_pin: bool,
}

/// Whether switching from a `from` profile to a `to` profile needs the PIN or the password
/// (audit A-1, owner decision 2026-12-04): into the main profile from any other, and out of a
/// Kids profile into anything but Kids. An unknown kind is locked both ways.
pub fn switch_is_locked(from: ProfileKind, to: ProfileKind) -> bool {
    use ProfileKind::*;
    match (from, to) {
        (Unknown, _) | (_, Unknown) => true,
        (Main, _) => false,
        (_, Main) => true,
        (Kids, Kids) => false,
        (Kids, _) => true,
        (Standard, _) => false,
    }
}

/// The profile PIN: 4 to 8 digits.
pub fn is_valid_pin(pin: &str) -> bool {
    (4..=8).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

/// `PUT /api/profiles/pin` (main profile only): sets the PIN, or clears it with `"pin": null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetProfilePin {
    pub password: String,
    pub pin: Option<String>,
}

/// `POST /api/profiles` (main profile only): a kids or standard profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateProfile {
    pub name: String,
    pub kind: ProfileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

/// `PUT /api/profiles/{id}` (main profile only). An absent field keeps the stored value;
/// `"avatar": null` clears the avatar. `"name": null` and `"kind": null` read as absent (keep
/// the stored value): a name or kind cannot be cleared, so `null` has nothing else to mean.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ProfileKind>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub avatar: Option<Option<String>>,
}

/// A field that is present, even as `null`, is `Some` (absent stays `None` by `default`).
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `POST /api/profiles/{id}/switch`. A locked switch ([`switch_is_locked`]) needs `pin` when the
/// account has one, else `password`; any other field is refused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwitchProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// The account password: unlocks a locked switch when the account has no PIN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

/// A token pair for the profile switched to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchResponse {
    pub token: String,
    /// Only from older servers, for a token without a sign-in session; this server moves the
    /// session instead and never sends it (kept so recorded answers still parse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    pub profile: Profile,
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use ProfileKind::*;

    #[test]
    fn main_and_leaving_kids_are_locked() {
        assert!(!switch_is_locked(Main, Kids));
        assert!(!switch_is_locked(Main, Standard));
        assert!(switch_is_locked(Kids, Main));
        assert!(switch_is_locked(Standard, Main));
        assert!(switch_is_locked(Kids, Standard));
        assert!(!switch_is_locked(Kids, Kids));
        assert!(!switch_is_locked(Standard, Kids));
        assert!(!switch_is_locked(Standard, Standard));
        assert!(switch_is_locked(Unknown, Kids));
    }

    #[test]
    fn pins_are_four_to_eight_digits() {
        assert!(is_valid_pin("1234"));
        assert!(is_valid_pin("12345678"));
        assert!(!is_valid_pin("123"));
        assert!(!is_valid_pin("123456789"));
        assert!(!is_valid_pin("12a4"));
        assert!(!is_valid_pin("١٢٣٤"));
    }
}
