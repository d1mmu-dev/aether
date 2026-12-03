//! The up-next panel (upstream `features/vibe/tabs/QueueTab.tsx`): the playing track, the queue's count with
//! a clear button (asks first), then every queue entry, including the current track at its original position. Entries already played are dimmed; upcoming
//! ones can play now, move up or down, or leave the queue. The desktop rail and the phone / tablet sheet
//! draw the same view; `scope` keeps their element ids apart.

use aether_api_types::playback_state::QueueItem;
use vertigo::{Computed, DomNode, JsJson, Value, bind, dom, get_driver};

use crate::i18n::{Locale, Msg, QueueAction, clear_queue_message, queue_action, queue_count};
use crate::icons::icon;
use crate::player::Player;
use crate::queue_edit::{can_move, up_next};
use crate::ui::{Ctx, flag_now, format_time};

const ROW_ACTION: &str = "flex h-8 w-8 items-center justify-center rounded-md text-[var(--text-muted)] outline-none transition-colors hover:bg-white/[0.08] hover:text-[var(--text-primary)] focus-visible:ring-2 focus-visible:ring-brand/60 disabled:pointer-events-none disabled:opacity-30";

/// The queue view; `clearing` opens the shell's clear-queue dialog ([`clear_dialog`]).
pub fn queue_view(ctx: &Ctx, scope: &'static str, clearing: Value<bool>) -> DomNode {
    let player = ctx.player.clone();
    let state = {
        let (queue, locale) = (player.queue_state(), ctx.prefs.locale.to_computed());
        Computed::from(move |c| (queue.get(c), locale.get(c)))
    };
    let body = state.render_value(bind!(player, clearing, scope, |((items, current), locale): (
        (Vec<QueueItem>, usize),
        Locale
    )| {
        if items.is_empty() {
            return dom! {
                <div class="flex-1 flex flex-col items-center justify-center px-6 py-12 text-center">
                    {icon("music", "w-10 h-10 text-[var(--text-muted)] mb-4")}
                    <p class="text-sm text-[var(--text-muted)]">{Msg::QueueEmpty.text(locale)}</p>
                </div>
            };
        }
        let now = match items.get(current) {
            Some(item) => now_row(&player, item, locale),
            None => dom! { <span /> },
        };
        let ask = bind!(clearing, |_| clearing.set(true));
        let clear_id = format!("{scope}-clear");
        let header = dom! {
            <div class="flex h-9 shrink-0 items-center justify-between border-b border-white/5 px-3 text-xs text-[var(--text-muted)]">
                <span data-queue-count="" data-testid="queue-count" class="tabular-nums">{queue_count(locale, items.len())}</span>
                <button type="button" id={clear_id} data-testid="queue-clear" aria-haspopup="dialog" on_click={ask}
                    class="flex items-center gap-1.5 rounded-md px-1.5 py-1 outline-none transition-colors hover:text-[var(--text-primary)] focus-visible:ring-2 focus-visible:ring-brand/60">
                    {icon("trash-2", "h-3.5 w-3.5")}
                    {Msg::ClearQueue.text(locale)}
                </button>
            </div>
        };
        let nothing_next = if up_next(items.len(), current) == 0 {
            dom! { <p class="shrink-0 px-3 py-4 text-xs text-[var(--text-muted)]">{Msg::NothingUpNext.text(locale)}</p> }
        } else {
            dom! { <span /> }
        };
        let rows = list_rows(&player, scope, &items, current, locale);
        dom! {
            <div class="flex-1 flex flex-col overflow-hidden">
                {now}
                {header}
                {nothing_next}
                <div class="flex-1 overflow-y-auto" role="list">{..rows}</div>
            </div>
        }
    }));
    let id = format!("{scope}-queue");
    dom! {
        <div id={id} tabindex="-1" data-testid="queue-panel" class="flex-1 flex flex-col overflow-hidden outline-none">{body}</div>
    }
}

fn list_rows(
    player: &Player,
    scope: &'static str,
    items: &[QueueItem],
    current: usize,
    locale: Locale,
) -> Vec<DomNode> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| row(player, scope, item, i, current, items.len(), locale))
        .collect()
}

/// The playing track: a press pauses or resumes it.
fn now_row(player: &Player, item: &QueueItem, locale: Locale) -> DomNode {
    let title = item.title.clone();
    let artist = item
        .artist
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let playing = player.playing();
    let label = {
        let title = title.clone();
        playing.map(move |p| {
            let action = if p {
                QueueAction::Pause
            } else {
                QueueAction::Play
            };
            queue_action(locale, action, &title)
        })
    };
    let state_icon = playing.render_value(|p| {
        if p {
            icon("pause", "w-3.5 h-3.5 text-[var(--text-muted)]")
        } else {
            icon("play", "w-3.5 h-3.5 text-[var(--text-muted)]")
        }
    });
    let toggle = bind!(player, |_| player.toggle());
    dom! {
        <button type="button" data-queue-now="" data-testid="queue-now" aria-label={label} on_click={toggle}
            class="flex items-center gap-3 px-3 py-2.5 bg-white/5 border-b border-white/5 shrink-0 w-full text-left hover:bg-white/[0.08] transition-colors outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-brand/60">
            {cover(player, item)}
            <div class="flex-1 min-w-0">
                <p class="text-sm text-white truncate">{title}</p>
                <p class="text-xs text-[var(--text-muted)] truncate">{artist}</p>
            </div>
            <div class="flex items-center gap-2 shrink-0">
                <div class="w-2 h-2 rounded-full bg-brand animate-pulse"></div>
                {state_icon}
            </div>
        </button>
    }
}

fn cover(player: &Player, item: &QueueItem) -> DomNode {
    let inner = match player.cover(item, 64) {
        Some(src) => {
            dom! { <img alt="" decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        None => icon("music", "w-3.5 h-3.5 text-white/25"),
    };
    dom! {
        <div class="relative w-8 h-8 rounded overflow-hidden bg-[#181818] shrink-0 flex items-center justify-center">{inner}</div>
    }
}

fn row(
    player: &Player,
    scope: &'static str,
    item: &QueueItem,
    index: usize,
    current: usize,
    len: usize,
    locale: Locale,
) -> DomNode {
    let upcoming = index > current;
    let title = item.title.clone();
    let artist = item
        .artist
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let is_current = index == current;
    let play = bind!(player, |_| {
        if is_current {
            player.toggle();
        } else {
            player.jump_to(index);
        }
    });
    let duration_class = if upcoming {
        // The actions take the duration's place on rows that have them.
        "text-xs text-[var(--text-muted)] tabular-nums shrink-0 hidden can-hover:block can-hover:group-hover:hidden can-hover:group-focus-within:hidden"
    } else {
        "text-xs text-[var(--text-muted)] tabular-nums shrink-0"
    };
    let row_class = if is_current {
        "group flex w-full items-center gap-1 pr-2 bg-brand/10 border-l-2 border-brand focus-within:bg-brand/20"
    } else if upcoming {
        "group flex w-full items-center gap-1 pr-2 transition-colors hover:bg-white/5 focus-within:bg-white/5"
    } else {
        "group flex w-full items-center gap-1 pr-2 transition-colors hover:bg-white/5 focus-within:bg-white/5 opacity-50"
    };
    let actions = if upcoming {
        actions(player, scope, &title, index, current, len, locale)
    } else {
        dom! { <span /> }
    };
    let play_label = {
        let title = title.clone();
        player.playing().map(move |playing| {
            queue_action(
                locale,
                if is_current && playing {
                    QueueAction::Pause
                } else {
                    QueueAction::Play
                },
                &title,
            )
        })
    };
    let current_attr = is_current.to_string();
    let button_testid = if is_current {
        "queue-current-toggle"
    } else {
        "queue-play-now"
    };
    let title_class = if is_current {
        "text-sm text-brand font-semibold truncate"
    } else {
        "text-sm text-[var(--text-primary)] truncate"
    };
    let play_id = format!("{scope}-play-{index}");
    dom! {
        <div role="listitem" data-queue-row="" data-testid="queue-item" data-queue-index={index.to_string()} aria-current={current_attr} class={row_class}>
            <button type="button" id={play_id} data-testid={button_testid} aria-label={play_label} on_click={play}
                class="flex min-w-0 flex-1 items-center gap-3 py-2 pl-3 text-left outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-brand/60">
                {cover(player, item)}
                <div class="flex-1 min-w-0">
                    <p class={title_class}>{title}</p>
                    <p class="text-xs text-[var(--text-muted)] truncate">{artist}</p>
                </div>
                <span class={duration_class}>{format_time(item.duration)}</span>
            </button>
            {actions}
        </div>
    }
}

/// Move up, move down and remove; shown on hover or focus where there is a pointer, always on touch.
fn actions(
    player: &Player,
    scope: &'static str,
    title: &str,
    index: usize,
    current: usize,
    len: usize,
    locale: Locale,
) -> DomNode {
    let up = bind!(player, |_| {
        player.move_queue_item(index, true);
        focus_after_move(scope, len, current, index - 1, "up");
    });
    let down = bind!(player, |_| {
        player.move_queue_item(index, false);
        focus_after_move(scope, len, current, index + 1, "down");
    });
    let remove = bind!(player, |_| {
        player.remove_from_queue(index);
        // The next entry slides into this place; else the one before; else the panel.
        focus_first(&[
            format!("{scope}-remove-{index}"),
            format!("{scope}-remove-{}", index - 1),
            format!("{scope}-queue"),
        ]);
    });
    let up_label = queue_action(locale, QueueAction::MoveUp, title);
    let down_label = queue_action(locale, QueueAction::MoveDown, title);
    let remove_label = queue_action(locale, QueueAction::Remove, title);
    let (up_id, down_id, remove_id) = (
        format!("{scope}-up-{index}"),
        format!("{scope}-down-{index}"),
        format!("{scope}-remove-{index}"),
    );
    dom! {
        <div class="flex shrink-0 items-center can-hover:hidden can-hover:group-hover:flex can-hover:group-focus-within:flex">
            <button type="button" id={up_id} data-testid="queue-move-up" aria-label={up_label.clone()} title={up_label}
                disabled={flag_now(!can_move(len, current, index, true))} on_click={up} class={ROW_ACTION}>
                {icon("chevron-up", "h-4 w-4")}
            </button>
            <button type="button" id={down_id} data-testid="queue-move-down" aria-label={down_label.clone()} title={down_label}
                disabled={flag_now(!can_move(len, current, index, false))} on_click={down} class={ROW_ACTION}>
                {icon("chevron-down", "h-4 w-4")}
            </button>
            <button type="button" id={remove_id} data-testid="queue-remove" aria-label={remove_label.clone()} title={remove_label}
                on_click={remove} class="flex h-8 w-8 items-center justify-center rounded-md text-[var(--text-muted)] outline-none transition-colors hover:bg-danger/10 hover:text-danger-light focus-visible:ring-2 focus-visible:ring-brand/60">
                {icon("x", "h-4 w-4")}
            </button>
        </div>
    }
}

/// Keeps a keyboard on the moved entry: the same button while it can still move that way, else its other
/// move button.
fn focus_after_move(scope: &str, len: usize, current: usize, to: usize, kind: &str) {
    let other = if kind == "up" { "down" } else { "up" };
    let same_ok = can_move(len, current, to, kind == "up");
    let first = if same_ok { kind } else { other };
    focus_first(&[
        format!("{scope}-{first}-{to}"),
        format!("{scope}-play-{to}"),
    ]);
}

/// Focuses the first existing element among `ids` once the change is drawn (nothing in SSR or tests).
fn focus_first(ids: &[String]) {
    if !get_driver().is_browser() {
        return;
    }
    let lookups: Vec<String> = ids
        .iter()
        .map(|id| format!("document.getElementById({})", js_string(id)))
        .collect();
    let script = format!("({})?.focus()", lookups.join(" || "));
    get_driver().spawn(async move {
        get_driver().next_paint().await;
        get_driver()
            .dom_access()
            .root("window")
            .call("eval", vec![JsJson::String(script)])
            .exec();
    });
}

/// A JavaScript string literal for an element id we built ourselves (letters, digits and dashes).
fn js_string(id: &str) -> String {
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    format!("\"{safe}\"")
}

/// The clear-queue confirmation (upstream `ConfirmDialog`), drawn at the shell's top level so no transformed
/// panel clips it. Escape and the backdrop cancel; focus starts on Cancel.
pub fn clear_dialog(ctx: &Ctx, clearing: Value<bool>) -> DomNode {
    let player = ctx.player.clone();
    let state = {
        let (clearing, queue, locale) = (
            clearing.clone(),
            player.queue_state(),
            ctx.prefs.locale.to_computed(),
        );
        Computed::from(move |c| (clearing.get(c), queue.get(c).0.len(), locale.get(c)))
    };
    state.render_value(bind!(player, clearing, |(open, len, locale): (bool, usize, Locale)| {
        if !open {
            return dom! { <span class="hidden" /> };
        }
        let cancel = bind!(clearing, |_| {
            clearing.set(false);
            focus_first(&["phone-clear".to_owned(), "desk-clear".to_owned()]);
        });
        let confirm = bind!(player, clearing, |_| {
            player.clear_queue();
            clearing.set(false);
            focus_first(&["phone-queue".to_owned(), "desk-queue".to_owned()]);
        });
        let on_key = bind!(clearing, |event: vertigo::KeyDownEvent| {
            if event.key == "Escape" {
                clearing.set(false);
                return true;
            }
            false
        });
        focus_first(&["queue-clear-cancel".to_owned()]);
        let title = Msg::ClearQueueQuestion.text(locale);
        dom! {
            <div class="fixed inset-0 z-(--z-modal) flex items-center justify-center p-4" on_key_down={on_key}>
                <div class="absolute inset-0 bg-black/75" on_click={cancel.clone()}></div>
                <div role="dialog" aria-modal="true" aria-label={title} data-testid="queue-clear-dialog"
                    class="relative w-full max-w-md rounded-lg border border-white/10 bg-[var(--bg-secondary)] p-6 animate-pop">
                    <h2 class="text-lg font-bold text-white mb-2">{title}</h2>
                    <p class="text-sm text-[var(--text-secondary)] mb-6">{clear_queue_message(locale, len)}</p>
                    <div class="flex justify-end gap-3">
                        <button type="button" id="queue-clear-cancel" on_click={cancel}
                            class="px-4 py-2 rounded-lg text-sm font-medium text-[var(--text-secondary)] hover:text-white hover:bg-white/5 border border-white/10 transition-colors">{Msg::Cancel.text(locale)}</button>
                        <button type="button" data-testid="queue-clear-confirm" on_click={confirm}
                            class="px-4 py-2 rounded-lg text-sm font-semibold bg-danger text-white hover:bg-danger-light transition-colors">{Msg::ClearQueue.text(locale)}</button>
                    </div>
                </div>
            </div>
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_track_stays_at_its_original_position_in_the_list() {
        use std::rc::Rc;
        use vertigo::{
            DomElement,
            dev::inspect::{DomDebugFragment, log_start},
        };
        let session = crate::auth::Session::new(Rc::new(crate::auth::MemoryStorage::default()));
        let player = Player::new(
            crate::api::client::ApiClient::new(session.token(), || {}),
            session,
        );
        let items: Vec<_> = ["Past", "Playing", "Next"]
            .iter()
            .map(|title| QueueItem {
                id: title.to_string(),
                title: title.to_string(),
                duration: 60.0,
                artist: None,
                album: None,
            })
            .collect();
        log_start();
        let rows = list_rows(&player, "test", &items, 1, Locale::En);
        let node: DomNode = DomElement::new("div")
            .child(dom! { <div>{..rows}</div> })
            .into();
        let f = DomDebugFragment::from_log();
        let listed: Vec<_> = f
            .map
            .values()
            .filter(|n| {
                n.attrs
                    .get(&"data-testid".into())
                    .is_some_and(|v| v == "queue-item")
            })
            .collect();
        assert_eq!(
            listed.len(),
            3,
            "the playing row must not disappear from the queue"
        );
        let current = listed
            .iter()
            .find(|n| {
                n.attrs
                    .get(&"aria-current".into())
                    .is_some_and(|v| v == "true")
            })
            .expect("current row is explicitly marked");
        assert_eq!(
            current
                .attrs
                .get(&"data-queue-index".into())
                .map(String::as_str),
            Some("1")
        );
        assert!(
            !f.map.values().any(|n| n
                .attrs
                .get(&"data-testid".into())
                .is_some_and(|v| v == "queue-current-indicator")),
            "highlight and aria-current are enough; no extra now-playing caption"
        );
        drop(node);
    }

    #[test]
    fn focus_ids_cannot_break_out_of_the_script() {
        assert_eq!(js_string("desk-up-3"), "\"desk-up-3\"");
        assert_eq!(js_string("a\");alert(1);//"), "\"aalert1\"");
    }
}
