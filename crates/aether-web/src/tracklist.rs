//! The track rows shared by the tracks, search and playlist pages. Three looks, one behaviour: play (queues
//! the whole visible list from that row), add to the queue, add to a playlist (a picker listing the user's
//! playlists), plus per-page extras (the playlist page adds "Remove"). The album page reuses the playlist picker
//! ([`playlist_picker`]) for its whole-album add.

use std::rc::Rc;

use aether_api_types::library::Track;
use aether_api_types::playlists::{AddItems, AddItemsResponse, PlaylistListEntry};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::i18n::{Locale, Msg, added_to_playlist};
use crate::icons::icon;
use crate::player::queue_item;
use crate::quality;
use crate::route::Route;
use crate::ui::{Ctx, cover_url, format_time, resource_view, rows_box};

/// Extra per-row controls (the playlist page adds "Remove").
pub type RowExtra = Rc<dyn Fn(usize, &Track) -> DomNode>;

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

/// Each mounted row owns its tap pair; controls stop propagation before reaching it.
fn row_play(
    ctx: &Ctx,
    tracks: &Rc<Vec<Track>>,
    i: usize,
    source: Option<crate::player::QueueSource>,
) -> impl Fn(vertigo::ClickEvent) + 'static {
    let taps = std::cell::RefCell::new(RowTap::default());
    let play = play_from(ctx, tracks, i, source);
    let (player, id) = (ctx.player.clone(), tracks[i].id.to_string());
    move |event| {
        let touch = matches!(
            crate::ui::bridge("touch", Vec::new()),
            vertigo::JsJson::True
        );
        if taps.borrow_mut().tap(
            get_driver().utc_now(),
            event.position.is_some(),
            event.alt_key || event.ctrl_key || event.shift_key || event.meta_key,
            touch,
        ) {
            let (current, _) = vertigo::transaction(|c| player.now_playing().get(c));
            if touch && current.as_deref() == Some(id.as_str()) {
                // A tap on the playing row pauses it instead of starting it over.
                player.toggle();
            } else {
                play(event);
            }
        }
    }
}

fn stop_row_tap(event: vertigo::ClickEvent) {
    event.stop_propagation();
}

fn play_from(
    ctx: &Ctx,
    tracks: &Rc<Vec<Track>>,
    i: usize,
    source: Option<crate::player::QueueSource>,
) -> impl Fn(vertigo::ClickEvent) + 'static {
    let (ctx, tracks) = (ctx.clone(), tracks.clone());
    move |event| {
        event.stop_propagation();
        let queue = tracks.iter().map(queue_item).collect();
        if let Some(source) = source.as_ref() {
            ctx.player.replace_source_at(source.clone(), queue, i);
        } else {
            ctx.player.play_queue(queue, i);
        }
    }
}

/// `(this row is the current track, it is playing)`.
fn state_of(ctx: &Ctx, id: String) -> Computed<(bool, bool)> {
    ctx.player
        .now_playing()
        .map(move |(current, playing)| (current.as_deref() == Some(id.as_str()), playing))
}

fn queue_button(ctx: &Ctx, track: &Track, class: &'static str) -> DomNode {
    let (ctx, track) = (ctx.clone(), track.clone());
    let ctx_label = ctx.prefs.text(crate::i18n::Msg::AddToQueue);
    let ctx_hint = ctx.prefs.text(crate::i18n::Msg::AddToQueue);
    let add = move |event: vertigo::ClickEvent| {
        event.stop_propagation();
        ctx.player.enqueue(queue_item(&track));
        ctx.notify(crate::i18n::added_to_queue(
            ctx.prefs.current(),
            &track.title,
        ));
    };
    dom! {
        <button class={class} title={ctx_hint} aria-label={ctx_label} on_click={add}>
            {icon("list-plus", "w-4 h-4")}
        </button>
    }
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
        let resource = load(bind!(ctx, async move {
            ctx.client
                .get::<Vec<PlaylistListEntry>>("/api/playlists?limit=100")
                .await
        }));
        let inner = resource_view(
            &ctx.prefs,
            resource,
            bind!(ctx, open, on_pick, |lists: Rc<Vec<PlaylistListEntry>>| {
                if !lists.iter().any(|p| p.summary.is_owner && !p.summary.is_hidden) {
                    return dom! {
                        <span class="block px-3 py-2 text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NoPlaylistsPicker)}</span>
                    };
                }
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
                        let pick = bind!(open, on_pick, name, id, |_| {
                            let close: Rc<dyn Fn()> = Rc::new(bind!(open, || open.set(false)));
                            on_pick(id.clone(), name.clone(), close);
                        });
                        dom! {
                            <button name="pick-playlist" on_click={pick}
                                class="block w-full text-left px-3 py-2 rounded-md text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/10 truncate">
                                {name}
                            </button>
                        }
                    })
                    .collect();
                rows_box(buttons)
            }),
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

/// A row's button: picking a playlist adds the track to it.
fn add_to_playlist(ctx: &Ctx, track_id: String, button_class: &'static str) -> DomNode {
    let on_pick: OnPick = Rc::new(bind!(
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
    ));
    let button = PickerButton {
        class: button_class,
        icon: "plus",
        icon_class: "w-4 h-4",
        label: Msg::AddToPlaylist,
        testid: "track-add-to-playlist",
        menu_side: "right-0",
        disabled: Value::new(false).to_computed(),
    };
    playlist_picker(ctx, button, on_pick)
}

fn cover_box(ctx: &Ctx, t: &Track, size: u32, class: &'static str) -> DomNode {
    let inner = match cover_url(
        t.album.cover_art.as_deref().unwrap_or_default(),
        size,
        token(ctx).as_deref(),
    ) {
        Some(src) => {
            let alt = t.title.clone();
            dom! { <img alt={alt} loading="lazy" decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        None => icon("music", "w-4 h-4 text-[var(--text-muted)]"),
    };
    dom! { <div class={class}>{inner}</div> }
}

/// The source file's format and bit rate (D316), on every row; `data-testid="track-quality"`.
fn quality_badge(ctx: &Ctx, t: &Track) -> DomNode {
    let (format, kbps) = (t.codec.clone(), t.bitrate);
    let text = ctx
        .prefs
        .format(move |l| quality::label(l, format.as_deref(), kbps));
    let hint = ctx.prefs.format(quality::source_hint);
    dom! {
        <span data-testid="track-quality" title={hint}
            class="shrink-0 text-micro tabular-nums font-medium whitespace-nowrap text-[var(--text-muted)] border border-white/10 rounded px-1.5 py-px">{text}</span>
    }
}

/// The library rows' grid columns: `# | title | album | actions` from `md` up, or without the album column.
fn row_grid(album_column: bool) -> &'static str {
    if album_column {
        "grid grid-cols-[auto_1fr_auto] md:grid-cols-[auto_1fr_1fr_auto]"
    } else {
        "grid grid-cols-[auto_1fr_auto]"
    }
}

/// Upstream `TracksList`'s trash button (shown on hover like the other row actions).
const ROW_DELETE: &str = "w-10 h-10 rounded-lg flex items-center justify-center text-[var(--text-secondary)] hover:text-danger hover:bg-danger/10 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-all duration-150 border border-transparent hover:border-danger/30 touch-reveal";

const ROW_ACTION: &str = "w-10 h-10 rounded-lg flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-white/10 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-all duration-150 border border-transparent hover:border-white/20";

/// The collection page's rows: `# | cover, title, artist | album | actions, duration`.
pub fn library_rows(ctx: &Ctx, tracks: Vec<Track>) -> DomNode {
    library_rows_with(ctx, tracks, Vec::new(), true, None, true)
}

/// [`library_rows`] with section headers (the album page's discs): each `(index, node)` goes before row
/// `index`; `album_column` false leaves out the album column (the album page, where every row has the same
/// album). Playing a row still queues the whole list from that row.
pub fn library_rows_with(
    ctx: &Ctx,
    tracks: Vec<Track>,
    headers: Vec<(usize, DomNode)>,
    album_column: bool,
    source: Option<crate::player::QueueSource>,
    deletable: bool,
) -> DomNode {
    let grid = row_grid(album_column);
    let admin = deletable.then(|| ctx.is_admin());
    let picked: crate::library_delete::Picked = vertigo::Value::new(None);
    let tracks = Rc::new(tracks);
    let rows: Vec<DomNode> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let state = state_of(ctx, t.id.to_string());
            let row_class = state.map(move |(current, _)| {
                format!(
                    "{grid} items-center gap-3 px-4 py-3 rounded-lg border-2 transition-all duration-200 group cursor-pointer touch-manipulation animate-rise {}",
                    if current {
                        "bg-brand/10 border-brand/30"
                    } else {
                        "bg-[var(--bg-primary)] border-white/5 hover:border-brand/30 hover:bg-brand/5"
                    }
                )
            });
            let title_class = state.map(|(current, _)| {
                format!(
                    "text-sm font-bold truncate tracking-tight {}",
                    if current { "text-brand" } else { "text-white" }
                )
            });
            let number = t.track_number.or(t.track_no).map(|n| n.to_string()).unwrap_or_default();
            let number_view = state.render_value(move |(current, playing)| {
                if current && playing {
                    dom! { <span class="text-sm tabular-nums font-bold group-hover:hidden text-brand">{icon("audio-lines", "w-4 h-4 text-brand")}</span> }
                } else if current {
                    dom! { <span class="text-sm tabular-nums font-bold group-hover:hidden text-brand">{number.clone()}</span> }
                } else {
                    dom! { <span class="text-sm tabular-nums font-bold group-hover:hidden text-[var(--text-muted)]">{number.clone()}</span> }
                }
            });
            let play = play_from(ctx, &tracks, i, source.clone());
            let row_tap = row_play(ctx, &tracks, i, source.clone());
            let title = t.title.clone();
            let artist = t.artist.name.clone();
            let album_cell = if album_column {
                let album_title = t.album.title.clone();
                dom! {
                    <div class="hidden md:block min-w-0">
                        <p class="text-xs tabular-nums text-[var(--text-muted)] truncate">{album_title}</p>
                    </div>
                }
            } else {
                dom! { <span class="hidden" /> }
            };
            let len = format_time(t.duration as f64);
            let queue = queue_button(ctx, t, ROW_ACTION);
            let heart = crate::favorites::heart(
                ctx,
                vertigo::Value::new(Some(t.id.to_string())).to_computed(),
                "row",
            );
            let add = add_to_playlist(ctx, t.id.to_string(), ROW_ACTION);
            let trash = if let Some(admin) = &admin {
                crate::library_delete::trigger(
                    ctx,
                    admin,
                    &picked,
                    crate::library_delete::Item {
                        kind: crate::library_delete::Kind::Track,
                        id: t.id.to_string(),
                        title: t.title.clone(),
                    },
                    ROW_DELETE,
                )
            } else {
                dom! { <span class="hidden" /> }
            };
            let cover = cover_box(ctx, t, 80, "relative w-11 h-11 bg-(--bg-tertiary) rounded border border-white/10 flex items-center justify-center overflow-hidden shrink-0");
            let badge = quality_badge(ctx, t);
            // A phone row has no room for the title beside the actions: they take a second line
            // there, after the badge.
            let mobile_badge = quality_badge(ctx, t);
            let style = format!("--i: {};", i.min(20));
            dom! {
                <div data-track-row="true" on_click={row_tap} class={row_class} style={style}>
                    <div class="w-8 flex items-center justify-center">
                        <button class="group/play w-10 h-10 flex items-center justify-center rounded-lg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/60"
                            aria-label={ctx.prefs.text(Msg::Play)} title={ctx.prefs.text(Msg::Play)} on_click={play}>
                            {number_view}
                            {icon("play", "w-4 h-4 text-brand opacity-0 group-hover:opacity-100 group-focus-visible/play:opacity-100 transition-opacity duration-150 fill-current")}
                        </button>
                    </div>
                    <div class="flex items-center gap-3 min-w-0">
                        {cover}
                        <div class="min-w-0">
                            <h3 class={title_class}>{title}</h3>
                            <div class="flex items-center gap-2 min-w-0">
                                <p class="text-xs tabular-nums text-[var(--text-muted)] truncate">{artist}</p>
                                <div class="hidden md:block shrink-0">{badge}</div>
                            </div>
                        </div>
                    </div>
                    {album_cell}
                    <div class="col-span-full md:col-span-1 -mt-2 md:mt-0 flex items-center md:gap-1" on_click={stop_row_tap}>
                        <div class="md:hidden mr-auto pl-1 min-w-0 overflow-hidden">{mobile_badge}</div>
                        {heart}
                        {queue}
                        {add}
                        {trash}
                        <span class="text-sm tabular-nums font-bold text-[var(--text-muted)] w-12 text-right">{len}</span>
                    </div>
                </div>
            }
        })
        .collect();
    let album_head = if album_column {
        dom! { <div class="hidden md:block text-xs font-semibold text-[var(--text-muted)]">{ctx.prefs.text(Msg::ColumnAlbum)}</div> }
    } else {
        dom! { <span class="hidden" /> }
    };
    let head_class = format!(
        "{grid} items-center gap-3 px-4 py-3 bg-[var(--bg-primary)] border-2 border-white/10 rounded-lg mb-2"
    );
    dom! {
        <div>
            <div class={head_class}>
                <div class="w-8 text-center text-xs font-semibold text-[var(--text-muted)]">"#"</div>
                <div class="text-xs font-semibold text-[var(--text-muted)]">{ctx.prefs.text(Msg::ColumnTitle)}</div>
                {album_head}
                <div class="w-[140px] text-right pr-2 text-xs font-semibold text-[var(--text-muted)]">{ctx.prefs.text(Msg::ColumnDuration)}</div>
            </div>
            <div class="space-y-1">{..with_headers(rows, headers)}</div>
            {crate::library_delete::dialog_host(ctx, &picked)}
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

/// The search page's compact rows: `n | cover | title, artist • album | duration`.
pub fn compact_rows(ctx: &Ctx, tracks: Vec<Track>) -> DomNode {
    let source = None;
    let tracks = Rc::new(tracks);
    let rows: Vec<DomNode> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let state = state_of(ctx, t.id.to_string());
            let title_class = state.map(|(current, _)| {
                format!(
                    "text-sm font-medium truncate {}",
                    if current { "text-brand" } else { "text-white" }
                )
            });
            let play = play_from(ctx, &tracks, i, source.clone());
            let row_tap = row_play(ctx, &tracks, i, source.clone());
            let title = t.title.clone();
            let artist = t.artist.name.clone();
            let album_title = t.album.title.clone();
            let artist_href = Route::Artist { id: t.artist.id.to_string() }.to_string();
            let album_href = Route::Album { id: t.album.id.to_string() }.to_string();
            let len = format_time(t.duration as f64);
            let n = (i + 1).to_string();
            let cover = cover_box(ctx, t, 80, "w-10 h-10 bg-(--bg-tertiary) rounded overflow-hidden flex-shrink-0 relative");
            let badge = quality_badge(ctx, t);
            let add = add_to_playlist(ctx, t.id.to_string(), "w-8 h-8 rounded-md flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-white/10 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-all");
            dom! {
                <div data-track-row="true" on_click={row_tap} class="flex items-center gap-3 p-2 rounded-md group transition-colors cursor-pointer hover:bg-white/5">
                    <button class="w-10 h-10 flex items-center justify-center flex-shrink-0" aria-label={ctx.prefs.text(Msg::Play)} title={ctx.prefs.text(Msg::Play)} on_click={play}>
                        <span class="text-sm text-[var(--text-secondary)] group-hover:hidden touch:hidden">{n}</span>
                        {icon("play", "w-4 h-4 text-white hidden group-hover:block touch:block ml-0.5")}
                    </button>
                    {cover}
                    <div class="flex-1 min-w-0">
                        <p class={title_class}>{title}</p>
                        <p class="text-xs text-[var(--text-secondary)] truncate">
                            <a on_click={stop_row_tap} class="hover:underline hover:text-white touch:pointer-events-none" href={artist_href}>{artist}</a>
                            <span class="mx-1">"•"</span>
                            <a on_click={stop_row_tap} class="hover:underline hover:text-white touch:pointer-events-none" href={album_href}>{album_title}</a>
                        </p>
                    </div>
                    <div class="max-md:hidden shrink-0">{badge}</div>
                    {add}
                    <span class="text-sm text-[var(--text-secondary)] flex-shrink-0">{len}</span>
                </div>
            }
        })
        .collect();
    dom! { <div class="space-y-1">{..rows}</div> }
}

/// The playlist page's rows: `n | cover, title, artist | album | duration | actions`.
pub fn playlist_rows(
    ctx: &Ctx,
    tracks: Vec<Track>,
    extra: RowExtra,
    source: crate::player::QueueSource,
) -> DomNode {
    let source = Some(source);
    let tracks = Rc::new(tracks);
    let rows: Vec<DomNode> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let state = state_of(ctx, t.id.to_string());
            let title_class = state.map(|(current, _)| {
                format!(
                    "text-sm font-bold truncate tracking-tight {}",
                    if current { "text-brand" } else { "text-white" }
                )
            });
            let play = play_from(ctx, &tracks, i, source.clone());
            let row_tap = row_play(ctx, &tracks, i, source.clone());
            let title = t.title.clone();
            let artist = t.artist.name.clone();
            let album_title = t.album.title.clone();
            let len = format_time(t.duration as f64);
            let len_mobile = format!(" · {len}");
            let n = (i + 1).to_string();
            let cover = cover_box(ctx, t, 80, "relative w-10 h-10 bg-[var(--bg-primary)] rounded-lg shrink-0 overflow-hidden border border-white/10");
            let queue = queue_button(ctx, t, "w-11 h-11 md:w-9 md:h-9 flex items-center justify-center rounded-lg hover:bg-white/10 text-[var(--text-muted)] hover:text-white transition-all");
            let more = extra(i, t);
            let badge = quality_badge(ctx, t);
            dom! {
                <div data-track-row="true" on_click={row_tap} class="grid grid-cols-[40px_minmax(0,1fr)_96px] md:grid-cols-[64px_minmax(0,2fr)_minmax(0,1fr)_56px_160px] gap-2 md:gap-4 px-4 py-2 rounded-lg hover:bg-white/[0.03] transition-all group cursor-pointer border border-transparent hover:border-white/5 touch-manipulation">
                    <div class="flex items-center justify-center gap-1">
                        <button class="w-8 h-8 flex items-center justify-center" aria-label={ctx.prefs.text(Msg::Play)} title={ctx.prefs.text(Msg::Play)} on_click={play}>
                            <span class="text-xs group-hover:hidden text-[var(--text-muted)]">{n}</span>
                            {icon("play", "w-4 h-4 text-white hidden group-hover:block")}
                        </button>
                    </div>
                    <div class="flex items-center gap-3 min-w-0">
                        {cover}
                        <div class="min-w-0">
                            <p class={title_class}>{title}</p>
                            <div class="flex items-center gap-2 min-w-0">
                                <p class="text-xs tabular-nums text-[var(--text-muted)] truncate">{artist}<span class="md:hidden">{len_mobile}</span></p>
                                {badge}
                            </div>
                        </div>
                    </div>
                    <p class="hidden md:block self-center text-xs tabular-nums text-[var(--text-muted)] truncate">{album_title}</p>
                    <span class="hidden md:block self-center text-xs tabular-nums text-[var(--text-muted)] text-right">{len}</span>
                    <div class="flex flex-wrap items-center justify-end gap-1" on_click={stop_row_tap}>
                        {queue}
                        {more}
                    </div>
                </div>
            }
        })
        .collect();
    dom! {
        <div class="w-full">
            <div class="hidden md:grid grid-cols-[64px_minmax(0,2fr)_minmax(0,1fr)_56px_160px] gap-4 px-4 py-2 text-xs text-[var(--text-muted)] border-b border-white/10 mb-2">
                <span class="text-center">"#"</span>
                <span>{ctx.prefs.text(Msg::ColumnTitle)}</span>
                <span>{ctx.prefs.text(Msg::ColumnAlbum)}</span>
                <span class="text-right">{ctx.prefs.text(Msg::ColumnDuration)}</span>
                <span class="sr-only">{ctx.prefs.text(Msg::ColumnActions)}</span>
            </div>
            <div>{..rows}</div>
        </div>
    }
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
    fn the_album_column_can_be_left_out() {
        assert_eq!(
            row_grid(true),
            "grid grid-cols-[auto_1fr_auto] md:grid-cols-[auto_1fr_1fr_auto]"
        );
        // Without it the rows keep the narrow layout at every width.
        assert_eq!(row_grid(false), "grid grid-cols-[auto_1fr_auto]");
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
