//! Admin-main account management over the existing auth endpoints.
use crate::i18n::Msg;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Admin,
}

// This payload deliberately has no Debug implementation: it contains a password.
#[derive(Clone, Serialize)]
pub struct NewUser {
    username: String,
    password: String,
    role: Role,
}

pub fn validate(username: &str, password: &str, role: Role) -> Result<NewUser, Msg> {
    let username = username.trim();
    if !(1..=50).contains(&username.chars().count()) {
        return Err(Msg::UsersNameRule);
    }
    if !aether_api_types::auth::password_length_ok(password) {
        return Err(Msg::PasswordLength);
    }
    Ok(NewUser {
        username: username.to_owned(),
        password: password.to_owned(),
        role,
    })
}

use crate::api::client::load;
use crate::i18n::UiError;
use crate::ui::{Ctx, flag, resource_view};
use aether_api_types::auth::MeResponse;
use std::rc::Rc;
use uuid::Uuid;
use vertigo::{Computed, DomNode, Resource, Value, bind, dom, get_driver};

#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserRow {
    id: Uuid,
    username: String,
    role: Role,
    created_at: String,
    #[serde(default)]
    two_factor_enabled: bool,
}

pub fn render(ctx: &Ctx, me: Computed<Resource<Rc<MeResponse>>>) -> DomNode {
    resource_view(
        &ctx.prefs,
        me,
        bind!(ctx, |me: Rc<MeResponse>| {
            if !crate::auth::is_admin(&me) {
                return dom! { <span class="hidden" /> };
            }
            let revision = Value::new(0_u32);
            let busy = Value::new(false);
            let refresh = bind!(revision, busy, |_| {
                if !vertigo::transaction(|c| busy.get(c)) {
                    revision.change(|n| *n += 1);
                }
            });
            let content = revision.render_value(bind!(ctx, me, revision, busy, |_| {
                let list = load(bind!(ctx, async move {
                    ctx.client.get::<Vec<UserRow>>("/api/auth/users").await
                }));
                resource_view(
                    &ctx.prefs,
                    list,
                    bind!(ctx, me, revision, busy, |rows: Rc<Vec<UserRow>>| {
                        body(&ctx, me.id, &rows, revision.clone(), busy.clone())
                    }),
                )
            }));
            dom! {
                <section id="users" data-settings="users" class="space-y-4">
                    <div class="flex flex-wrap items-center justify-between gap-3">
                        <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::SettingsPeople)}</h2>
                        <button type="button" name="refresh-users" class={super::BUTTON} disabled={flag(busy.to_computed())} on_click={refresh}>{ctx.prefs.text(Msg::UsersRefresh)}</button>
                    </div>
                    {content}
                </section>
            }
        }),
    )
}

fn body(
    ctx: &Ctx,
    current: Uuid,
    rows: &[UserRow],
    revision: Value<u32>,
    busy: Value<bool>,
) -> DomNode {
    let username = Value::new(String::new());
    let password = Value::new(String::new());
    let role = Value::new(Role::User);
    let error = Value::new(None::<UiError>);
    let confirming = Value::new(None::<Uuid>);
    let confirmation = Value::new(String::new());
    let create = bind!(ctx, username, password, role, error, busy, revision, || {
        if vertigo::transaction(|c| busy.get(c)) {
            return;
        }
        let body =
            vertigo::transaction(|c| validate(&username.get(c), &password.get(c), role.get(c)));
        let body = match body {
            Ok(body) => body,
            Err(e) => {
                error.set(Some(UiError::Msg(e)));
                return;
            }
        };
        busy.set(true);
        error.set(None);
        get_driver().spawn(bind!(
            ctx,
            username,
            password,
            role,
            error,
            busy,
            revision,
            async move {
                let result = ctx
                    .client
                    .post::<_, UserRow>("/api/auth/create-user", &body)
                    .await;
                password.set(String::new());
                match result {
                    Ok(_) => {
                        username.set(String::new());
                        role.set(Role::User);
                        revision.change(|n| *n += 1);
                    }
                    Err(e) => error.set(Some(UiError::Server(e.message))),
                }
                busy.set(false);
            }
        ));
    });
    let roles: Vec<DomNode> = [(Role::User, "user", Msg::RoleMember), (Role::Admin, "admin", Msg::RoleAdministrator)]
        .into_iter().map(|(value, id, label)| {
            let pressed = role.map(move |r| (r == value).to_string());
            let pick = bind!(role, busy, |_| { if !vertigo::transaction(|c| busy.get(c)) { role.set(value); } });
            dom! {
                <button type="button" data-user-role={id} aria-pressed={pressed} on_click={pick} disabled={flag(busy.to_computed())} class={super::BUTTON}>{ctx.prefs.text(label)}</button>
            }
        }).collect();
    let users: Vec<DomNode> = rows.iter().map(|user| {
        let id = user.id;
        let name = user.username.clone();
        let label = ctx.prefs.text(if user.role == Role::Admin { Msg::RoleAdministrator } else { Msg::RoleMember });
        let date = user.created_at.get(..10).unwrap_or_default().to_owned();
        let ask = bind!(confirming, confirmation, busy, error, |_| {
            if !vertigo::transaction(|c| busy.get(c)) && id != current {
                confirming.set(Some(id)); confirmation.set(String::new()); error.set(None);
            }
        });
        let disabled = busy.map(move |b| b || id == current);
        // For a person who lost their authenticator and recovery codes (D-391); their sessions end.
        let reset_2fa = if user.two_factor_enabled {
            let reset = bind!(ctx, busy, error, revision, |_| {
                if vertigo::transaction(|c| busy.get(c)) { return; }
                busy.set(true); error.set(None);
                get_driver().spawn(bind!(ctx, busy, error, revision, async move {
                    match ctx.client.post::<_, aether_api_types::playlists::MessageResponse>(&format!("/api/auth/users/{id}/reset-2fa"), &()).await {
                        Ok(_) => { ctx.notify(ctx.prefs.now(Msg::UsersReset2faDone)); revision.change(|n| *n += 1); }
                        Err(e) => error.set(Some(UiError::Server(e.message))),
                    }
                    busy.set(false);
                }));
            });
            dom! { <button type="button" name="reset-user-2fa" class={super::BUTTON} disabled={flag(busy.to_computed())} on_click={reset}>{ctx.prefs.text(Msg::UsersReset2fa)}</button> }
        } else {
            dom! { <span class="hidden" /> }
        };
        let dialog = confirming.render_value(bind!(ctx, confirming, confirmation, name, busy, error, revision, |chosen| {
            if chosen != Some(id) { return dom! { <span class="hidden" /> }; }
            let disabled = Computed::from(bind!(confirmation, name, busy, |c| { busy.get(c) || confirmation.get(c) != name }));
            let cancel = bind!(confirming, busy, |_| { if !vertigo::transaction(|c| busy.get(c)) { confirming.set(None); } });
            let delete = bind!(ctx, confirming, confirmation, name, busy, error, revision, |_| {
                if vertigo::transaction(|c| busy.get(c) || confirmation.get(c) != name) || id == current { return; }
                busy.set(true); error.set(None);
                get_driver().spawn(bind!(ctx, confirming, busy, error, revision, async move {
                    match ctx.client.delete::<aether_api_types::playlists::MessageResponse>(&format!("/api/auth/users/{id}")).await {
                        Ok(_) => { confirming.set(None); revision.change(|n| *n += 1); }
                        Err(e) => error.set(Some(UiError::Server(e.message))),
                    }
                    busy.set(false);
                }));
            });
            dom! {
                <div class="space-y-3 rounded-lg border border-danger/30 p-3 mt-3">
                    <label class="block text-sm">{ctx.prefs.text(Msg::UsersDeleteHint)}<span class="block font-semibold break-all">{name.clone()}</span>
                        <input type="text" name="confirm-user-name" autocomplete="off" value={confirmation.clone()} on_input={bind!(confirmation, |text| confirmation.set(text))} disabled={flag(busy.to_computed())} class={super::FIELD} />
                    </label>
                    <div class="flex flex-wrap gap-2">
                        <button type="button" name="cancel-user-delete" class={super::BUTTON} disabled={flag(busy.to_computed())} on_click={cancel}>{ctx.prefs.text(Msg::Cancel)}</button>
                        <button type="button" name="confirm-user-delete" class={super::BUTTON} disabled={flag(disabled)} on_click={delete}>{ctx.prefs.text(Msg::Delete)}</button>
                    </div>
                </div>
            }
        }));
        dom! {
            <div data-user-id={id.to_string()} data-user-name={name.clone()} class="rounded-lg border border-white/10 p-3">
                <div class="flex items-center justify-between gap-3">
                    <div class="min-w-0"><p class="font-semibold break-all">{name}</p><p class="t-meta">{label}<span class="ml-2">{date}</span></p></div>
                    <div class="flex flex-wrap gap-2 justify-end">
                        {reset_2fa}
                        <button type="button" name="delete-user" class={super::BUTTON} title={ctx.prefs.text(Msg::UsersDeleteAction)} aria-label={ctx.prefs.text(Msg::UsersDeleteAction)} disabled={flag(disabled)} on_click={ask}>{ctx.prefs.text(Msg::Delete)}</button>
                    </div>
                </div>
                {dialog}
            </div>
        }
    }).collect();
    let error_view = super::message_view(ctx, error);
    dom! {
        <div class="space-y-5">
            <p class="t-meta">{ctx.prefs.text(Msg::UsersScopeHint)}</p>
            <form class="space-y-3 rounded-lg border border-white/10 p-4" on_submit={create}>
                <label class="block text-sm">{ctx.prefs.text(Msg::Username)}<input name="new-username" type="text" autocomplete="off" value={username.clone()} on_input={bind!(username, |v| username.set(v))} class={super::FIELD} disabled={flag(busy.to_computed())} /></label>
                <label class="block text-sm">{ctx.prefs.text(Msg::Password)}<input name="new-user-password" type="password" autocomplete="new-password" value={password.clone()} on_input={bind!(password, |v| password.set(v))} class={super::FIELD} disabled={flag(busy.to_computed())} /></label>
                <div role="group" aria-label={ctx.prefs.text(Msg::UsersRole)} class="flex flex-wrap gap-2">{..roles}</div>
                <button type="submit" name="create-user" class={super::BUTTON} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::UsersCreate)}</button>
            </form>
            {error_view}
            <div class="space-y-3">{..users}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_creation_is_bounded_and_sends_explicit_role_without_trimming_password() {
        let request = validate("  User CASE  ", " pass word ", Role::User).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"username":"User CASE","password":" pass word ","role":"user"})
        );
        assert_eq!(
            serde_json::to_value(validate("Admin", "valid-password", Role::Admin).unwrap())
                .unwrap()["role"],
            "admin"
        );
        assert!(validate("x", "12345678", Role::User).is_ok());
        assert!(validate(&"ż".repeat(50), "12345678", Role::User).is_ok());
        assert!(validate(&"ż".repeat(51), "12345678", Role::User).is_err());
        assert!(validate("   ", "12345678", Role::User).is_err());
        assert!(validate("name", "1234567", Role::User).is_err());
    }
}
