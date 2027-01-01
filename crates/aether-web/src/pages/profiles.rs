//! Account-local profile selection (D-248). Into the main profile, or out of a Kids profile, the
//! switch asks for the profile PIN, or the account password without one (audit A-1).

use crate::api::profiles::Unlock;
use crate::api::{client::load, profiles};
use crate::i18n::Msg;
use crate::route::Route;
use crate::ui::{Ctx, flag, resource_view};
use aether_api_types::profiles::{
    AVATAR_PRESETS, Profile, ProfileKind, ProfilesResponse, switch_is_locked,
};
use vertigo::{DomNode, Value, bind, dom, get_driver};

pub fn avatar_text(preset: Option<&str>, name: &str) -> String {
    let glyphs = [
        "🐱", "🐶", "🦊", "🦉", "🐻", "🐼", "🐰", "🐧", "🤖", "🚀", "⭐", "🎵",
    ];
    preset
        .and_then(|key| AVATAR_PRESETS.iter().position(|p| *p == key))
        .map(|i| glyphs[i].to_owned())
        .unwrap_or_else(|| name.chars().next().unwrap_or('?').to_uppercase().collect())
}

pub fn avatar(profile: &Profile) -> DomNode {
    let text = avatar_text(profile.avatar.as_deref(), &profile.name);
    let hue = profile
        .id
        .as_bytes()
        .iter()
        .fold(0u32, |sum, b| sum + u32::from(*b))
        % 360;
    let style = format!("background: hsl({hue} 45% 28%);");
    dom! { <span aria-hidden="true" class="night inline-flex items-center justify-center rounded-lg w-12 h-12 text-2xl shrink-0" style={style}>{text}</span> }
}

/// Both entry points use the same switch transaction; the successful document replacement
/// discards page data, queue, podcast marks, search state, timers and request Resources.
pub fn choose(
    ctx: &Ctx,
    profile: Profile,
    unlock: Unlock,
    busy: Value<bool>,
    error: Value<Option<String>>,
) {
    if !ctx.session.begin_switch() {
        return;
    }
    busy.set(true);
    error.set(None);
    get_driver().spawn(bind!(ctx, busy, error, async move {
        match profiles::switch(&ctx.client, &profile, unlock).await {
            Ok(done) => {
                ctx.client.retire();
                ctx.player.stop();
                ctx.session.remember_profile(&done.profile);
                let url = ctx.session.replace(&done.token);
                crate::app::forget_covers_then_open(url);
            }
            Err(err) => {
                ctx.session.end_switch();
                error.set(Some(err.message));
                busy.set(false);
            }
        }
    }));
}

/// A locked switch waiting for its PIN or password.
#[derive(Clone, PartialEq)]
struct Locked {
    profile: Profile,
    pin: bool,
}

pub fn render(ctx: &Ctx) -> DomNode {
    let busy = Value::new(false);
    let error = Value::new(None);
    let locked: Value<Option<Locked>> = Value::new(None);
    let secret = Value::new(String::new());
    let data = load(bind!(ctx, async move { profiles::list(&ctx.client).await }));
    let tiles = resource_view(
        &ctx.prefs,
        data,
        bind!(ctx, busy, error, locked, secret, |data: std::rc::Rc<
            ProfilesResponse,
        >| {
            let from = data
                .profiles
                .iter()
                .find(|p| p.id == data.current)
                .map_or(ProfileKind::Unknown, |p| p.kind);
            let rows: Vec<DomNode> = data.profiles.iter().map(|profile| {
            let name = profile.name.clone();
            // The profile kind, not a content rating: kids profiles have no content filters.
            let badge = if profile.kind == ProfileKind::Kids {
                ctx.prefs.text(Msg::KindKids)
            } else {
                crate::ui::fixed_text("")
            };
            let picture = avatar(profile);
            let profile = profile.clone();
            let lock = (profile.id != data.current && switch_is_locked(from, profile.kind))
                .then_some(Locked { profile: profile.clone(), pin: data.has_pin });
            let click = bind!(ctx, busy, error, locked, secret, |_| match lock.clone() {
                Some(l) => {
                    error.set(None);
                    secret.set(String::new());
                    locked.set(Some(l));
                }
                None => choose(&ctx, profile.clone(), Unlock::None, busy.clone(), error.clone()),
            });
            dom! {
                <button class="flex flex-col items-center gap-3 p-6 rounded-lg border border-white/10 hover:border-brand hover:bg-white/5 disabled:opacity-50" on_click={click} disabled={flag(busy.to_computed())}>
                    {picture}
                    <span class="text-lg font-semibold text-white">{name}</span>
                    <span class="text-xs text-brand">{badge}</span>
                </button>
            }
        }).collect();
            let main = data
                .profiles
                .iter()
                .any(|p| p.id == data.current && crate::auth::is_main(Some(p)));
            let manage = if main {
                dom! { <a href={Route::Settings.to_string()} class="text-brand hover:underline">{ctx.prefs.text(Msg::ManageProfiles)}</a> }
            } else {
                dom! { <span /> }
            };
            dom! {
                <div class="space-y-8">
                    <div class="grid grid-cols-2 md:grid-cols-3 gap-4">{..rows}</div>
                    {manage}
                </div>
            }
        }),
    );
    let unlock_view = locked.render_value(bind!(ctx, busy, error, locked, secret, |l: Option<Locked>| {
        let Some(l) = l else {
            return dom! { <span /> };
        };
        let t = |m: Msg| ctx.prefs.text(m);
        let (label, kind, mode, complete) = if l.pin {
            (Msg::ProfilePinAsk, "password", "numeric", "off")
        } else {
            (Msg::ProfilePasswordAsk, "password", "text", "current-password")
        };
        let submit = bind!(ctx, busy, error, secret, l, || {
            let value = vertigo::transaction(|c| secret.get(c));
            if value.is_empty() {
                return;
            }
            let unlock = if l.pin { Unlock::Pin(value) } else { Unlock::Password(value) };
            choose(&ctx, l.profile.clone(), unlock, busy.clone(), error.clone());
        });
        let cancel = bind!(locked, |_| locked.set(None));
        dom! {
            <form id="profile-unlock" class="mx-auto max-w-sm space-y-3 text-left" on_submit={submit}>
                <label class="block space-y-1">
                    <span class="text-sm text-[var(--text-secondary)]">{t(label)}{format!(" ({})", l.profile.name)}</span>
                    <input id="profile-unlock-secret" name="profile-unlock-secret" type={kind} inputmode={mode} autocomplete={complete}
                        class="w-full rounded-lg bg-white/5 border border-white/10 px-3 py-2 text-white"
                        value={secret.clone()} on_input={bind!(secret, |v: String| secret.set(v))} />
                </label>
                <div class="flex gap-2">
                    <button type="submit" class="px-4 py-2 rounded-lg bg-brand text-black font-semibold disabled:opacity-50" disabled={flag(busy.to_computed())}>{t(Msg::ProfileUnlock)}</button>
                    <button type="button" class="px-4 py-2 rounded-lg border border-white/10" on_click={cancel}>{t(Msg::Cancel)}</button>
                </div>
            </form>
        }
    }));
    let error_view = error.render_value(|message| match message {
        Some(message) => dom! { <p role="alert" class="text-danger-light py-4">{message}</p> },
        None => dom! { <span /> },
    });
    let sign_out = bind!(ctx, |_| ctx.sign_out());
    dom! {
        <main class="min-h-screen bg-black text-white flex items-center justify-center p-6">
            <div class="w-full max-w-3xl space-y-8 text-center">
                <h1 class="text-4xl font-bold">{ctx.prefs.text(Msg::WhoIsListening)}</h1>
                {tiles}
                {unlock_view}
                {error_view}
                <button class="text-sm text-[var(--text-muted)] hover:text-white" on_click={sign_out}>{ctx.prefs.text(Msg::SignOut)}</button>
            </div>
        </main>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shared_avatar_preset_has_a_glyph_and_unknown_uses_initial() {
        for preset in aether_api_types::profiles::AVATAR_PRESETS {
            assert_ne!(avatar_text(Some(preset), "Alice"), "A", "{preset}");
        }
        assert_eq!(avatar_text(None, "Alice"), "A");
        assert_eq!(avatar_text(Some("future"), "Alice"), "A");
        assert_eq!(avatar_text(None, ""), "?");
    }
}
