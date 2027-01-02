//! `/playlists/<id>`: hero (mosaic cover, name, counts), play / shuffle / visibility / delete, the track table.
//!
//! Every change is followed by a refetch (not an optimistic edit): the page then always shows what the
//! backend has, including its error when a call is refused. Hide/restore is per profile; adjacent moves
//! use item ids and stored-order anchors. Share links and drag reordering remain outside this slice.

use std::rc::Rc;

use aether_api_types::library::Track;
use aether_api_types::playlists::{
    MessageResponse, Playlist, PlaylistDetail, RemoveItemResponse, UpdatePlaylist,
};
use vertigo::{DomNode, Value, bind, dom, get_driver};

use super::validate_name;
use crate::api::client::load;
use crate::components::{Kind, eyebrow, mosaic_covers, section_header};
use crate::i18n::{Msg, UiError, delete_playlist_confirm, song_count, total_duration};
use crate::icons::icon;
use crate::player::queue_item;
use crate::route::Route;
use crate::tracklist::{Look, RowExtra, track_rows};
use crate::ui::{Ctx, cover_url, flag, resource_view};

pub fn render(ctx: &Ctx, id: String) -> DomNode {
    let reload = Value::new(0_u32);
    // Outside the reloaded part: a move reloads the page and the next one follows.
    let arranging = Value::new(false);
    reload.render_value(bind!(ctx, id, reload, arranging, |_: u32| {
        let resource = load(bind!(ctx, id, async move {
            ctx.client
                .get::<PlaylistDetail>(&format!("/api/playlists/{id}"))
                .await
        }));
        resource_view(
            &ctx.prefs,
            resource,
            bind!(ctx, id, reload, arranging, |detail: Rc<PlaylistDetail>| {
                body(&ctx, &id, &reload, &arranging, &detail)
            }),
        )
    }))
}

const ICON_BUTTON: &str = "h-8 w-8 rounded-lg flex items-center justify-center transition-all";

fn body(
    ctx: &Ctx,
    id: &str,
    reload: &Value<u32>,
    arranging: &Value<bool>,
    detail: &PlaylistDetail,
) -> DomNode {
    let id = id.to_owned();
    let message: Value<Option<UiError>> = Value::new(None);
    let prefs = ctx.prefs.clone();
    let tracks: Vec<Track> = detail.items.iter().map(|i| i.track.clone()).collect();
    let favorites = detail.summary.playlist.is_favorites;
    let playlist_name = crate::favorites::playlist_name(
        favorites,
        &detail.summary.playlist.name,
        vertigo::transaction(|c| ctx.prefs.locale.get(c)),
    );
    crate::breadcrumbs::set(
        ctx,
        crate::route::Route::Playlist { id: id.clone() },
        vec![crate::breadcrumbs::Crumb::name(&playlist_name, None)],
    );
    let is_public = detail.summary.playlist.is_public;
    let is_owner = detail.summary.is_owner;
    let is_hidden = detail.summary.is_hidden;
    let busy = Value::new(false);
    let reversed = detail.summary.playlist.reverse_order;
    let item_ids = Rc::new(
        detail
            .items
            .iter()
            .map(|i| i.id.to_string())
            .collect::<Vec<_>>(),
    );
    let toggle_hidden = bind!(ctx, id, message, reload, busy, |_| {
        if vertigo::transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        message.set(None);
        get_driver().spawn(bind!(ctx, id, message, reload, busy, async move {
            let path = format!("/api/playlists/{id}/hide");
            let result = if is_hidden {
                ctx.client.delete::<MessageResponse>(&path).await
            } else {
                ctx.client
                    .post::<_, MessageResponse>(&path, &serde_json::json!({}))
                    .await
            };
            busy.set(false);
            match result {
                Ok(_) => {
                    ctx.playlists_rev.change(|n| *n += 1);
                    reload.change(|n| *n += 1);
                }
                Err(e) => message.set(Some(UiError::Server(e.message))),
            }
        }));
    });
    let hidden_label = prefs.text(if is_hidden {
        Msg::UnhidePlaylist
    } else {
        Msg::HidePlaylist
    });
    let name = Value::new(playlist_name.clone());
    let editing = Value::new(false);
    let confirming = Value::new(false);

    let source = crate::player::QueueSource::Playlist(id.clone());
    let play_label = ctx
        .player
        .source_label(&prefs, source.clone(), playlist_name.clone());
    let play_glyph = ctx.player.source_icon(source.clone());
    let play_all = {
        let queue: Vec<_> = tracks.iter().map(queue_item).collect();
        bind!(ctx, source, |_| ctx
            .player
            .play_source(source.clone(), queue.clone()))
    };
    let shuffle_play = {
        let queue: Vec<_> = tracks.iter().map(queue_item).collect();
        bind!(ctx, source, |_| ctx.player.replace_source(
            source.clone(),
            crate::player::shuffled(queue.clone())
        ))
    };

    // Enter or leaving the field saves, Escape cancels (as the legacy inline title edit).
    let save_name = bind!(
        ctx,
        id,
        name,
        message,
        reload,
        editing,
        playlist_name,
        || {
            let typed = vertigo::transaction(|c| name.get(c));
            editing.set(false);
            if typed.trim() == playlist_name {
                return;
            }
            let new_name = match validate_name(&typed) {
                Ok(n) => n,
                Err(m) => {
                    message.set(Some(UiError::Msg(m)));
                    return;
                }
            };
            get_driver().spawn(bind!(ctx, id, message, reload, async move {
                let body = UpdatePlaylist {
                    name: Some(new_name),
                    is_public: None,
                    reverse_order: None,
                };
                match ctx
                    .client
                    .put::<_, Playlist>(&format!("/api/playlists/{id}"), &body)
                    .await
                {
                    Ok(_) => {
                        ctx.playlists_rev.change(|n| *n += 1);
                        reload.change(|n| *n += 1);
                    }
                    Err(err) => message.set(Some(UiError::Server(err.message))),
                }
            }));
        }
    );

    let toggle_public = bind!(ctx, id, message, reload, |_| {
        get_driver().spawn(bind!(ctx, id, message, reload, async move {
            let body = UpdatePlaylist {
                name: None,
                is_public: Some(!is_public),
                reverse_order: None,
            };
            match ctx
                .client
                .put::<_, Playlist>(&format!("/api/playlists/{id}"), &body)
                .await
            {
                Ok(_) => {
                    ctx.playlists_rev.change(|n| *n += 1);
                    reload.change(|n| *n += 1);
                }
                Err(err) => message.set(Some(UiError::Server(err.message))),
            }
        }));
    });

    let delete = bind!(ctx, id, message, |_| {
        get_driver().spawn(bind!(ctx, id, message, async move {
            match ctx
                .client
                .delete::<MessageResponse>(&format!("/api/playlists/{id}"))
                .await
            {
                Ok(_) => {
                    ctx.playlists_rev.change(|n| *n += 1);
                    ctx.router.set(Route::Playlists);
                }
                Err(err) => message.set(Some(UiError::Server(err.message))),
            }
        }));
    });
    let ask = bind!(confirming, |_| confirming.set(true));
    let cancel = bind!(confirming, |_| confirming.set(false));
    let dialog = confirming.render_value(bind!(confirming, delete, cancel, playlist_name, prefs, |sure: bool| {
        if !sure {
            return dom! { <span class="hidden" /> };
        }
        let named = playlist_name.clone();
        let text = prefs.format(move |l| delete_playlist_confirm(l, &named));
        let escape = bind!(confirming, |e: vertigo::KeyDownEvent| {
            let closes = e.key == "Escape";
            if closes {
                confirming.set(false);
            }
            closes
        });
        dom! {
            <div class="fixed inset-0 z-(--z-modal) flex items-center justify-center p-4" on_key_down={escape}>
                <div class="absolute inset-0 bg-black/70" on_click={cancel.clone()}></div>
                <div role="alertdialog" aria-modal="true" aria-label={prefs.text(Msg::DeletePlaylistQuestion)} class="relative w-full max-w-md rounded-lg border border-white/10 bg-[var(--bg-secondary)] p-6 animate-pop">
                    <h2 class="text-lg font-bold text-white mb-2">{prefs.text(Msg::DeletePlaylistQuestion)}</h2>
                    <p class="text-sm text-[var(--text-secondary)] mb-6">{text}</p>
                    <div class="flex justify-end gap-3">
                        <button type="button" data-autofocus="" class="px-4 py-2 rounded-lg text-sm font-medium text-[var(--text-secondary)] hover:text-white hover:bg-white/5 border border-white/10 transition-colors" on_click={cancel.clone()}>{prefs.text(Msg::Cancel)}</button>
                        <button type="button" name="confirm-delete" class="px-4 py-2 rounded-lg text-sm font-semibold bg-danger text-white hover:bg-danger-light transition-colors" on_click={delete.clone()}>{prefs.text(Msg::Delete)}</button>
                    </div>
                </div>
            </div>
        }
    }));

    let remove: Rc<dyn Fn(usize)> = {
        let ids: Vec<String> = tracks.iter().map(|t| t.id.to_string()).collect();
        Rc::new(bind!(ctx, id, message, reload, busy, |index: usize| {
            let Some(track_id) = ids.get(index).cloned() else {
                return;
            };
            if vertigo::transaction(|c| busy.get(c)) {
                return;
            }
            busy.set(true);
            get_driver().spawn(bind!(ctx, id, message, reload, busy, async move {
                match ctx
                    .client
                    .delete::<RemoveItemResponse>(&format!("/api/playlists/{id}/items/{track_id}"))
                    .await
                {
                    Ok(_) => {
                        ctx.playlists_rev.change(|n| *n += 1);
                        reload.change(|n| *n += 1);
                    }
                    Err(err) => message.set(Some(UiError::Server(err.message))),
                }
                busy.set(false);
            }));
        }))
    };
    // While arranging, each row has its arrows and a remove button.
    let arrange: RowExtra = {
        let (ctx, id, message, reload, busy, remove) = (
            ctx.clone(),
            id.clone(),
            message.clone(),
            reload.clone(),
            busy.clone(),
            remove.clone(),
        );
        Rc::new(move |index: usize, _| {
            let item_id = item_ids[index].clone();
            let moves: Vec<DomNode> = [true, false].into_iter().map(|up| {
                let body = super::move_anchor(&item_ids, index, up, reversed);
                let disabled = busy.map({ let edge = body.is_none(); move |b| b || edge });
                let label = ctx.prefs.text(if up { Msg::PlaylistMoveUp } else { Msg::PlaylistMoveDown });
                let action = if up { "move-up" } else { "move-down" };
                let glyph = if up { "chevron-up" } else { "chevron-down" };
                let move_click = bind!(ctx, id, item_id, body, busy, message, reload, |_| {
                    let Some(body) = body.clone() else { return; };
                    if vertigo::transaction(|c| busy.get(c)) { return; }
                    busy.set(true);
                    message.set(None);
                    get_driver().spawn(bind!(ctx, id, item_id, body, busy, message, reload, async move {
                        let result = ctx.client.post::<_, aether_api_types::playlists::MoveItemResponse>(
                            &format!("/api/playlists/{id}/items/{item_id}/move"), &body).await;
                        busy.set(false);
                        match result {
                            Ok(_) => { ctx.playlists_rev.change(|n| *n += 1); reload.change(|n| *n += 1); }
                            Err(e) => message.set(Some(UiError::Server(e.message))),
                        }
                    }));
                });
                dom! {
                    <button type="button" name={action} title={label.clone()} aria-label={label} disabled={flag(disabled)} on_click={move_click}
                        class="w-10 h-10 flex items-center justify-center rounded-lg hover:bg-white/10 text-[var(--text-secondary)] disabled:opacity-30 disabled:cursor-not-allowed">
                        {icon(glyph, "w-5 h-5")}
                    </button>
                }
            }).collect();
            let label = ctx.prefs.text(Msg::RemoveFromPlaylist);
            let click = bind!(remove, |_| remove(index));
            dom! {
                <span data-playlist-item={item_id} class="contents">
                {..moves}
                <button type="button" disabled={flag(busy.to_computed())} name="remove-track" aria-label={label.clone()} title={label} on_click={click}
                    class="w-10 h-10 flex items-center justify-center rounded-lg hover:bg-white/10 text-[var(--text-secondary)] hover:text-danger-light transition-all">
                    {icon("x", "w-4 h-4")}
                </button>
                </span>
            }
        })
    };

    let message_view = message.render_value(bind!(prefs, |m: Option<UiError>| match m {
        // A catalogue message follows the language in place; a server body is shown as received.
        Some(e) => {
            let text = prefs.format(move |l| e.text(l));
            dom! { <p class="mt-3 text-sm text-danger-light">{text}</p> }
        }
        None => dom! { <span class="hidden" /> },
    }));

    // Cover mosaic and the blurred hero backdrop of the leading cover.
    let token = ctx.session.media_token();
    let ranked = mosaic_covers(
        tracks
            .iter()
            .map(|t| t.album.cover_art.clone().unwrap_or_default()),
    );
    let cover_size = if ranked.len() == 1 { 400 } else { 200 };
    let covers: Vec<String> = ranked
        .iter()
        .filter_map(|art| cover_url(art, cover_size, token.as_deref()))
        .collect();
    let backdrop = match ranked
        .first()
        .and_then(|art| cover_url(art, 500, token.as_deref()))
    {
        Some(src) => dom! {
            <div class="absolute inset-0 overflow-hidden">
                <div class="absolute inset-0 scale-110 blur-md opacity-20">
                    <img alt="" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} />
                </div>
                <div class="absolute inset-0 bg-gradient-to-b from-transparent via-(--bg-primary)/80 to-(--bg-primary)"></div>
            </div>
        },
        None => dom! { <span class="hidden" /> },
    };
    let cover_art = match covers.len() {
        0 => {
            dom! { <div class="w-full h-full flex items-center justify-center">{icon("list-music", "w-16 h-16 text-white/10")}</div> }
        }
        1 => {
            let src = covers[0].clone();
            dom! { <img alt="" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        _ => {
            let cells: Vec<DomNode> = covers
                .iter()
                .map(|src| {
                    let src = src.clone();
                    dom! { <div class="relative bg-[var(--bg-primary)]"><img alt="" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /></div> }
                })
                .collect();
            dom! { <div class="grid grid-cols-2 gap-0 w-full h-full">{..cells}</div> }
        }
    };

    let total: i64 = tracks.iter().map(|t| t.duration).sum();
    let track_total = detail.summary.track_count;
    let songs = prefs.format(move |l| song_count(l, track_total));
    let length = prefs.format(move |l| total_duration(l, total));
    let counts = if total > 0 {
        dom! {
            <div class="flex flex-wrap items-center gap-3 text-xs tabular-nums text-[var(--text-secondary)]">
                <span>{songs}</span>
                <span class="text-[var(--text-muted)]">"|"</span>
                <span>{length}</span>
            </div>
        }
    } else {
        dom! {
            <div class="flex flex-wrap items-center gap-3 text-xs tabular-nums text-[var(--text-secondary)]">
                <span>{songs}</span>
            </div>
        }
    };

    // The favourites keep their name.
    let title_view = if !is_owner || favorites {
        let title = playlist_name.clone();
        dom! { <h1 class="text-2xl md:text-4xl font-bold break-words mb-2">{title}</h1> }
    } else {
        editing.render_value(bind!(name, save_name, editing, playlist_name, prefs, |is_editing: bool| {
        if is_editing {
            let on_key = bind!(save_name, editing, |event: vertigo::KeyDownEvent| {
                match event.code.as_str() {
                    "Enter" => {
                        save_name();
                        true
                    }
                    "Escape" => {
                        editing.set(false);
                        true
                    }
                    _ => false,
                }
            });
            dom! {
                <input type="text" name="rename" autofocus="true" aria-label={prefs.text(Msg::PlaylistName)} value={name.clone()}
                    on_input={bind!(name, |v: String| name.set(v))} on_key_down={on_key}
                    class="text-2xl md:text-4xl lg:text-5xl font-bold text-white leading-tight tracking-tight bg-transparent border-b border-white/30 outline-none w-full" />
            }
        } else {
            let start = bind!(name, editing, playlist_name, |_| {
                name.set(playlist_name.clone());
                editing.set(true);
            });
            let title = playlist_name.clone();
            dom! {
                <h1 class="text-2xl md:text-4xl lg:text-5xl font-bold text-white leading-tight line-clamp-2 mb-2 tracking-tight cursor-text hover:underline hover:decoration-white/20 decoration-2 underline-offset-4"
                    on_click={start}>{title}</h1>
            }
        }
    }))
    };

    let play_button = if tracks.is_empty() {
        dom! { <span class="hidden" /> }
    } else {
        dom! {
            <button name="play-all" aria-label={play_label.clone()} title={play_label} on_click={play_all}
                class="h-12 w-12 rounded-lg bg-brand hover:bg-brand-hover hover:scale-105 flex items-center justify-center transition-all">
                {play_glyph}
            </button>
        }
    };
    let shuffle_button = if tracks.len() > 1 {
        dom! {
            <button title={prefs.text(Msg::ShufflePlay)} aria-label={prefs.text(Msg::ShufflePlay)} on_click={shuffle_play}
                class="h-8 w-8 rounded-lg hover:bg-white/10 flex items-center justify-center text-[var(--text-muted)] hover:text-white transition-all">
                {icon("shuffle", "w-5 h-5")}
            </button>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    let visibility_class = format!(
        "{ICON_BUTTON} {}",
        if is_public {
            "text-brand"
        } else {
            "text-[var(--text-muted)] hover:text-white/60"
        }
    );
    let visibility_title = prefs.text(if is_public {
        Msg::MakePrivate
    } else {
        Msg::MakePublic
    });
    let visibility_icon = if is_public {
        icon("globe", "w-5 h-5")
    } else {
        icon("lock", "w-5 h-5")
    };

    let kids = match id.parse() {
        Ok(playlist) => crate::kids_allow::chips(ctx, "playlist", playlist),
        Err(_) => dom! { <span class="hidden" /> },
    };
    let look = Look {
        source: Some(source.clone()),
        remove: is_owner.then(|| remove.clone()),
        arrange: is_owner.then(|| (arranging.clone(), arrange)),
        ..Look::default()
    };
    let arrange_button = if is_owner && tracks.len() > 1 {
        let toggle = bind!(arranging, |_| arranging.change(|on| *on = !*on));
        let pressed = arranging.map(|on| on.to_string());
        let label = arranging.map(|on| {
            if on {
                Msg::ArrangeDone
            } else {
                Msg::ArrangeTracks
            }
        });
        let locale = prefs.locale.clone();
        let label = vertigo::Computed::from(move |c| label.get(c).text(locale.get(c)).to_owned());
        dom! {
            <button type="button" name="arrange-tracks" aria-pressed={pressed} on_click={toggle}
                class="h-11 px-3 shrink-0 whitespace-nowrap rounded-lg flex items-center gap-2 text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:text-white">
                {icon("grip-vertical", "w-4 h-4")}{label}
            </button>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    let list = if tracks.is_empty() {
        dom! {
            <div class="relative overflow-hidden rounded-lg border-2 border-white/10 bg-gradient-to-br from-(--bg-secondary) to-(--bg-primary) p-12">
                <div class="absolute top-0 left-0 w-1 h-full bg-gradient-to-b from-brand to-brand-dark"></div>
                <div class="flex items-center gap-3 mb-8 pb-4 border-b border-white/10">
                    <div class="w-2 h-2 bg-brand"></div>
                    <span class="text-xs text-[var(--text-secondary)]">{prefs.text(Msg::EmptyPlaylist)}</span>
                </div>
                <div class="flex flex-col items-center text-center">
                    <div class="w-16 h-16 rounded-lg bg-white/5 border border-white/10 flex items-center justify-center mb-6">
                        {icon("list-music", "w-8 h-8 text-white/10")}
                    </div>
                    <h3 class="text-2xl font-bold tracking-tight text-white mb-2">{prefs.text(Msg::NoTracksYet)}</h3>
                    <p class="text-xs text-[var(--text-muted)]">{prefs.text(Msg::AddTracksToStart)}</p>
                </div>
            </div>
        }
    } else {
        dom! {
            <div class="w-full">
                <div class="flex items-start gap-3">
                    <div class="flex-1 min-w-0">{section_header(Kind::Playlist, prefs.text(Msg::TabTracks), tracks.len() as i64)}</div>
                    {arrange_button}
                </div>
                {track_rows(ctx, tracks.iter().map(Into::into).collect(), look)}
            </div>
        }
    };

    dom! {
        <div class="min-h-screen bg-gradient-to-b from-(--bg-primary) to-black section-stack">
            <div class="relative">
                {backdrop}
                <div class="relative page-shell pt-8 pb-6">
                    <a href={Route::Playlists.to_string()}
                        class="flex w-fit min-h-[44px] items-center gap-2 text-xs tabular-nums text-[var(--text-muted)] hover:text-white transition-colors mb-6">
                        {icon("arrow-left", "w-3.5 h-3.5")}
                        {prefs.text(Msg::NavPlaylists)}
                    </a>
                    {eyebrow(prefs.text(Msg::PlaylistEyebrow))}
                    <div class="flex items-end gap-6">
                        <div class="w-[140px] h-[140px] md:w-[192px] md:h-[192px] bg-[var(--bg-primary)] rounded-lg shrink-0 overflow-hidden relative border-2 border-white/10">
                            {cover_art}
                        </div>
                        <div class="flex-1 min-w-0 pb-1">
                            {title_view}
                            {counts}
                            {kids}
                        </div>
                    </div>
                    {message_view}
                </div>
            </div>
            <div class="relative page-shell py-4">
                <div class="flex items-center gap-4">
                    {play_button}
                    {shuffle_button}
                    <div class="flex-1"></div>
                    <button type="button" name="toggle-hidden" aria-pressed={is_hidden.to_string()} title={hidden_label.clone()} aria-label={hidden_label} on_click={toggle_hidden} disabled={flag(busy.to_computed())}
                        class="h-11 w-11 rounded-lg flex items-center justify-center text-[var(--text-muted)] hover:bg-white/10">
                        {icon(if is_hidden { "eye" } else { "eye-off" }, "w-5 h-5")}
                    </button>
                    {if is_owner && !favorites { dom! { <div class="flex gap-4">
                    <button disabled={flag(busy.to_computed())} name="toggle-public" class={visibility_class} title={visibility_title.clone()} aria-label={visibility_title} on_click={toggle_public}>
                        {visibility_icon}
                    </button>
                    <button disabled={flag(busy.to_computed())} name="delete-playlist" title={prefs.text(Msg::DeletePlaylist)} aria-label={prefs.text(Msg::DeletePlaylist)} on_click={ask}
                        class="h-8 w-8 rounded-lg flex items-center justify-center text-[var(--text-muted)] hover:text-danger-light transition-all">
                        {icon("trash-2", "w-5 h-5")}
                    </button>
                    </div> } } else { dom! { <span class="hidden" /> } }}
                </div>
            </div>
            <div class="relative page-shell pb-32">{list}</div>
            {dialog}
        </div>
    }
}
