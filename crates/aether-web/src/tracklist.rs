//! The one track row of every list: collection, album, playlist, mix and search (D-421). It shows the cover
//! (or the number, on an album), title, artist, album, length and the heart; everything else is in the row's
//! "more" menu, a sheet on a phone and a small window beside the button on a desktop. Playing a row queues
//! the whole list from it. The album page and the full player reuse the playlist picker
//! ([`playlist_picker`], [`track_picker`]).

use std::rc::Rc;

use aether_api_types::library::Track;
use aether_api_types::playback_state::QueueItem;
use aether_api_types::playlists::{AddItems, AddItemsResponse, PlaylistListEntry};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::i18n::{Locale, Msg, added_to_playlist};
use crate::icons::icon;
use crate::player::queue_item;
use crate::quality;
use crate::route::Route;
use crate::ui::{Ctx, cover_url, format_time, resource_view, rows_box};

/// What takes the place of a row's heart and menu while its list is being arranged (a playlist).
pub type RowExtra = Rc<dyn Fn(usize, &QueueItem) -> DomNode>;

/// One song of a list: what it queues, its number on the album and the source file's format and bit rate.
pub struct Row {
    pub item: QueueItem,
    pub number: Option<i32>,
    pub quality: Option<(Option<String>, Option<i32>)>,
}

impl From<&Track> for Row {
    fn from(t: &Track) -> Self {
        Row {
            item: queue_item(t),
            number: t.track_number.or(t.track_no),
            quality: Some((t.codec.clone(), t.bitrate)),
        }
    }
}

/// How one page's list differs from the others.
#[derive(Default)]
pub struct Look {
    pub source: Option<crate::player::QueueSource>,
    /// An album's own page: the song's number instead of its cover, and no album.
    pub on_album: bool,
    /// Nodes before the row at each index (the album's discs).
    pub headers: Vec<(usize, DomNode)>,
    /// Administrators may delete the song from the library here.
    pub deletable: bool,
    /// "Remove from playlist" of the row at an index.
    pub remove: Option<Rc<dyn Fn(usize)>>,
    /// While true the rows show `RowExtra` instead of the heart and the menu.
    pub arrange: Option<(Value<bool>, RowExtra)>,
}

fn token(ctx: &Ctx) -> Option<String> {
    ctx.session.media_token()
}

#[derive(Default)]
struct RowTap {
    previous: Option<u64>,
}

impl RowTap {
    /// Whether this tap plays: the second of a pair, or any one on a touch screen, where a double tap
    /// zooms the page and nothing says to try one.
    fn tap(&mut self, now: u64, pointer: bool, modified: bool, touch: bool) -> bool {
        if !pointer || modified {
            self.previous = None;
            return false;
        }
        if touch {
            return true;
        }
        let paired = self
            .previous
            .take()
            .is_some_and(|then| now.checked_sub(then).is_some_and(|elapsed| elapsed <= 300));
        if !paired {
            self.previous = Some(now);
        }
        paired
    }
}

fn is_touch() -> bool {
    matches!(
        crate::ui::bridge("touch", Vec::new()),
        vertigo::JsJson::True
    )
}

/// Each mounted row owns its tap pair; controls stop propagation before reaching it.
fn row_play(play: Rc<dyn Fn()>) -> impl Fn(vertigo::ClickEvent) + 'static {
    let taps = std::cell::RefCell::new(RowTap::default());
    move |event| {
        if taps.borrow_mut().tap(
            get_driver().utc_now(),
            event.position.is_some(),
            event.alt_key || event.ctrl_key || event.shift_key || event.meta_key,
            is_touch(),
        ) {
            play();
        }
    }
}

fn stop_row_tap(event: vertigo::ClickEvent) {
    event.stop_propagation();
}

/// Plays the list from row `i`. On a touch screen the playing row pauses instead of starting over.
fn play_from(
    ctx: &Ctx,
    items: &Rc<Vec<QueueItem>>,
    i: usize,
    source: Option<crate::player::QueueSource>,
) -> Rc<dyn Fn()> {
    Rc::new(bind!(ctx, items, || {
        let (current, _) = vertigo::transaction(|c| ctx.player.now_playing().get(c));
        if current.as_deref() == Some(items[i].id.as_str()) && is_touch() {
            ctx.player.toggle();
        } else if let Some(source) = source.as_ref() {
            ctx.player
                .replace_source_at(source.clone(), (*items).clone(), i);
        } else {
            ctx.player.play_queue((*items).clone(), i);
        }
    }))
}

/// `(this row is the current track, it is playing)`.
fn state_of(ctx: &Ctx, id: String) -> Computed<(bool, bool)> {
    ctx.player
        .now_playing()
        .map(move |(current, playing)| (current.as_deref() == Some(id.as_str()), playing))
}

/// The message after adding `track` to the playlist called `name`.
pub fn add_message(locale: Locale, name: &str, answer: &AddItemsResponse) -> String {
    added_to_playlist(locale, name, answer.added > 0)
}

/// The button that opens a [`playlist_picker`].
pub struct PickerButton {
    pub class: &'static str,
    pub icon: &'static str,
    pub icon_class: &'static str,
    pub label: Msg,
    pub testid: &'static str,
    /// Where the list opens: under the button's right edge (rows) or its left edge.
    pub menu_side: &'static str,
    /// While true the button does nothing (an add is in flight).
    pub disabled: Computed<bool>,
}

/// Called with the picked playlist's `(id, name)` and a handle that closes the list.
pub type OnPick = Rc<dyn Fn(String, String, Rc<dyn Fn()>)>;

/// The user's own playlists as buttons (`GET /api/playlists?limit=100`); picking one calls `on_pick`.
fn playlist_list(ctx: &Ctx, close: Rc<dyn Fn()>, on_pick: OnPick) -> DomNode {
    let resource = load(bind!(ctx, async move {
        ctx.client
            .get::<Vec<PlaylistListEntry>>("/api/playlists?limit=100")
            .await
    }));
    resource_view(
        &ctx.prefs,
        resource,
        bind!(ctx, close, on_pick, |lists: Rc<Vec<PlaylistListEntry>>| {
            let buttons: Vec<DomNode> = lists
                .iter()
                .filter(|p| p.summary.is_owner && !p.summary.is_hidden)
                .map(|p| {
                    let name = crate::favorites::playlist_name(
                        p.summary.playlist.is_favorites,
                        &p.summary.playlist.name,
                        vertigo::transaction(|c| ctx.prefs.locale.get(c)),
                    );
                    let id = p.summary.playlist.id.to_string();
                    let pick = bind!(close, on_pick, name, id, |_| {
                        on_pick(id.clone(), name.clone(), close.clone());
                    });
                    dom! {
                        <button name="pick-playlist" on_click={pick}
                            class="block w-full text-left px-3 py-2 rounded-md text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/10 truncate">
                            {name}
                        </button>
                    }
                })
                .collect();
            if buttons.is_empty() {
                return dom! {
                    <span class="block px-3 py-2 text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NoPlaylistsPicker)}</span>
                };
            }
            rows_box(buttons)
        }),
    )
}

/// A button that opens the list of the user's playlists (`GET /api/playlists?limit=100`); picking one calls
/// `on_pick`. Shared by the track rows and the album page, so both offer the same list.
pub fn playlist_picker(ctx: &Ctx, button: PickerButton, on_pick: OnPick) -> DomNode {
    let open = Value::new(false);
    let toggle = bind!(open, |_| open.change(|o| *o = !*o));
    let menu_class = format!(
        "absolute {} top-full mt-1 z-(--z-dropdown) w-56 max-h-64 overflow-y-auto rounded-lg border border-white/10 bg-[var(--bg-hover)] p-1 shadow-xl",
        button.menu_side
    );
    let picker = open.render_value(bind!(ctx, open, on_pick, menu_class, |is_open: bool| {
        if !is_open {
            return dom! { <span /> };
        }
        let inner = playlist_list(
            &ctx,
            Rc::new(bind!(open, || open.set(false))),
            on_pick.clone(),
        );
        dom! {
            <div class={menu_class.clone()} data-testid="playlist-picker">
                {inner}
            </div>
        }
    }));
    let disabled = button.disabled.clone();
    let toggle = move |e| {
        if !vertigo::transaction(|c| disabled.get(c)) {
            toggle(e);
        }
    };
    let aria_disabled = button.disabled.map(|d| d.to_string());
    let icon_node = icon(button.icon, button.icon_class);
    dom! {
        <div class="relative" on_click={stop_row_tap}>
            <button type="button" name="add-to-playlist" data-testid={button.testid} class={button.class}
                aria-disabled={aria_disabled}
                title={ctx.prefs.text(button.label)} aria-label={ctx.prefs.text(button.label)} on_click={toggle}>
                {icon_node}
            </button>
            {picker}
        </div>
    }
}

/// Picking a playlist adds the track to it.
fn add_track(ctx: &Ctx, track_id: String) -> OnPick {
    Rc::new(bind!(
        ctx,
        track_id,
        |id: String, name: String, close: Rc<dyn Fn()>| {
            get_driver().spawn(bind!(ctx, track_id, async move {
                let body = AddItems::one(track_id);
                let result = ctx
                    .client
                    .post::<_, AddItemsResponse>(&format!("/api/playlists/{id}/items"), &body)
                    .await;
                ctx.notify(match result {
                    Ok(answer) => add_message(ctx.prefs.current(), &name, &answer),
                    Err(err) => err.message,
                });
                ctx.playlists_rev.change(|n| *n += 1);
                close();
            }));
        }
    ))
}

/// The full player's "add to playlist" button for a library track.
pub fn track_picker(ctx: &Ctx, track_id: String, button_class: &'static str) -> DomNode {
    let button = PickerButton {
        class: button_class,
        icon: "plus",
        icon_class: "w-5 h-5",
        label: Msg::AddToPlaylist,
        testid: "track-add-to-playlist",
        menu_side: "right-0",
        disabled: Value::new(false).to_computed(),
    };
    playlist_picker(ctx, button, add_track(ctx, track_id))
}

fn cover_image(ctx: &Ctx, item: &QueueItem) -> DomNode {
    let art = item.album.as_ref().and_then(|a| a.cover_art.as_deref());
    match cover_url(art.unwrap_or_default(), 80, token(ctx).as_deref()) {
        Some(src) => {
            dom! { <img alt="" loading="lazy" decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        None => icon("music", "w-4 h-4 text-[var(--text-muted)]"),
    }
}

/// The source file's format and bit rate (D-316); `data-testid="track-quality"`.
fn quality_badge(ctx: &Ctx, (format, kbps): &(Option<String>, Option<i32>)) -> DomNode {
    let (format, kbps) = (format.clone(), *kbps);
    let text = ctx
        .prefs
        .format(move |l| quality::label(l, format.as_deref(), kbps));
    let hint = ctx.prefs.format(quality::source_hint);
    dom! {
        <span data-testid="track-quality" title={hint}
            class="shrink-0 text-micro tabular-nums font-medium whitespace-nowrap text-[var(--text-muted)] border border-white/10 rounded px-1.5 py-px">{text}</span>
    }
}

/// The rows' grid columns: `cover, title, artist | album | heart, length, menu` from `md` up.
fn row_grid(on_album: bool) -> &'static str {
    if on_album {
        "grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 px-2 md:px-3"
    } else {
        "grid grid-cols-[minmax(0,1fr)_auto] md:grid-cols-[minmax(0,2fr)_minmax(0,1fr)_auto] items-center gap-3 px-2 md:px-3"
    }
}

const LINK: &str = "hover:underline hover:text-white touch:pointer-events-none";

/// A page's songs.
pub fn track_rows(ctx: &Ctx, songs: Vec<Row>, look: Look) -> DomNode {
    let grid = row_grid(look.on_album);
    let items = Rc::new(songs.iter().map(|r| r.item.clone()).collect::<Vec<_>>());
    let menu: Value<Option<usize>> = Value::new(None);
    let arranging = match &look.arrange {
        Some((on, _)) => on.to_computed(),
        None => Value::new(false).to_computed(),
    };
    let extra = look.arrange.map(|(_, extra)| extra);
    let rows: Vec<DomNode> = songs
        .iter()
        .enumerate()
        .map(|(i, song)| {
            let item = &song.item;
            let state = state_of(ctx, item.id.clone());
            let row_class = state.map(move |(current, _)| {
                format!(
                    "{grid} py-1.5 rounded-lg transition-colors duration-150 group cursor-pointer touch-manipulation {}",
                    if current { "bg-brand/10" } else { "hover:bg-white/5" }
                )
            });
            let title_class = state.map(|(current, _)| {
                format!(
                    "text-sm font-semibold truncate {}",
                    if current { "text-brand" } else { "text-white" }
                )
            });
            let start = play_from(ctx, &items, i, look.source.clone());
            let row_tap = row_play(start.clone());
            let play = move |event: vertigo::ClickEvent| {
                event.stop_propagation();
                start();
            };
            let lead = if look.on_album {
                let number = song.number.map(|n| n.to_string()).unwrap_or_default();
                dom! { <span class="text-sm tabular-nums text-[var(--text-muted)]">{number}</span> }
            } else {
                cover_image(ctx, item)
            };
            // Over the cover or the number: what plays, and what a click does.
            let on_album = look.on_album;
            let playing = state.render_value(move |(current, playing)| {
                if !current {
                    return dom! { <span class="hidden" /> };
                }
                let ground = if on_album { "bg-[var(--bg-hover)]" } else { "night bg-black/60" };
                dom! {
                    <span class={format!("absolute inset-0 flex items-center justify-center {ground}")}>
                        {icon(if playing { "audio-lines" } else { "pause" }, "w-4 h-4 text-brand")}
                    </span>
                }
            });
            let hover_ground = if on_album { "bg-[var(--bg-hover)]" } else { "night bg-black/60" };
            let lead_class = if on_album {
                "group/play relative w-9 h-10 shrink-0 flex items-center justify-center rounded overflow-hidden"
            } else {
                "group/play relative w-11 h-11 shrink-0 flex items-center justify-center rounded overflow-hidden bg-(--bg-tertiary)"
            };
            let artist = match &item.artist {
                Some(a) => {
                    let href = Route::Artist { id: a.id.clone() }.to_string();
                    dom! { <a on_click={stop_row_tap} class={LINK} href={href}>{a.name.clone()}</a> }
                }
                None => dom! { <span /> },
            };
            let album = match &item.album {
                Some(a) if !on_album => {
                    let href = Route::Album { id: a.id.clone() }.to_string();
                    dom! {
                        <p class="hidden md:block min-w-0 text-sm text-[var(--text-secondary)] truncate">
                            <a on_click={stop_row_tap} class={LINK} href={href}>{a.title.clone()}</a>
                        </p>
                    }
                }
                _ => dom! { <span class="hidden" /> },
            };
            let badge = match &song.quality {
                Some(q) => dom! { <div class="hidden md:block shrink-0">{quality_badge(ctx, q)}</div> },
                None => dom! { <span class="hidden" /> },
            };
            let length = format_time(item.duration);
            let short = format!(" · {length}");
            let tail = arranging.render_value(bind!(ctx, item, extra, menu, |on: bool| {
                if let Some(extra) = extra.as_ref().filter(|_| on) {
                    return extra(i, &item);
                }
                let heart = crate::favorites::heart(
                    &ctx,
                    Value::new(Some(item.id.clone())).to_computed(),
                    "row",
                );
                let open = bind!(menu, |_| menu.set(Some(i)));
                let expanded = menu.map(move |m| (m == Some(i)).to_string());
                dom! {
                    <div class="contents">
                        {heart}
                        <span class="hidden md:block text-sm tabular-nums text-[var(--text-secondary)] w-12 text-right">{length.clone()}</span>
                        <button type="button" name="row-menu" aria-haspopup="dialog" aria-expanded={expanded}
                            aria-label={ctx.prefs.text(Msg::RowMenu)} title={ctx.prefs.text(Msg::RowMenu)} on_click={open}
                            class="w-10 h-10 flex items-center justify-center rounded-lg text-[var(--text-muted)] hover:text-white hover:bg-white/10">
                            {icon("ellipsis", "w-5 h-5")}
                        </button>
                    </div>
                }
            }));
            dom! {
                <div data-track-row="true" data-track-index={i.to_string()} on_click={row_tap} class={row_class}>
                    <div class="flex items-center gap-3 min-w-0">
                        <button type="button" class={lead_class} aria-label={ctx.prefs.text(Msg::Play)} title={ctx.prefs.text(Msg::Play)} on_click={play}>
                            {lead}
                            {playing}
                            <span class={format!("absolute inset-0 hidden group-hover:flex group-focus-visible/play:flex items-center justify-center {hover_ground}")}>
                                {icon("play", "w-4 h-4 text-white fill-current")}
                            </span>
                        </button>
                        <div class="min-w-0">
                            <p class={title_class}>{item.title.clone()}</p>
                            <div class="flex items-center gap-2 min-w-0">
                                <p class="text-xs tabular-nums text-[var(--text-secondary)] truncate">{artist}<span class="md:hidden">{short}</span></p>
                                {badge}
                            </div>
                        </div>
                    </div>
                    {album}
                    <div class="flex items-center md:gap-1" on_click={stop_row_tap}>{tail}</div>
                </div>
            }
        })
        .collect();
    let picked: crate::library_delete::Picked = Value::new(None);
    let can_delete = if look.deletable {
        ctx.is_admin()
    } else {
        Value::new(false).to_computed()
    };
    let songs = Rc::new(songs);
    let remove = look.remove;
    let menu_view = menu.render_value(bind!(ctx, menu, picked, |open: Option<usize>| {
        match open.and_then(|i| songs.get(i).map(|song| (i, song))) {
            Some((i, song)) => row_menu(
                &ctx,
                song,
                &menu,
                look.on_album,
                remove.as_ref().map(|r| {
                    let r = r.clone();
                    Rc::new(move || r(i)) as Rc<dyn Fn()>
                }),
                &can_delete,
                &picked,
            ),
            None => dom! { <span class="hidden" /> },
        }
    }));
    dom! {
        <div>
            <div class="space-y-0.5">{..with_headers(rows, look.headers)}</div>
            {menu_view}
            {crate::library_delete::dialog_host(ctx, &picked)}
        </div>
    }
}

const MENU_ITEM: &str = "w-full min-h-11 flex items-center gap-3 px-3 rounded-lg text-left text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/10 transition-colors";
const MENU_DANGER: &str = "w-full min-h-11 flex items-center gap-3 px-3 rounded-lg text-left text-sm text-danger-light hover:bg-danger/10 transition-colors";

/// Everything a row does besides playing and the heart. `bridge.js` puts it beside its button on a desktop.
fn row_menu(
    ctx: &Ctx,
    song: &Row,
    menu: &Value<Option<usize>>,
    on_album: bool,
    remove: Option<Rc<dyn Fn()>>,
    can_delete: &Computed<bool>,
    picked: &crate::library_delete::Picked,
) -> DomNode {
    let item = song.item.clone();
    let picking = Value::new(false);
    let close = bind!(menu, |_: vertigo::ClickEvent| menu.set(None));
    let on_key = bind!(menu, |event: vertigo::KeyDownEvent| {
        let closes = event.key == "Escape";
        if closes {
            menu.set(None);
        }
        closes
    });
    let entry = |name: &'static str,
                 glyph: &'static str,
                 label: Msg,
                 class: &'static str,
                 run: Rc<dyn Fn()>| {
        dom! {
            <button type="button" name={name} class={class} on_click={move |_| run()}>
                {icon(glyph, "w-5 h-5 shrink-0")}{ctx.prefs.text(label)}
            </button>
        }
    };
    let queue = entry(
        "add-to-queue",
        "list-plus",
        Msg::AddToQueue,
        MENU_ITEM,
        Rc::new(bind!(ctx, menu, item, || {
            menu.set(None);
            ctx.player.enqueue(item.clone());
            ctx.notify(crate::i18n::added_to_queue(
                ctx.prefs.current(),
                &item.title,
            ));
        })),
    );
    let add = entry(
        "add-to-playlist",
        "plus",
        Msg::AddToPlaylist,
        MENU_ITEM,
        Rc::new(bind!(picking, || picking.set(true))),
    );
    let link = |href: Option<String>, glyph: &'static str, label: Msg| match href {
        Some(href) => dom! {
            <a class={MENU_ITEM} href={href} on_click={close.clone()}>
                {icon(glyph, "w-5 h-5 shrink-0")}{ctx.prefs.text(label)}
            </a>
        },
        None => dom! { <span class="hidden" /> },
    };
    let artist = link(
        item.artist
            .as_ref()
            .map(|a| Route::Artist { id: a.id.clone() }.to_string()),
        "user",
        Msg::GoToArtist,
    );
    let album = link(
        item.album
            .as_ref()
            .filter(|_| !on_album)
            .map(|a| Route::Album { id: a.id.clone() }.to_string()),
        "library",
        Msg::GoToAlbum,
    );
    let remove = match remove {
        Some(run) => entry(
            "remove-track",
            "x",
            Msg::RemoveFromPlaylist,
            MENU_ITEM,
            Rc::new(bind!(menu, || {
                menu.set(None);
                run();
            })),
        ),
        None => dom! { <span class="hidden" /> },
    };
    let delete_item = Rc::new(crate::library_delete::Item {
        kind: crate::library_delete::Kind::Track,
        id: item.id.clone(),
        title: item.title.clone(),
    });
    let trash = can_delete.render_value(bind!(ctx, menu, picked, |allowed: bool| {
        if !allowed {
            return dom! { <span class="hidden" /> };
        }
        let ask = bind!(menu, picked, delete_item, |_| {
            menu.set(None);
            picked.set(Some(delete_item.clone()));
        });
        dom! {
            <button type="button" name="delete-track" data-testid="library-delete" class={MENU_DANGER} on_click={ask}>
                {icon("trash-2", "w-5 h-5 shrink-0")}{ctx.prefs.text(Msg::DeleteTrackTitle)}
            </button>
        }
    }));
    let actions_class = picking.map(|p| if p { "hidden" } else { "block" }.to_owned());
    let lists = picking.render_value(bind!(ctx, menu, item, |on: bool| {
        if !on {
            return dom! { <span class="hidden" /> };
        }
        let lists = playlist_list(
            &ctx,
            Rc::new(bind!(menu, || menu.set(None))),
            add_track(&ctx, item.id.clone()),
        );
        dom! {
            <div data-testid="playlist-picker">
                <p class="px-3 py-2 text-xs font-semibold text-[var(--text-muted)]">{ctx.prefs.text(Msg::AddToPlaylist)}</p>
                {lists}
            </div>
        }
    }));
    let quality = match &song.quality {
        Some(q) => quality_badge(ctx, q),
        None => dom! { <span class="hidden" /> },
    };
    let artist_name = item
        .artist
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_default();
    crate::ui::bridge_after_paint("placeMenu", Vec::new());
    dom! {
        <div class="fixed inset-0 z-(--z-modal)" on_key_down={on_key}>
            <div class="absolute inset-0 bg-black/60 min-[1025px]:bg-transparent" on_click={close.clone()}></div>
            <div role="dialog" aria-modal="true" aria-label={item.title.clone()} data-testid="row-menu"
                class="absolute overflow-y-auto overscroll-contain bg-[var(--bg-secondary)] border-white/10 p-2 max-[1024px]:inset-x-0 max-[1024px]:bottom-0 max-[1024px]:mx-auto max-[1024px]:max-w-xl max-[1024px]:max-h-[85vh] max-[1024px]:rounded-t-2xl max-[1024px]:border-t max-[1024px]:animate-panel-up max-[1024px]:pb-[max(1rem,env(safe-area-inset-bottom))] min-[1025px]:w-64 min-[1025px]:max-h-96 min-[1025px]:rounded-xl min-[1025px]:border min-[1025px]:shadow-2xl min-[1025px]:opacity-0">
                <div class="flex items-center gap-3 px-3 py-2 mb-1 border-b border-white/10 min-[1025px]:hidden">
                    <div class="relative w-11 h-11 shrink-0 rounded overflow-hidden flex items-center justify-center bg-(--bg-tertiary)">{cover_image(ctx, &item)}</div>
                    <div class="min-w-0 flex-1">
                        <p class="text-sm font-semibold text-white truncate">{item.title.clone()}</p>
                        <p class="text-xs text-[var(--text-secondary)] truncate">{artist_name}</p>
                    </div>
                    {quality}
                </div>
                <div class={actions_class}>{queue}{add}{artist}{album}{remove}{trash}</div>
                {lists}
            </div>
        </div>
    }
}

/// `rows` with each header placed before its row index (headers past the end go last).
fn with_headers<T>(rows: Vec<T>, headers: Vec<(usize, T)>) -> Vec<T> {
    let mut headers = headers.into_iter().peekable();
    let mut out = Vec::with_capacity(rows.len());
    for (i, row) in rows.into_iter().enumerate() {
        while let Some(header) = headers.next_if(|(at, _)| *at <= i) {
            out.push(header.1);
        }
        out.push(row);
    }
    out.extend(headers.map(|(_, header)| header));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_plays_only_on_the_second_pointer_tap_within_300_ms() {
        let mut row = RowTap::default();
        assert!(!row.tap(1000, true, false, false));
        assert!(row.tap(1300, true, false, false));
        assert!(
            !row.tap(1400, true, false, false),
            "a triple tap must not play twice"
        );
        assert!(
            !row.tap(1800, true, false, false),
            "late tap starts a new pair"
        );
        assert!(row.tap(1900, true, false, false));
    }

    #[test]
    fn modified_keyboard_or_backwards_taps_never_complete_a_pair() {
        let mut row = RowTap::default();
        assert!(!row.tap(1000, true, false, false));
        assert!(!row.tap(1100, true, true, false));
        assert!(!row.tap(1200, true, false, false));
        assert!(!row.tap(1250, false, false, false));
        assert!(!row.tap(1300, true, false, false));
        assert!(!row.tap(1200, true, false, false));
    }

    #[test]
    fn one_tap_plays_on_a_touch_screen() {
        let mut row = RowTap::default();
        assert!(row.tap(1000, true, false, true));
        assert!(row.tap(5000, true, false, true));
        assert!(
            !row.tap(6000, false, false, true),
            "the keyboard has the button"
        );
    }

    #[test]
    fn taps_on_different_rows_do_not_form_a_pair() {
        let (mut a, mut b) = (RowTap::default(), RowTap::default());
        assert!(!a.tap(1000, true, false, false));
        assert!(!b.tap(1100, true, false, false));
    }

    fn answer(added: i64) -> AddItemsResponse {
        AddItemsResponse {
            added,
            duplicated: added == 0,
            duplicates: i64::from(added == 0),
            rejected: vec![],
        }
    }

    #[test]
    fn an_album_page_has_no_album_column() {
        assert!(row_grid(false).contains("md:grid-cols-"));
        assert!(!row_grid(true).contains("md:grid-cols-"));
    }

    #[test]
    fn headers_go_before_their_rows() {
        let rows = vec!["r0", "r1", "r2", "r3"];
        assert_eq!(
            with_headers(rows.clone(), vec![(0, "d1"), (2, "d2")]),
            ["d1", "r0", "r1", "d2", "r2", "r3"]
        );
        assert_eq!(with_headers(rows.clone(), vec![]), rows);
        assert_eq!(with_headers(vec!["r0"], vec![(5, "late")]), ["r0", "late"]);
    }

    #[test]
    fn message_tells_added_from_duplicate() {
        assert_eq!(add_message(Locale::En, "Road", &answer(1)), "Added to Road");
        assert_eq!(
            add_message(Locale::En, "Road", &answer(0)),
            "Already in Road"
        );
        assert_eq!(
            add_message(Locale::Pl, "Road", &answer(0)),
            "Ten utwór jest już na playliście „Road”"
        );
    }
}
