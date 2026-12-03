//! `/`: the Home page (upstream `app/page.tsx` with `features/home/**`).
//!
//! A greeting, then one section per request, each on its own: Library radio, Continue listening, Recently added,
//! Made For You (with the Mood Mixer), Recommended and Popular podcasts. A section shows card blanks while its
//! request runs; once it answers, it shows its cards in a [`carousel`](crate::carousel), and a failed or empty answer
//! hides it, as upstream (React Query leaves no data, so `visible` is false). Library radio is the exception: like
//! upstream, it stays and offers a tile that asks again (and asks again by itself every 30 s while the page is open).
//!
//! Every reply is fenced: a page that has gone, or a newer request of the same section (Refresh against the first
//! load), wins over a late answer. Upstream's Popular artists, Featured playlists and Audiobooks need backends aether
//! does not have yet; they and upstream's query cache are follow-ups (D-323).

use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;

use aether_api_types::library::Artist;
use aether_api_types::mixes::{Mix, MixesRefreshReply};
use aether_api_types::podcasts::DiscoveryItem;
use aether_api_types::recommendations::RecommendedArtist;
use vertigo::{Computed, DomElement, DomNode, DropResource, Value, bind, dom, get_driver};

use crate::api::client::ApiError;
use crate::api::home::{self, Listened, ListenedItem};
use crate::api::mixes;
use crate::api::radio::browser_time_zone;
use crate::carousel::{carousel, carousel_item};
use crate::components::{Card, Kind, media_card_with_progress};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::home_cache::{CHART_STALE_MS, MIXES_STALE_MS, Plan, RECENT_STALE_MS, Slot};
use crate::pages::identification::present::Fence;
use crate::pages::mixes::{SMALL_BUTTON, mix_covers};
use crate::pages::mood_mixer;
use crate::pages::podcasts::{discovery_card, image_url};
use crate::pages::radio::data::{RadioRow, build_radio_row, covers_from, merge_covers};
use crate::pages::radio::{Covers, station_card};
use crate::route::Route;
use crate::ui::{Ctx, cover_url, flag};

/// Upstream `useRadioRow` `refetchInterval` while the row failed.
const RADIO_RETRY_MS: u32 = 30_000;

/// What one Home section shows.
#[derive(Debug)]
pub enum Section<T> {
    Loading,
    Ready(Rc<Vec<T>>),
    /// Failed or empty: upstream renders nothing for it.
    Hidden,
}

impl<T> Clone for Section<T> {
    fn clone(&self) -> Self {
        match self {
            Section::Loading => Section::Loading,
            Section::Ready(list) => Section::Ready(list.clone()),
            Section::Hidden => Section::Hidden,
        }
    }
}

/// Snapshot identity: a new answer is a new state, without equality on the server's types.
impl<T> PartialEq for Section<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Section::Loading, Section::Loading) | (Section::Hidden, Section::Hidden) => true,
            (Section::Ready(a), Section::Ready(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl<T> Section<T> {
    /// A kept or fresh list: its cards, or nothing when it is empty (upstream `visible: loading || items.length > 0`;
    /// a failed first answer hides the section too, see [`settle`]).
    pub fn shown(list: Rc<Vec<T>>) -> Self {
        if list.is_empty() {
            Section::Hidden
        } else {
            Section::Ready(list)
        }
    }
}

/// Awaits `fetch` and shows its answer only while `ticket` is the section's newest request on a mounted page; an
/// answer is handed to `keep` (the cache) too.
pub async fn settle<T: 'static>(
    fence: Fence,
    ticket: u64,
    target: Value<Section<T>>,
    fetch: impl Future<Output = Result<Vec<T>, ApiError>>,
    keep: impl FnOnce(Rc<Vec<T>>),
) {
    let answer = fetch.await;
    if !fence.current(ticket) {
        return;
    }
    match answer {
        Ok(list) => {
            let list = Rc::new(list);
            keep(list.clone());
            target.set(Section::shown(list));
        }
        // Upstream keeps a query's data when a refetch fails: only a section with nothing shown hides.
        Err(_) => {
            if !matches!(vertigo::transaction(|c| target.get(c)), Section::Ready(_)) {
                target.set(Section::Hidden);
            }
        }
    }
}

/// Upstream `HomeHero` `getGreeting`: before noon, before six, then evening (local time).
pub fn greeting(hour: u32) -> Msg {
    match hour {
        0..=11 => Msg::GoodMorning,
        12..=17 => Msg::GoodAfternoon,
        _ => Msg::GoodEvening,
    }
}

/// The local hour of `utc_ms` for a zone `offset_secs` east of UTC.
pub fn local_hour(utc_ms: u64, offset_secs: i32) -> u32 {
    let local = (utc_ms / 1000) as i64 + i64::from(offset_secs);
    (local.rem_euclid(86_400) / 3_600) as u32
}

/// A card's second line.
#[derive(Debug, Clone, PartialEq)]
pub enum Subtitle {
    Artist,
    Podcast,
    Text(String),
}

/// One card of a Home row, before it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub href: String,
    pub cover: Option<String>,
    pub title: String,
    pub subtitle: Subtitle,
    pub podcast: bool,
    /// Percent heard (podcasts).
    pub progress: Option<f64>,
    /// A recommended artist the library has no page for: the card searches for the name instead.
    pub search: Option<String>,
}

/// Library ids are UUIDs (as the artist route accepts them).
fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Upstream `ContinueListening`: an artist opens its page under the label "Artist"; a podcast opens its show, with
/// its author (or "Podcast") and the progress bar. Kinds aether-web has no page for are left out.
pub fn listened_tile(item: &ListenedItem, token: Option<&str>) -> Option<Tile> {
    match item.listened() {
        Listened::Artist => Some(Tile {
            href: Route::Artist {
                id: item.id.clone(),
            }
            .to_string(),
            cover: item
                .cover_art
                .as_deref()
                .and_then(|art| cover_url(art, 300, token)),
            title: item.name.clone(),
            subtitle: Subtitle::Artist,
            podcast: false,
            progress: None,
            search: None,
        }),
        Listened::Podcast => Some(Tile {
            href: Route::PodcastShow {
                id: item.id.clone(),
            }
            .to_string(),
            cover: image_url(item.cover_art.as_deref(), 300, token),
            title: item.name.clone(),
            subtitle: match item.author.as_deref().filter(|a| !a.is_empty()) {
                Some(author) => Subtitle::Text(author.to_owned()),
                None => Subtitle::Podcast,
            },
            podcast: true,
            progress: item.progress,
            search: None,
        }),
        Listened::Other => None,
    }
}

/// Upstream `ArtistsGrid` for Recently added: the artist's page, "Artist".
pub fn artist_tile(artist: &Artist, token: Option<&str>) -> Tile {
    Tile {
        href: Route::Artist {
            id: artist.id.to_string(),
        }
        .to_string(),
        cover: artist
            .cover_art
            .as_deref()
            .and_then(|art| cover_url(art, 300, token)),
        title: artist.name.clone(),
        subtitle: Subtitle::Artist,
        podcast: false,
        progress: None,
        search: None,
    }
}

/// Upstream `ArtistsGrid` for Recommended. A library artist opens its page; an artist aether knows only by name (its
/// id is the name, D-113) has no page, so the card searches for it.
pub fn recommended_tile(artist: &RecommendedArtist, token: Option<&str>) -> Tile {
    let library = is_uuid(&artist.id);
    Tile {
        href: if library {
            Route::Artist {
                id: artist.id.clone(),
            }
            .to_string()
        } else {
            Route::Search.to_string()
        },
        cover: artist
            .cover_art
            .as_deref()
            .and_then(|art| cover_url(art, 300, token)),
        title: artist.name.clone(),
        subtitle: Subtitle::Artist,
        podcast: false,
        progress: None,
        search: (!library).then(|| artist.name.clone()),
    }
}

/// How Refresh ended (upstream: the POST, then React Query refetches `GET /mixes`).
#[derive(Debug, PartialEq)]
pub enum Refreshed {
    /// The fresh draw, as `GET /mixes` lists it.
    Listed(Vec<Mix>),
    /// The draw was made but the list did not answer: the row keeps what it shows (React Query keeps its data).
    Kept,
}

/// Upstream `handleRefreshMixes`: a failed POST is an error (the toast); after it succeeds the row is the refetched
/// list, never the POST's own reply.
pub async fn refresh_then_list<P, L, F>(post: P, list: L) -> Result<Refreshed, ApiError>
where
    P: Future<Output = Result<MixesRefreshReply, ApiError>>,
    L: FnOnce() -> F,
    F: Future<Output = Result<Vec<Mix>, ApiError>>,
{
    post.await?;
    Ok(match list().await {
        Ok(mixes) => Refreshed::Listed(mixes),
        Err(_) => Refreshed::Kept,
    })
}

fn tile_card(ctx: &Ctx, tile: &Tile, index: usize) -> DomNode {
    let subtitle = match &tile.subtitle {
        Subtitle::Artist => ctx.prefs.text(Msg::ArtistEyebrow),
        Subtitle::Podcast => ctx.prefs.text(Msg::PodcastEyebrow),
        Subtitle::Text(text) => Value::new(text.clone()).to_computed(),
    };
    let card = media_card_with_progress(
        ctx.prefs.locale.to_computed(),
        Card {
            href: tile.href.clone(),
            covers: tile.cover.iter().cloned().collect(),
            title: tile.title.clone(),
            subtitle,
            kind: if tile.podcast {
                Kind::Podcast
            } else {
                Kind::Artist
            },
            on_play: None,
            index,
        },
        tile.progress,
    );
    match &tile.search {
        // The search page reads the top bar's box, so the card fills it on its way there.
        Some(name) => {
            let query = ctx.query.clone();
            let name = name.clone();
            let fill = move |_| query.set(name.clone());
            carousel_item(dom! { <div on_click={fill}>{card}</div> })
        }
        None => carousel_item(card),
    }
}

/// Upstream `SectionHeader` (size md): coloured bar, title, optional badge, hairline, then a "Show all" link or the
/// section's own actions.
fn header(
    bar: &'static str,
    title: Computed<String>,
    badge: Option<Computed<String>>,
    end: DomNode,
) -> DomNode {
    let bar_class = format!("w-1 rounded-full shrink-0 h-7 {bar}");
    let badge = match badge {
        Some(text) => dom! {
            <span class="inline-flex items-center px-2 py-0.5 rounded-full text-xs font-medium ring-1 bg-type-track/20 text-white ring-type-track/40">{text}</span>
        },
        None => dom! { <span class="hidden" /> },
    };
    dom! {
        <div class="flex items-center gap-3 mb-4">
            <span aria-hidden="true" class={bar_class}></span>
            <h2 class="font-bold tracking-tight text-white text-xl">{title}</h2>
            {badge}
            <span class="flex-1 border-t border-white/10"></span>
            {end}
        </div>
    }
}

fn show_all(ctx: &Ctx, to: Route) -> DomNode {
    dom! {
        <a class="flex items-center gap-1 -my-3 py-3 min-h-[44px] text-xs text-[var(--text-muted)] hover:text-white transition-colors group shrink-0"
            href={to.to_string()}>
            {ctx.prefs.text(Msg::ShowAll)}
            {icon("chevron-right", "w-3.5 h-3.5 group-hover:translate-x-1 transition-transform")}
        </a>
    }
}

/// Upstream `PodcastShelfPlaceholder`: a row of card-sized blanks.
fn placeholder(ctx: &Ctx) -> DomNode {
    let cells = (0..8)
        .map(|_| {
            carousel_item(dom! {
                <div data-placeholder-card="true">
                    <div class="aspect-square w-full rounded-lg bg-[var(--bg-tertiary)] ring-1 ring-white/10 animate-pulse"></div>
                    <div class="h-0.5 mt-1"></div>
                    <div class="pt-1.5 px-0.5">
                        <div class="h-5 py-1"><div class="h-full w-3/4 rounded bg-white/[0.06]"></div></div>
                        <div class="mt-0.5 h-4 py-0.5"><div class="h-full w-1/2 rounded bg-white/[0.04]"></div></div>
                    </div>
                </div>
            })
        })
        .collect();
    carousel(&ctx.prefs, cells)
}

/// A card row's section: header and blanks while loading, header and cards once ready, nothing when hidden.
fn row_section<T: 'static>(
    ctx: &Ctx,
    testid: &'static str,
    head: Rc<dyn Fn() -> DomNode>,
    state: &Value<Section<T>>,
    cards: fn(&Ctx, &[T]) -> Vec<DomNode>,
) -> DomNode {
    let ctx = ctx.clone();
    state.render_value(move |s| {
        let body = match s {
            Section::Hidden => return dom! { <span class="hidden" /> },
            Section::Loading => placeholder(&ctx),
            Section::Ready(list) => carousel(&ctx.prefs, cards(&ctx, &list)),
        };
        dom! {
            <section data-testid={testid}>
                {head()}
                {body}
            </section>
        }
    })
}

/// The cards of a row of [`Tile`]s.
fn tile_cards<T>(
    ctx: &Ctx,
    list: &[T],
    tiles: fn(&T, Option<&str>) -> Option<Tile>,
) -> Vec<DomNode> {
    let token = ctx.session.current_token();
    list.iter()
        .filter_map(|item| tiles(item, token.as_deref()))
        .enumerate()
        .map(|(i, tile)| tile_card(ctx, &tile, i))
        .collect()
}

/// Upstream `PodcastShelf`: each chart show opens its preview, the author under its title.
fn podcast_cards(ctx: &Ctx, list: &[DiscoveryItem]) -> Vec<DomNode> {
    list.iter()
        .enumerate()
        .map(|(i, show)| carousel_item(discovery_card(ctx, show, i)))
        .collect()
}

/// Starts a section's request (browser only) under a new ticket of its fence.
fn start<T: 'static>(
    fence: &Fence,
    state: &Value<Section<T>>,
    slot: &Slot<T>,
    fetch: impl Future<Output = Result<Vec<T>, ApiError>> + 'static,
) {
    if !get_driver().is_browser() {
        return;
    }
    let ticket = fence.begin();
    let slot = slot.clone();
    get_driver().spawn(settle(
        fence.clone(),
        ticket,
        state.clone(),
        fetch,
        move |list| slot.store(list, now_ms()),
    ));
}

/// The browser's clock (ms since the epoch); 0 while the server renders.
fn now_ms() -> u64 {
    if get_driver().is_browser() {
        get_driver().utc_now()
    } else {
        0
    }
}

/// What a section starts as for a visit's cache plan, and whether it asks the server.
pub fn opening<T>(plan: Plan<T>) -> (Section<T>, bool) {
    match plan {
        Plan::Fetch => (Section::Loading, true),
        Plan::Show(list) => (Section::shown(list), false),
        Plan::ShowAndFetch(list) => (Section::shown(list), true),
    }
}

/// A section for this visit: its kept answer when there is one, and its request when the cache says so (upstream's
/// stale time, D-323).
fn cached<T: 'static, F>(
    fence: &Fence,
    slot: &Slot<T>,
    stale_ms: u64,
    fetch: impl FnOnce() -> F,
) -> Value<Section<T>>
where
    F: Future<Output = Result<Vec<T>, ApiError>> + 'static,
{
    if !get_driver().is_browser() {
        return Value::new(Section::Loading);
    }
    let (initial, ask) = opening(slot.visit(now_ms(), stale_ms));
    let state = Value::new(initial);
    if ask {
        start(fence, &state, slot, fetch());
    }
    state
}

fn hero(ctx: &Ctx) -> DomNode {
    // The server renders without the listener's clock: the greeting is written once the app runs.
    let hour = if get_driver().is_browser() {
        local_hour(get_driver().utc_now(), get_driver().timezone_offset())
    } else {
        12
    };
    dom! {
        <header class="page-shell pt-6 pb-5" data-testid="home-hero">
            <div class="flex flex-wrap items-end justify-between gap-4">
                <div class="min-w-0">
                    <h1 class="t-page-title">{ctx.prefs.text(greeting(hour))}</h1>
                    <p class="mt-2 text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::HomeTagline)}</p>
                </div>
            </div>
        </header>
    }
}

/// What the Library radio row shows.
#[derive(Clone, PartialEq)]
enum RadioState {
    Loading,
    Failed,
    Ready(Rc<RadioRow>),
}

/// Loads Home's stations (`covers=none`), then lends them covers from the full row; while it fails and the page is
/// open, asks again every 30 s.
fn load_radio(ctx: &Ctx, fence: &Fence, state: &Value<RadioState>, covers: &Value<Covers>) {
    if !get_driver().is_browser() {
        return;
    }
    let ticket = fence.begin();
    let (ctx, fence, state, covers) = (ctx.clone(), fence.clone(), state.clone(), covers.clone());
    get_driver().spawn(async move {
        loop {
            let tz = browser_time_zone();
            let now = now_ms();
            let offset = get_driver().timezone_offset();
            let previous = ctx.home.radio.borrow().clone();
            if let Some(snapshot) = &previous {
                covers.set(snapshot.covers.clone());
                state.set(RadioState::Ready(snapshot.row.clone()));
                if snapshot.fresh(now, offset, &tz) {
                    return;
                }
            }
            let answer = home::home_radio_stations(&ctx.client, &tz).await;
            if !fence.current(ticket) {
                return;
            }
            match answer {
                Ok(reply) => {
                    let row = Rc::new(build_radio_row(&reply.stations));
                    covers.set(Rc::new(row.covers.clone()));
                    state.set(RadioState::Ready(row.clone()));
                    let full = home::home_radio_row(&ctx.client, &tz).await;
                    if fence.current(ticket)
                        && let Ok(full) = full
                    {
                        let shown = vertigo::transaction(|c| covers.get(c));
                        let merged =
                            Rc::new(merge_covers(&shown, covers_from(&row, &full.stations)));
                        covers.set(merged.clone());
                        *ctx.home.radio.borrow_mut() = Some(super::home_cache::RadioSnapshot {
                            row,
                            covers: merged,
                            day: super::home_cache::local_day(now, offset),
                            zone: tz,
                            fetched: now,
                        });
                    }
                    return;
                }
                Err(_) if previous.is_none() => state.set(RadioState::Failed),
                Err(_) => {}
            }
            get_driver().sleep(RADIO_RETRY_MS).await;
            if !fence.current(ticket) {
                return;
            }
        }
    });
}

/// Keep a single set of station controls across breakpoints. Page wrappers become
/// display:contents on desktop so the existing carousel keeps its card geometry.
fn station_pages(ctx: &Ctx, cells: Vec<DomNode>) -> DomNode {
    let mut cells = cells.into_iter();
    let mut pages = Vec::new();
    while cells.len() > 0 {
        let group: Vec<_> = cells
            .by_ref()
            .take(6)
            .map(|cell| {
                dom! {
                    <div class="min-w-0 lg:flex-shrink-0 lg:snap-start lg:w-(--card-w)">{cell}</div>
                }
            })
            .collect();
        pages.push(dom! {
            <div class="grid w-full shrink-0 snap-start grid-cols-2 grid-rows-3 sm:grid-cols-3 sm:grid-rows-2 gap-(--card-gap) lg:contents">{..group}</div>
        });
    }
    crate::carousel::paged_carousel(&ctx.prefs, pages)
}

fn station_blanks(ctx: &Ctx) -> DomNode {
    let cells = (0..6)
        .map(|_| {
            dom! { <div class="h-30 rounded-lg bg-[var(--bg-primary)] border border-white/10 animate-pulse"></div> }
        })
        .collect();
    station_pages(ctx, cells)
}

/// Upstream `LibraryRadioStations` on Home: every station of the home row in one carousel; a failed row is one
/// tile that asks again.
fn library_radio(ctx: &Ctx, alive: &Rc<Cell<bool>>) -> DomNode {
    let fence = Fence::new(alive.clone());
    let state = Value::new(RadioState::Loading);
    let covers: Value<Covers> = Value::new(Rc::default());
    let loading: Value<Option<String>> = Value::new(None);
    load_radio(ctx, &fence, &state, &covers);
    let body = state.render_value(bind!(ctx, fence, state, covers, loading, |s: RadioState| {
        match s {
            RadioState::Loading => station_blanks(&ctx),
            RadioState::Failed => {
                let again = bind!(ctx, fence, state, covers, |_| {
                    state.set(RadioState::Loading);
                    load_radio(&ctx, &fence, &state, &covers);
                });
                let tile = dom! {
                    <button type="button" data-testid="home-radio-retry" on_click={again}
                        class="relative group overflow-hidden text-left bg-[var(--bg-primary)] border border-white/10 hover:border-brand/40 rounded-lg transition-[border-color] duration-150 w-full h-30">
                        <div aria-hidden="true" class="absolute inset-0 bg-gradient-to-br from-brand/30 to-transparent"></div>
                        <div class="absolute inset-0 p-3 flex flex-col justify-end">
                            <h3 class="text-base font-bold text-white truncate tracking-tight leading-tight">{ctx.prefs.text(Msg::RadioStations)}</h3>
                            <p class="text-xs truncate text-white/75">{ctx.prefs.text(Msg::RadioRowRetry)}</p>
                        </div>
                    </button>
                };
                station_pages(&ctx, vec![tile])
            }
            RadioState::Ready(row) => {
                let cards = row
                    .stations()
                    .enumerate()
                    .map(|(i, station)| station_card(&ctx, station, &covers, i, &loading))
                    .collect();
                station_pages(&ctx, cards)
            }
        }
    }));
    dom! {
        <section data-testid="home-library-radio">
            {header("bg-brand", ctx.prefs.text(Msg::LibraryRadio), None, show_all(ctx, Route::Radio))}
            {body}
        </section>
    }
}

/// Upstream `MixesGrid`: a card per mix, four covers, `N tracks`.
fn mix_cards(ctx: &Ctx, list: &[Mix]) -> Vec<DomNode> {
    let token = ctx.session.current_token();
    list.iter()
        .enumerate()
        .map(|(index, mix)| {
            let n = mix.track_count;
            let card = media_card_with_progress(
                ctx.prefs.locale.to_computed(),
                Card {
                    href: Route::Mix { id: mix.id.clone() }.to_string(),
                    covers: mix_covers(mix, token.as_deref()),
                    title: crate::server_names::server_text(ctx.prefs.current(), &mix.name),
                    subtitle: ctx.prefs.format(move |l| i18n::track_total(l, n)),
                    kind: Kind::Playlist,
                    on_play: None,
                    index,
                },
                None,
            );
            carousel_item(dom! { <div data-mix-card="true">{card}</div> })
        })
        .collect()
}

fn load_mixes(ctx: &Ctx, fence: &Fence, state: &Value<Section<Mix>>) {
    let client = ctx.client.clone();
    start(fence, state, &ctx.home.mixes, async move {
        mixes::mixes(&client, &browser_time_zone()).await
    });
}

/// Upstream "Made For You": shown while loading or with mixes; Mood Mixer and Refresh in its header. Refresh draws
/// again and refetches the list. Returns the section and the Mood Mixer dialog (kept outside the section, so a
/// reload of the row never closes it).
fn made_for_you(ctx: &Ctx, alive: &Rc<Cell<bool>>) -> (DomNode, DomNode) {
    let fence = Fence::new(alive.clone());
    let client = ctx.client.clone();
    let state = cached(&fence, &ctx.home.mixes, MIXES_STALE_MS, || async move {
        mixes::mixes(&client, &browser_time_zone()).await
    });
    let refreshing = Value::new(false);
    let mixer_open = Value::new(false);
    let reload: Rc<dyn Fn()> = Rc::new(bind!(ctx, fence, state, || load_mixes(
        &ctx, &fence, &state
    )));
    let mixer = mood_mixer::dialog(ctx, &mixer_open, &Fence::new(alive.clone()), reload);

    let refresh = bind!(ctx, fence, state, refreshing, |_| {
        if vertigo::transaction(|c| refreshing.get(c)) || !get_driver().is_browser() {
            return;
        }
        refreshing.set(true);
        // A new ticket: the first load, if it is still out, can no longer overwrite the fresh draw.
        let ticket = fence.begin();
        get_driver().spawn(bind!(ctx, fence, state, refreshing, async move {
            let tz = browser_time_zone();
            let (client, list_tz) = (ctx.client.clone(), tz.clone());
            let answer = refresh_then_list(mixes::refresh(&ctx.client, &tz), || async move {
                mixes::mixes(&client, &list_tz).await
            })
            .await;
            if !fence.current(ticket) {
                return;
            }
            match answer {
                Ok(Refreshed::Listed(list)) => {
                    let list = Rc::new(list);
                    ctx.home.mixes.store(list.clone(), now_ms());
                    state.set(Section::shown(list));
                }
                Ok(Refreshed::Kept) => {}
                Err(_) => ctx.notify(ctx.prefs.now(Msg::MixesRefreshFailed)),
            }
            refreshing.set(false);
        }));
    });
    let refresh_label = {
        let (refreshing, locale) = (refreshing.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            let msg = if refreshing.get(c) {
                Msg::Refreshing
            } else {
                Msg::Refresh
            };
            msg.text(locale.get(c)).to_owned()
        })
    };
    let refresh_disabled = flag(refreshing.to_computed());
    let head: Rc<dyn Fn() -> DomNode> = Rc::new(bind!(
        ctx,
        refresh,
        refresh_label,
        refreshing,
        refresh_disabled,
        mixer_open,
        || {
            let refresh_icon = refreshing.render_value(|busy| {
                if busy {
                    icon("loader-circle", "w-3.5 h-3.5 animate-spin")
                } else {
                    icon(
                        "refresh-cw",
                        "w-3.5 h-3.5 group-hover:rotate-180 transition-transform duration-150",
                    )
                }
            });
            let action = dom! {
                <span class="shrink-0 flex items-center gap-2">
                    {mood_mixer::button(&ctx, &mixer_open)}
                    <button type="button" class={SMALL_BUTTON} aria-label={ctx.prefs.text(Msg::RefreshMixes)} disabled={refresh_disabled.clone()}
                        on_click={refresh.clone()}>
                        {refresh_icon}
                        <span class="hidden sm:inline">{refresh_label.clone()}</span>
                    </button>
                </span>
            };
            header(
                "bg-type-track",
                ctx.prefs.text(Msg::MadeForYou),
                None,
                action,
            )
        }
    ));
    let ctx = ctx.clone();
    let section = state.render_value(move |s| {
        let body = match s {
            Section::Hidden => return dom! { <span class="hidden" /> },
            Section::Loading => placeholder(&ctx),
            Section::Ready(list) => carousel(&ctx.prefs, mix_cards(&ctx, &list)),
        };
        dom! {
            <section data-testid="home-made-for-you">
                {head()}
                {body}
            </section>
        }
    });
    (section, mixer)
}

fn simple_head(
    ctx: &Ctx,
    bar: &'static str,
    title: Msg,
    badge: Option<Msg>,
    all: Option<Route>,
) -> Rc<dyn Fn() -> DomNode> {
    let ctx = ctx.clone();
    Rc::new(move || {
        let end = match all.clone() {
            Some(route) => show_all(&ctx, route),
            None => dom! { <span class="hidden" /> },
        };
        header(
            bar,
            ctx.prefs.text(title),
            badge.map(|b| ctx.prefs.text(b)),
            end,
        )
    })
}

pub fn render(ctx: &Ctx) -> DomNode {
    let alive = Rc::new(Cell::new(true));

    let fence = || Fence::new(alive.clone());
    let client = ctx.client.clone();
    let listened = cached(
        &fence(),
        &ctx.home.listened,
        RECENT_STALE_MS,
        || async move { home::recently_listened(&client).await },
    );
    let client = ctx.client.clone();
    let added = cached(&fence(), &ctx.home.added, RECENT_STALE_MS, || async move {
        home::recently_added(&client).await
    });
    let client = ctx.client.clone();
    let recommended = cached(
        &fence(),
        &ctx.home.recommended,
        MIXES_STALE_MS,
        || async move { home::for_you(&client).await },
    );
    let client = ctx.client.clone();
    let podcasts = cached(
        &fence(),
        &ctx.home.podcasts,
        CHART_STALE_MS,
        || async move { home::popular_podcasts(&client).await },
    );

    let radio = library_radio(ctx, &alive);
    let listened = row_section(
        ctx,
        "home-continue-listening",
        simple_head(
            ctx,
            "bg-brand",
            Msg::ContinueListening,
            None,
            Some(Route::Artists),
        ),
        &listened,
        |ctx, list| tile_cards(ctx, list, listened_tile),
    );
    let added = row_section(
        ctx,
        "home-recently-added",
        simple_head(
            ctx,
            "bg-type-artist",
            Msg::RecentlyAdded,
            None,
            Some(Route::Artists),
        ),
        &added,
        |ctx, list| tile_cards(ctx, list, |a, token| Some(artist_tile(a, token))),
    );
    let (mixes, mixer) = made_for_you(ctx, &alive);
    let recommended = row_section(
        ctx,
        "home-recommended",
        // Upstream's "Show all" opens `/discover`, which aether-web does not have yet.
        simple_head(
            ctx,
            "bg-type-artist",
            Msg::Recommended,
            Some(Msg::LocalEngine),
            None,
        ),
        &recommended,
        |ctx, list| tile_cards(ctx, list, |a, token| Some(recommended_tile(a, token))),
    );
    let podcasts = row_section(
        ctx,
        "home-popular-podcasts",
        simple_head(
            ctx,
            "bg-type-podcast",
            Msg::PopularPodcasts,
            None,
            Some(Route::Podcasts),
        ),
        &podcasts,
        podcast_cards,
    );

    let root = DomElement::new("div")
        .attr_static("class", "min-h-screen")
        .attr_static("data-testid", "home-page");
    let (gone, kept) = (alive.clone(), ctx.home.clone());
    root.append_drop_resource(DropResource::new(move || {
        gone.set(false);
        kept.leave(now_ms());
    }));
    let root = root.child(hero(ctx)).child(dom! {
        <div class="section-stack relative page-shell page-end pt-2">
            {radio}
            {listened}
            {added}
            {mixes}
            {recommended}
            {podcasts}
        </div>
    });
    root.child(mixer).into()
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use serde_json::json;

    fn run<T>(fut: impl Future<Output = T>) -> T {
        let mut fut = pin!(fut);
        match fut.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("still pending"),
        }
    }

    fn err() -> ApiError {
        ApiError {
            status: Some(500),
            message: "boom".into(),
        }
    }

    #[test]
    fn a_section_hides_when_its_answer_was_empty() {
        assert_eq!(Section::<u8>::shown(Rc::new(vec![])), Section::Hidden);
        match Section::shown(Rc::new(vec![1_u8, 2])) {
            Section::Ready(list) => assert_eq!(*list, vec![1, 2]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_late_answer_never_overwrites_a_newer_one_or_a_page_that_has_gone() {
        let alive = Rc::new(Cell::new(true));
        let fence = Fence::new(alive.clone());
        let target: Value<Section<u8>> = Value::new(Section::Loading);
        let old = fence.begin();
        let new = fence.begin();
        run(settle(
            fence.clone(),
            new,
            target.clone(),
            std::future::ready(Ok(vec![2])),
            |_| {},
        ));
        run(settle(
            fence.clone(),
            old,
            target.clone(),
            std::future::ready(Ok(vec![1])),
            |_| {},
        ));
        match vertigo::transaction(|c| target.get(c)) {
            Section::Ready(list) => assert_eq!(*list, vec![2]),
            other => panic!("{other:?}"),
        }
        let last = fence.begin();
        alive.set(false);
        run(settle(
            fence,
            last,
            target.clone(),
            std::future::ready(Err(err())),
            |_| {},
        ));
        assert!(matches!(
            vertigo::transaction(|c| target.get(c)),
            Section::Ready(_)
        ));
    }

    #[test]
    fn a_failed_background_answer_keeps_what_is_shown_and_answers_are_kept() {
        let fence = Fence::new(Rc::new(Cell::new(true)));
        let shown = Rc::new(vec![1_u8]);
        let target = Value::new(Section::Ready(shown.clone()));
        let ticket = fence.begin();
        run(settle(
            fence.clone(),
            ticket,
            target.clone(),
            std::future::ready(Err(err())),
            |_| panic!("an error is not kept"),
        ));
        assert_eq!(
            vertigo::transaction(|c| target.get(c)),
            Section::Ready(shown)
        );

        let kept = std::cell::RefCell::new(None);
        let ticket = fence.begin();
        run(settle(
            fence.clone(),
            ticket,
            target.clone(),
            std::future::ready(Ok(vec![3])),
            |list| *kept.borrow_mut() = Some((*list).clone()),
        ));
        assert_eq!(*kept.borrow(), Some(vec![3]));

        // A first load that fails still hides the section.
        let first: Value<Section<u8>> = Value::new(Section::Loading);
        let ticket = fence.begin();
        run(settle(
            fence,
            ticket,
            first.clone(),
            std::future::ready(Err(err())),
            |_| {},
        ));
        assert_eq!(vertigo::transaction(|c| first.get(c)), Section::Hidden);
    }

    #[test]
    fn a_visit_opens_from_the_cache_and_asks_only_when_stale_or_empty() {
        let (state, ask) = opening::<u8>(Plan::Fetch);
        assert_eq!((state, ask), (Section::Loading, true));
        let kept = Rc::new(vec![4_u8]);
        assert_eq!(
            opening(Plan::Show(kept.clone())),
            (Section::Ready(kept.clone()), false)
        );
        assert_eq!(
            opening(Plan::ShowAndFetch(kept.clone())),
            (Section::Ready(kept), true)
        );
        assert_eq!(
            opening::<u8>(Plan::Show(Rc::new(vec![]))),
            (Section::Hidden, false)
        );
    }

    #[test]
    fn the_greeting_follows_the_local_hour() {
        assert_eq!(greeting(0), Msg::GoodMorning);
        assert_eq!(greeting(11), Msg::GoodMorning);
        assert_eq!(greeting(12), Msg::GoodAfternoon);
        assert_eq!(greeting(17), Msg::GoodAfternoon);
        assert_eq!(greeting(18), Msg::GoodEvening);
        assert_eq!(greeting(23), Msg::GoodEvening);
        // 2026-11-27 10:30 UTC: 11:30 in Warsaw (+1 h), 05:30 in New York (-5 h), 23:30 in Auckland (+13 h).
        let utc = 1_795_775_400_000;
        assert_eq!(local_hour(utc, 0), 10);
        assert_eq!(local_hour(utc, 3_600), 11);
        assert_eq!(local_hour(utc, -5 * 3_600), 5);
        assert_eq!(local_hour(utc, 13 * 3_600), 23);
        assert_eq!(local_hour(0, -3_600), 23);
    }

    fn listened(v: serde_json::Value) -> ListenedItem {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn continue_listening_opens_artists_and_shows_and_skips_other_kinds() {
        let artist = listened(
            json!({"id": "01a1d732-5e21-7190-aca2-dcc705aaf906", "name": "Untagged Artist",
            "coverArt": "01a1d732-5e21-7190-aca2-dcc705aaf906", "type": "artist"}),
        );
        let tile = listened_tile(&artist, Some("t")).unwrap();
        assert_eq!(tile.href, "/artist?id=01a1d732-5e21-7190-aca2-dcc705aaf906");
        assert_eq!(
            tile.cover.as_deref(),
            Some("/api/library/cover-art/01a1d732-5e21-7190-aca2-dcc705aaf906?size=300&token=t")
        );
        assert_eq!(
            (tile.subtitle, tile.podcast, tile.progress),
            (Subtitle::Artist, false, None)
        );

        let show = listened(
            json!({"id": "01a1d732-73f5-741e-8603-638478e907b3", "name": "Race Show",
            "coverArt": "http://127.0.0.1:46427/img/race.png", "type": "podcast", "author": "Race Author",
            "progress": 10}),
        );
        let tile = listened_tile(&show, Some("t")).unwrap();
        assert_eq!(
            tile.href,
            "/podcasts/show?id=01a1d732-73f5-741e-8603-638478e907b3"
        );
        assert_eq!(
            tile.cover.as_deref(),
            Some(
                "/api/library/cover-art?url=http%3A%2F%2F127.0.0.1%3A46427%2Fimg%2Frace.png&size=300&token=t"
            )
        );
        assert_eq!(tile.subtitle, Subtitle::Text("Race Author".into()));
        assert_eq!((tile.podcast, tile.progress), (true, Some(10.0)));

        let anonymous = listened(
            json!({"id": "01a1d732-73f5-741e-8603-638478e907b3", "name": "Show", "type": "podcast", "author": ""}),
        );
        assert_eq!(
            listened_tile(&anonymous, Some("t")).unwrap().subtitle,
            Subtitle::Podcast
        );
        assert_eq!(
            listened_tile(
                &listened(json!({"id": "b", "name": "Book", "type": "audiobook"})),
                None
            ),
            None
        );
    }

    #[test]
    fn recommended_library_artists_open_their_page_and_name_only_ones_search() {
        let reply: aether_api_types::recommendations::ForYouReply =
            serde_json::from_str(include_str!(
                "../../../aether-api-types/tests/fixtures/m5b_recommendations_response.json"
            ))
            .unwrap();
        let library = recommended_tile(&reply.artists[0], Some("t"));
        assert_eq!(
            library.href,
            "/artist?id=01a2027e-9d94-7611-a1fb-04a304a39867"
        );
        assert_eq!(library.search, None);
        assert!(library.cover.is_some());
        let name_only = recommended_tile(&reply.artists[1], Some("t"));
        assert_eq!(name_only.href, "/search");
        assert_eq!(name_only.search.as_deref(), Some("Nowhere Collective"));
        assert_eq!(name_only.cover, None);
    }

    fn mix(id: &str) -> Mix {
        serde_json::from_value(
            json!({"id": id, "type": "deep-cuts", "name": id, "description": "",
            "trackIds": [], "coverUrls": [], "trackCount": 0}),
        )
        .unwrap()
    }

    #[test]
    fn refresh_shows_the_refetched_list_not_the_posts_reply() {
        let posted = MixesRefreshReply {
            message: "ok".into(),
            mixes: vec![mix("from-post")],
        };
        let answer = run(refresh_then_list(
            std::future::ready(Ok(posted.clone())),
            || std::future::ready(Ok(vec![mix("from-get")])),
        ));
        assert_eq!(answer, Ok(Refreshed::Listed(vec![mix("from-get")])));

        let kept = run(refresh_then_list(std::future::ready(Ok(posted)), || {
            std::future::ready(Err(err()))
        }));
        assert_eq!(kept, Ok(Refreshed::Kept));

        let asked = Cell::new(false);
        let failed = run(refresh_then_list(std::future::ready(Err(err())), || {
            asked.set(true);
            std::future::ready(Ok(vec![]))
        }));
        assert_eq!(failed, Err(err()));
        assert!(!asked.get(), "no refetch after a failed draw");
    }
}
