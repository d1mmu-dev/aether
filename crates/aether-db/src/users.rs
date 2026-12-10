use aether_core::profile::{AccountId, ProfileId, ProfileKind};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::api_keys;

pub const ROLE_ADMIN: &str = "admin";
pub const ROLE_USER: &str = "user";

/// The longest username, in characters (Unicode scalar values) after trimming. Registration,
/// both admin create paths and both sign-in paths use it, so no account can hold a name that
/// cannot sign in.
pub const MAX_USERNAME_CHARS: usize = 50;

/// A username's fold key (D-390): lower case (Unicode, not the database's locale), then
/// compatibility decomposition with every combining mark dropped, then NFC. Every spelling that
/// reads as the same name (`Ivy`, `ＩＶＹ`, `i̇vy`) gets one key, and the key alone decides
/// whether a name is taken and which account a sign-in names.
pub fn username_key(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    name.trim()
        .to_lowercase()
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .nfc()
        .collect()
}

/// Whether `name` (trimmed) may be given to a new account (D-390): 1 to
/// [`MAX_USERNAME_CHARS`] characters, each a digit, `.`, `_`, `-` or a Latin letter (A–Z and
/// the accented Latin letters U+00C0–U+024F, so `Michał` or `Zoë` work), written in NFC.
/// Other scripts are refused so a name cannot be spelled to look like another; existing names
/// keep working.
pub fn check_new_username(name: &str) -> Result<(), &'static str> {
    use unicode_normalization::UnicodeNormalization;
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 || count > MAX_USERNAME_CHARS {
        return Err("Username must be 1 to 50 characters");
    }
    let latin = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, '.' | '_' | '-')
            || (('\u{00C0}'..='\u{024F}').contains(&c) && c.is_alphabetic())
    };
    if !name.chars().all(latin) || name.nfc().ne(name.chars()) {
        return Err("Username may only use letters, digits, '.', '_' and '-'");
    }
    Ok(())
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn look_alike_spellings_share_one_key() {
        assert_eq!(username_key("Ivy"), "ivy");
        assert_eq!(username_key(" ＩＶＹ "), "ivy");
        assert_eq!(username_key("i\u{307}vy"), "ivy");
        assert_eq!(username_key("\u{130}vy"), "ivy");
        assert_eq!(username_key("Zoë"), username_key("zoe\u{308}"));
        assert_eq!(username_key("Michał"), "michał");
        assert_ne!(username_key("anna"), username_key("ana"));
    }

    #[test]
    fn new_names_are_latin_letters_digits_and_three_marks() {
        for ok in ["ana", "Michał", "Zoë", "dj.k-9_x", "A"] {
            assert_eq!(check_new_username(ok), Ok(()), "{ok}");
        }
        for bad in [
            "",
            "a b",
            "аna",
            "ivy\u{307}",
            "zoe\u{308}",
            "x@y",
            "名前",
            &"a".repeat(51),
        ] {
            assert!(check_new_username(bad).is_err(), "{bad:?}");
        }
    }
}

/// Fills [`username_key`] for accounts made before it existed. A key another account already
/// holds is left empty and logged: that account is still found by its exact name.
pub async fn backfill_username_keys(pool: &PgPool) -> sqlx::Result<u64> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, username FROM users WHERE username_key IS NULL ORDER BY created_at, id",
    )
    .fetch_all(pool)
    .await?;
    let mut filled = 0;
    for (id, name) in rows {
        let done = sqlx::query(
            "UPDATE users SET username_key = $2
             WHERE id = $1 AND username_key IS NULL
               AND NOT EXISTS (SELECT 1 FROM users WHERE username_key = $2)",
        )
        .bind(id)
        .bind(username_key(&name))
        .execute(pool)
        .await;
        match done {
            Ok(d) if d.rows_affected() == 1 => filled += 1,
            Ok(_) => tracing::warn!(user = %id, "another account already has this username's key"),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                tracing::warn!(user = %id, "another account already has this username's key")
            }
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Advisory lock key that serialises registrations ("kima" in ASCII, then 1).
const REGISTRATION_LOCK: i64 = 0x6b69_6d61_0000_0001;

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub password_hash: String,
    pub role: String,
    pub onboarding_complete: bool,
    pub token_version: i32,
    pub created_at: OffsetDateTime,
}

impl User {
    pub fn account(&self) -> AccountId {
        AccountId::new(self.id)
    }

    /// The account's main profile (its id is the account's).
    pub fn main_profile(&self) -> ProfileId {
        ProfileId::main_of(self.account())
    }
}

#[derive(Debug)]
pub enum Registration {
    Created(User),
    Closed,
    UsernameTaken,
}

/// Creates a user. The first user becomes admin; later ones need registration to be open.
pub async fn register(
    pool: &PgPool,
    id: Uuid,
    username: &str,
    password_hash: &str,
) -> sqlx::Result<Registration> {
    let mut tx = pool.begin().await?;
    // Two simultaneous first sign-ups would otherwise both see zero users and both become admin.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(REGISTRATION_LOCK)
        .execute(&mut *tx)
        .await?;

    let existing = sqlx::query_scalar!(r#"SELECT count(*) AS "count!" FROM users"#)
        .fetch_one(&mut *tx)
        .await?;
    if existing > 0 {
        let open = sqlx::query_scalar!("SELECT registration_open FROM system_settings")
            .fetch_one(&mut *tx)
            .await?;
        if !open {
            return Ok(Registration::Closed);
        }
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM users
                 WHERE username_key = $2 OR lower(username) = lower($1)) AS "taken!""#,
            username,
            username_key(username)
        )
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Ok(Registration::UsernameTaken);
        }
    }

    let role = if existing == 0 { ROLE_ADMIN } else { ROLE_USER };
    let user = sqlx::query_as!(
        User,
        r#"INSERT INTO users (id, username, password_hash, role, username_key)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, username, password_hash, role, onboarding_complete, token_version, created_at"#,
        id,
        username,
        password_hash,
        role,
        username_key(username)
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Registration::Created(user))
}

pub async fn find_by_username(pool: &PgPool, username: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as!(
        User,
        r#"SELECT id, username, password_hash, role, onboarding_complete, token_version, created_at
           FROM users WHERE id = user_named($1, $2)"#,
        username,
        username_key(username)
    )
    .fetch_optional(pool)
    .await
}

/// What a password sign-in looks up: the database's own case fold of the typed name (always
/// present) and the account it resolves to, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct SignInLookup {
    /// [`username_key`] of the typed name: the key every lookup matches on.
    pub fold: String,
    pub user: Option<User>,
}

/// [`find_by_username`] plus the database's fold of `username`, in one query whose work does
/// not depend on whether the account exists. The sign-in limiter keys on the fold, so every
/// spelling that reaches the same account shares one budget, and an unknown name is charged
/// exactly like a known one.
pub async fn sign_in_lookup(pool: &PgPool, username: &str) -> sqlx::Result<SignInLookup> {
    let fold = username_key(username);
    let row = sqlx::query!(
        r#"SELECT u.id AS "id?", u.username AS "username?",
                  u.password_hash AS "password_hash?", u.role AS "role?",
                  u.onboarding_complete AS "onboarding_complete?",
                  u.token_version AS "token_version?", u.created_at AS "created_at?"
           FROM (SELECT 1) AS one
           LEFT JOIN users u ON u.id = user_named($1::text, $2)"#,
        username,
        fold
    )
    .fetch_one(pool)
    .await?;
    let user = match (
        row.id,
        row.username,
        row.password_hash,
        row.role,
        row.onboarding_complete,
        row.token_version,
        row.created_at,
    ) {
        (
            Some(id),
            Some(username),
            Some(password_hash),
            Some(role),
            Some(onboarding_complete),
            Some(token_version),
            Some(created_at),
        ) => Some(User {
            id,
            username,
            password_hash,
            role,
            onboarding_complete,
            token_version,
            created_at,
        }),
        _ => None,
    };
    Ok(SignInLookup { fold, user })
}

pub async fn find_by_id(pool: &PgPool, id: Uuid) -> sqlx::Result<Option<User>> {
    sqlx::query_as!(
        User,
        r#"SELECT id, username, password_hash, role, onboarding_complete, token_version, created_at
           FROM users WHERE id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await
}

/// What a request's token resolves to: the account it names and one of that account's
/// profiles.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub account: AccountId,
    pub profile: ProfileId,
    pub profile_kind: ProfileKind,
    pub username: String,
    pub role: String,
    pub token_version: i32,
}

/// The session for `profile` of `account`, in one query that binds the two: a profile of
/// another account (a forged or stale `profileId`) or a deleted one is `None`, never "that
/// other profile".
pub async fn find_session(
    pool: &PgPool,
    account: AccountId,
    profile: ProfileId,
) -> sqlx::Result<Option<Session>> {
    let Some(row) = sqlx::query!(
        r#"SELECT u.id AS "account: AccountId", p.id AS "profile: ProfileId", p.kind,
                  u.username, u.role, u.token_version
           FROM profiles p JOIN users u ON u.id = p.user_id
           WHERE p.id = $1 AND u.id = $2"#,
        profile.into_uuid(),
        account.into_uuid()
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(Session {
        account: row.account,
        profile: row.profile,
        profile_kind: row
            .kind
            .parse()
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
        username: row.username,
        role: row.role,
        token_version: row.token_version,
    }))
}

pub async fn count(pool: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar!(r#"SELECT count(*) AS "count!" FROM users"#)
        .fetch_one(pool)
        .await
}

pub async fn registration_open(pool: &PgPool) -> sqlx::Result<bool> {
    sqlx::query_scalar!("SELECT registration_open FROM system_settings")
        .fetch_one(pool)
        .await
}

pub async fn set_onboarding_complete(pool: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE users SET onboarding_complete = true WHERE id = $1",
        id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The username is already in use (compared ignoring case).
#[derive(Debug, PartialEq, Eq)]
pub struct Taken;

#[derive(Debug, PartialEq, Eq)]
pub enum Deletion {
    Deleted,
    NotFound,
    LastAdmin,
}

/// All users, oldest first.
pub async fn list(pool: &PgPool) -> sqlx::Result<Vec<User>> {
    sqlx::query_as!(
        User,
        r#"SELECT id, username, password_hash, role, onboarding_complete, token_version, created_at
           FROM users ORDER BY created_at ASC, id ASC"#
    )
    .fetch_all(pool)
    .await
}

/// Creates a user on an admin's behalf. Onboarding is skipped for them, as upstream does.
pub async fn create_by_admin(
    pool: &PgPool,
    id: Uuid,
    username: &str,
    password_hash: &str,
    role: &str,
) -> sqlx::Result<Result<User, Taken>> {
    // The unique indexes on lower(username) and username_key arbitrate races; no conflict
    // target means any counts.
    let user = sqlx::query_as!(
        User,
        r#"INSERT INTO users (id, username, password_hash, role, onboarding_complete, username_key)
           VALUES ($1, $2, $3, $4, true, $5)
           ON CONFLICT DO NOTHING
           RETURNING id, username, password_hash, role, onboarding_complete, token_version, created_at"#,
        id,
        username,
        password_hash,
        role,
        username_key(username)
    )
    .fetch_optional(pool)
    .await?;
    Ok(user.ok_or(Taken))
}

/// Deletes a user unconditionally. Returns whether a row existed.
pub async fn delete(pool: &PgPool, id: Uuid) -> sqlx::Result<bool> {
    let done = sqlx::query!("DELETE FROM users WHERE id = $1", id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Deletes a user unless they are the last admin. Serialised with registrations and other
/// deletions, so two admins deleting each other cannot leave the server without one.
pub async fn delete_unless_last_admin(pool: &PgPool, id: Uuid) -> sqlx::Result<Deletion> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(REGISTRATION_LOCK)
        .execute(&mut *tx)
        .await?;
    let Some(role) = sqlx::query_scalar!("SELECT role FROM users WHERE id = $1", id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(Deletion::NotFound);
    };
    if role == ROLE_ADMIN {
        let admins = sqlx::query_scalar!(
            r#"SELECT count(*) AS "count!" FROM users WHERE role = $1"#,
            ROLE_ADMIN
        )
        .fetch_one(&mut *tx)
        .await?;
        if admins <= 1 {
            return Ok(Deletion::LastAdmin);
        }
    }
    sqlx::query!("DELETE FROM users WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Deletion::Deleted)
}

#[derive(Debug, PartialEq, Eq)]
pub enum RoleChange {
    Changed,
    NotFound,
    LastAdmin,
}

/// Sets a user's role unless that would demote the last admin. Serialised with registrations and
/// deletions under the same lock, so two admins demoting each other cannot both succeed.
pub async fn set_role_unless_last_admin(
    pool: &PgPool,
    id: Uuid,
    role: &str,
) -> sqlx::Result<RoleChange> {
    let mut tx = pool.begin().await?;
    let change = set_role_unless_last_admin_in(&mut tx, id, role).await?;
    if change == RoleChange::Changed {
        tx.commit().await?;
    }
    Ok(change)
}

/// `set_role_unless_last_admin` on the caller's transaction, which must be open: the advisory
/// lock is held until the caller commits or rolls back, so the caller can fold further changes
/// into the same transaction. Nothing is committed here.
pub async fn set_role_unless_last_admin_in(
    conn: &mut PgConnection,
    id: Uuid,
    role: &str,
) -> sqlx::Result<RoleChange> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(REGISTRATION_LOCK)
        .execute(&mut *conn)
        .await?;
    let Some(current) = sqlx::query_scalar!("SELECT role FROM users WHERE id = $1", id)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(RoleChange::NotFound);
    };
    if current == ROLE_ADMIN && role != ROLE_ADMIN {
        let admins = sqlx::query_scalar!(
            r#"SELECT count(*) AS "count!" FROM users WHERE role = $1"#,
            ROLE_ADMIN
        )
        .fetch_one(&mut *conn)
        .await?;
        if admins <= 1 {
            return Ok(RoleChange::LastAdmin);
        }
    }
    sqlx::query!("UPDATE users SET role = $2 WHERE id = $1", id, role)
        .execute(&mut *conn)
        .await?;
    Ok(RoleChange::Changed)
}

/// Sets a new password hash, bumps the token version and revokes all of the account's app tokens (every profile's).
/// `seen_version` is what the caller verified the old password against: the update then applies
/// only if the version is unchanged. `None` updates unconditionally. Returns the new version,
/// or `None` if nothing matched (the user changed meanwhile or is gone).
///
/// Takes a connection so the caller owns the transaction. The token deletion runs on the same
/// connection, so tokens and password can only commit together, whoever the caller is.
pub async fn set_password(
    conn: &mut PgConnection,
    id: Uuid,
    password_hash: &str,
    seen_version: Option<i32>,
) -> sqlx::Result<Option<i32>> {
    let version = sqlx::query_scalar!(
        "UPDATE users SET password_hash = $2, token_version = token_version + 1
         WHERE id = $1 AND ($3::int IS NULL OR token_version = $3) RETURNING token_version",
        id,
        password_hash,
        seen_version
    )
    .fetch_optional(&mut *conn)
    .await?;
    if version.is_some() {
        api_keys::delete_all_for_account(conn, AccountId::new(id)).await?;
    }
    Ok(version)
}

/// The account's profile PIN hash, if it has one.
pub async fn profile_pin_hash(pool: &PgPool, id: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT profile_pin_hash FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
}

/// Sets (or with `None` clears) the account's profile PIN hash.
pub async fn set_profile_pin_hash(pool: &PgPool, id: Uuid, hash: Option<&str>) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET profile_pin_hash = $2 WHERE id = $1")
        .bind(id)
        .bind(hash)
        .execute(pool)
        .await?;
    Ok(())
}

/// Ends every sign-in of the account: bumps the token version and revokes its app tokens, which
/// do not carry the version.
pub async fn bump_token_version(pool: &PgPool, id: Uuid) -> sqlx::Result<i32> {
    let mut tx = pool.begin().await?;
    let version = sqlx::query_scalar!(
        "UPDATE users SET token_version = token_version + 1 WHERE id = $1 RETURNING token_version",
        id
    )
    .fetch_one(&mut *tx)
    .await?;
    api_keys::delete_all_for_account(&mut tx, AccountId::new(id)).await?;
    tx.commit().await?;
    Ok(version)
}
