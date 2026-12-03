//! `/vibe`: the library mapped by sound (upstream `app/vibe/page.tsx`).
//!
//! What is here: the `vibeEmbeddings` gate, the map with its 202 "computing" polling and empty
//! state, a flat (top-down) drawing of the map's points coloured by mood, the mood legend, a search
//! box that finds tracks by name on the map and by sound (`POST /vibe/search`), the selected
//! track's panel (Play, Match Vibe, Similar) and its similar-tracks list with play and queue.
//! `?track=<id>` opens a track's panel and its matches; the player's "match this vibe" button opens
//! it for the current track. "Song path" in a panel waits for an end track (a point or a search
//! pick) and plays upstream's 12-step drift between them. Upstream's WebGL scene and Blend are not
//! ported (`crates/aether-web/README.md`, D-250).

pub mod logic;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use aether_api_types::playback_state::QueueItem;
use aether_api_types::vibe::{
    AlchemyResponse, MapResponse, MapTrack, SearchTrack, SimilarResponse,
};
use vertigo::{
    Computed, DomElement, DomNode, KeyDownEvent, Reactive, Resource, Value, bind, dom, get_driver,
};

use crate::api::client::load;
use crate::api::radio::{SoundRebuild, describe_sound_rebuild, enrichment_progress, sound_rebuild};
use crate::api::vibe::{self as api, Features, MapState, SEARCH_LIMIT};
use crate::i18n::{self, Msg, UiError};
use crate::icons::icon;
use crate::prefs::Prefs;
use crate::route::Route;
use crate::ui::{Ctx, cover_url, fixed_text, flag_now};
use logic::{CacheUse, Column, Found, Generation, Picks, SoundFailure, Via};

/// How often a map that is still being computed is asked for again (upstream: every 4 s).
const POLL_MS: u32 = 4000;
/// Give up polling after an hour; the page offers "Try again".
const MAX_POLLS: u32 = 900;
/// Idle time before the search box's text is searched by name (upstream: 150 ms).
const DEBOUNCE_MS: u32 = 250;
/// Further idle time before the same text is also searched by sound (`POST /vibe/search` runs the
/// text model), so typing does not send one request per pause.
const SOUND_DEBOUNCE_MS: u32 = 350;
/// Name matches listed under the search box (upstream `searchLibrary` default).
const NAME_LIMIT: usize = 8;
/// Set once the map's first-visit hint is dismissed (upstream `kima_vibe_onboarding_seen`), so it
/// stays dismissed across visits and reloads.
const HINT_SEEN_KEY: &str = "aether-web.vibe-hint-seen";

fn hint_seen(storage: &dyn crate::auth::Storage) -> bool {
    storage.get(HINT_SEEN_KEY).as_deref() == Some("true")
}

fn mark_hint_seen(storage: &dyn crate::auth::Storage) {
    storage.set(HINT_SEEN_KEY, "true");
}

/// Vibe state that outlives one visit to the page, kept in [`Ctx`]: the loaded map (upstream keeps
/// it in React Query for an hour) and the generation of the map loader, so a page left and opened
/// again never leaves an older polling loop running.
#[derive(Clone, Default)]
pub struct Shared {
    loader: Generation,
    kept: Rc<RefCell<Option<Kept>>>,
}

#[derive(Clone)]
struct Kept {
    map: Rc<MapResponse>,
    fetched_at: u64,
}

impl Shared {
    fn kept(&self) -> Option<Kept> {
        self.kept.borrow().clone()
    }

    fn keep(&self, map: Rc<MapResponse>) {
        let fetched_at = get_driver().utc_now();
        *self.kept.borrow_mut() = Some(Kept { map, fetched_at });
    }

    fn forget(&self) {
        *self.kept.borrow_mut() = None;
    }
}

#[derive(Clone, PartialEq)]
enum MapLoad {
    Loading,
    Computing,
    /// The map waits on the sound features (upstream `useSoundRebuild` on the vibe page).
    Rebuilding(SoundRebuild),
    Ready(Rc<MapResponse>),
    /// The server's message as received, or the page's own (polling gave up).
    Failed(UiError),
}

/// What the map lights up.
#[derive(Clone, PartialEq)]
enum Lit {
    None,
    Mood(String),
    Search(Rc<Vec<String>>),
    Similar(Rc<Vec<String>>),
    /// A song path being played, start to end.
    Path(Rc<Vec<String>>),
    /// A blend's results.
    Blend(Rc<Vec<String>>),
}

/// The phone sheet's stops (upstream `VibePanelSheet`): the handle and tabs, half the page, all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Snap {
    Peek,
    Half,
    Full,
}

impl Snap {
    fn height(self) -> &'static str {
        match self {
            Snap::Peek => "var(--vibe-sheet-peek)",
            Snap::Half => "56%",
            Snap::Full => "100%",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Snap::Peek => "peek",
            Snap::Half => "half",
            Snap::Full => "full",
        }
    }

    fn parse(name: &str) -> Option<Snap> {
        match name {
            "peek" => Some(Snap::Peek),
            "half" => Some(Snap::Half),
            "full" => Some(Snap::Full),
            _ => None,
        }
    }

    /// One stop down (Escape, upstream): full → half → peek.
    fn down(self) -> Snap {
        match self {
            Snap::Full => Snap::Half,
            _ => Snap::Peek,
        }
    }
}

/// The phone sheet's tabs. Upstream's fourth, activity (notifications and downloads), has no Aether
/// counterpart on this page yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SheetTab {
    NowPlaying,
    Queue,
    Lyrics,
}

/// The blend request of the open Blend panel.
#[derive(Clone, PartialEq)]
enum BlendRun {
    Idle,
    Running,
    Ready(Rc<AlchemyResponse>),
    Failed(String),
}

/// The similar-tracks request of the open panel.
#[derive(Clone, PartialEq)]
enum Matches {
    Idle,
    Loading(String),
    Ready(String, Rc<SimilarResponse>),
    Failed(String, UiError),
}

impl Matches {
    /// The track the request was made for.
    fn of(&self) -> Option<&str> {
        match self {
            Matches::Idle => None,
            Matches::Loading(of) | Matches::Ready(of, _) | Matches::Failed(of, _) => Some(of),
        }
    }
}

/// The search box's results: the query, its name matches and the merged list (sound pending or not).
#[derive(Clone, PartialEq)]
struct Results {
    query: String,
    count: usize,
    found: Vec<Found>,
    sound: Sound,
}

#[derive(Clone, PartialEq)]
enum Sound {
    Pending,
    Done,
    /// The server has no text model (503): a quiet note, and no more sound searches on this page.
    Unavailable,
    Failed(String),
}

fn is_vibe_page(ctx: &Ctx) -> bool {
    matches!(
        vertigo::transaction(|c| ctx.router.get(c)),
        Route::Vibe { .. }
    )
}

/// The page. It stays mounted while only `?track=` changes (`Route::page`), so the map, search,
/// mood and highlights survive the player's "match this vibe" on this page.
pub fn render(ctx: &Ctx) -> DomNode {
    let attempt = Value::new(0u32);
    let body = attempt.render_value(bind!(ctx, attempt, |n: u32| {
        let features = load(bind!(ctx, async move { api::features(&ctx.client).await }));
        features.render_value(bind!(ctx, attempt, |state: Resource<Rc<Features>>| {
            let t = |m: Msg| ctx.prefs.text(m);
            match state {
                Resource::Loading => note(t(Msg::ChartingLibrary), None, true, None),
                Resource::Error(message) => {
                    let retry = bind!(attempt, |_| attempt.set(n.wrapping_add(1)));
                    note(
                        t(Msg::MapLoadFailed),
                        Some(fixed_text(message)),
                        false,
                        Some(retry_button(&ctx.prefs, retry)),
                    )
                }
                Resource::Ready(f) if !f.vibe_embeddings => {
                    note(t(Msg::VibeOff), Some(t(Msg::VibeOffDetail)), false, None)
                }
                Resource::Ready(_) => map_page(&ctx),
            }
        }))
    }));
    dom! {
        <div data-testid="vibe-page" class="vibe-sky relative w-full overflow-hidden animate-rise h-[calc(100vh-168px)] tablet:h-full">
            {body}
        </div>
    }
}

fn retry_button(prefs: &Prefs, on_click: impl Fn(vertigo::ClickEvent) + 'static) -> DomNode {
    dom! {
        <button class="mt-3 inline-flex items-center justify-center rounded-lg bg-brand px-3 py-1.5 text-xs font-semibold text-black hover:bg-brand-hover" on_click={on_click}>{prefs.text(Msg::TryAgain)}</button>
    }
}

/// Upstream `CenteredNote`.
fn note(
    title: Computed<String>,
    detail: Option<Computed<String>>,
    spinner: bool,
    action: Option<DomNode>,
) -> DomNode {
    let spinner = if spinner {
        dom! { <span class="mx-auto mb-3 block h-5 w-5 animate-spin rounded-full border-2 border-white/15 border-t-brand"></span> }
    } else {
        dom! { <span /> }
    };
    let detail = match detail {
        Some(d) => dom! { <p class="mt-1 text-xs text-[var(--text-muted)]">{d}</p> },
        None => dom! { <span /> },
    };
    let action = action.unwrap_or_else(|| dom! { <span /> });
    dom! {
        <div class="vibe-sky flex h-full w-full items-center justify-center">
            <div class="max-w-xs px-6 text-center" role="status">
                {spinner}
                <p class="text-sm text-[var(--text-secondary)]">{title}</p>
                {detail}
                {action}
            </div>
        </div>
    }
}

fn map_page(ctx: &Ctx) -> DomNode {
    // The first state is decided here, not written later: a `Value` cannot be set while rendering.
    let (initial, job) = plan_map(ctx, false);
    let state = Value::new(initial);
    if let Some(job) = job {
        run_map(ctx, state.clone(), job);
    }
    let t = bind!(ctx, |m: Msg| ctx.prefs.text(m));
    state.render_value(bind!(ctx, state, t, |load: MapLoad| match load {
        MapLoad::Loading => note(t(Msg::ChartingLibrary), None, true, None),
        MapLoad::Computing => note(
            t(Msg::ChartingLibrary),
            Some(t(Msg::BuildingMap)),
            true,
            None,
        ),
        MapLoad::Rebuilding(rebuild) => note(
            t(Msg::SoundFeaturesTitle),
            Some(ctx.prefs.format(move |l| {
                i18n::map_rebuild_note(l, &describe_sound_rebuild(l, rebuild))
            })),
            true,
            None,
        ),
        MapLoad::Failed(error) => {
            let retry = bind!(ctx, state, |_| {
                let (initial, job) = plan_map(&ctx, true);
                state.set(initial);
                if let Some(job) = job {
                    run_map(&ctx, state.clone(), job);
                }
            });
            let detail = ctx.prefs.format(move |l| error.text(l));
            note(
                t(Msg::MapLoadFailed),
                Some(detail),
                false,
                Some(retry_button(&ctx.prefs, retry)),
            )
        }
        MapLoad::Ready(map) if map.tracks.is_empty() => note(
            t(Msg::NoVibeTracks),
            Some(t(Msg::RunEnrichment)),
            false,
            None,
        ),
        MapLoad::Ready(map) => scene(&ctx, map),
    }))
}

/// A map request loop to run: its loader generation and the kept map already on screen, if any.
struct MapJob {
    generation: u32,
    shown: Option<Rc<MapResponse>>,
}

/// What the page shows first and whether it asks the server: a kept map younger than an hour is
/// shown with no request; an older one is shown and asked for again quietly; otherwise the map is
/// loaded. Every plan retires older loaders (a page left and opened again, "Try again"); `retry`
/// also drops the kept map.
fn plan_map(ctx: &Ctx, retry: bool) -> (MapLoad, Option<MapJob>) {
    if !get_driver().is_browser() {
        return (MapLoad::Loading, None);
    }
    let shared = &ctx.vibe;
    let generation = shared.loader.begin();
    if retry {
        shared.forget();
    }
    let kept = shared.kept();
    match (
        logic::cache_use(kept.as_ref().map(|k| k.fetched_at), get_driver().utc_now()),
        kept,
    ) {
        (CacheUse::Fresh, Some(kept)) => (MapLoad::Ready(kept.map), None),
        (CacheUse::Stale, Some(kept)) => (
            MapLoad::Ready(kept.map.clone()),
            Some(MapJob {
                generation,
                shown: Some(kept.map),
            }),
        ),
        _ => (
            MapLoad::Loading,
            Some(MapJob {
                generation,
                shown: None,
            }),
        ),
    }
}

/// Asks for the map until it is ready, failed, a newer loader started or the page was left; checks
/// after every await. A refresh of a shown map keeps the drawing when the layout did not change.
/// The step still being built, if any; a failed progress read counts as nothing owed.
async fn rebuilding(ctx: &Ctx) -> Option<SoundRebuild> {
    enrichment_progress(&ctx.client)
        .await
        .ok()
        .as_ref()
        .and_then(sound_rebuild)
}

fn run_map(ctx: &Ctx, state: Value<MapLoad>, job: MapJob) {
    let shared = ctx.vibe.clone();
    let MapJob {
        generation,
        mut shown,
    } = job;
    let live = bind!(ctx, shared, || shared.loader.is_current(generation)
        && is_vibe_page(&ctx));
    get_driver().spawn(bind!(ctx, async move {
        for _ in 0..MAX_POLLS {
            let answer = api::map(&ctx.client).await;
            if !live() {
                return;
            }
            match (answer, shown.take()) {
                (Ok(MapState::Ready(map)), Some(old)) if logic::same_map(&old, &map) => {
                    // Same layout: keep the drawing (and the user's search, mood and panel).
                    shared.keep(old);
                    return;
                }
                // An empty map while the features are still built waits on them and is fetched again.
                (Ok(MapState::Ready(map)), None) if map.tracks.is_empty() => {
                    match rebuilding(&ctx).await {
                        Some(r) if live() => state.set(MapLoad::Rebuilding(r)),
                        Some(_) => return,
                        None => {
                            state.set(MapLoad::Ready(Rc::new(map)));
                            return;
                        }
                    }
                }
                (Ok(MapState::Ready(map)), _) => {
                    let map = Rc::new(map);
                    shared.keep(map.clone());
                    state.set(MapLoad::Ready(map));
                    return;
                }
                (Ok(MapState::Computing(_)), _) => {
                    shared.forget();
                    let r = rebuilding(&ctx).await;
                    if !live() {
                        return;
                    }
                    state.set(r.map_or(MapLoad::Computing, MapLoad::Rebuilding));
                }
                // A failed background refresh keeps the map on screen (upstream keeps cached data).
                (Err(_), Some(_)) => return,
                (Err(err), None) => {
                    state.set(MapLoad::Failed(UiError::Server(err.message)));
                    return;
                }
            }
            get_driver().sleep(POLL_MS).await;
            if !live() {
                return;
            }
        }
        state.set(MapLoad::Failed(UiError::Msg(Msg::MapStillBuilding)));
    }));
}

/// Everything the scene's parts share. Cheap to clone (handles).
#[derive(Clone)]
struct Scene {
    ctx: Ctx,
    map: Rc<MapResponse>,
    hay: Rc<Vec<String>>,
    index: Rc<HashMap<String, usize>>,
    selected: Value<Option<String>>,
    lit: Value<Lit>,
    matches: Value<Matches>,
    results: Value<Option<Rc<Results>>>,
    typed: Value<String>,
    search_gen: Generation,
    /// Sound-search answers by query, for this page's lifetime.
    sound_cache: Rc<RefCell<HashMap<String, Rc<Vec<SearchTrack>>>>>,
    sound_off: Rc<Cell<bool>>,
    hint: Value<bool>,
    /// The start of a song path waiting for its end track (upstream `driftSourceId`).
    drift: Value<Option<String>>,
    blend_open: Value<bool>,
    picks: Value<Picks>,
    column: Value<Column>,
    blend_run: Value<BlendRun>,
    blend_gen: Generation,
    /// The 3-D scene's host element id (one scene per mounted page).
    host: Rc<String>,
    /// False once the browser turned out to have no WebGL 2.
    webgl: Value<bool>,
    /// Set for a moment after a click ended a song path, so the click's double does not play over
    /// the path (upstream `driftPickedAt`, 600 ms).
    just_pathed: Rc<Cell<bool>>,
    snap: Value<Snap>,
    tab: Value<SheetTab>,
}

impl Scene {
    fn track(&self, id: &str) -> Option<&MapTrack> {
        self.index.get(id).and_then(|i| self.map.tracks.get(*i))
    }

    /// Opens (or closes) a track's panel. Another track drops the previous one's matches, its
    /// highlight and any similar request still on its way.
    fn select(&self, id: Option<String>) {
        if id.is_none() {
            self.cancel_drift();
        }
        let matches = vertigo::transaction(|c| self.matches.get(c));
        if !logic::keeps_matches(matches.of(), id.as_deref()) {
            if matches != Matches::Idle {
                self.matches.set(Matches::Idle);
            }
            if matches!(vertigo::transaction(|c| self.lit.get(c)), Lit::Similar(_)) {
                self.lit.set(Lit::None);
            }
        }
        self.selected.set(id);
    }

    /// A point or search result chosen: the end of a waiting song path, else the track's panel
    /// (upstream `handleTrackClick`). The start itself only cancels the wait.
    fn choose(&self, id: String) {
        if let Some(start) = vertigo::transaction(|c| self.drift.get(c)) {
            self.drift.set(None);
            if start != id {
                self.just_pathed.set(true);
                let flag = self.just_pathed.clone();
                get_driver().spawn(async move {
                    get_driver().sleep(600).await;
                    flag.set(false);
                });
                self.song_path(start, id);
            }
            return;
        }
        self.select(Some(id));
    }

    fn cancel_drift(&self) {
        if vertigo::transaction(|c| self.drift.get(c)).is_some() {
            self.drift.set(None);
        }
    }

    /// "Song path" in a track's panel: the next point or search pick ends the path; pressed again, it stops waiting.
    fn toggle_drift(&self, id: String) {
        let waiting = vertigo::transaction(|c| self.drift.get(c));
        if waiting.is_none() {
            self.close_blend();
            // On a phone the end is tapped on the map: the sheet steps out of the way.
            if vertigo::transaction(|c| self.snap.get(c)) != Snap::Peek {
                self.snap.set(Snap::Peek);
            }
        }
        self.drift.set(if waiting.as_deref() == Some(id.as_str()) {
            None
        } else {
            Some(id)
        });
    }

    /// The path from `start` to `end` replaces the queue and plays from its start; the path is lit
    /// on the map (upstream `finishDrift` with `replaceOperation`).
    fn song_path(&self, start: String, end: String) {
        let Some(body) = api::path_request(&start, &end) else {
            return;
        };
        self.ctx.notify(self.ctx.prefs.now(Msg::FindingPath));
        let me = self.clone();
        get_driver().spawn(async move {
            let answer = api::path(&me.ctx.client, &body).await;
            if !is_vibe_page(&me.ctx) {
                return;
            }
            match answer {
                Ok(found) => {
                    let queue = api::path_queue(&found);
                    let ids: Vec<String> = queue.iter().map(|i| i.id.clone()).collect();
                    let n = queue.len();
                    me.clear_search();
                    me.matches.set(Matches::Idle);
                    me.lit.set(Lit::Path(Rc::new(ids)));
                    me.ctx.player.play_in_order(queue, 0);
                    me.ctx
                        .notify(i18n::song_path_queued(me.ctx.prefs.current(), n));
                }
                Err(err) if !err.message.is_empty() => me.ctx.notify(err.message),
                Err(_) => me.ctx.notify(me.ctx.prefs.now(Msg::PathFailed)),
            }
        });
    }

    /// The toolbar's Blend: opens the panel (a waiting song path ends) or closes it.
    fn toggle_blend(&self) {
        if vertigo::transaction(|c| self.blend_open.get(c)) {
            self.close_blend();
        } else {
            self.cancel_drift();
            self.blend_open.set(true);
        }
    }

    /// Closing Blend forgets its picks and results, drops an answer still on its way and unlights
    /// its results (upstream unmounts the panel).
    fn close_blend(&self) {
        if !vertigo::transaction(|c| self.blend_open.get(c)) {
            return;
        }
        self.blend_gen.begin();
        self.blend_open.set(false);
        self.picks.set(Picks::default());
        self.column.set(Column::Add);
        self.blend_run.set(BlendRun::Idle);
        if matches!(vertigo::transaction(|c| self.lit.get(c)), Lit::Blend(_)) {
            self.lit.set(Lit::None);
        }
    }

    fn add_to_blend(&self, id: String, title: String) {
        let column = vertigo::transaction(|c| self.column.get(c));
        let mut picks = vertigo::transaction(|c| self.picks.get(c));
        if picks.pick(column, &id, &title) {
            self.picks.set(picks);
        }
        self.clear_search();
    }

    fn remove_from_blend(&self, id: &str) {
        let mut picks = vertigo::transaction(|c| self.picks.get(c));
        picks.remove(id);
        self.picks.set(picks);
    }

    /// "Blend": the picks' combined sound, its matches listed and lit (upstream `runBlend`).
    fn run_blend(&self) {
        let picks = vertigo::transaction(|c| self.picks.get(c));
        let Some(body) = api::alchemy_request(picks.ids(Column::Add), picks.ids(Column::Subtract))
        else {
            return;
        };
        let this = self.blend_gen.begin();
        self.blend_run.set(BlendRun::Running);
        let me = self.clone();
        get_driver().spawn(async move {
            let answer = api::alchemy(&me.ctx.client, &body).await;
            if !me.blend_gen.is_current(this) || !is_vibe_page(&me.ctx) {
                return;
            }
            match answer {
                Ok(found) => {
                    let ids = found.tracks.iter().map(|t| t.id.clone()).collect();
                    me.select(None);
                    me.lit.set(Lit::Blend(Rc::new(ids)));
                    me.blend_run.set(BlendRun::Ready(Rc::new(found)));
                }
                Err(err) => {
                    if matches!(vertigo::transaction(|c| me.lit.get(c)), Lit::Blend(_)) {
                        me.lit.set(Lit::None);
                    }
                    let message = if err.message.is_empty() {
                        me.ctx.prefs.now(Msg::BlendFailed)
                    } else {
                        err.message
                    };
                    me.blend_run.set(BlendRun::Failed(message));
                }
            }
        });
    }

    /// "Play result": the blend's matches replace the queue, in order.
    fn play_blend(&self) {
        if let BlendRun::Ready(found) = vertigo::transaction(|c| self.blend_run.get(c)) {
            let queue: Vec<QueueItem> = found.tracks.iter().map(api::match_item).collect();
            if !queue.is_empty() {
                self.ctx.player.play_in_order(queue, 0);
            }
        }
    }

    /// "Similar": the track's matches, lit on the map and listed in its panel.
    fn similar(&self, id: String) {
        self.matches.set(Matches::Loading(id.clone()));
        let me = self.clone();
        get_driver().spawn(async move {
            let answer = api::similar(&me.ctx.client, &id).await;
            // A newer request (another track, a closed panel) wins.
            let open = vertigo::transaction(|c| me.selected.get(c));
            if vertigo::transaction(|c| me.matches.get(c)) != Matches::Loading(id.clone())
                || open.as_deref() != Some(id.as_str())
            {
                return;
            }
            match answer {
                Ok(found) if found.tracks.is_empty() => me
                    .matches
                    .set(Matches::Failed(id, UiError::Msg(Msg::NoMatchesYet))),
                Ok(found) => {
                    let mut ids = vec![id.clone()];
                    ids.extend(found.tracks.iter().map(|t| t.id.clone()));
                    me.lit.set(Lit::Similar(Rc::new(ids)));
                    me.matches.set(Matches::Ready(id, Rc::new(found)));
                }
                Err(err) => me
                    .matches
                    .set(Matches::Failed(id, UiError::Server(err.message))),
            }
        });
    }

    /// "Match Vibe": the track and its matches replace the queue and play in order, shuffle off
    /// (upstream `replaceOperation`).
    fn match_vibe(&self, id: String) {
        let me = self.clone();
        get_driver().spawn(async move {
            let ready = match vertigo::transaction(|c| me.matches.get(c)) {
                Matches::Ready(source, found) if source == id => Ok((*found).clone()),
                _ => api::similar(&me.ctx.client, &id).await,
            };
            let found = match ready {
                Ok(found) if found.tracks.is_empty() => {
                    me.ctx.notify(me.ctx.prefs.now(Msg::NoMatchesYet));
                    return;
                }
                Ok(found) => found,
                Err(err) => {
                    me.ctx.notify(err.message);
                    return;
                }
            };
            match api::track(&me.ctx.client, &id).await {
                Ok(source) => {
                    let queue = api::vibe_queue(source, &found.tracks);
                    let n = queue.len() - 1;
                    me.ctx.player.play_in_order(queue, 0);
                    me.ctx.notify(i18n::vibe_queued(me.ctx.prefs.current(), n));
                }
                Err(err) => me.ctx.notify(err.message),
            }
        });
    }

    /// Plays (or queues) one track by id; the queue item comes from the track's detail.
    fn play_by_id(&self, id: String, queue_only: bool) {
        let ctx = self.ctx.clone();
        get_driver().spawn(async move {
            match api::track(&ctx.client, &id).await {
                Ok(item) if queue_only => {
                    ctx.notify(i18n::added_to_queue(ctx.prefs.current(), &item.title));
                    ctx.player.enqueue(item);
                }
                Ok(item) => ctx.player.play_queue(vec![item], 0),
                Err(_) => ctx.notify(ctx.prefs.now(Msg::CouldNotPlayTrack)),
            }
        });
    }

    fn toggle_mood(&self, mood: String) {
        let current = vertigo::transaction(|c| self.lit.get(c));
        self.cancel_drift();
        self.close_blend();
        self.clear_search();
        self.select(None);
        self.lit.set(if current == Lit::Mood(mood.clone()) {
            Lit::None
        } else {
            Lit::Mood(mood)
        });
    }

    fn clear_search(&self) {
        self.search_gen.begin();
        self.typed.set(String::new());
        self.results.set(None);
        if matches!(vertigo::transaction(|c| self.lit.get(c)), Lit::Search(_)) {
            self.lit.set(Lit::None);
        }
    }

    /// Closes the result list and drops answers still on their way (the typed text stays).
    fn close_results(&self) {
        self.search_gen.begin();
        self.results.set(None);
    }

    /// A search result picked: its panel opens, the list closes.
    /// A search result picked: added to an open Blend, else the end of a waiting song path or the
    /// track's panel.
    fn pick(&self, id: String, title: String) {
        self.close_results();
        if vertigo::transaction(|c| self.blend_open.get(c)) {
            self.add_to_blend(id, title);
        } else {
            self.fly_to(&id);
            self.choose(id);
        }
    }

    /// Glides the camera to a track (upstream `flyTo` on a search pick).
    fn fly_to(&self, id: &str) {
        call_scene("flyTo", &self.host, id);
    }

    /// What the 3-D scene hears from the pointer.
    fn on_scene(&self, message: &str) {
        if let Some(id) = message.strip_prefix("click:") {
            self.choose(id.to_owned());
        } else if let Some(id) = message.strip_prefix("play:") {
            if !self.just_pathed.get() {
                self.play_by_id(id.to_owned(), false);
            }
        } else if message == "background" {
            // Upstream `handleBackgroundClick`: a waiting path stops; with nothing lit the panel closes.
            self.cancel_drift();
            if vertigo::transaction(|c| self.lit.get(c)) == Lit::None {
                self.select(None);
            }
        } else if message == "unsupported" {
            self.webgl.set(false);
        }
    }

    /// Escape: closes the result list first, then a waiting song path, then the panel.
    fn on_escape(&self) -> bool {
        let snap = vertigo::transaction(|c| self.snap.get(c));
        if snap != Snap::Peek && compact() {
            self.snap.set(snap.down());
            return true;
        }
        if vertigo::transaction(|c| self.results.get(c)).is_some() {
            self.close_results();
            true
        } else if vertigo::transaction(|c| self.drift.get(c)).is_some() {
            self.cancel_drift();
            true
        } else if vertigo::transaction(|c| self.blend_open.get(c)) {
            self.close_blend();
            true
        } else if vertigo::transaction(|c| self.selected.get(c)).is_some() {
            self.select(None);
            true
        } else {
            false
        }
    }

    /// Typing in the search box: after a pause, name matches at once and sound matches when the
    /// server answers. A newer keystroke drops older answers.
    fn on_type(&self, text: String) {
        self.typed.set(text.clone());
        let this = self.search_gen.begin();
        let me = self.clone();
        get_driver().spawn(async move {
            get_driver().sleep(DEBOUNCE_MS).await;
            if !me.search_gen.is_current(this) {
                return;
            }
            me.search(text, this).await;
        });
    }

    async fn search(&self, text: String, this: u32) {
        let Some(body) = api::search_request(&text, SEARCH_LIMIT) else {
            self.results.set(None);
            if matches!(vertigo::transaction(|c| self.lit.get(c)), Lit::Search(_)) {
                self.lit.set(Lit::None);
            }
            return;
        };
        let names = logic::search_library(&self.map.tracks, &self.hay, &text, NAME_LIMIT);
        let by_name: Vec<Found> = names
            .top
            .iter()
            .filter_map(|i| self.map.tracks.get(*i))
            .map(|t| Found {
                id: t.id.clone(),
                title: t.title.clone(),
                artist: t.artist.clone(),
                via: Via::Name,
            })
            .collect();
        let lit: Vec<String> = names.ids.iter().cloned().collect();
        self.lit.set(Lit::Search(Rc::new(lit)));
        self.matches.set(Matches::Idle);
        let pending = Results {
            query: body.query.clone(),
            count: names.count,
            found: by_name.clone(),
            sound: Sound::Pending,
        };
        let with_sound = |tracks: &[SearchTrack]| Results {
            found: logic::found_tracks(by_name.clone(), tracks, SEARCH_LIMIT as usize),
            sound: Sound::Done,
            ..pending.clone()
        };
        if self.sound_off.get() {
            let quiet = Results {
                sound: Sound::Unavailable,
                ..pending.clone()
            };
            self.results.set(Some(Rc::new(quiet)));
            return;
        }
        let cached = self.sound_cache.borrow().get(&body.query).cloned();
        if let Some(tracks) = cached {
            self.results.set(Some(Rc::new(with_sound(&tracks))));
            return;
        }
        self.results.set(Some(Rc::new(pending.clone())));
        get_driver().sleep(SOUND_DEBOUNCE_MS).await;
        if !self.search_gen.is_current(this) {
            return;
        }
        let answer = api::search(&self.ctx.client, &body).await;
        let done = match answer {
            Ok(sound) => {
                let tracks = Rc::new(sound.tracks);
                self.sound_cache
                    .borrow_mut()
                    .insert(body.query.clone(), tracks.clone());
                with_sound(&tracks)
            }
            Err(err) => match logic::sound_failure(err.status, err.message) {
                SoundFailure::Unavailable => {
                    self.sound_off.set(true);
                    Results {
                        sound: Sound::Unavailable,
                        ..pending
                    }
                }
                SoundFailure::Error(message) => Results {
                    sound: Sound::Failed(message),
                    ..pending
                },
            },
        };
        if !self.search_gen.is_current(this) {
            return;
        }
        self.results.set(Some(Rc::new(done)));
    }
}

fn scene(ctx: &Ctx, map: Rc<MapResponse>) -> DomNode {
    let index: HashMap<String, usize> = map
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.clone(), i))
        .collect();
    let s = Scene {
        ctx: ctx.clone(),
        hay: Rc::new(logic::haystacks(&map.tracks)),
        index: Rc::new(index),
        map,
        selected: Value::new(None),
        lit: Value::new(Lit::None),
        matches: Value::new(Matches::Idle),
        results: Value::new(None),
        typed: Value::new(String::new()),
        search_gen: Generation::default(),
        sound_cache: Rc::new(RefCell::new(HashMap::new())),
        sound_off: Rc::new(Cell::new(false)),
        hint: Value::new(!hint_seen(&crate::auth::BrowserStorage)),
        drift: Value::new(None),
        blend_open: Value::new(false),
        picks: Value::new(Picks::default()),
        column: Value::new(Column::Add),
        blend_run: Value::new(BlendRun::Idle),
        blend_gen: Generation::default(),
        host: Rc::new(next_scene_id()),
        webgl: Value::new(true),
        just_pathed: Rc::new(Cell::new(false)),
        snap: Value::new(Snap::Peek),
        tab: Value::new(SheetTab::NowPlaying),
    };
    // `?track=<id>` (the player's "match this vibe", a shared link): that track's panel and matches.
    // The page stays mounted when only the param changes, so this follows it without a reload.
    let track = Computed::from(bind!(ctx, |c| match ctx.router.get(c) {
        Route::Vibe { track } => track,
        _ => None,
    }));
    let follow = track.subscribe(bind!(s, |track: Option<String>| {
        if let Some(id) = track {
            // Writes are not allowed inside a subscription: defer them.
            get_driver().spawn(bind!(s, async move {
                s.close_results();
                s.select(Some(id.clone()));
                s.similar(id);
            }));
        }
    }));
    let root = DomElement::new("div")
        .attr_static("class", "relative h-full w-full")
        .on_key_down(bind!(s, |event: KeyDownEvent| {
            event.key == "Escape" && s.on_escape()
        }));
    root.append_drop_resource(follow);
    // The sheet's stop belongs to the selection (upstream): a selection opens it to half, none closes it.
    let open_on_select = s
        .selected
        .to_computed()
        .subscribe(bind!(s, |selected: Option<String>| {
            get_driver().spawn(bind!(s, async move {
                let snap = vertigo::transaction(|c| s.snap.get(c));
                match (&selected, snap) {
                    (Some(_), Snap::Peek) => s.snap.set(Snap::Half),
                    (None, Snap::Half | Snap::Full) => s.snap.set(Snap::Peek),
                    _ => {}
                }
            }));
        }));
    root.append_drop_resource(open_on_select);
    let glow = dom! {
        <div aria-hidden="true" class="pointer-events-none absolute inset-0"
            style="background: radial-gradient(circle at 18% 30%, rgba(95,47,142,0.04), transparent 55%), radial-gradient(circle at 82% 72%, rgba(125,47,102,0.03), transparent 55%); mix-blend-mode: screen;"></div>
    };
    root.child(glow)
        .child(map3d(&s))
        // Blend sits under the toolbar so the search results it is filled from stay on top.
        .child(blend_panel(&s))
        .child(toolbar(&s))
        .child(legend(&s))
        .child(hint(&s))
        .child(drift_note(&s))
        .child(panel(&s))
        .child(sheet(&s))
        .into()
}

// ---- the map drawing ------------------------------------------------------------------------------------------

thread_local! { static SCENE_SEQ: Cell<u64> = const { Cell::new(0) }; }

fn next_scene_id() -> String {
    SCENE_SEQ.with(|s| {
        s.set(s.get() + 1);
        format!("vibe-scene-{}", s.get())
    })
}

/// Calls `window.aetherVibe3d.<method>(host, arg)` in the browser.
fn call_scene(method: &str, host: &str, arg: &str) {
    if get_driver().is_browser() {
        get_driver()
            .dom_access()
            .root("window")
            .get("aetherVibe3d")
            .call(method, vec![host.into(), arg.into()])
            .fetch();
    }
}

/// What the scene is given once: per track `[id, x, y, z, title, artist, mood]` (mood an index into
/// `moods`, or -1), and each mood's colour.
fn scene_data(map: &MapResponse, moods: &[String]) -> String {
    let tracks: Vec<serde_json::Value> = map
        .tracks
        .iter()
        .map(|t| {
            let mood = moods
                .iter()
                .position(|m| *m == t.dominant_mood)
                .map_or(-1, |i| i as i64);
            serde_json::json!([t.id, t.x, t.y, t.z, t.title, t.artist, mood])
        })
        .collect();
    let colours: Vec<[u8; 3]> = moods
        .iter()
        .map(|m| {
            let (r, g, b) = logic::mood_rgb(m);
            [r, g, b]
        })
        .collect();
    serde_json::json!({ "tracks": tracks, "moods": colours }).to_string()
}

/// The moods that colour the scene: every mood a track leads with, except none.
fn scene_moods(map: &MapResponse) -> Vec<String> {
    logic::mood_counts(&map.tracks)
        .into_iter()
        .map(|(m, _)| m)
        .collect()
}

/// The scene's state: what is lit (a song path in order), the selected and playing tracks, the
/// mood being previewed, and whether a click picks a song path's end.
fn scene_state(
    tracks: &[MapTrack],
    moods: &[String],
    lit: &Lit,
    selected: Option<String>,
    playing: Option<String>,
    picking: bool,
) -> String {
    let (ids, ordered, focus): (Vec<&str>, bool, i64) = match lit {
        Lit::None => (Vec::new(), false, -1),
        Lit::Mood(mood) => (
            tracks
                .iter()
                .filter(|t| t.dominant_mood == *mood)
                .map(|t| t.id.as_str())
                .collect(),
            false,
            moods
                .iter()
                .position(|m| m == mood)
                .map_or(-1, |i| i as i64),
        ),
        Lit::Path(ids) => (ids.iter().map(String::as_str).collect(), true, -1),
        Lit::Search(ids) | Lit::Similar(ids) | Lit::Blend(ids) => {
            (ids.iter().map(String::as_str).collect(), false, -1)
        }
    };
    serde_json::json!({
        "lit": ids,
        "ordered": ordered,
        "selected": selected,
        "playing": playing,
        "focusMood": focus,
        "picking": picking,
    })
    .to_string()
}

/// The 3-D star field (upstream `VibeMapScene`): a WebGL 2 canvas driven by `vibe3d.js`. Without
/// WebGL 2 it says so, as upstream does.
fn map3d(s: &Scene) -> DomNode {
    let moods = Rc::new(scene_moods(&s.map));
    let input_id = format!("{}-events", s.host);
    let input = DomElement::new("input")
        .attr_static("type", "hidden")
        .attr("id", input_id.clone())
        .on_input(bind!(s, |message: String| s.on_scene(&message)));
    let label = s.ctx.prefs.text(Msg::VibeMapLabel);
    let canvas = dom! { <canvas class="absolute inset-0 h-full w-full" aria-hidden="true" /> };
    let host = DomElement::new("div")
        .attr("id", s.host.as_str().to_owned())
        .attr_static("class", "absolute inset-0 touch-none select-none")
        .attr_static("style", "cursor: grab")
        .attr_static("role", "application")
        .attr_static("data-testid", "vibe-map-field")
        .attr("data-track-count", s.map.tracks.len().to_string())
        .attr("aria-label", label)
        .child(canvas)
        .child(input);
    if get_driver().is_browser() {
        vertigo::js! { window.eval(SCENE_JS) };
        let playing = s.ctx.player.now_playing().map(|(id, _)| id);
        let state = Computed::from(bind!(s, playing, |c| (
            s.lit.get(c),
            s.selected.get(c),
            playing.get(c),
            s.drift.get(c).is_some()
        )));
        let push = state.subscribe(bind!(s, moods, |(lit, selected, playing, picking): (
            Lit,
            Option<String>,
            Option<String>,
            bool
        )| {
            call_scene(
                "update",
                &s.host,
                &scene_state(&s.map.tracks, &moods, &lit, selected, playing, picking),
            );
        }));
        host.append_drop_resource(push);
        let data = scene_data(&s.map, &moods);
        let (host_id, events) = (s.host.clone(), input_id);
        get_driver().spawn(async move {
            get_driver()
                .dom_access()
                .root("window")
                .get("aetherVibe3d")
                .call(
                    "mount",
                    vec![host_id.as_str().into(), events.into(), data.into()],
                )
                .fetch();
        });
        let host_id = s.host.clone();
        host.append_drop_resource(vertigo::DropResource::new(move || {
            call_scene("dispose", &host_id, "");
        }));
    }
    let unsupported = s.webgl.render_value(bind!(s, |ok: bool| {
        if ok {
            return dom! { <span /> };
        }
        dom! {
            <div data-testid="vibe-map-unsupported" class="absolute inset-0 flex items-center justify-center px-6 text-center text-sm text-[var(--text-secondary)]">
                {s.ctx.prefs.text(Msg::WebGlUnavailable)}
            </div>
        }
    }));
    // Upstream's vignette pass, as a gradient over the canvas.
    dom! {
        <div class="contents">
            {host}
            <div aria-hidden="true" class="pointer-events-none absolute inset-0"
                style="background: radial-gradient(ellipse at center, transparent 55%, rgba(0,0,0,0.55) 100%);"></div>
            {unsupported}
        </div>
    }
}

const SCENE_JS: &str = include_str!("vibe3d.js");

// ---- toolbar (search) -----------------------------------------------------------------------------------------

fn toolbar(s: &Scene) -> DomNode {
    let on_input = bind!(s, |text: String| s.on_type(text));
    let clear_button = s.typed.render_value(bind!(s, |text: String| {
        if text.is_empty() {
            return dom! { <span /> };
        }
        let clear = bind!(s, |_| s.clear_search());
        dom! {
            <button class="absolute right-1.5 top-1/2 -translate-y-1/2 flex items-center justify-center rounded-full p-1 text-white/60 hover:text-white"
                aria-label={s.ctx.prefs.text(Msg::ClearSearch)} on_click={clear}>
                {icon("x", "h-3.5 w-3.5")}
            </button>
        }
    }));
    let blend = bind!(s, |_| s.toggle_blend());
    let home = bind!(s, |_| call_scene("reset", &s.host, ""));
    let blend_on = s.blend_open.map(|on| on.to_string());
    let results = s
        .results
        .render_value(bind!(s, |results: Option<Rc<Results>>| match results {
            Some(r) => results_list(&s, &r),
            None => dom! { <span /> },
        }));
    dom! {
        <div class="vibe-glass absolute left-1/2 top-4 z-(--z-scene) flex w-max max-w-[calc(100%-1.5rem)] -translate-x-1/2 items-center gap-1 rounded-xl p-1 tablet:left-3 tablet:right-3 tablet:w-auto tablet:translate-x-0">
            <div class="relative w-full">
                {icon("search", "pointer-events-none absolute left-2.5 top-1/2 h-4 w-4 -translate-y-1/2 text-white/55")}
                <input type="text" value={s.typed.to_computed()} on_input={on_input}
                    placeholder={s.ctx.prefs.text(Msg::VibeSearchPlaceholder)} aria-label={s.ctx.prefs.text(Msg::VibeSearchLabel)}
                    autocomplete="off" autocapitalize="none"
                    class="h-9 w-80 tablet:w-full rounded-lg bg-white/[0.04] pl-8 pr-8 text-sm text-white placeholder-white/55 caret-[var(--color-brand)] outline-none transition-colors focus:bg-white/[0.07]" />
                {clear_button}
                {results}
            </div>
            <button data-testid="vibe-home" aria-label={s.ctx.prefs.text(Msg::ShowWholeLibrary)} title={s.ctx.prefs.text(Msg::ShowWholeLibrary)} on_click={home}
                class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg text-white/70 transition-colors hover:bg-white/10 hover:text-white">
                {icon("maximize-2", "h-4 w-4")}
            </button>
            <button data-testid="vibe-blend-toggle" aria-pressed={blend_on} aria-label={s.ctx.prefs.text(Msg::OpenBlend)} title={s.ctx.prefs.text(Msg::OpenBlend)} on_click={blend}
                class="flex h-9 shrink-0 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-white/75 transition-colors hover:bg-white/10 hover:text-white aria-pressed:bg-white/[0.12] aria-pressed:text-white">
                {icon("sliders-horizontal", "h-4 w-4")}<span class="tablet:hidden">{s.ctx.prefs.text(Msg::Blend)}</span>
            </button>
        </div>
    }
}

fn results_list(s: &Scene, r: &Results) -> DomNode {
    let prefs = &s.ctx.prefs;
    let summary = {
        let (count, query) = (r.count, r.query.clone());
        prefs.format(move |l| i18n::vibe_name_matches(l, count, &query))
    };
    let sound = match &r.sound {
        Sound::Pending => {
            dom! { <p class="px-3 pb-1 text-[11px] text-white/45">{prefs.text(Msg::ListeningForSound)}</p> }
        }
        Sound::Done => dom! { <span /> },
        Sound::Unavailable => {
            dom! { <p class="px-3 pb-1 text-[11px] text-white/45">{prefs.text(Msg::SoundSearchOff)}</p> }
        }
        Sound::Failed(message) => {
            let message = message.clone();
            let message = prefs.format(move |l| i18n::sound_search_failed(l, &message));
            dom! { <p class="px-3 pb-1 text-[11px] text-danger-light">{message}</p> }
        }
    };
    let rows: Vec<DomNode> = r
        .found
        .iter()
        .map(|f| {
            let pick = bind!(s, f, |_| s.pick(f.id.clone(), f.title.clone()));
            let play = bind!(s, f, |_| s.play_by_id(f.id.clone(), false));
            let queue = bind!(s, f, |_| s.play_by_id(f.id.clone(), true));
            let via = match f.via {
                Via::Name => fixed_text(""),
                Via::Sound => prefs.text(Msg::SoundsLikeIt),
            };
            let (title, artist) = (f.title.clone(), f.artist.clone());
            dom! {
                <div class="group flex items-center gap-1 px-1 hover:bg-white/[0.06]" role="listitem" data-vibe-result="true">
                    <button class="min-w-0 flex-1 px-2 py-2 text-left" on_click={pick}>
                        <span class="block truncate text-sm text-[var(--text-primary)]">{title}</span>
                        <span class="block truncate text-xs text-white/60">{artist}<span class="ml-2 text-white/40">{via}</span></span>
                    </button>
                    <button class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-white/60 hover:bg-white/10 hover:text-white" aria-label={prefs.text(Msg::Play)} title={prefs.text(Msg::Play)} on_click={play}>
                        {icon("play", "h-3.5 w-3.5 fill-current")}
                    </button>
                    <button class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-white/60 hover:bg-white/10 hover:text-white" aria-label={prefs.text(Msg::AddToQueue)} title={prefs.text(Msg::AddToQueue)} on_click={queue}>
                        {icon("list-plus", "h-4 w-4")}
                    </button>
                </div>
            }
        })
        .collect();
    dom! {
        <div id="vibe-search-results" role="list" aria-label={prefs.text(Msg::MatchingTracks)}
            class="vibe-glass vibe-glass--solid absolute left-0 top-full z-10 mt-2 w-full min-w-72 max-h-[60vh] overflow-y-auto rounded-xl py-1">
            <p class="px-3 pb-1 pt-1.5 text-[11px] text-white/60" aria-live="polite">{summary}</p>
            {sound}
            {..rows}
        </div>
    }
}

// ---- mood legend and hint ---------------------------------------------------------------------------------------

fn legend(s: &Scene) -> DomNode {
    let counts = logic::mood_counts(&s.map.tracks);
    let chips: Vec<DomNode> = counts
        .into_iter()
        .map(|(mood, count)| {
            let (r, g, b) = logic::mood_rgb(&mood);
            let on = s.lit.to_computed().map(bind!(mood, |lit| lit == Lit::Mood(mood.clone())));
            let style = on.map(move |on| {
                if on {
                    format!("border-color: rgb({r} {g} {b} / 0.7); background: rgb({r} {g} {b} / 0.16); color: #fff;")
                } else {
                    "border-color: rgba(255,255,255,0.1); background: rgba(8,5,14,0.5); color: rgba(255,255,255,0.72);".to_owned()
                }
            });
            let pressed = on.map(|on| on.to_string());
            let dot = format!("background: rgb({r} {g} {b}); box-shadow: 0 0 6px rgb({r} {g} {b} / 0.8);");
            let label = s.ctx.prefs.text(logic::mood_label(&mood));
            let count = count.to_string();
            let toggle = bind!(s, mood, |_| s.toggle_mood(mood.clone()));
            dom! {
                <button class="group flex shrink-0 items-center focus-visible:outline-none" aria-pressed={pressed} on_click={toggle}>
                    <span class="flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] transition-colors group-focus-visible:ring-2 group-focus-visible:ring-white/40" style={style}>
                        <span class="h-1.5 w-1.5 rounded-full" style={dot}></span>
                        {label}
                        <span class="tabular-nums text-white/60">{count}</span>
                    </span>
                </button>
            }
        })
        .collect();
    let total = {
        let n = s.map.track_count as i64;
        s.ctx.prefs.format(move |l| i18n::track_count(l, n))
    };
    // On phones and tablets the track panel is a bottom sheet over the legend: hide the legend meanwhile.
    let class = s.selected.map(|selected| {
        format!(
            "absolute z-(--z-scene) left-3 bottom-3 max-w-[min(30rem,calc(100%-25rem))] tablet:max-w-[calc(100%-1.5rem)] tablet:bottom-[calc(var(--mini-clearance)+96px)]{}",
            if selected.is_some() { " tablet:hidden" } else { "" }
        )
    });
    dom! {
        <div class={class}>
            <div class="flex flex-wrap gap-1.5" role="group" aria-label={s.ctx.prefs.text(Msg::MoodsInLibrary)}>{..chips}</div>
            <p class="mt-2"><span class="shrink-0 text-[11px] tabular-nums text-white/60">{total}</span></p>
        </div>
    }
}

fn hint(s: &Scene) -> DomNode {
    let visible = Computed::from(bind!(s, |c| {
        s.hint.get(c) && s.selected.get(c).is_none() && s.lit.get(c) == Lit::None
    }));
    visible.render_value(bind!(s, |show: bool| {
        if !show {
            return dom! { <span /> };
        }
        let dismiss = bind!(s, |_| {
            mark_hint_seen(&crate::auth::BrowserStorage);
            s.hint.set(false);
        });
        dom! {
            <div class="absolute bottom-3 right-3 z-(--z-scene) w-[22rem] max-w-sm tablet:hidden">
                <div class="vibe-glass flex items-start gap-3 rounded-xl px-4 py-3">
                    <div class="min-w-0 flex-1">
                        <p class="mb-0.5 text-xs font-semibold text-[var(--text-primary)]">{s.ctx.prefs.text(Msg::VibeHintTitle)}</p>
                        <p class="text-xs leading-relaxed text-[var(--text-secondary)]">{s.ctx.prefs.text(Msg::VibeHintBody)}</p>
                    </div>
                    <button aria-label={s.ctx.prefs.text(Msg::Dismiss)} class="shrink-0 rounded text-[var(--text-muted)] transition-colors hover:text-white/70" on_click={dismiss}>
                        {icon("x", "h-4 w-4")}
                    </button>
                </div>
            </div>
        }
    }))
}

/// While a song path waits for its end: what to do, and a way out.
fn drift_note(s: &Scene) -> DomNode {
    s.drift.render_value(bind!(s, |waiting: Option<String>| {
        if waiting.is_none() {
            return dom! { <span /> };
        }
        let cancel = bind!(s, |_| s.cancel_drift());
        dom! {
            <div data-testid="vibe-drift" role="status" class="vibe-glass vibe-glass--solid absolute inset-x-3 top-[4.25rem] z-(--z-scene) mx-auto flex w-fit max-w-[calc(100%-1.5rem)] items-center gap-3 rounded-xl px-3 py-2 text-xs text-[var(--text-primary)]">
                {icon("compass", "h-4 w-4 shrink-0 text-brand")}
                <span>{s.ctx.prefs.text(Msg::SongPathPickEnd)}</span>
                <button class="shrink-0 rounded-md px-2 py-1 text-white/70 hover:bg-white/10 hover:text-white" on_click={cancel}>{s.ctx.prefs.text(Msg::Cancel)}</button>
            </div>
        }
    }))
}

// ---- blend --------------------------------------------------------------------------------------------------------

/// Upstream `VibeAlchemy`: "more like" and "less like" columns filled from the search box, Blend,
/// and the numbered results with a play button.
fn blend_panel(s: &Scene) -> DomNode {
    s.blend_open.render_value(bind!(s, |open: bool| {
        if !open {
            return dom! { <span /> };
        }
        let t = |m: Msg| s.ctx.prefs.text(m);
        let close = bind!(s, |_| s.close_blend());
        let columns = Computed::from(bind!(s, |c| (s.picks.get(c), s.column.get(c)))).render_value(
            bind!(s, |(picks, active): (Picks, Column)| {
                let col = |c: Column, label: Msg, tone: &'static str, mark: &'static str| {
                    let rows: Vec<DomNode> = picks
                        .column(c)
                        .iter()
                        .map(|(id, title)| {
                            let remove = bind!(s, id, |_| s.remove_from_blend(&id));
                            let title = title.clone();
                            dom! {
                                <div class="mb-1 flex items-center gap-1" data-vibe-blend-pick={mark}>
                                    <span class="min-w-0 flex-1 truncate text-xs text-[var(--text-secondary)]">{title}</span>
                                    <button class="shrink-0 text-[var(--text-muted)] hover:text-white" aria-label={s.ctx.prefs.text(Msg::RemoveFromBlend)} on_click={remove}>
                                        {icon("x", "h-3 w-3")}
                                    </button>
                                </div>
                            }
                        })
                        .collect();
                    let pressed = (active == c).to_string();
                    let class = if active == c {
                        format!("mb-2 flex items-center gap-1 text-xs {tone}")
                    } else {
                        "mb-2 flex items-center gap-1 text-xs text-[var(--text-muted)]".to_owned()
                    };
                    let choose = bind!(s, |_| s.column.set(c));
                    let sign = if c == Column::Add { "plus" } else { "x" };
                    dom! {
                        <div class="min-w-0">
                            <button class={class} aria-pressed={pressed} data-vibe-blend-column={mark} on_click={choose}>
                                {icon(sign, "h-3 w-3")}{s.ctx.prefs.text(label)}
                            </button>
                            {..rows}
                        </div>
                    }
                };
                let add = col(Column::Add, Msg::MoreLike, "text-success", "add");
                let sub = col(Column::Subtract, Msg::LessLike, "text-danger-light", "subtract");
                dom! { <div class="grid grid-cols-2 gap-3">{add}{sub}</div> }
            }),
        );
        let go = bind!(s, |_| s.run_blend());
        let button = Computed::from(bind!(s, |c| (s.picks.get(c).ready(), s.blend_run.get(c) == BlendRun::Running)))
            .render_value(bind!(s, go, |(ready, running): (bool, bool)| {
                let label = s.ctx.prefs.text(if running { Msg::BlendComputing } else { Msg::Blend });
                let disabled = flag_now(!ready || running);
                dom! {
                    <button data-testid="vibe-blend-run" disabled={disabled} on_click={go.clone()}
                        class="mt-3 flex w-full items-center justify-center gap-1.5 rounded-lg bg-brand px-3 py-2 text-xs font-semibold text-black hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-40">
                        {icon("sliders-horizontal", "h-3.5 w-3.5")}{label}
                    </button>
                }
            }));
        let outcome = s.blend_run.render_value(bind!(s, |run: BlendRun| match run {
            BlendRun::Failed(message) => {
                dom! { <p class="mt-2 text-center text-xs text-danger-light" role="status">{message}</p> }
            }
            BlendRun::Ready(found) => blend_results(&s, &found),
            _ => dom! { <span /> },
        }));
        dom! {
            <aside id="vibe-blend-panel" role="region" aria-labelledby="vibe-blend-title" data-testid="vibe-blend-panel"
                class="vibe-glass vibe-glass--solid absolute left-4 top-[4.5rem] z-(--z-scene) w-[min(22rem,calc(100%-2rem))] max-h-[calc(100%-11rem)] overflow-y-auto overscroll-contain rounded-2xl p-4 animate-slide-in tablet:left-3 tablet:right-3 tablet:w-auto tablet:max-h-[45%]">
                <div class="mb-3 flex items-center gap-2">
                    {icon("sliders-horizontal", "h-4 w-4 text-brand")}
                    <p id="vibe-blend-title" class="flex-1 text-sm font-semibold text-[var(--text-primary)]">{t(Msg::Blend)}</p>
                    <button aria-label={t(Msg::CloseBlend)} on_click={close}
                        class="-mr-1.5 rounded-md p-1.5 text-[var(--text-muted)] transition-colors hover:bg-white/10 hover:text-white">
                        {icon("x", "h-4 w-4")}
                    </button>
                </div>
                {columns}
                <p class="mt-2 text-[11px] text-white/50">{t(Msg::BlendHowTo)}</p>
                {button}
                {outcome}
            </aside>
        }
    }))
}

fn blend_results(s: &Scene, found: &AlchemyResponse) -> DomNode {
    let prefs = &s.ctx.prefs;
    let rows: Vec<DomNode> = found
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = (i + 1).to_string();
            let (title, artist) = (api::shown_title(t).to_owned(), t.artist.name.clone());
            let similarity = logic::percent(t.similarity);
            dom! {
                <div class="flex items-center gap-2 px-1 py-1" data-vibe-blend-result="true">
                    <span class="w-5 shrink-0 text-right text-[11px] tabular-nums text-white/40">{n}</span>
                    <div class="min-w-0 flex-1">
                        <span class="block truncate text-xs text-[var(--text-primary)]">{title}</span>
                        <span class="block truncate text-[11px] text-white/55">{artist}</span>
                    </div>
                    <span class="shrink-0 text-[11px] tabular-nums text-white/45">{similarity}</span>
                </div>
            }
        })
        .collect();
    let n = found.tracks.len();
    let label = prefs.format(move |l| i18n::play_blend(l, n));
    let play = bind!(s, |_| s.play_blend());
    dom! {
        <div class="mt-3 border-t border-white/10 pt-3">
            <button data-testid="vibe-blend-play" on_click={play}
                class="mb-2 flex w-full items-center justify-center gap-1.5 rounded-lg border border-[var(--color-brand)]/40 bg-[var(--color-brand)]/15 px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--color-brand)]/25">
                {icon("play", "h-3.5 w-3.5 fill-current")}{label}
            </button>
            <div>{..rows}</div>
        </div>
    }
}

// ---- the phone sheet ---------------------------------------------------------------------------------------------

/// Phones and tablets (the stylesheet's `tablet` breakpoint), where the sheet replaces the side panel.
fn compact() -> bool {
    get_driver().is_browser()
        && matches!(
            vertigo::js! { window.matchMedia("(max-width: 1024px)").matches },
            vertigo::JsJson::True
        )
}

const SHEET_ACTION: &str = "flex flex-1 flex-col items-center gap-1 min-h-[52px] rounded-lg border px-1 py-2 text-[var(--text-primary)] transition-colors focus-visible:outline-none focus-visible:ring-2 border-white/10 bg-white/[0.06] hover:bg-white/[0.12] focus-visible:ring-white/40 aria-pressed:border-brand/40 aria-pressed:bg-brand/15";
const SHEET_ACTION_PLAY: &str = "flex flex-1 flex-col items-center gap-1 min-h-[52px] rounded-lg border px-1 py-2 text-[var(--text-primary)] transition-colors focus-visible:outline-none focus-visible:ring-2 border-brand/40 bg-brand/15 focus-visible:ring-brand/60";

/// Upstream `VibePanelSheet` on phones and tablets: a sheet with three stops (handle and tabs, half,
/// the whole page) dragged by its handle; the selected track's actions above the now playing, queue
/// and lyrics tabs. The shell's mini player stays under it (upstream folds it into the sheet).
fn sheet(s: &Scene) -> DomNode {
    let t = |m: Msg| s.ctx.prefs.text(m);
    let sheet_id = format!("{}-sheet", s.host);
    let handle_id = format!("{}-handle", s.host);
    let events_id = format!("{}-sheet-events", s.host);
    let events = DomElement::new("input")
        .attr_static("type", "hidden")
        .attr("id", events_id.clone())
        .on_input(bind!(s, |name: String| {
            if let Some(snap) = Snap::parse(&name) {
                s.snap.set(snap);
            }
        }));
    let style = s.snap.map(|snap| {
        format!(
            "height: {}; transition: height 340ms cubic-bezier(0.32, 0.72, 0, 1);",
            snap.height()
        )
    });
    let snap_name = s.snap.map(|snap| snap.name().to_owned());
    let open = s.snap.map(|snap| snap != Snap::Peek);
    let scrim_class = open.map(|open| {
        if open {
            "pointer-events-auto absolute inset-0 bg-black/40 backdrop-blur-sm opacity-100 transition-opacity duration-300"
        } else {
            "pointer-events-none absolute inset-0 bg-black/40 backdrop-blur-sm opacity-0 transition-opacity duration-300"
        }
        .to_owned()
    });
    let close = bind!(s, |_| s.snap.set(Snap::Peek));
    let inert = open.map(|open| (!open).then(|| "true".to_owned()));
    let actions = s.selected.render_value(bind!(s, |selected: Option<String>| {
        let Some(id) = selected else {
            return dom! { <span /> };
        };
        let t = |m: Msg| s.ctx.prefs.text(m);
        let (title, artist) = s
            .track(&id)
            .map(|t| (t.title.clone(), t.artist.clone()))
            .unwrap_or_default();
        let play = bind!(s, id, |_| s.play_by_id(id.clone(), false));
        let vibe = bind!(s, id, |_| s.match_vibe(id.clone()));
        let similar = bind!(s, id, |_| s.similar(id.clone()));
        let drift = bind!(s, id, |_| s.toggle_drift(id.clone()));
        let drifting = s
            .drift
            .map(bind!(id, |d| (d.as_deref() == Some(id.as_str())).to_string()));
        dom! {
            <div data-testid="vibe-sheet-actions" class="shrink-0 border-b border-white/5 px-3 pb-2">
                <p class="mb-2 mt-0.5 truncate text-xs text-[var(--text-muted)]">
                    <span class="text-[var(--text-secondary)]">{title}</span>" · "{artist}
                </p>
                <div class="flex gap-2">
                    <button class={SHEET_ACTION_PLAY} aria-label={t(Msg::PlayThisTrack)} on_click={play}>
                        {icon("play", "h-4 w-4 fill-current")}<span class="text-[11px] font-medium leading-tight">{t(Msg::Play)}</span>
                    </button>
                    <button class={SHEET_ACTION} aria-label={t(Msg::BuildVibePlaylist)} on_click={vibe}>
                        {icon("sparkles", "h-4 w-4")}<span class="text-[11px] font-medium leading-tight">{t(Msg::MatchVibe)}</span>
                    </button>
                    <button class={SHEET_ACTION} aria-label={t(Msg::FindSimilar)} on_click={similar}>
                        {icon("audio-waveform", "h-4 w-4")}<span class="text-[11px] font-medium leading-tight">{t(Msg::Similar)}</span>
                    </button>
                    <button class={SHEET_ACTION} data-testid="vibe-sheet-song-path" aria-pressed={drifting} aria-label={t(Msg::SongPathFromHere)} on_click={drift}>
                        {icon("compass", "h-4 w-4")}<span class="text-[11px] font-medium leading-tight">{t(Msg::SongPath)}</span>
                    </button>
                </div>
            </div>
        }
    }));
    let tab = |which: SheetTab, label: Msg, key: &'static str| {
        let selected = s.tab.map(move |t| (t == which).to_string());
        let choose = bind!(s, |_| {
            s.tab.set(which);
            if vertigo::transaction(|c| s.snap.get(c)) == Snap::Peek {
                s.snap.set(Snap::Half);
            }
        });
        dom! {
            <button role="tab" data-vibe-sheet-tab={key} aria-selected={selected} aria-controls="vibe-sheet-tab" on_click={choose}
                class="h-11 flex-1 border-b-2 border-transparent text-xs font-medium text-white/60 transition-colors aria-selected:border-brand aria-selected:text-white">
                {s.ctx.prefs.text(label)}
            </button>
        }
    };
    let tabs = dom! {
        <div role="tablist" aria-label={t(Msg::VibePanel)} class="flex shrink-0 border-b border-white/5 px-2">
            {tab(SheetTab::NowPlaying, Msg::FullPlayer, "now-playing")}
            {tab(SheetTab::Queue, Msg::QueueEyebrow, "queue")}
            {tab(SheetTab::Lyrics, Msg::Lyrics, "lyrics")}
        </div>
    };
    let clearing = Value::new(false);
    let body = s
        .tab
        .render_value(bind!(s, clearing, |tab: SheetTab| match tab {
            SheetTab::NowPlaying => now_playing_tab(&s.ctx),
            SheetTab::Queue =>
                crate::queue_panel::queue_view(&s.ctx, "vibe-sheet", clearing.clone()),
            SheetTab::Lyrics => crate::pages::full_player::lyrics_panel(&s.ctx),
        }));
    let host = vertigo::dom_element! {
        <div class="pointer-events-none absolute inset-x-0 top-0 bottom-[calc(var(--mini-clearance)+4px)] z-(--z-scene) hidden tablet:block" style="--vibe-sheet-peek: 90px">
            <div data-testid="vibe-sheet-scrim" aria-hidden="true" class={scrim_class} on_click={close}></div>
            <div id={sheet_id.clone()} data-testid="vibe-sheet" data-snap={snap_name} style={style}
                class="pointer-events-auto absolute inset-x-0 bottom-0 flex flex-col overflow-clip rounded-t-2xl border-t border-white/10 bg-[var(--bg-primary)] shadow-[0_-20px_48px_-16px_rgba(0,0,0,0.85)]">
                <div id={handle_id.clone()} role="separator" aria-orientation="horizontal" aria-label={t(Msg::VibePanel)} data-testid="vibe-sheet-handle"
                    class="flex h-11 shrink-0 cursor-grab touch-none items-center justify-center active:cursor-grabbing">
                    <span class="h-1 w-10 rounded-full bg-white/20"></span>
                </div>
                <div class="flex min-h-0 flex-1 flex-col">
                    {tabs}
                    <div inert={inert} class="flex min-h-0 flex-1 flex-col">
                        {actions}
                        <div id="vibe-sheet-tab" role="tabpanel" class="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain pb-[env(safe-area-inset-bottom)]">
                            {body}
                        </div>
                    </div>
                </div>
            </div>
            {events}
            {crate::queue_panel::clear_dialog(&s.ctx, clearing)}
        </div>
    };
    if get_driver().is_browser() {
        get_driver().spawn(async move {
            get_driver()
                .dom_access()
                .root("window")
                .get("aetherVibe3d")
                .call(
                    "sheet",
                    vec![handle_id.into(), sheet_id.into(), events_id.into()],
                )
                .fetch();
        });
    }
    host.into()
}

/// Upstream `NowPlayingTab`: the playing track's cover, title, artist, album, length and place in the queue.
fn now_playing_tab(ctx: &Ctx) -> DomNode {
    let state = {
        let (queue, locale) = (ctx.player.queue_state(), ctx.prefs.locale.to_computed());
        Computed::from(move |c| (queue.get(c), locale.get(c)))
    };
    let token = ctx.session.current_token();
    state.render_value(move |((items, index), locale): ((Vec<QueueItem>, usize), i18n::Locale)| {
        let Some(item) = items.get(index) else {
            return dom! {
                <div class="flex flex-1 flex-col items-center justify-center px-6 py-10 text-center">
                    {icon("music", "mb-4 h-10 w-10 text-[var(--text-muted)]")}
                    <p class="text-sm text-[var(--text-muted)]">{Msg::StartListening.text(locale)}</p>
                </div>
            };
        };
        let cover = item
            .album
            .as_ref()
            .and_then(|a| a.cover_art.as_deref())
            .and_then(|art| cover_url(art, 200, token.as_deref()));
        let art = match cover {
            Some(src) => dom! { <img srcset={crate::ui::cover_srcset(&src)} src={src} alt="" class="h-full w-full object-cover" /> },
            None => icon("music", "m-auto h-8 w-8 text-white/10"),
        };
        let artist = item.artist.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        let album = item.album.as_ref().map(|a| a.title.clone()).unwrap_or_default();
        let place = if items.len() > 1 {
            format!(" · {}", i18n::queue_place(locale, index + 1, items.len()))
        } else {
            String::new()
        };
        let meta = format!("{}{place}", crate::ui::format_time(item.duration));
        let title = item.title.clone();
        dom! {
            <div data-testid="vibe-now-playing" class="flex items-start gap-3 p-4">
                <div class="relative flex h-24 w-24 shrink-0 overflow-hidden rounded-lg bg-[#181818]">{art}</div>
                <div class="min-w-0 flex-1">
                    <p class="truncate text-base font-semibold text-white">{title}</p>
                    <p class="truncate text-sm text-[var(--text-secondary)]">{artist}</p>
                    <p class="truncate text-xs text-[var(--text-secondary)]">{album}</p>
                    <p class="mt-1 text-[11px] text-[var(--text-muted)]">{meta}</p>
                </div>
            </div>
        }
    })
}

// ---- the selected track's panel ---------------------------------------------------------------------------------

const ACTION_PLAIN: &str = "flex items-center justify-center gap-1.5 rounded-lg border px-3 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/40 border-white/10 bg-white/[0.06] hover:bg-white/[0.12]";
const ACTION_PLAY: &str = "flex items-center justify-center gap-1.5 rounded-lg border px-3 py-2 text-xs font-medium text-[var(--text-primary)] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/40 border-[var(--color-brand)]/40 bg-[var(--color-brand)]/15 hover:bg-[var(--color-brand)]/25";

fn panel(s: &Scene) -> DomNode {
    s.selected.render_value(bind!(s, |selected: Option<String>| {
        let Some(id) = selected else {
            return dom! { <span /> };
        };
        let close = bind!(s, |_| s.select(None));
        let play = bind!(s, id, |_| s.play_by_id(id.clone(), false));
        let vibe = bind!(s, id, |_| s.match_vibe(id.clone()));
        let similar = bind!(s, id, |_| s.similar(id.clone()));
        let drift = bind!(s, id, |_| s.toggle_drift(id.clone()));
        let drifting = s
            .drift
            .map(bind!(id, |d| (d.as_deref() == Some(id.as_str())).to_string()));
        let head = panel_head(&s, &id);
        let moods = s
            .track(&id)
            .map_or_else(|| dom! { <span /> }, |t| mood_rows(&s.ctx.prefs, t));
        let t = |m: Msg| s.ctx.prefs.text(m);
        let list = similar_list(&s, id.clone());
        dom! {
            <aside id="vibe-track-panel" role="region" aria-labelledby="vibe-track-panel-title"
                class="vibe-glass absolute right-4 top-[4.5rem] z-(--z-scene) w-[min(20rem,calc(100%-2rem))] max-h-[calc(100%-6rem)] overflow-y-auto overscroll-contain rounded-2xl p-4 animate-slide-in tablet:hidden">
                <div class="flex items-start gap-3">
                    {head}
                    <button aria-label={t(Msg::CloseTrackDetails)} on_click={close}
                        class="-mr-1.5 -mt-1 rounded-md p-1.5 text-[var(--text-muted)] transition-colors hover:bg-white/10 hover:text-white focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/40">
                        {icon("x", "h-4 w-4")}
                    </button>
                </div>
                {moods}
                <div class="mt-4 grid grid-cols-2 gap-2">
                    <button aria-label={t(Msg::PlayThisTrack)} class={ACTION_PLAY} on_click={play}>
                        {icon("play", "h-3.5 w-3.5 fill-current")}{t(Msg::Play)}
                    </button>
                    <button aria-label={t(Msg::BuildVibePlaylist)} class={ACTION_PLAIN} on_click={vibe}>
                        {icon("sparkles", "h-3.5 w-3.5")}{t(Msg::MatchVibe)}
                    </button>
                    <button aria-label={t(Msg::FindSimilar)} class={ACTION_PLAIN} on_click={similar}>
                        {icon("audio-waveform", "h-3.5 w-3.5")}{t(Msg::Similar)}
                    </button>
                    <button aria-label={t(Msg::SongPathFromHere)} aria-pressed={drifting} data-testid="vibe-song-path" class={ACTION_PLAIN} on_click={drift}>
                        {icon("compass", "h-3.5 w-3.5")}{t(Msg::SongPath)}
                    </button>
                </div>
                {list}
            </aside>
        }
    }))
}

/// Cover, title, artist link and album link: from the map when the track is on it, otherwise from
/// the track's detail (a sound-search result or `?track=` that is not on the map yet).
fn panel_head(s: &Scene, id: &str) -> DomNode {
    let token = s.ctx.session.current_token();
    let prefs = s.ctx.prefs.clone();
    if let Some(t) = s.track(id) {
        let cover = t
            .cover_url
            .as_deref()
            .and_then(|c| cover_url(c, 128, token.as_deref()));
        return head_view(
            &prefs,
            cover,
            fixed_text(t.title.clone()),
            t.artist.clone(),
            Some(t.artist_id.clone()),
            Some(t.album_id.clone()),
            None,
        );
    }
    let id = id.to_owned();
    let client = s.ctx.client.clone();
    let detail = load(async move { api::track(&client, &id).await });
    detail.render_value(move |state: Resource<Rc<QueueItem>>| match state {
        Resource::Ready(item) => {
            let album = item.album.clone();
            let cover = album
                .as_ref()
                .and_then(|a| a.cover_art.as_deref())
                .and_then(|c| cover_url(c, 128, token.as_deref()));
            let artist = item.artist.clone();
            head_view(
                &prefs,
                cover,
                fixed_text(item.title.clone()),
                artist.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                artist.map(|a| a.id),
                album.map(|a| a.id),
                Some(Msg::NotOnMapYet),
            )
        }
        Resource::Loading => head_view(
            &prefs,
            None,
            prefs.text(Msg::Loading),
            String::new(),
            None,
            None,
            None,
        ),
        Resource::Error(message) => head_view(
            &prefs,
            None,
            fixed_text(message),
            String::new(),
            None,
            None,
            None,
        ),
    })
}

fn head_view(
    prefs: &Prefs,
    cover: Option<String>,
    title: Computed<String>,
    artist: String,
    artist_id: Option<String>,
    album_id: Option<String>,
    note: Option<Msg>,
) -> DomNode {
    let cover = match cover {
        Some(src) => {
            dom! { <img alt="" class="absolute inset-0 h-full w-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
        }
        None => icon(
            "music",
            "absolute inset-0 m-auto h-6 w-6 text-[var(--text-muted)]",
        ),
    };
    let artist = match artist_id {
        Some(id) => {
            let href = Route::Artist { id }.to_string();
            dom! { <a href={href} class="block truncate text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] underline-offset-2 hover:underline">{artist}</a> }
        }
        None => dom! { <p class="truncate text-xs text-[var(--text-secondary)]">{artist}</p> },
    };
    let album = match album_id {
        Some(id) => {
            let href = Route::Album { id }.to_string();
            dom! { <a href={href} class="mt-0.5 inline-block text-[11px] text-[var(--text-muted)] hover:text-[var(--text-secondary)] underline-offset-2 hover:underline">{prefs.text(Msg::OpenAlbum)}</a> }
        }
        None => dom! { <span /> },
    };
    let note = match note {
        Some(n) => dom! { <p class="mt-0.5 text-[11px] text-white/45">{prefs.text(n)}</p> },
        None => dom! { <span /> },
    };
    dom! {
        <div class="flex min-w-0 flex-1 items-start gap-3">
            <div class="relative h-16 w-16 shrink-0 overflow-hidden rounded-lg bg-white/5">{cover}</div>
            <div class="min-w-0 flex-1 pt-0.5">
                <p id="vibe-track-panel-title" class="truncate text-sm font-semibold text-[var(--text-primary)]">{title}</p>
                {artist}
                {album}
                {note}
            </div>
        </div>
    }
}

/// The mood bars and positivity of a track on the map (upstream `TrackPanel`).
fn mood_rows(prefs: &Prefs, t: &MapTrack) -> DomNode {
    let rows: Vec<DomNode> = logic::mood_bars(&t.moods)
        .into_iter()
        .map(|(key, width)| {
            let (r, g, b) = logic::mood_rgb(&key);
            let label = prefs.text(logic::mood_label(&key));
            let style = format!("width: {width:.1}%; background: rgb({r} {g} {b} / 0.85);");
            dom! {
                <div class="grid grid-cols-[5.5rem_1fr] items-center gap-2 text-[11px]">
                    <span class="text-[var(--text-secondary)]">{label}</span>
                    <div class="h-1 overflow-hidden rounded-full bg-white/[0.07]">
                        <div class="h-full rounded-full" style={style}></div>
                    </div>
                </div>
            }
        })
        .collect();
    let mut stats = Vec::new();
    for (name, value) in [(Msg::Energy, t.energy), (Msg::Positivity, t.valence)] {
        if let Some(v) = value {
            let v = logic::percent(v);
            stats.push(dom! {
                <div class="rounded-lg bg-white/[0.04] px-3 py-2">
                    <dt class="text-micro tracking-[0.12em] text-[var(--text-muted)]">{prefs.text(name)}</dt>
                    <dd class="text-sm font-medium tabular-nums text-[var(--text-primary)]">{v}</dd>
                </div>
            });
        }
    }
    let bars = if rows.is_empty() {
        dom! { <span /> }
    } else {
        dom! { <div class="mt-4 space-y-1.5">{..rows}</div> }
    };
    let stats = if stats.is_empty() {
        dom! { <span /> }
    } else {
        dom! { <dl class="mt-4 grid grid-cols-2 gap-2">{..stats}</dl> }
    };
    dom! { <div>{bars}{stats}</div> }
}

/// The open track's matches: a "play all" (= Match Vibe) and one row per match with play and queue.
fn similar_list(s: &Scene, id: String) -> DomNode {
    s.matches.render_value(bind!(s, id, |m: Matches| match m {
        Matches::Loading(of) if of == id => dom! {
            <p class="mt-4 text-[11px] text-white/50" role="status">{s.ctx.prefs.text(Msg::FindingSimilar)}</p>
        },
        Matches::Failed(of, error) if of == id => {
            let message = s.ctx.prefs.format(move |l| error.text(l));
            dom! { <p class="mt-4 text-[11px] text-danger-light" role="status">{message}</p> }
        }
        Matches::Ready(of, found) if of == id => match_rows(&s, &id, &found),
        _ => dom! { <span /> },
    }))
}

fn match_rows(s: &Scene, id: &str, found: &SimilarResponse) -> DomNode {
    let prefs = &s.ctx.prefs;
    let items: Rc<Vec<QueueItem>> = Rc::new(found.tracks.iter().map(api::match_item).collect());
    let rows: Vec<DomNode> = found
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let play = bind!(s, items, |_| s.ctx.player.play_queue(items.to_vec(), i));
            let item = api::match_item(t);
            let queue = bind!(s, item, |_| {
                s.ctx
                    .notify(i18n::added_to_queue(s.ctx.prefs.current(), &item.title));
                s.ctx.player.enqueue(item.clone());
            });
            let (title, artist) = (api::shown_title(t).to_owned(), t.artist.name.clone());
            let similarity = logic::percent(t.similarity);
            dom! {
                <div class="group flex items-center gap-1 rounded-lg hover:bg-white/[0.06]" data-vibe-match="true">
                    <button class="min-w-0 flex-1 px-2 py-1.5 text-left" aria-label={prefs.text(Msg::Play)} title={prefs.text(Msg::PlayFromHere)} on_click={play}>
                        <span class="block truncate text-xs text-[var(--text-primary)]">{title}</span>
                        <span class="block truncate text-[11px] text-white/55">{artist}</span>
                    </button>
                    <span class="shrink-0 text-[11px] tabular-nums text-white/45" title={prefs.text(Msg::SimilarityHint)}>{similarity}</span>
                    <button class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-white/60 hover:bg-white/10 hover:text-white" aria-label={prefs.text(Msg::AddToQueue)} title={prefs.text(Msg::AddToQueue)} on_click={queue}>
                        {icon("list-plus", "h-4 w-4")}
                    </button>
                </div>
            }
        })
        .collect();
    let id = id.to_owned();
    let play_all = bind!(s, id, |_| s.match_vibe(id.clone()));
    let n = found.tracks.len();
    let heading = prefs.format(move |l| i18n::similar_tracks(l, n));
    dom! {
        <div class="mt-4">
            <div class="mb-1.5 flex items-center justify-between">
                <p class="text-micro tracking-[0.12em] text-[var(--text-muted)]">{heading}</p>
                <button class="text-[11px] text-brand hover:underline" on_click={play_all}>{prefs.text(Msg::PlayAsVibeQueue)}</button>
            </div>
            <div class="space-y-0.5">{..rows}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{hint_seen, mark_hint_seen};
    use crate::auth::MemoryStorage;

    fn track(id: &str, mood: &str) -> aether_api_types::vibe::MapTrack {
        serde_json::from_value(serde_json::json!({
            "id": id, "x": 0.1, "y": 0.2, "z": 0.3, "colour": 0.0, "title": format!("T {id}"),
            "artist": "A", "artistId": "a", "albumId": "b", "coverUrl": null, "dominantMood": mood,
            "moodScore": 0.0, "moods": {}, "energy": null, "valence": null
        }))
        .unwrap()
    }

    #[test]
    fn the_scene_hears_what_is_lit_in_order_and_the_previewed_mood() {
        use super::{Lit, scene_data, scene_state};
        use std::rc::Rc;
        let tracks = vec![
            track("a", "moodHappy"),
            track("b", "moodSad"),
            track("c", "moodHappy"),
        ];
        let moods = vec!["moodSad".to_owned(), "moodHappy".to_owned()];
        let state = |lit: &Lit| -> serde_json::Value {
            serde_json::from_str(&scene_state(
                &tracks,
                &moods,
                lit,
                Some("b".into()),
                None,
                true,
            ))
            .unwrap()
        };
        let path = state(&Lit::Path(Rc::new(vec!["c".into(), "a".into()])));
        assert_eq!(path["lit"], serde_json::json!(["c", "a"]));
        assert_eq!(
            (path["ordered"].as_bool(), path["focusMood"].as_i64()),
            (Some(true), Some(-1))
        );
        assert_eq!(
            (path["selected"].as_str(), path["picking"].as_bool()),
            (Some("b"), Some(true))
        );
        let mood = state(&Lit::Mood("moodHappy".into()));
        assert_eq!(mood["lit"], serde_json::json!(["a", "c"]));
        assert_eq!(
            (mood["ordered"].as_bool(), mood["focusMood"].as_i64()),
            (Some(false), Some(1))
        );
        assert_eq!(state(&Lit::None)["lit"], serde_json::json!([]));

        let map = aether_api_types::vibe::MapResponse {
            tracks: vec![track("a", "moodHappy"), track("b", "")],
            track_count: 2,
            computed_at: String::new(),
            mood_signature: String::new(),
        };
        let data: serde_json::Value = serde_json::from_str(&scene_data(&map, &moods)).unwrap();
        assert_eq!(
            data["tracks"][0],
            serde_json::json!(["a", 0.1, 0.2, 0.3, "T a", "A", 1])
        );
        assert_eq!(data["tracks"][1][6], -1);
        assert_eq!(
            data["moods"][1],
            serde_json::json!(super::logic::mood_rgb("moodHappy"))
        );
    }

    #[test]
    fn the_sheet_steps_down_one_stop_and_reads_back_its_stops() {
        use super::Snap;
        assert_eq!(
            (Snap::Full.down(), Snap::Half.down(), Snap::Peek.down()),
            (Snap::Half, Snap::Peek, Snap::Peek)
        );
        for s in [Snap::Peek, Snap::Half, Snap::Full] {
            assert_eq!(Snap::parse(s.name()), Some(s));
        }
        assert_eq!(Snap::parse("open"), None);
    }

    #[test]
    fn the_hint_shows_until_dismissed_and_stays_dismissed() {
        let storage = MemoryStorage::default();
        assert!(!hint_seen(&storage));
        mark_hint_seen(&storage);
        assert!(hint_seen(&storage));
    }
}
