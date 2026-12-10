//! Kids approvals (D-246 follow-up): on an artist, album or playlist page the main profile gets
//! one chip per kids profile of the account to allow or withdraw it, and Settings > Profiles
//! lists each kids profile's approvals. A kids profile with approvals sees only those, and
//! never explicit music; without any it sees the whole library except explicit music.

use std::rc::Rc;

use aether_api_types::profiles::{KidsAllowed, Profile, ProfileKind};
use uuid::Uuid;
use vertigo::{DomNode, Resource, Value, bind, dom, get_driver};

use crate::api::profiles as api;
use crate::i18n::{Msg, kids_allow_label};
use crate::icons::icon;
use crate::ui::Ctx;

/// One kids profile and whether it has the item.
#[derive(Clone, PartialEq)]
struct Chip {
    kid: Profile,
    allowed: bool,
}

const CHIP: &str = "h-9 px-3 rounded-full border text-sm flex items-center gap-1.5 transition-all aria-pressed:border-brand aria-pressed:text-brand border-white/10 text-[var(--text-secondary)] hover:text-white";

/// The chips for `kind` (`artist`, `album`, `playlist`) `item`; nothing unless the session is
/// the main profile and the account has a kids profile.
pub fn chips(ctx: &Ctx, kind: &'static str, item: Uuid) -> DomNode {
    let state: Value<Vec<Chip>> = Value::new(Vec::new());
    let main = ctx.me().map(|me| match me {
        Resource::Ready(me) => me
            .profile
            .as_ref()
            .is_none_or(|p| p.kind == ProfileKind::Main),
        _ => false,
    });
    let loaded = Rc::new(std::cell::Cell::new(false));
    main.render_value(bind!(ctx, state, loaded, |main: bool| {
        if !main {
            return dom! { <span class="hidden" /> };
        }
        if get_driver().is_browser() && !loaded.replace(true) {
            get_driver().spawn(bind!(ctx, state, async move {
                let Ok(list) = api::list(&ctx.client).await else {
                    return;
                };
                let mut chips = Vec::new();
                for kid in list.profiles.into_iter().filter(|p| p.kind == ProfileKind::Kids) {
                    let allowed = api::allowed(&ctx.client, kid.id)
                        .await
                        .is_ok_and(|a| a.items.iter().any(|i| i.id == item));
                    chips.push(Chip { kid, allowed });
                }
                state.set(chips);
            }));
        }
        state.render_value(bind!(ctx, state, |chips: Vec<Chip>| {
            let nodes: Vec<DomNode> = chips
                .into_iter()
                .map(|chip| {
                    let label = ctx.prefs.format({
                        let name = chip.kid.name.clone();
                        move |l| kids_allow_label(l, &name, chip.allowed)
                    });
                    let toggle = bind!(ctx, state, chip, |_| {
                        let on = !chip.allowed;
                        get_driver().spawn(bind!(ctx, state, chip, async move {
                            match api::set_allowed(&ctx.client, chip.kid.id, kind, item, on).await {
                                Ok(_) => state.change(|chips| {
                                    if let Some(c) = chips.iter_mut().find(|c| c.kid.id == chip.kid.id) {
                                        c.allowed = on;
                                    }
                                }),
                                Err(err) => ctx.notify(err.message),
                            }
                        }));
                    });
                    let pressed = chip.allowed.to_string();
                    let mark = if chip.allowed { icon("check", "w-4 h-4") } else { icon("smile", "w-4 h-4") };
                    dom! {
                        <button type="button" data-testid="kids-allow" aria-pressed={pressed} class={CHIP} on_click={toggle}>
                            {mark}<span>{label}</span>
                        </button>
                    }
                })
                .collect();
            dom! { <div class="flex flex-wrap items-center gap-2">{..nodes}</div> }
        }))
    }))
}

/// Settings > Profiles: the approvals of the kids profile `kid`, each with a withdraw button.
pub fn settings_list(ctx: &Ctx, kid: Uuid) -> DomNode {
    let items: Value<Option<Vec<KidsAllowed>>> = Value::new(None);
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, items, async move {
            if let Ok(answer) = api::allowed(&ctx.client, kid).await {
                items.set(Some(answer.items));
            }
        }));
    }
    let list = items.render_value(bind!(ctx, items, |list: Option<Vec<KidsAllowed>>| {
        let Some(list) = list else {
            return dom! { <span class="hidden" /> };
        };
        let hint = ctx.prefs.text(if list.is_empty() {
            Msg::KidsAllowedNone
        } else {
            Msg::KidsAllowedSome
        });
        let rows: Vec<DomNode> = list
            .into_iter()
            .map(|entry| {
                let name = match &entry.detail {
                    Some(artist) => format!("{} — {artist}", entry.name),
                    None => entry.name.clone(),
                };
                let withdraw = bind!(ctx, items, entry, |_| {
                    get_driver().spawn(bind!(ctx, items, entry, async move {
                        match api::set_allowed(&ctx.client, kid, &entry.kind, entry.id, false).await {
                            Ok(_) => items.change(|list| {
                                if let Some(list) = list {
                                    list.retain(|i| !(i.id == entry.id && i.kind == entry.kind));
                                }
                            }),
                            Err(err) => ctx.notify(err.message),
                        }
                    }));
                });
                let kind = entry.kind.clone();
                dom! {
                    <li class="flex items-center justify-between gap-3 text-sm" data-testid="kids-allowed-item">
                        <span class="text-white truncate"><span class="text-xs text-[var(--text-muted)] mr-2">{kind}</span>{name}</span>
                        <button type="button" class="text-xs text-[var(--text-secondary)] hover:text-danger-light" on_click={withdraw}>{ctx.prefs.text(Msg::KidsWithdraw)}</button>
                    </li>
                }
            })
            .collect();
        dom! { <div class="space-y-2"><p class="text-xs text-[var(--text-muted)]">{hint}</p><ul class="space-y-1">{..rows}</ul></div> }
    }));
    dom! {
        <div class="space-y-2" data-testid="kids-allowed">
            <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::KidsAllowedMusic)}</h3>
            {list}
        </div>
    }
}
