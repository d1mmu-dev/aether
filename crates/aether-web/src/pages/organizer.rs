//! `/organizer`: the administrator's library organizer (D-414). The folder pattern (two templates
//! with live examples and a variables help), a move preview (a copy one when the server has a copy
//! target), the per-album `from → to` rows with collisions and case-only renames flagged, apply and
//! undo (each armed by a first click, sent by a second), and the recent runs. On opening it shows a
//! run still being worked on, else the newest run when it is an unapplied preview (the identification
//! page starts a one-album preview and comes here, D-415).
//!
//! Only the administrator's main profile gets the page; nothing is requested from the organizer
//! routes before `/api/auth/me` says so (the server's admin-only routes stay the authority). A run
//! being worked on is polled once a second until it settles; every late reply is fenced, and leaving
//! the page stops the polling.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Resource, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::organizer::{
    self as api, AlbumGroup, Capabilities, Example, Row, Run, Runs, VARIABLES,
};
use crate::i18n::{self, Msg};
use crate::pages::identification::present::Fence;
use crate::ui::{BTN_PRIMARY, Ctx, INPUT, error_row, flag, loading_row};

const BUTTON: &str = "inline-flex items-center justify-center rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 disabled:opacity-50 disabled:cursor-not-allowed";
const ARMED: &str = "inline-flex items-center justify-center rounded-lg px-3 py-2 text-sm font-semibold bg-brand text-black hover:bg-brand-hover disabled:opacity-50";
const CHIP: &str = "inline-flex items-center rounded-full border border-white/15 bg-white/5 px-2 py-0.5 text-xs text-[var(--text-secondary)]";
const WARN_CHIP: &str = "inline-flex items-center rounded-full border border-warning/40 px-2 py-0.5 text-xs text-warning";
const MUTED: &str = "text-sm text-[var(--text-muted)]";
const CARD: &str = "rounded-lg border border-white/10 bg-white/5 p-4 space-y-3 min-w-0";
const H2: &str = "text-lg font-semibold text-white";
/// How often a run being worked on is read again.
const POLL_MS: u32 = 1000;
/// How long typing pauses before the examples are asked for.
const DEBOUNCE_MS: u32 = 250;
/// The server's built-in patterns (`aether_library::organize::template`), for "Restore defaults".
const DEFAULT_ALBUM: &str = "$albumartist/$album ($year)/$track $title";
const DEFAULT_COMPILATION: &str = "Various Artists/$album ($year)/$track $artist - $title";

/// The examples for the typed patterns: still asking, the answer, or the server's refusal.
#[derive(Clone, PartialEq)]
enum Examples {
    Loading,
    Ready(Rc<Vec<Example>>),
    Invalid(String),
}

/// The run shown and its album pages loaded so far.
#[derive(Clone)]
struct Shown {
    run: Rc<Run>,
    albums: Rc<Vec<AlbumGroup>>,
    total: i64,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.run, &other.run) && Rc::ptr_eq(&self.albums, &other.albums)
    }
}

#[derive(Clone)]
struct Org {
    ctx: Ctx,
    alive: Rc<Cell<bool>>,
    album: Value<String>,
    compilation: Value<String>,
    /// The patterns as last saved (`None` until read).
    saved: Value<Option<(String, String)>>,
    examples: Value<Examples>,
    examples_fence: Fence,
    caps: Value<Option<Capabilities>>,
    runs: Value<Option<Rc<Runs>>>,
    shown: Value<Option<Shown>>,
    run_fence: Fence,
    busy: Value<bool>,
    /// `apply:<run>` or `undo:<run>` after a first click.
    armed: Value<Option<String>>,
    error: Value<Option<String>>,
}

impl Org {
    fn spawn(&self, f: impl std::future::Future<Output = ()> + 'static) {
        if self.alive.get() {
            get_driver().spawn(f);
        }
    }

    fn load_patterns(&self) {
        let o = self.clone();
        self.spawn(async move {
            if let Ok(p) = api::patterns(&o.ctx.client).await
                && o.alive.get()
            {
                o.album.set(p.organizer_path_template.clone());
                o.compilation.set(p.organizer_compilation_template.clone());
                o.saved.set(Some((
                    p.organizer_path_template,
                    p.organizer_compilation_template,
                )));
                o.ask_examples(0);
            }
        });
    }

    /// Asks for the examples of the patterns as typed, after `delay` ms; the newest request wins.
    fn ask_examples(&self, delay: u32) {
        let ticket = self.examples_fence.begin();
        let o = self.clone();
        self.spawn(async move {
            if delay > 0 {
                get_driver().sleep(delay).await;
                if !o.examples_fence.current(ticket) {
                    return;
                }
            }
            o.examples.set(Examples::Loading);
            let (album, comp) = transaction(|c| (o.album.get(c), o.compilation.get(c)));
            let reply = api::examples(&o.ctx.client, &album, &comp).await;
            if o.examples_fence.current(ticket) {
                o.examples.set(match reply {
                    Ok(e) => Examples::Ready(Rc::new(e.examples)),
                    Err(e) => Examples::Invalid(e.message),
                });
            }
        });
    }

    fn save(&self) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.busy.set(true);
        let o = self.clone();
        self.spawn(async move {
            let (album, comp) = transaction(|c| (o.album.get(c), o.compilation.get(c)));
            let reply = api::save(&o.ctx.client, &album, &comp).await;
            o.busy.set(false);
            match reply {
                Ok(_) => {
                    o.ctx.notify(o.ctx.prefs.now(Msg::OrgSaved));
                    o.load_patterns();
                }
                Err(e) => o.ctx.notify(e.message),
            }
        });
    }

    fn load_side(&self) {
        let o = self.clone();
        self.spawn(async move {
            if let Ok(c) = api::capabilities(&o.ctx.client).await {
                o.caps.set(Some(c));
            }
        });
        self.load_runs(true);
    }

    /// Reads the recent runs; with `follow`, a run the server is still working on is shown.
    fn load_runs(&self, follow: bool) {
        let o = self.clone();
        self.spawn(async move {
            if let Ok(runs) = api::runs(&o.ctx.client).await {
                let working = api::followed(&runs.runs).map(|r| r.id.clone());
                o.runs.set(Some(Rc::new(runs)));
                if follow && let Some(id) = working {
                    o.show(id);
                }
            }
        });
    }

    /// Shows run `id`: polls it while the server works on it, then loads its first album page.
    fn show(&self, id: String) {
        let ticket = self.run_fence.begin();
        self.armed.set(None);
        let o = self.clone();
        self.spawn(async move {
            loop {
                let reply = api::run(&o.ctx.client, &id).await;
                if !o.run_fence.current(ticket) {
                    return;
                }
                let run = match reply {
                    Ok(run) => Rc::new(run),
                    Err(e) => {
                        o.error.set(Some(e.message));
                        return;
                    }
                };
                let working = api::is_working(&run.state);
                o.shown.set(Some(Shown {
                    run: run.clone(),
                    albums: Rc::new(Vec::new()),
                    total: 0,
                }));
                if !working {
                    o.load_runs(false);
                    if run.state != "superseded" {
                        o.more(ticket, run, Rc::new(Vec::new()));
                    }
                    return;
                }
                get_driver().sleep(POLL_MS).await;
                if !o.run_fence.current(ticket) {
                    return;
                }
            }
        });
    }

    /// Appends the next album page of the shown run.
    fn more(&self, ticket: u64, run: Rc<Run>, have: Rc<Vec<AlbumGroup>>) {
        let o = self.clone();
        self.spawn(async move {
            let reply = api::albums(&o.ctx.client, &run.id, have.len() as i64).await;
            if !o.run_fence.current(ticket) {
                return;
            }
            match reply {
                Ok(page) => {
                    let mut albums = (*have).clone();
                    albums.extend(page.albums);
                    o.shown.set(Some(Shown {
                        run,
                        albums: Rc::new(albums),
                        total: page.total,
                    }));
                }
                Err(e) => o.error.set(Some(e.message)),
            }
        });
    }

    fn preview(&self, mode: &'static str) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.busy.set(true);
        self.error.set(None);
        let o = self.clone();
        self.spawn(async move {
            let reply = api::preview(&o.ctx.client, mode, None).await;
            o.busy.set(false);
            match reply {
                Ok(started) => o.show(started.run_id),
                Err(e) => o.error.set(Some(e.message)),
            }
        });
    }

    /// `apply` or `undo` of `run`: the first click arms, the second sends.
    fn act(&self, action: &'static str, run: &str) {
        let key = format!("{action}:{run}");
        if transaction(|c| self.armed.get(c)).as_deref() != Some(key.as_str()) {
            self.armed.set(Some(key));
            return;
        }
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.armed.set(None);
        self.busy.set(true);
        self.error.set(None);
        let (o, run) = (self.clone(), run.to_owned());
        self.spawn(async move {
            let reply = api::act(&o.ctx.client, &run, action).await;
            o.busy.set(false);
            match reply {
                Ok(started) => o.show(started.run_id),
                Err(e) => o.error.set(Some(e.message)),
            }
            o.load_runs(false);
        });
    }
}

fn allowed(me: &Resource<Rc<MeResponse>>) -> Option<bool> {
    match me {
        Resource::Ready(me) => Some(crate::auth::is_admin(me)),
        _ => None,
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let me = ctx.me();
    let body = me.render_value(bind!(ctx, |state: Resource<Rc<MeResponse>>| {
        match (allowed(&state), state) {
            (Some(true), _) => organizer(&ctx),
            (Some(false), _) => {
                dom! { <p role="status" class={MUTED} data-organizer="admin-only">{ctx.prefs.text(Msg::OrgAdminOnly)}</p> }
            }
            (None, Resource::Error(message)) => error_row(message),
            (None, _) => loading_row(&ctx.prefs),
        }
    }));
    dom! {
        <div class="page-shell py-8 pb-32 space-y-6" data-testid="organizer-page">
            <header class="space-y-2">
                <h1 class="text-2xl font-bold text-white">{ctx.prefs.text(Msg::OrgTitle)}</h1>
                <p class="text-sm text-[var(--text-secondary)] max-w-3xl">{ctx.prefs.text(Msg::OrgIntro)}</p>
            </header>
            {body}
        </div>
    }
}

/// The admin's page. Its first requests start here, i.e. only after the role check.
fn organizer(ctx: &Ctx) -> DomNode {
    let alive = Rc::new(Cell::new(true));
    let o = Org {
        ctx: ctx.clone(),
        alive: alive.clone(),
        album: Value::new(String::new()),
        compilation: Value::new(String::new()),
        saved: Value::new(None),
        examples: Value::new(Examples::Loading),
        examples_fence: Fence::new(alive.clone()),
        caps: Value::new(None),
        runs: Value::new(None),
        shown: Value::new(None),
        run_fence: Fence::new(alive.clone()),
        busy: Value::new(false),
        armed: Value::new(None),
        error: Value::new(None),
    };
    if get_driver().is_browser() {
        o.load_patterns();
        o.load_side();
    }
    let root = DomElement::new("div").attr_static("class", "space-y-8");
    root.append_drop_resource(DropResource::new(bind!(alive, || alive.set(false))));
    root.child(pattern_section(&o))
        .child(preview_section(&o))
        .child(runs_section(&o))
        .into()
}

fn pattern_section(o: &Org) -> DomNode {
    let ctx = &o.ctx;
    let field = |value: &Value<String>, id: &'static str, label: Msg| {
        let set = bind!(o, value, |v: String| {
            value.set(v);
            o.ask_examples(DEBOUNCE_MS);
        });
        dom! {
            <label class="block space-y-1">
                <span class="text-sm text-white">{ctx.prefs.text(label)}</span>
                <input id={id} name={id} type="text" autocomplete="off" spellcheck="false" data-organizer={id}
                    class={format!("{INPUT} font-mono text-sm")} value={value.to_computed()} on_input={set} />
            </label>
        }
    };
    let album = field(&o.album, "organizer-template", Msg::OrgPatternAlbum);
    let compilation = field(
        &o.compilation,
        "organizer-compilation-template",
        Msg::OrgPatternCompilation,
    );
    let examples = o.examples.render_value(bind!(ctx, |e: Examples| match e {
        Examples::Loading => dom! { <p role="status" class={MUTED}>{ctx.prefs.text(Msg::Loading)}</p> },
        Examples::Invalid(message) => dom! { <p role="alert" class="text-sm text-danger-light break-words" data-organizer="pattern-error">{message}</p> },
        Examples::Ready(list) if list.is_empty() => dom! { <p class={MUTED}>{ctx.prefs.text(Msg::OrgNoExamples)}</p> },
        Examples::Ready(list) => {
            let rows: Vec<DomNode> = list.iter().map(|e| {
                let kind = if e.compilation {
                    dom! { <span class={CHIP}>{ctx.prefs.text(Msg::OrgPatternCompilation)}</span> }
                } else {
                    dom! { <span class="hidden" /> }
                };
                dom! { <li class="py-2 space-y-0.5 min-w-0" data-organizer="example">
                    <p class="text-xs text-[var(--text-muted)] break-all">{e.from.clone()}</p>
                    <p class="text-sm text-white break-all font-mono">{"→ "}{e.to.clone()}{" "}{kind}</p>
                </li> }
            }).collect();
            dom! { <ul class="divide-y divide-white/5">{..rows}</ul> }
        }
    }));
    let vars: Vec<DomNode> = VARIABLES
        .iter()
        .map(|name| {
            let msg = var_msg(name);
            dom! { <li class="flex flex-wrap gap-x-2 text-sm"><code class="font-mono text-brand">{format!("${name}")}</code><span class="text-[var(--text-secondary)]">{ctx.prefs.text(msg)}</span></li> }
        })
        .collect();
    let invalid = o.examples.map(|e| matches!(e, Examples::Invalid(_)));
    let busy = o.busy.clone();
    let save_off = Computed::from(move |c| invalid.get(c) | busy.get(c));
    let save = bind!(o, |_| o.save());
    let defaults = bind!(o, |_| {
        o.album.set(DEFAULT_ALBUM.to_owned());
        o.compilation.set(DEFAULT_COMPILATION.to_owned());
        o.ask_examples(0);
    });
    dom! {
        <section class="space-y-4" aria-labelledby="organizer-pattern-heading" data-organizer="pattern">
            <h2 id="organizer-pattern-heading" class={H2}>{ctx.prefs.text(Msg::OrgPattern)}</h2>
            <p class={MUTED}>{ctx.prefs.text(Msg::OrgPatternHint)}</p>
            <div class="grid gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
                <div class="space-y-4 min-w-0">
                    {album}
                    {compilation}
                    <div class="flex flex-wrap gap-2">
                        <button type="button" class={BTN_PRIMARY} disabled={flag(save_off)} on_click={save} data-organizer="save">{ctx.prefs.text(Msg::OrgSave)}</button>
                        <button type="button" class={BUTTON} on_click={defaults} data-organizer="defaults">{ctx.prefs.text(Msg::OrgDefaults)}</button>
                    </div>
                    <div class={CARD} data-organizer="examples">
                        <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::OrgExamples)}</h3>
                        {examples}
                    </div>
                </div>
                <div class={CARD} data-organizer="variables">
                    <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::OrgVariables)}</h3>
                    <ul class="space-y-1">{..vars}</ul>
                    <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::OrgBracketsHint)}</p>
                </div>
            </div>
        </section>
    }
}

fn var_msg(name: &str) -> Msg {
    match name {
        "albumartist" => Msg::OrgVarAlbumArtist,
        "artist" => Msg::OrgVarArtist,
        "album" => Msg::OrgVarAlbum,
        "year" => Msg::OrgVarYear,
        "title" => Msg::OrgVarTitle,
        "track" => Msg::OrgVarTrack,
        "disc" => Msg::OrgVarDisc,
        "disctotal" => Msg::OrgVarDiscTotal,
        _ => Msg::OrgVarTrackTotal,
    }
}

fn state_msg(state: &str) -> Msg {
    match state {
        "planning" => Msg::OrgStatePlanning,
        "previewed" => Msg::OrgStatePreviewed,
        "applying" => Msg::OrgStateApplying,
        "done" => Msg::OrgStateDone,
        "undoing" => Msg::OrgStateUndoing,
        "undone" => Msg::OrgStateUndone,
        "superseded" => Msg::OrgStateSuperseded,
        _ => Msg::OrgStateFailed,
    }
}

/// A journal row's state once something happened to it (`planned` and `unchanged` say nothing).
fn row_state_msg(state: &str) -> Option<Msg> {
    match state {
        "planned" | "unchanged" => None,
        "done" => Some(Msg::OrgRowDone),
        "undone" => Some(Msg::OrgStateUndone),
        "skipped" => Some(Msg::OrgRowSkipped),
        "staged" | "undo_staged" => Some(Msg::OrgRowStaged),
        _ => Some(Msg::OrgStateFailed),
    }
}

fn mode_msg(mode: &str) -> Msg {
    if mode == "copy" {
        Msg::OrgModeCopy
    } else {
        Msg::OrgModeMove
    }
}

fn preview_section(o: &Org) -> DomNode {
    let ctx = &o.ctx;
    // The preview plans with the saved patterns: say so while the typed ones differ.
    let dirty = Computed::from(bind!(o, |c| match o.saved.get(c) {
        Some((a, b)) => o.album.get(c) != a || o.compilation.get(c) != b,
        None => false,
    }));
    let buttons = Computed::from(bind!(o, dirty, |c| (o.caps.get(c), dirty.get(c))))
        .render_value(bind!(o, |(caps, dirty): (Option<Capabilities>, bool)| {
            let ctx = &o.ctx;
            let Some(caps) = caps else {
                return dom! { <p role="status" class={MUTED}>{ctx.prefs.text(Msg::Loading)}</p> };
            };
            let busy = o.busy.clone();
            let off = Computed::from(move |c| busy.get(c) | dirty);
            let root = DomElement::new("div").attr_static("class", "flex flex-wrap items-center gap-2");
            if caps.move_available {
                root.add_child(dom! { <button type="button" class={BTN_PRIMARY} disabled={flag(off.clone())}
                    on_click={bind!(o, |_| o.preview("move"))} data-organizer="preview-move">{ctx.prefs.text(Msg::OrgPreviewMove)}</button> });
            } else {
                root.add_child(dom! { <p role="note" class={MUTED} data-organizer="read-only">{ctx.prefs.text(Msg::OrgReadOnly)}</p> });
            }
            if caps.copy_available {
                root.add_child(dom! { <button type="button" class={BUTTON} disabled={flag(off)}
                    on_click={bind!(o, |_| o.preview("copy"))} data-organizer="preview-copy">{ctx.prefs.text(Msg::OrgPreviewCopy)}</button> });
            }
            if dirty {
                root.add_child(dom! { <p role="note" class="text-sm text-warning" data-organizer="save-first">{ctx.prefs.text(Msg::OrgSaveFirst)}</p> });
            }
            root.into()
        }));
    let error = o.error.render_value(|e: Option<String>| match e {
        Some(message) => {
            dom! { <p role="alert" class="text-sm text-danger-light break-words" data-organizer="error">{message}</p> }
        }
        None => dom! { <span class="hidden" /> },
    });
    let shown = o.shown.render_value(bind!(o, |s: Option<Shown>| match s {
        Some(s) => run_view(&o, &s),
        None => dom! { <span class="hidden" /> },
    }));
    dom! {
        <section class="space-y-4" aria-labelledby="organizer-preview-heading" data-organizer="preview">
            <h2 id="organizer-preview-heading" class={H2}>{ctx.prefs.text(Msg::OrgPreviewTitle)}</h2>
            <p class={MUTED}>{ctx.prefs.text(Msg::OrgPreviewHint)}</p>
            {buttons}
            {error}
            {shown}
        </section>
    }
}

/// The shown run: its state and counts, the apply button for a preview, then its albums.
fn run_view(o: &Org, s: &Shown) -> DomNode {
    let ctx = &o.ctx;
    let run = s.run.clone();
    let working = api::is_working(&run.state);
    let summary = run.summary.clone().unwrap_or_default();
    let (planned, collisions, unchanged) = (summary.planned, summary.collisions, summary.unchanged);
    let counts = ctx
        .prefs
        .format(move |l| i18n::org_summary(l, planned, collisions, unchanged));
    let root = DomElement::new("div")
        .attr_static("class", "space-y-4")
        .attr("data-run-id", run.id.clone())
        .attr("data-run-state", run.state.clone());
    let progress: DomNode = if working {
        dom! { <div class="h-1.5 w-full overflow-hidden rounded-full bg-white/10" role="progressbar" aria-busy="true">
            <div class="h-full w-1/3 animate-pulse rounded-full bg-brand"></div>
        </div> }
    } else {
        dom! { <span class="hidden" /> }
    };
    root.add_child(dom! {
        <div class={CARD} data-organizer="run">
            <div class="flex flex-wrap items-center gap-2">
                <span class={CHIP}>{ctx.prefs.text(mode_msg(&run.mode))}</span>
                <span class="text-sm font-semibold text-white" role="status" data-organizer="run-state">{ctx.prefs.text(state_msg(&run.state))}</span>
            </div>
            {progress}
            <p class="text-sm text-[var(--text-secondary)] tabular-nums" data-organizer="summary">{counts}</p>
        </div>
    });
    if let Some(error) = run.error.clone() {
        root.add_child(dom! { <p role="alert" class="text-sm text-danger-light break-words" data-organizer="run-error">{error}</p> });
    }
    if run.state == "previewed" {
        if planned == 0 {
            root.add_child(dom! { <p role="status" class="text-sm text-white" data-organizer="nothing">{ctx.prefs.text(Msg::OrgNothingToDo)}</p> });
        } else {
            let id = run.id.clone();
            let key = format!("apply:{id}");
            let armed = o.armed.map(move |a| a.as_deref() == Some(key.as_str()));
            let copy = run.mode == "copy";
            root.add_child(armed.render_value(bind!(o, id, |armed: bool| {
                let label = o
                    .ctx
                    .prefs
                    .format(move |l| i18n::org_apply(l, copy, planned, armed));
                let class = if armed { ARMED } else { BTN_PRIMARY };
                dom! { <div>
                    <button type="button" class={class} data-organizer="apply" data-armed={armed.to_string()}
                        disabled={flag(o.busy.to_computed())} on_click={bind!(o, id, |_| o.act("apply", &id))}
                        on_blur={bind!(o, || o.armed.set(None))}>{label}</button>
                </div> }
            })));
        }
    }
    let albums: Vec<DomNode> = s.albums.iter().map(|g| album_card(ctx, g)).collect();
    root.add_child(dom! { <div class="space-y-3" data-organizer="albums">{..albums}</div> });
    if (s.albums.len() as i64) < s.total {
        let (run, have) = (s.run.clone(), s.albums.clone());
        let more = bind!(o, run, have, |_| {
            // A fresh ticket: a later `show` still wins.
            let ticket = o.run_fence.begin();
            o.more(ticket, run.clone(), have.clone());
        });
        root.add_child(dom! { <button type="button" class={BUTTON} on_click={more} data-organizer="more">{ctx.prefs.text(Msg::OrgMore)}</button> });
    }
    root.into()
}

fn album_card(ctx: &Ctx, g: &AlbumGroup) -> DomNode {
    let title = match (&g.artist, &g.album) {
        (Some(artist), Some(album)) => {
            dom! { <h3 class="text-sm font-semibold text-white break-words">{format!("{artist} — {album}")}</h3> }
        }
        _ => {
            dom! { <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::OrgNoAlbum)}</h3> }
        }
    };
    let (same, moved): (Vec<&Row>, Vec<&Row>) = g.rows.iter().partition(|r| r.unchanged());
    let rows: Vec<DomNode> = moved.iter().map(|r| row_view(ctx, r)).collect();
    let n = same.len();
    let unchanged: DomNode = if n > 0 {
        dom! { <p class="text-xs text-[var(--text-muted)]" data-organizer="unchanged">{ctx.prefs.format(move |l| i18n::org_unchanged(l, n))}</p> }
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! {
        <article class={CARD} data-organizer="album" data-album-id={g.album_id.clone().unwrap_or_default()}>
            {title}
            <ul class="divide-y divide-white/5">{..rows}</ul>
            {unchanged}
        </article>
    }
}

fn row_view(ctx: &Ctx, r: &Row) -> DomNode {
    let mut chips = Vec::new();
    if r.collision {
        chips.push(dom! { <span class={WARN_CHIP} data-organizer="collision">{ctx.prefs.text(Msg::OrgCollision)}</span> });
    }
    if r.case_only {
        chips.push(dom! { <span class={WARN_CHIP} data-organizer="case-only">{ctx.prefs.text(Msg::OrgCaseOnly)}</span> });
    }
    if let Some(msg) = row_state_msg(&r.state) {
        chips.push(dom! { <span class={CHIP} data-organizer="row-state" data-state={r.state.clone()}>{ctx.prefs.text(msg)}</span> });
    }
    let note: DomNode = match r.note.clone() {
        Some(note) => dom! { <p class="text-xs text-warning break-words">{note}</p> },
        None => dom! { <span class="hidden" /> },
    };
    dom! {
        <li class="py-2 space-y-0.5 min-w-0" data-organizer="row" data-row-id={r.id.to_string()}>
            <p class="text-xs text-[var(--text-muted)] break-all">{r.from.clone()}</p>
            <p class="text-sm text-white break-all">{"→ "}{r.to.clone()}</p>
            <div class="flex flex-wrap gap-1">{..chips}</div>
            {note}
        </li>
    }
}

fn runs_section(o: &Org) -> DomNode {
    let ctx = &o.ctx;
    let list = o
        .runs
        .render_value(bind!(o, |runs: Option<Rc<Runs>>| {
            let ctx = &o.ctx;
            let Some(runs) = runs else {
                return dom! { <p role="status" class={MUTED}>{ctx.prefs.text(Msg::Loading)}</p> };
            };
            if runs.runs.is_empty() {
                return dom! { <p class={MUTED} data-organizer="no-runs">{ctx.prefs.text(Msg::OrgNoRuns)}</p> };
            }
            let undo_id = api::undoable(&runs.runs).map(|r| r.id.clone());
            let rows: Vec<DomNode> = runs
                .runs
                .iter()
                .map(|r| run_row(&o, r, undo_id.as_deref() == Some(r.id.as_str())))
                .collect();
            dom! { <ul class="divide-y divide-white/5 rounded-lg border border-white/10">{..rows}</ul> }
        }));
    dom! {
        <section class="space-y-3" aria-labelledby="organizer-runs-heading" data-organizer="runs">
            <h2 id="organizer-runs-heading" class={H2}>{ctx.prefs.text(Msg::OrgRuns)}</h2>
            {list}
        </section>
    }
}

fn run_row(o: &Org, r: &Run, undo: bool) -> DomNode {
    let ctx = &o.ctx;
    let when = r
        .created_at
        .as_deref()
        .map(|t| api::local_minute(t, get_driver().timezone_offset()))
        .unwrap_or_default();
    let summary = r.summary.clone().unwrap_or_default();
    let (planned, collisions, unchanged) = (summary.planned, summary.collisions, summary.unchanged);
    let counts = ctx
        .prefs
        .format(move |l| i18n::org_summary(l, planned, collisions, unchanged));
    let id = r.id.clone();
    let show = bind!(o, id, |_| o.show(id.clone()));
    let undo_button: DomNode = if undo {
        let key = format!("undo:{id}");
        let armed = o.armed.map(move |a| a.as_deref() == Some(key.as_str()));
        armed.render_value(bind!(o, id, |armed: bool| {
            let label = o.ctx.prefs.format(move |l| i18n::org_undo(l, armed));
            let class = if armed { ARMED } else { BUTTON };
            dom! { <button type="button" class={class} data-organizer="undo" data-armed={armed.to_string()}
                disabled={flag(o.busy.to_computed())} on_click={bind!(o, id, |_| o.act("undo", &id))}
                on_blur={bind!(o, || o.armed.set(None))}>{label}</button> }
        }))
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! {
        <li class="flex flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2" data-organizer="run-row" data-run-id={id.clone()} data-run-state={r.state.clone()}>
            <span class="text-sm text-white tabular-nums">{when}</span>
            <span class={CHIP}>{ctx.prefs.text(mode_msg(&r.mode))}</span>
            <span class={CHIP}>{ctx.prefs.text(state_msg(&r.state))}</span>
            <span class="text-xs text-[var(--text-muted)] tabular-nums">{counts}</span>
            <span class="flex-1"></span>
            <button type="button" class={BUTTON} on_click={show} data-organizer="show">{ctx.prefs.text(Msg::OrgShow)}</button>
            {undo_button}
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_states_are_translated() {
        assert_eq!(row_state_msg("planned"), None);
        assert_eq!(row_state_msg("unchanged"), None);
        assert_eq!(row_state_msg("done"), Some(Msg::OrgRowDone));
        assert_eq!(row_state_msg("undo_failed"), Some(Msg::OrgStateFailed));
    }

    #[test]
    fn every_variable_has_its_own_help() {
        let msgs: Vec<Msg> = VARIABLES.iter().map(|v| var_msg(v)).collect();
        for (i, m) in msgs.iter().enumerate() {
            assert!(!msgs[..i].contains(m), "{:?}", VARIABLES[i]);
        }
    }
}
