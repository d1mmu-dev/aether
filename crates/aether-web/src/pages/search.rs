//! `/search`: results for the top bar's search box over `GET /api/search`, grouped as artists / tracks /
//! albums. The request goes out 300 ms after the typing stops; an empty query shows a hint and sends nothing.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::library::{Album, Artist, Track};
use aether_api_types::podcasts::EpisodeHit;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PodcastHit {
    id: String,
    title: String,
    author: Option<String>,
    image_url: Option<String>,
}

/// The existing endpoint also searches followed podcasts and their episodes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct SearchResponse {
    artists: Vec<Artist>,
    albums: Vec<Album>,
    tracks: Vec<Track>,
    podcasts: Vec<PodcastHit>,
    episodes: Vec<EpisodeHit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    All,
    Artists,
    Albums,
    Tracks,
    Podcasts,
    Episodes,
}

impl Group {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Artists,
        Self::Albums,
        Self::Tracks,
        Self::Podcasts,
        Self::Episodes,
    ];
    fn count(self, found: &SearchResponse) -> usize {
        match self {
            Self::All => {
                found.artists.len()
                    + found.albums.len()
                    + found.tracks.len()
                    + found.podcasts.len()
                    + found.episodes.len()
            }
            Self::Artists => found.artists.len(),
            Self::Albums => found.albums.len(),
            Self::Tracks => found.tracks.len(),
            Self::Podcasts => found.podcasts.len(),
            Self::Episodes => found.episodes.len(),
        }
    }
    fn shows(self, group: Self) -> bool {
        self == Self::All || self == group
    }
    fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Artists => "artists",
            Self::Albums => "albums",
            Self::Tracks => "tracks",
            Self::Podcasts => "podcasts",
            Self::Episodes => "episodes",
        }
    }
    fn label(self) -> Msg {
        match self {
            Self::All => Msg::SearchAll,
            Self::Artists => Msg::TabArtists,
            Self::Albums => Msg::TabAlbums,
            Self::Tracks => Msg::TabTracks,
            Self::Podcasts => Msg::SectionPodcasts,
            Self::Episodes => Msg::PodcastSearchEpisodes,
        }
    }
}

use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::components::{Card, Kind, media_card, media_grid};
use crate::i18n::{Msg, album_count};
use crate::icons::icon;
use crate::route::Route;
use crate::tracklist::compact_rows;
use crate::ui::{Ctx, cover_url, empty_state, fixed_text, resource_view};

/// How long the box must be idle before a request goes out.
const DEBOUNCE_MS: u32 = 300;
/// Results per group.
const LIMIT: u32 = 20;

/// The query as it is sent: surrounding whitespace dropped. `None` means "no request".
pub fn normalize(typed: &str) -> Option<String> {
    let q = typed.trim();
    (!q.is_empty()).then(|| q.to_owned())
}

/// Percent-encodes everything outside the URL-unreserved set (UTF-8 bytes).
pub fn encode_query(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Library,
    Discover,
    Soulseek,
}

impl Mode {
    /// Which result body owns the debounced top-bar query, independently of the peer form.
    fn query_body(self) -> Self {
        match self {
            Self::Soulseek => Self::Library,
            other => other,
        }
    }
}

fn mode_bar(ctx: &Ctx, mode: &Value<Mode>) -> DomNode {
    let buttons: Vec<DomNode> = [
        (Mode::Library, "library", Msg::SearchLibraryMode),
        (Mode::Discover, "discover", Msg::SearchDiscoverMode),
    ].into_iter().map(|(value, id, label)| {
        let pressed = mode.map(move |current| (current == value).to_string());
        let pick = bind!(mode, |_| mode.set(value));
        let id = format!("search-mode-{id}");
        dom! {
            <button type="button" data-testid={id} aria-pressed={pressed} on_click={pick}
                class="rounded-full border border-white/10 px-4 py-2 text-sm aria-pressed:bg-brand/20 aria-pressed:text-brand focus-visible:ring-2 focus-visible:ring-brand/60">
                {ctx.prefs.text(label)}
            </button>
        }
    }).collect();
    let peer = ctx.is_admin().render_value(bind!(ctx, mode, |admin| {
        if !admin { return dom! { <span class="hidden" /> }; }
        let capability = load(bind!(ctx, async move {
            ctx.client.get::<crate::api::soulseek::Capability>(crate::api::soulseek::PUBLIC_CONFIG_PATH).await
        }));
        capability.render_value(bind!(ctx, mode, |state| {
            if !matches!(state, vertigo::Resource::Ready(ref cap) if cap.soulseek) {
                return dom! { <span class="hidden" /> };
            }
            let pressed = mode.map(|current| (current == Mode::Soulseek).to_string());
            let pick = bind!(mode, |_| mode.set(Mode::Soulseek));
            dom! {
                <button type="button" data-testid="search-mode-soulseek" aria-pressed={pressed} on_click={pick}
                    class="rounded-full border border-white/10 px-4 py-2 text-sm aria-pressed:bg-brand/20 aria-pressed:text-brand focus-visible:ring-2 focus-visible:ring-brand/60">
                    {ctx.prefs.text(Msg::SearchCombinedMode)}
                </button>
            }
        }))
    }));
    dom! { <div role="group" aria-label={ctx.prefs.text(Msg::SearchModes)} class="page-shell flex flex-wrap gap-2 pt-6">{..buttons}{peer}</div> }
}

/// MusicBrainz artists the library lacks, under the library results (D-406). Quiet: nothing
/// shows while MusicBrainz is asked, or when it fails.
fn outside_library(ctx: &Ctx, q: &str) -> DomNode {
    use crate::api::discover::{
        AlbumHit, ArtistHit, SongHit, search_albums, search_artists, search_songs,
    };
    let artists: Value<Vec<ArtistHit>> = Value::new(Vec::new());
    let albums: Value<Vec<AlbumHit>> = Value::new(Vec::new());
    let songs: Value<Vec<SongHit>> = Value::new(Vec::new());
    // Three MusicBrainz searches, each shown when it answers (the artists usually first). A few
    // of each here, under the library's results; the Discover tab lists them all.
    let q = q.to_owned();
    get_driver().spawn(bind!(ctx, artists, q, async move {
        if !still_asked(&ctx, &q).await {
            return;
        }
        if let Ok(found) = search_artists(&ctx.client, &q).await {
            artists.set(
                found
                    .into_iter()
                    .filter(|h| h.library_id.is_none())
                    .take(4)
                    .collect(),
            );
        }
    }));
    get_driver().spawn(bind!(ctx, albums, q, async move {
        if !still_asked(&ctx, &q).await {
            return;
        }
        if let Ok(found) = search_albums(&ctx.client, &q).await {
            albums.set(
                found
                    .into_iter()
                    .filter(|h| h.library_album_id.is_none())
                    .take(6)
                    .collect(),
            );
        }
    }));
    get_driver().spawn(bind!(ctx, songs, q, async move {
        if !still_asked(&ctx, &q).await {
            return;
        }
        if let Ok(found) = search_songs(&ctx.client, &q).await {
            songs.set(
                found
                    .into_iter()
                    .filter(|h| h.library_track_id.is_none())
                    .take(6)
                    .collect(),
            );
        }
    }));
    let any = Computed::from(bind!(artists, albums, songs, |c| {
        !artists.get(c).is_empty() || !albums.get(c).is_empty() || !songs.get(c).is_empty()
    }));
    let heading = any.render_value(bind!(ctx, |any| if any {
        dom! { <h2 class="text-base font-semibold text-white">{ctx.prefs.text(Msg::SearchOutsideLibrary)}</h2> }
    } else {
        dom! { <span class="hidden" /> }
    }));
    let artists = artists.render_value(bind!(ctx, |hits: Vec<ArtistHit>| {
        discover_artists(&ctx, &hits, Msg::DiscoverArtists)
    }));
    let albums = albums.render_value(bind!(ctx, |hits: Vec<AlbumHit>| {
        discover_albums(&ctx, &hits)
    }));
    let songs = songs.render_value(bind!(ctx, |hits: Vec<SongHit>| {
        discover_songs(&ctx, &hits)
    }));
    dom! {
        <div data-testid="search-outside-library" class="my-8 space-y-5">
            {heading}{artists}{albums}{songs}
        </div>
    }
}

/// How long the library's answer stands alone before MusicBrainz is asked (D-411).
const OUTSIDE_DELAY_MS: u32 = 700;

/// Waits [`OUTSIDE_DELAY_MS`], then whether the top bar still asks `q`. MusicBrainz answers in a
/// second or more, one request at a time: asked for every pause in the typing, the stale
/// searches held the browser's connections and delayed the next library answer.
async fn still_asked(ctx: &Ctx, q: &str) -> bool {
    get_driver().sleep(OUTSIDE_DELAY_MS).await;
    let typed = vertigo::transaction(|c| ctx.query.get(c));
    normalize(&typed).as_deref() == Some(q)
}

/// The kind's icon. No cover: each would be a cover-art request to the hub, and slow ones held
/// the browser's few connections the next library search needs (D-411).
fn thumb(fallback: &'static str) -> DomNode {
    dom! {
        <div class="w-10 h-10 shrink-0 rounded bg-(--bg-hover) flex items-center justify-center">
            {icon(fallback, "w-5 h-5 text-[var(--text-muted)]")}
        </div>
    }
}

/// MusicBrainz albums (D-410): each opens its album page, or the library album when held.
fn discover_albums(ctx: &Ctx, hits: &[crate::api::discover::AlbumHit]) -> DomNode {
    if hits.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let rows: Vec<DomNode> = hits
        .iter()
        .map(|h| {
            let href = match &h.library_album_id {
                Some(id) => Route::Album { id: id.clone() }.to_string(),
                None => Route::DiscoverAlbum { mbid: h.rg_mbid.clone() }.to_string(),
            };
            let line = [Some(h.artist.clone()), h.year.map(|y| y.to_string()), h.kind.clone()]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" • ");
            let title = h.title.clone();
            dom! {
                <a data-testid="discover-album-hit" href={href}
                    class="min-w-0 flex items-center gap-3 px-3 py-2 rounded-lg border border-white/5 hover:border-brand/30 hover:bg-brand/5 transition">
                    {thumb("list-music")}
                    <div class="min-w-0 flex-1">
                        <p class="text-sm font-semibold text-white truncate">{title}</p>
                        <p class="text-xs text-[var(--text-muted)] truncate">{line}</p>
                    </div>
                </a>
            }
        })
        .collect();
    dom! {
        <section data-testid="discover-albums" class="space-y-2">
            <h2 class="text-sm font-semibold text-[var(--text-secondary)]">{ctx.prefs.text(Msg::DiscoverAlbums)}</h2>
            <div class="grid gap-2 md:grid-cols-2">{..rows}</div>
        </section>
    }
}

/// MusicBrainz songs (D-410): each opens its album page and has Soulseek's Download button
/// for that one song.
fn discover_songs(ctx: &Ctx, hits: &[crate::api::discover::SongHit]) -> DomNode {
    if hits.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let can_grab = crate::pages::artist::grab_capability(ctx);
    let rows: Vec<DomNode> = hits
        .iter()
        .map(|h| {
            let href = Route::DiscoverAlbum { mbid: h.rg_mbid.clone() }.to_string();
            let line = [Some(h.artist.clone()), Some(h.album.clone()), h.year.map(|y| y.to_string())]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" • ");
            let title = h.title.clone();
            let grab = if h.library_track_id.is_some() {
                dom! { <span class="shrink-0 text-micro font-semibold rounded px-1.5 py-px bg-brand/15 text-brand">{ctx.prefs.text(Msg::DiscoverInLibraryBadge)}</span> }
            } else {
                let request = crate::api::soulseek::GrabRequest {
                    artist: h.artist.clone(),
                    album: h.album.clone(),
                    track: Some(h.title.clone()),
                };
                crate::pages::artist::grab_button(ctx, &can_grab, request, None, None)
            };
            dom! {
                <div data-testid="discover-song-hit"
                    class="min-w-0 flex items-center gap-3 px-3 py-2 rounded-lg border border-white/5 hover:border-brand/30 hover:bg-brand/5 transition">
                    <a href={href} class="flex min-w-0 flex-1 items-center gap-3">
                        {thumb("music")}
                        <div class="min-w-0 flex-1">
                            <p class="text-sm font-semibold text-white truncate">{title}</p>
                            <p class="text-xs text-[var(--text-muted)] truncate">{line}</p>
                        </div>
                    </a>
                    <div class="shrink-0 flex items-center">{grab}</div>
                </div>
            }
        })
        .collect();
    dom! {
        <section data-testid="discover-songs" class="space-y-2">
            <h2 class="text-sm font-semibold text-[var(--text-secondary)]">{ctx.prefs.text(Msg::DiscoverSongs)}</h2>
            <div class="grid gap-2 md:grid-cols-2">{..rows}</div>
        </section>
    }
}

/// MusicBrainz artists (D-403): each opens its discovery page, or the library page when held.
fn discover_artists(ctx: &Ctx, hits: &[crate::api::discover::ArtistHit], heading: Msg) -> DomNode {
    if hits.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let rows: Vec<DomNode> = hits
        .iter()
        .map(|h| {
            let href = match &h.library_id {
                Some(id) => Route::Artist { id: id.clone() }.to_string(),
                None => Route::DiscoverArtist { mbid: h.mbid.clone() }.to_string(),
            };
            let name = h.name.clone();
            let facts: String = [h.disambiguation.clone(), h.country.clone()]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" • ");
            let held = if h.library_id.is_some() {
                dom! { <span class="shrink-0 text-micro font-semibold rounded px-1.5 py-px bg-brand/15 text-brand">{ctx.prefs.text(Msg::DiscoverInLibraryBadge)}</span> }
            } else {
                dom! { <span class="hidden" /> }
            };
            dom! {
                <a data-testid="discover-artist-hit" href={href}
                    class="flex items-center gap-3 px-3 py-2 rounded-lg border border-white/5 hover:border-brand/30 hover:bg-brand/5 transition">
                    {icon("user", "w-5 h-5 shrink-0 text-[var(--text-muted)]")}
                    <div class="min-w-0 flex-1">
                        <p class="text-sm font-semibold text-white truncate">{name}</p>
                        <p class="text-xs text-[var(--text-muted)] truncate">{facts}</p>
                    </div>
                    {held}
                </a>
            }
        })
        .collect();
    dom! {
        <section data-testid="discover-artists" class="space-y-2">
            <h2 class="text-sm font-semibold text-[var(--text-secondary)]">{ctx.prefs.text(heading)}</h2>
            <div class="grid gap-2 md:grid-cols-2">{..rows}</div>
        </section>
    }
}

fn discovery_results(
    ctx: &Ctx,
    found: &aether_api_types::podcasts::ShowSearch,
    show_ai: bool,
) -> DomNode {
    use crate::pages::podcasts::{ai, image_url};
    let (hits, hidden) = ai::visible(&found.results, show_ai, |hit| hit.ai_label);
    let cards: Vec<DomNode> = hits
        .into_iter()
        .enumerate()
        .map(|(index, hit)| {
            media_card(
                ctx.prefs.locale.to_computed(),
                Card {
                    href: Route::PodcastPreview {
                        itunes_id: hit.id.to_string(),
                    }
                    .to_string(),
                    covers: image_url(
                        hit.cover_url.as_deref(),
                        300,
                        ctx.session.media_token().as_deref(),
                    )
                    .into_iter()
                    .collect(),
                    title: hit.name.clone(),
                    subtitle: ai::labelled(
                        &ctx.prefs,
                        hit.artist.clone().unwrap_or_default(),
                        hit.ai_label,
                    ),
                    kind: Kind::Podcast,
                    on_play: None,
                    index,
                },
            )
        })
        .collect();
    let content = if cards.is_empty() {
        empty_state(
            "search",
            ctx.prefs.text(Msg::NothingFound),
            ctx.prefs.text(Msg::SearchDiscoverHint),
        )
    } else {
        media_grid(cards)
    };
    let note = ai::hidden_note(&ctx.prefs, hidden);
    dom! { <div data-testid="search-discovery-results">{note}{content}</div> }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let mode = Value::new(Mode::Library);
    let bar = mode_bar(ctx, &mode);
    let show_ai = crate::pages::podcasts::ai::show_ai_state(ctx);
    let selected = Value::new(Group::All);
    // The query the results are for: the top bar's text, once typing paused.
    let settled = Value::new(vertigo::transaction(|c| ctx.query.get(c)));
    let generation = Rc::new(Cell::new(0_u32));
    let watcher =
        ctx.query
            .to_computed()
            .render_value(bind!(settled, generation, |typed: String| {
                let this = generation.get() + 1;
                generation.set(this);
                get_driver().spawn(bind!(settled, generation, async move {
                    get_driver().sleep(DEBOUNCE_MS).await;
                    if generation.get() == this {
                        settled.set(typed);
                    }
                }));
                dom! { <span /> }
            }));

    let query_mode = Computed::from(bind!(settled, mode, |c| (
        settled.get(c),
        mode.get(c).query_body()
    )));
    let body = query_mode.render_value(bind!(ctx, selected, show_ai, |(q, mode): (
        String,
        Mode
    )| {
        let Some(q) = normalize(&q) else {
            return page(
                ctx.prefs.text(Msg::NavSearch),
                empty_state(
                    "search",
                    ctx.prefs.text(Msg::TypeToSearch),
                    ctx.prefs.text(Msg::TypeToSearchHelp),
                ),
            );
        };
        // The query is the user's own text: shown as typed, never translated.
        let heading = fixed_text(q.clone());
        if mode == Mode::Discover {
            let artists = {
                let q = q.clone();
                let found = load(bind!(ctx, async move {
                    crate::api::discover::search_artists(&ctx.client, &q).await
                }));
                resource_view(
                    &ctx.prefs,
                    found,
                    bind!(ctx, |hits: Rc<Vec<crate::api::discover::ArtistHit>>| {
                        discover_artists(&ctx, &hits, Msg::DiscoverArtists)
                    }),
                )
            };
            let albums = {
                let q = q.clone();
                let found = load(bind!(ctx, async move {
                    crate::api::discover::search_albums(&ctx.client, &q).await
                }));
                resource_view(
                    &ctx.prefs,
                    found,
                    bind!(ctx, |hits: Rc<Vec<crate::api::discover::AlbumHit>>| {
                        discover_albums(&ctx, &hits)
                    }),
                )
            };
            let songs = {
                let q = q.clone();
                let found = load(bind!(ctx, async move {
                    crate::api::discover::search_songs(&ctx.client, &q).await
                }));
                resource_view(
                    &ctx.prefs,
                    found,
                    bind!(ctx, |hits: Rc<Vec<crate::api::discover::SongHit>>| {
                        discover_songs(&ctx, &hits)
                    }),
                )
            };
            let resource = load(bind!(ctx, async move {
                crate::api::podcasts::search_shows(&ctx.client, &q).await
            }));
            let pill = crate::pages::podcasts::ai::pill(&ctx.prefs, &show_ai);
            let results = resource_view(
                &ctx.prefs,
                resource,
                bind!(ctx, show_ai, |found: Rc<
                    aether_api_types::podcasts::ShowSearch,
                >| {
                    crate::pages::podcasts::ai::when_known(
                        &show_ai,
                        bind!(ctx, found, |on| discovery_results(&ctx, &found, on)),
                    )
                }),
            );
            return page(
                heading,
                dom! {
                    <div class="space-y-4">
                        <p class="t-meta">{ctx.prefs.text(Msg::SearchDiscoverHint)}</p>
                        {artists}{albums}{songs}
                        {pill}{results}
                    </div>
                },
            );
        }
        let asked = q.clone();
        let resource = load(bind!(ctx, async move {
            ctx.client
                .get::<SearchResponse>(&format!("/api/search?q={}&limit={LIMIT}", encode_query(&q)))
                .await
        }));
        let library = resource_view(
            &ctx.prefs,
            resource,
            bind!(ctx, selected, asked, |found: Rc<SearchResponse>| {
                let bar = filters(&ctx, &found, selected.clone());
                let outside = outside_library(&ctx, &asked);
                let content =
                    selected.render_value(bind!(ctx, found, |group| groups(&ctx, &found, group)));
                // Nothing held: the artists outside the library come before the empty state.
                if Group::All.count(&found) == 0 {
                    dom! { <div>{bar}{outside}{content}</div> }
                } else {
                    dom! { <div>{bar}{content}{outside}</div> }
                }
            }),
        );
        page(heading, library)
    }));

    // Keep peer searches mounted across global-query changes. Only an explicit mode switch
    // retires the existing page and its bounded polling/search cleanup. On wide screens the
    // peer panel sits beside the library results (library first); on phones it follows them.
    let soulseek = mode.render_value(bind!(ctx, |mode| {
        if mode == Mode::Soulseek {
            let panel = crate::pages::soulseek::render(&ctx);
            dom! {
                <aside data-testid="search-peer-panel" class="min-w-0 xl:w-[30rem] xl:shrink-0">
                    {panel}
                </aside>
            }
        } else {
            dom! { <span class="hidden" /> }
        }
    }));

    dom! {
        <div>
            {watcher}{bar}
            <div class="flex flex-col gap-6 xl:flex-row xl:items-start">
                <div data-testid="search-library-column" class="min-w-0 flex-1">{body}</div>
                {soulseek}
            </div>
        </div>
    }
}

fn page(heading: Computed<String>, content: DomNode) -> DomNode {
    dom! {
        <div data-testid="search-page" class="min-h-screen relative overflow-hidden">
            <div class="relative z-(--z-raised) page-shell py-8">
                <div class="mb-8">
                    <div class="flex items-center justify-between mb-6">
                        <div>
                            <h1 class="text-2xl font-semibold mb-2 tracking-tight">{heading}</h1>
                        </div>
                    </div>
                </div>
                {content}
            </div>
        </div>
    }
}

fn filters(ctx: &Ctx, found: &SearchResponse, selected: Value<Group>) -> DomNode {
    let buttons: Vec<DomNode> = Group::ALL.into_iter().map(|group| {
        let count = group.count(found).to_string();
        let pressed = selected.map(move |value| (value == group).to_string());
        let pick = bind!(selected, |_| selected.set(group));
        let id = format!("search-filter-{}", group.id());
        dom! {
            <button type="button" data-testid={id} data-result-count={count.clone()} aria-pressed={pressed} on_click={pick}
                class="shrink-0 rounded-full border border-white/10 px-4 py-2 text-sm hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:text-brand focus-visible:ring-2 focus-visible:ring-brand/60">
                {ctx.prefs.text(group.label())}<span class="ml-2 text-xs tabular-nums">{count}</span>
            </button>
        }
    }).collect();
    let limit = ctx
        .prefs
        .format(|locale| format!("{}: {LIMIT}", Msg::SearchGroupLimit.text(locale)));
    dom! {
        <div class="mb-6 space-y-2 min-w-0">
            <div role="group" aria-label={ctx.prefs.text(Msg::SearchFilters)} class="flex gap-2 overflow-x-auto pb-2">{..buttons}</div>
            <p class="text-xs text-[var(--text-muted)]">{limit}</p>
            <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::SearchFollowedHint)}</p>
        </div>
    }
}

fn section(
    testid: &'static str,
    bar: &'static str,
    title: Computed<String>,
    body: DomNode,
) -> DomNode {
    dom! {
        <section data-testid={testid}>
            <div class="flex items-center gap-3 mb-6">
                <span class={bar}></span>
                <h2 class="font-bold tracking-tight text-white text-2xl">{title}</h2>
                <span class="flex-1 border-t border-white/10"></span>
            </div>
            {body}
        </section>
    }
}

fn top_result(ctx: &Ctx, artist: &Artist) -> DomNode {
    let href = Route::Artist {
        id: artist.id.to_string(),
    }
    .to_string();
    let art = cover_url(
        artist.cover_art.as_deref().unwrap_or_default(),
        300,
        ctx.session.media_token().as_deref(),
    )
    .map(|src| dom! { <img srcset={crate::ui::cover_srcset(&src)} src={src} alt="" class="w-20 h-20 rounded-xl object-cover shrink-0" /> })
    .unwrap_or_else(|| crate::icons::icon("music", "w-20 h-20 text-[var(--text-muted)] shrink-0"));
    let name = artist.name.clone();
    dom! {
        <a data-testid="search-top-result" href={href} class="flex items-center gap-4 rounded-2xl border border-white/10 bg-white/5 p-5 hover:bg-brand/10 focus-visible:ring-2 focus-visible:ring-brand/60 min-w-0">
            {art}
            <div class="min-w-0">
                <p class="text-xs text-brand mb-2">{ctx.prefs.text(Msg::SearchTopArtist)}</p>
                <h2 class="text-2xl font-bold break-words">{name}</h2>
                <p class="t-meta mt-2">{ctx.prefs.text(Msg::SearchOpenArtist)}</p>
            </div>
        </a>
    }
}

fn groups(ctx: &Ctx, found: &SearchResponse, selected: Group) -> DomNode {
    if selected.count(found) == 0 {
        return empty_state(
            "search",
            ctx.prefs.text(Msg::NoMatches),
            ctx.prefs.text(Msg::NoMatchesHelp),
        );
    }
    // Match the reference: feature the server's first library artist, not an invented ranking.
    let top = if selected.shows(Group::Artists) {
        found
            .artists
            .first()
            .map(|artist| top_result(ctx, artist))
            .unwrap_or_else(|| dom! { <span class="hidden" /> })
    } else {
        dom! { <span class="hidden" /> }
    };
    let token = ctx.session.media_token();
    let locale = ctx.prefs.locale.to_computed();
    let artists = if !selected.shows(Group::Artists) || found.artists.is_empty() {
        dom! { <span /> }
    } else {
        let cards: Vec<DomNode> = found
            .artists
            .iter()
            .enumerate()
            .map(|(i, a)| {
                media_card(
                    locale.clone(),
                    Card {
                        href: Route::Artist {
                            id: a.id.to_string(),
                        }
                        .to_string(),
                        covers: Vec::new(),
                        title: a.name.clone(),
                        subtitle: {
                            let albums = a.album_count;
                            ctx.prefs.format(move |l| album_count(l, albums))
                        },
                        kind: Kind::Artist,
                        on_play: None,
                        index: i,
                    },
                )
            })
            .collect();
        section(
            "search-section-artists",
            "w-1 rounded-full shrink-0 h-8 bg-type-artist",
            ctx.prefs.text(Msg::TabArtists),
            media_grid(cards),
        )
    };
    let tracks = if !selected.shows(Group::Tracks) || found.tracks.is_empty() {
        dom! { <span /> }
    } else {
        section(
            "search-section-tracks",
            "w-1 rounded-full shrink-0 h-8 bg-type-track",
            ctx.prefs.text(Msg::TabTracks),
            compact_rows(ctx, found.tracks.clone()),
        )
    };
    let albums = if !selected.shows(Group::Albums) || found.albums.is_empty() {
        dom! { <span /> }
    } else {
        let cards: Vec<DomNode> = found
            .albums
            .iter()
            .enumerate()
            .map(|(i, a)| {
                media_card(
                    locale.clone(),
                    Card {
                        href: Route::Album {
                            id: a.id.to_string(),
                        }
                        .to_string(),
                        covers: cover_url(
                            a.cover_art.as_deref().unwrap_or_default(),
                            300,
                            token.as_deref(),
                        )
                        .into_iter()
                        .collect(),
                        title: a.title.clone(),
                        subtitle: fixed_text(a.artist.name.clone()),
                        kind: Kind::Album,
                        on_play: None,
                        index: i,
                    },
                )
            })
            .collect();
        section(
            "search-section-albums",
            "w-1 rounded-full shrink-0 h-8 bg-type-album",
            ctx.prefs.text(Msg::TabAlbums),
            media_grid(cards),
        )
    };
    let podcasts = if !selected.shows(Group::Podcasts) || found.podcasts.is_empty() {
        dom! { <span /> }
    } else {
        let cards: Vec<_> = found
            .podcasts
            .iter()
            .enumerate()
            .map(|(i, hit)| {
                media_card(
                    locale.clone(),
                    Card {
                        href: Route::PodcastShow { id: hit.id.clone() }.to_string(),
                        covers: crate::pages::podcasts::image_url(
                            hit.image_url.as_deref(),
                            300,
                            token.as_deref(),
                        )
                        .into_iter()
                        .collect(),
                        title: hit.title.clone(),
                        subtitle: fixed_text(hit.author.clone().unwrap_or_default()),
                        kind: Kind::Podcast,
                        on_play: None,
                        index: i,
                    },
                )
            })
            .collect();
        section(
            "search-section-podcasts",
            "w-1 rounded-full shrink-0 h-8 bg-type-podcast",
            ctx.prefs.text(Msg::SectionPodcasts),
            media_grid(cards),
        )
    };
    let episodes = if !selected.shows(Group::Episodes) || found.episodes.is_empty() {
        dom! { <span /> }
    } else {
        let rows: Vec<_> = found.episodes.iter().map(|hit| {
            let href = Route::PodcastShow { id: hit.podcast_id.to_string() }.to_string();
            let date = hit.published_at.as_deref().and_then(|date| date.get(..10)).unwrap_or_default();
            let meta = if date.is_empty() { hit.podcast_title.clone() } else { format!("{} · {date}", hit.podcast_title) };
            dom! {
                <a data-testid="search-episode" href={href} class="block rounded-lg border border-white/10 px-4 py-3 hover:bg-white/5 focus-visible:ring-2 focus-visible:ring-brand/60">
                    <p class="text-sm font-medium text-[var(--text-primary)] break-words">{hit.title.clone()}</p>
                    <p class="text-xs text-[var(--text-muted)] mt-1">{meta}</p>
                </a>
            }
        }).collect();
        section(
            "search-section-episodes",
            "w-1 rounded-full shrink-0 h-8 bg-type-podcast",
            ctx.prefs.text(Msg::PodcastSearchEpisodes),
            dom! { <div class="space-y-2">{..rows}</div> },
        )
    };
    dom! {
        <div class="section-stack">
            {top}
            {artists}
            {tracks}
            {albums}
            {podcasts}
            {episodes}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podcast_only_results_are_not_empty_and_counts_respect_the_selected_group() {
        let found: SearchResponse = serde_json::from_value(serde_json::json!({
            "artists": [], "albums": [], "tracks": [], "audiobooks": [],
            "podcasts": [{"id":"01a2167e-a56d-759c-a175-99a2ba5e608a", "title":"Original CASE", "author":null, "imageUrl":null, "description":null, "episodeCount":3}],
            "episodes": [{"id":"01a2167e-a56e-70e8-8a4e-e1d781e52884", "podcastId":"01a2167e-a56d-759c-a175-99a2ba5e608a", "podcastTitle":"Original CASE", "title":"Episode", "publishedAt":null}]
        })).unwrap();
        assert_eq!(Group::All.count(&found), 2);
        assert_eq!(Group::Podcasts.count(&found), 1);
        assert_eq!(Group::Episodes.count(&found), 1);
        assert_eq!(Group::Tracks.count(&found), 0);
        assert_eq!(Group::Artists.count(&found), 0);
        assert_eq!(Group::Albums.count(&found), 0);
        assert_eq!(found.podcasts[0].title, "Original CASE");
        assert_eq!(
            Group::ALL.len(),
            6,
            "no audiobook/integration filter in this release"
        );
    }

    #[test]
    fn opening_peer_search_keeps_the_library_query_body() {
        assert!(Mode::Soulseek.query_body() == Mode::Library.query_body());
        assert!(Mode::Discover.query_body() != Mode::Library.query_body());
    }

    #[test]
    fn empty_or_blank_query_sends_no_request() {
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("   "), None);
        assert_eq!(normalize("  song 1 ").as_deref(), Some("song 1"));
    }

    #[test]
    fn query_is_percent_encoded() {
        assert_eq!(encode_query("song 1"), "song%201");
        assert_eq!(encode_query("a&b=c#d"), "a%26b%3Dc%23d");
        assert_eq!(encode_query("żó"), "%C5%BC%C3%B3");
        assert_eq!(encode_query("A-z_0.9~"), "A-z_0.9~");
    }
}
