//! `/album?id=<uuid>`: one library album (upstream `app/album/[id]/page.tsx`, functional subset: hero with cover,
//! title, artist link, year, song count and length; Play, Shuffle and Add to playlist; the track list grouped by
//! disc, without the album column).
//!
//! The answer of `GET /api/library/albums/{id}` already carries every track, so the page makes one request. It is
//! fenced: a late answer of a retried request or of an unmounted page is dropped.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::library::Track;
use vertigo::{DomElement, DomNode, DropResource, Value, bind, dom, get_driver};

use crate::api::library::{self, AlbumDetail};
use crate::api::playlists::{self, AddBatchAnswer};
use crate::api::soulseek::GrabRequest;
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::artist::{grab_button, grab_quality_picker};
use crate::pages::identification::present::Fence;
use crate::pages::library_detail::{DetailState, album_title, album_year, disc_headers};
use crate::player::queue_item;
use crate::player::shuffled;
use crate::route::Route;
use crate::tracklist::{Look, OnPick, PickerButton, playlist_picker, track_rows};
use crate::ui::{Ctx, cover_url, empty_state};

/// Small secondary buttons and links of the page messages.
pub(super) const SMALL_BUTTON: &str = "inline-flex items-center justify-center gap-2 min-h-[44px] rounded-lg font-semibold transition-colors duration-200 bg-white/5 hover:bg-white/10 text-[var(--text-secondary)] hover:text-white border border-white/10 hover:border-white/20 px-4 text-sm";
const PLAY_BUTTON: &str = "h-12 w-12 rounded-full bg-brand hover:scale-105 active:scale-95 flex items-center justify-center transition-all";
const ADD_BUTTON: &str = "h-11 w-11 rounded-lg hover:bg-white/10 flex items-center justify-center text-[var(--text-secondary)] hover:text-white transition-all aria-disabled:opacity-50 aria-disabled:cursor-wait";
const SHUFFLE_BUTTON: &str = "h-11 w-11 rounded-full hover:bg-white/10 flex items-center justify-center text-[var(--text-secondary)] hover:text-white transition-all";

/// One detail page instance: its state, its fence and the request it repeats on retry.
#[derive(Clone)]
pub(super) struct Loader<T: 'static> {
    pub state: Value<DetailState<T>>,
    pub fence: Fence,
    pub alive: Rc<Cell<bool>>,
}

impl<T: 'static> Loader<T> {
    pub fn new() -> Self {
        let alive = Rc::new(Cell::new(true));
        Loader {
            state: Value::new(DetailState::Loading),
            fence: Fence::new(alive.clone()),
            alive,
        }
    }

    /// Starts `fetch` (browser only); only the newest request of a mounted page writes its answer.
    pub fn start<F>(&self, fetch: F)
    where
        F: std::future::Future<Output = Result<T, crate::api::client::ApiError>> + 'static,
    {
        if !get_driver().is_browser() || !self.alive.get() {
            return;
        }
        let ticket = self.fence.begin();
        let (state, fence) = (self.state.clone(), self.fence.clone());
        get_driver().spawn(async move {
            let answer = fetch.await;
            if fence.current(ticket) {
                state.set(DetailState::from_result(answer));
            }
        });
    }

    /// The page root: `testid` plus a drop resource that retires every pending answer when the page goes.
    pub fn root(&self, testid: &'static str) -> DomElement {
        let root = DomElement::new("div")
            .attr_static("class", "min-h-screen")
            .attr_static("data-testid", testid);
        let alive = self.alive.clone();
        root.append_drop_resource(DropResource::new(move || alive.set(false)));
        root
    }
}

/// Upstream `PageMessage`: a title, one line and an action.
pub(super) fn page_message(
    ctx: &Ctx,
    state: &'static str,
    title: Msg,
    text: Msg,
    action: DomNode,
) -> DomNode {
    let (title, text) = (ctx.prefs.text(title), ctx.prefs.text(text));
    dom! {
        <div class="page-shell py-16 flex flex-col items-center text-center gap-3" data-testid="detail-message" data-state={state}>
            <h1 class="text-2xl font-bold text-white">{title}</h1>
            <p class="text-sm text-[var(--text-secondary)] max-w-md">{text}</p>
            {action}
        </div>
    }
}

pub(super) fn loading_view() -> DomNode {
    dom! {
        <div class="flex items-center justify-center min-h-[50vh]" data-testid="detail-loading" data-state="loading">
            {icon("loader-circle", "w-8 h-8 animate-spin text-brand")}
        </div>
    }
}

/// The retry action of a failed load; `message` (the server's, as received) rides in the title.
pub(super) fn retry_button(ctx: &Ctx, message: String, again: impl Fn() + 'static) -> DomNode {
    let click = move |_| again();
    dom! {
        <button type="button" class={SMALL_BUTTON} data-testid="detail-retry" title={message} on_click={click}>
            {ctx.prefs.text(Msg::TryAgain)}
        </button>
    }
}

/// Play and Shuffle for `tracks` (nothing to play: no buttons; one track: no shuffle).
pub(super) fn play_buttons(
    ctx: &Ctx,
    name: &str,
    tracks: &[Track],
    testid: &'static str,
    source: crate::player::QueueSource,
) -> DomNode {
    if tracks.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let queue: Vec<_> = tracks.iter().map(queue_item).collect();
    let play = {
        let name = name.to_owned();
        let label = ctx.player.source_label(&ctx.prefs, source.clone(), name);
        let glyph = ctx.player.source_icon(source.clone());
        let click = bind!(ctx, queue, source, |_| ctx
            .player
            .play_source(source.clone(), queue.clone()));
        dom! {
            <button type="button" data-testid={testid} aria-label={label.clone()} title={label} on_click={click} class={PLAY_BUTTON}>
                {glyph}
            </button>
        }
    };
    let shuffle = if queue.len() > 1 {
        let name = name.to_owned();
        let label = ctx.prefs.format(move |l| i18n::play_mix(l, &name, true));
        let click = bind!(ctx, queue, source, |_| ctx
            .player
            .replace_source(source.clone(), shuffled(queue.clone())));
        let id = format!("{}-shuffle", testid.trim_end_matches("-play"));
        dom! {
            <button type="button" data-testid={id} aria-label={label} title={ctx.prefs.text(Msg::ShufflePlay)} on_click={click} class={SHUFFLE_BUTTON}>
                {icon("shuffle", "w-5 h-5")}
            </button>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! { <div class="flex items-center gap-4">{play}{shuffle}</div> }
}

/// The administrator's metadata pencil for this album (upstream `MetadataEditor type="album"`).
fn album_editor(
    ctx: &Ctx,
    album: &aether_api_types::library::Album,
    reload: Rc<dyn Fn()>,
) -> DomNode {
    use crate::metadata_editor::{self as editor, Editor, Form};
    let shown_name = album
        .display_title
        .clone()
        .unwrap_or_else(|| album.title.clone());
    let shown_year = album.display_year.or(album.year);
    crate::metadata_editor::button(
        ctx,
        Editor {
            kind: editor::Kind::Album,
            id: album.id.to_string(),
            shown: Form {
                name: shown_name.clone(),
                year: shown_year.map(|y| y.to_string()).unwrap_or_default(),
                genres: album.genres.join(", "),
                mbid: album.rg_mbid.clone().unwrap_or_default(),
                ..Form::default()
            },
            original_name: (album.display_title.is_some() && shown_name != album.title)
                .then(|| album.title.clone()),
            original_year: album
                .display_year
                .filter(|y| Some(*y) != album.year)
                .map(|_| album.year.map(|y| y.to_string()).unwrap_or_default()),
            has_overrides: album.has_user_overrides,
            saved: reload,
        },
    )
}

/// The hero both pages share: art, eyebrow, title, a meta line.
///
/// `backdrop`: the image blurred behind the hero (upstream `HeroBackdrop`); its palette tint comes from the
/// page's `data-tint-src` scope ([`tint_scope`]). Without an image the backdrop is upstream's fixed fallback
/// gradient. `title_extra` sits beside the title (upstream `titleExtra`: the "Edited" mark and the pencil).
pub(super) struct Hero {
    pub art: DomNode,
    pub eyebrow: Msg,
    pub eyebrow_dot: &'static str,
    pub title: String,
    pub meta: DomNode,
    pub backdrop: Option<String>,
    pub title_extra: DomNode,
}

pub(super) fn hero(ctx: &Ctx, hero: Hero) -> DomNode {
    let Hero {
        art,
        eyebrow,
        eyebrow_dot,
        title,
        meta,
        backdrop,
        title_extra,
    } = hero;
    let dot = format!("w-1.5 h-1.5 rounded-full {eyebrow_dot}");
    let backdrop = match backdrop {
        Some(src) => dom! {
            <div aria-hidden="true" data-testid="hero-backdrop" class="absolute inset-0 overflow-hidden [mask-image:linear-gradient(to_bottom,black_50%,transparent_100%)]">
                <div class="absolute inset-0 scale-110 blur-2xl">
                    <img alt="" decoding="async" class="absolute inset-0 w-full h-full object-cover" src={src} />
                </div>
                <div class="absolute inset-0 bg-black/50"></div>
                <div data-testid="hero-tint" class="absolute inset-0 [background:var(--hero-tint,linear-gradient(to_bottom,rgba(0,0,0,0.5)_0%,rgba(0,0,0,0.7)_40%,var(--bg-primary)_100%))]"></div>
            </div>
        },
        None => dom! {
            <div aria-hidden="true" data-testid="hero-backdrop" class="absolute inset-0 [mask-image:linear-gradient(to_bottom,black_50%,transparent_100%)] [background:linear-gradient(to_bottom,#3d2a1e_0%,#1a1a1a_50%,var(--bg-primary)_100%)]"></div>
        },
    };
    dom! {
        <div class="relative">
            {backdrop}
            <div class="relative pt-10 md:pt-16 pb-6 page-shell">
                <div class="flex flex-col sm:flex-row sm:items-end gap-5 md:gap-6">
                    {art}
                    <div class="flex-1 min-w-0 pb-1">
                        <p class="t-eyebrow mb-2 flex items-center gap-2">
                            <span aria-hidden="true" class={dot}></span>
                            {ctx.prefs.text(eyebrow)}
                        </p>
                        <div class="flex items-center gap-2 mb-2">
                            <h1 class="min-w-0 text-2xl md:text-4xl lg:text-5xl font-bold text-white leading-tight line-clamp-2 break-words">{title}</h1>
                            {title_extra}
                        </div>
                        {meta}
                    </div>
                </div>
            </div>
        </div>
    }
}

/// The page element carrying the cover palette (upstream `useImageColor`): `tint.js` reads `data-tint-src` and
/// sets `--hero-tint` / `--page-tint` on it. Installs the script once in the browser.
pub(super) fn tint_scope(root: vertigo::DomElement, src: Option<&str>) -> vertigo::DomElement {
    match src {
        Some(src) => root
            .attr("data-tint-src", src.to_owned())
            .attr_static("data-tint-kind", "music"),
        None => root,
    }
}

/// Upstream `MetadataEditControls`' "Edited" mark beside a title with user overrides.
pub(super) fn edited_mark(ctx: &Ctx, edited: bool) -> DomNode {
    if edited {
        dom! { <span data-testid="metadata-edited" class="px-2 py-0.5 text-xs bg-white/10 text-[var(--text-secondary)] rounded-full border border-white/10 shrink-0">{ctx.prefs.text(Msg::MetaEdited)}</span> }
    } else {
        dom! { <span class="hidden" /> }
    }
}

/// The album's "add to playlist": one batch request at a time, its answer shown only while the page that
/// sent it is still mounted.
#[derive(Clone)]
pub(super) struct AlbumAdd {
    pub busy: Value<bool>,
    fence: Fence,
}

impl AlbumAdd {
    pub fn new(alive: Rc<Cell<bool>>) -> Self {
        AlbumAdd {
            busy: Value::new(false),
            fence: Fence::new(alive),
        }
    }

    /// Starts an add: its ticket, or `None` while another one is in flight.
    pub fn begin(&self) -> Option<u64> {
        if vertigo::transaction(|c| self.busy.get(c)) {
            return None;
        }
        self.busy.set(true);
        Some(self.fence.begin())
    }

    /// The add with `ticket` ended (whatever way): the playlists are refreshed once (`playlists_rev`), and
    /// the answer may be shown only when the page is still mounted.
    pub fn settle(&self, ticket: u64, playlists_rev: &Value<u32>) -> bool {
        playlists_rev.change(|n| *n += 1);
        let current = self.fence.current(ticket);
        if current {
            self.busy.set(false);
        }
        current
    }
}

/// `/album?id=<id>`.
pub fn render(ctx: &Ctx, id: String) -> DomNode {
    let loader: Loader<AlbumDetail> = Loader::new();
    let load = {
        let (ctx, id, loader) = (ctx.clone(), id.clone(), loader.clone());
        Rc::new(move || {
            let (client, id) = (ctx.client.clone(), id.clone());
            loader.start(async move { library::album(&client, &id).await });
        })
    };
    // A synchronous write in render is refused: start after it.
    get_driver().spawn(bind!(load, async move { load() }));

    let body = loader.state.render_value(bind!(ctx, loader, load, |s: DetailState<AlbumDetail>| match s {
        DetailState::Loading => loading_view(),
        DetailState::Missing => page_message(
            &ctx,
            "missing",
            Msg::AlbumNotFound,
            Msg::AlbumGone,
            dom! { <a class={SMALL_BUTTON} href={Route::Albums { artist: None }.to_string()}>{ctx.prefs.text(Msg::TabAlbums)}</a> },
        ),
        DetailState::Failed(message) => {
            let again = bind!(loader, load, || {
                loader.state.set(DetailState::Loading);
                load();
            });
            page_message(&ctx, "error", Msg::AlbumLoadFailed, Msg::ServerNoAnswer, retry_button(&ctx, message, again))
        }
        DetailState::Ready(detail) => album_body(&ctx, &detail, &loader.alive, load.clone()),
    }));
    loader.root("album-page").child(body).into()
}

/// The album's "add to playlist" button (upstream `AlbumActionBar`): picking a playlist adds every track, in
/// album order, in one batch request; the toast says what was added and skipped.
fn add_album_button(ctx: &Ctx, tracks: &[Track], alive: &Rc<Cell<bool>>) -> DomNode {
    let add = AlbumAdd::new(alive.clone());
    let body = Rc::new(playlists::album_batch(tracks));
    let on_pick: OnPick = Rc::new(bind!(
        ctx,
        add,
        body,
        |id: String, name: String, close: Rc<dyn Fn()>| {
            let Some(ticket) = add.begin() else {
                return;
            };
            close();
            get_driver().spawn(bind!(ctx, add, body, async move {
                let result = playlists::add_batch(&ctx.client, &id, &body).await;
                if add.settle(ticket, &ctx.playlists_rev) {
                    ctx.notify(match result {
                        Ok(AddBatchAnswer {
                            added,
                            skipped_existing,
                            skipped_invalid,
                        }) => i18n::album_added_to_playlist(
                            ctx.prefs.current(),
                            &name,
                            added,
                            skipped_existing,
                            skipped_invalid,
                        ),
                        Err(err) => err.message,
                    });
                }
            }));
        }
    ));
    let button = PickerButton {
        class: ADD_BUTTON,
        icon: "list-plus",
        icon_class: "w-5 h-5",
        label: Msg::AddAlbumToPlaylist,
        testid: "album-add-to-playlist",
        menu_side: "left-0",
        disabled: add.busy.to_computed(),
    };
    playlist_picker(ctx, button, on_pick)
}

fn album_body(
    ctx: &Ctx,
    detail: &Rc<AlbumDetail>,
    alive: &Rc<Cell<bool>>,
    reload: Rc<dyn Fn()>,
) -> DomNode {
    let album = &detail.album;
    let token = ctx.session.media_token();
    let title = album_title(album).to_owned();
    let art = match cover_url(
        album.cover_art.as_deref().unwrap_or_default(),
        600,
        token.as_deref(),
    ) {
        Some(src) => {
            let alt = title.clone();
            dom! { <img alt={alt} decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        None => icon("music", "w-14 h-14 text-[var(--text-muted)]"),
    };
    let art = dom! {
        <div class="relative flex items-center justify-center w-[160px] h-[160px] md:w-[220px] md:h-[220px] bg-(--bg-hover) rounded-lg shrink-0 overflow-hidden shadow-[0_8px_24px_rgba(0,0,0,0.35)]">
            {art}
        </div>
    };
    let artist_href = Route::Artist {
        id: album.artist.id.to_string(),
    }
    .to_string();
    let artist_name = album.artist.name.clone();
    crate::breadcrumbs::set(
        ctx,
        Route::Album {
            id: album.id.to_string(),
        },
        vec![
            crate::breadcrumbs::Crumb::name(
                &artist_name,
                Some(Route::Artist {
                    id: album.artist.id.to_string(),
                }),
            ),
            crate::breadcrumbs::Crumb::name(&title, None),
        ],
    );
    let (year, songs, seconds) = (album_year(album), album.track_count, album.duration);
    let facts = ctx
        .prefs
        .format(move |l| i18n::album_facts(l, year, songs, seconds));
    let separator = facts.map(|f| {
        if f.is_empty() {
            String::new()
        } else {
            "•".to_owned()
        }
    });
    let meta = dom! {
        <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-[var(--text-secondary)]">
            <a class="font-medium text-white hover:underline" data-testid="album-artist" href={artist_href}>{artist_name}</a>
            <span aria-hidden="true">{separator}</span>
            <span data-testid="album-facts">{facts}</span>
        </div>
    };

    // Soulseek grabs of what the album lacks (D-404): the whole album and each missing song.
    let can_grab = crate::pages::artist::grab_capability(ctx);
    let lacks = !detail.missing_tracks().is_empty();
    let list = if detail.tracks.is_empty() {
        empty_state(
            "music",
            ctx.prefs.text(Msg::NoTracks),
            ctx.prefs.text(Msg::AlbumHasNoTracks),
        )
    } else {
        let mut headers: Vec<(usize, DomNode)> = disc_headers(&detail.tracks)
            .into_iter()
            .map(|(at, disc, subtitle)| {
                let label = ctx.prefs.format(move |l| i18n::disc_label(l, disc, subtitle.as_deref()));
                let node = dom! {
                    <h2 data-testid="album-disc" class="flex items-center gap-2 pt-4 pb-1 px-1 text-sm font-semibold text-[var(--text-secondary)]">
                        {icon("library", "w-4 h-4")}
                        {label}
                    </h2>
                };
                (at, node)
            })
            .collect();
        let missing = detail.missing_tracks();
        let at = crate::pages::library_detail::missing_positions(&detail.tracks, &missing);
        headers.extend(at.into_iter().zip(&missing).map(|(at, m)| {
            let request = GrabRequest {
                artist: album.artist.name.clone(),
                album: title.clone(),
                track: Some(m.title.clone()),
            };
            (
                at,
                missing_row(
                    ctx,
                    m,
                    grab_button(ctx, &can_grab, request, None, Some(reload.clone())),
                ),
            )
        }));
        // Stable: a disc header stays before the missing tracks at its index.
        headers.sort_by_key(|(at, _)| *at);
        track_rows(
            ctx,
            detail.tracks.iter().map(Into::into).collect(),
            Look {
                source: Some(crate::player::QueueSource::Album(album.id.to_string())),
                on_album: true,
                headers,
                ..Look::default()
            },
        )
    };
    let actions = if detail.tracks.is_empty() {
        dom! { <span class="hidden" /> }
    } else {
        add_album_button(ctx, &detail.tracks, alive)
    };
    let grabs = if lacks {
        let request = GrabRequest {
            artist: album.artist.name.clone(),
            album: title.clone(),
            track: None,
        };
        dom! {
            <div data-testid="album-grab" class="flex flex-wrap items-center gap-3">
                {grab_button(ctx, &can_grab, request, Some(Msg::GrabAlbum), Some(reload.clone()))}
                {grab_quality_picker(ctx, &can_grab)}
            </div>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    let cover = cover_url(
        album.cover_art.as_deref().unwrap_or_default(),
        600,
        token.as_deref(),
    );
    let title_extra = dom! {
        <div class="flex items-center gap-2 shrink-0">
            {edited_mark(ctx, album.has_user_overrides)}
            {album_editor(ctx, album, reload)}
            {crate::library_delete::button(ctx, &ctx.is_admin(), crate::library_delete::Item { kind: crate::library_delete::Kind::Album, id: album.id.to_string(), title: title.clone() }, crate::library_delete::HERO_BUTTON)}
            {crate::kids_allow::chips(ctx, "album", album.id)}
        </div>
    };
    let root = tint_scope(DomElement::new("div").attr_static("data-state", "ready"), cover.as_deref())
        .child(hero(
            ctx,
            Hero {
                art,
                eyebrow: Msg::AlbumEyebrow,
                eyebrow_dot: "bg-type-album",
                title: title.clone(),
                meta,
                backdrop: cover,
                title_extra,
            },
        ))
        .child(dom! {
        // Upstream's faint palette wash under the hero.
        <div class="relative flex-1">
            <div aria-hidden="true" data-testid="page-tint" class="absolute inset-0 pointer-events-none [background:var(--page-tint,none)]"></div>
            <div class="relative page-shell py-4 flex flex-wrap items-center gap-4">
                {play_buttons(ctx, &title, &detail.tracks, "album-play", crate::player::QueueSource::Album(album.id.to_string()))}
                {actions}
                {grabs}
            </div>
            <div class="relative page-shell page-end" data-testid="album-tracks">{list}</div>
        </div>
        });
    root.into()
}

/// A track of the album the library lacks (D-402): greyed, not playable; `grab` is its
/// Soulseek button (D-404), outside the grey.
pub(crate) fn missing_row(
    ctx: &Ctx,
    m: &crate::api::library::MissingTrack,
    grab: DomNode,
) -> DomNode {
    let number = m.number.to_string();
    let title = m.title.clone();
    let duration = m
        .duration_secs
        .map(|s| crate::ui::format_time(f64::from(s)))
        .unwrap_or_default();
    dom! {
        <div data-testid="album-missing-track" title={ctx.prefs.text(Msg::AlbumTrackMissing)}
            class="grid grid-cols-[auto_1fr_auto_auto] items-center gap-3 px-2 md:px-3 py-1.5 rounded-lg border border-dashed border-white/10 select-none">
            <div class="w-9 text-center text-sm tabular-nums text-[var(--text-muted)] opacity-40">{number}</div>
            <div class="min-w-0 opacity-40">
                <p class="text-sm font-bold truncate tracking-tight text-[var(--text-secondary)]">{title}</p>
                <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::AlbumTrackMissing)}</p>
            </div>
            <div class="text-right pr-2 text-xs tabular-nums text-[var(--text-muted)] opacity-40">{duration}</div>
            <div class="flex justify-end">{grab}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vertigo::transaction;

    fn busy(add: &AlbumAdd) -> bool {
        transaction(|c| add.busy.get(c))
    }

    #[test]
    fn one_album_add_at_a_time() {
        let add = AlbumAdd::new(Rc::new(Cell::new(true)));
        let rev = Value::new(0_u32);
        let ticket = add.begin().expect("first add starts");
        assert!(busy(&add));
        assert_eq!(add.begin(), None, "a second pick waits for the first");
        assert!(add.settle(ticket, &rev));
        assert!(!busy(&add));
        assert_eq!(transaction(|c| rev.get(c)), 1);
        assert!(add.begin().is_some(), "the next add may start");
    }

    #[test]
    fn a_late_answer_for_a_gone_page_is_dropped_but_still_refreshes_playlists() {
        let alive = Rc::new(Cell::new(true));
        let add = AlbumAdd::new(alive.clone());
        let rev = Value::new(0_u32);
        let ticket = add.begin().unwrap();
        alive.set(false);
        assert!(!add.settle(ticket, &rev));
        assert_eq!(transaction(|c| rev.get(c)), 1);
    }
}
