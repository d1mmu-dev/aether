//! Existing enrichment progress and reversible operator controls.
mod hidden;
mod maintenance;
mod remote_ml;
mod upkeep;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Idle,
    Running,
    Paused,
    Stopping,
    #[serde(other)]
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Pause,
    Resume,
    Stop,
    Sync,
    Retry,
}
impl Action {
    fn allowed(self, status: Status) -> bool {
        match self {
            Self::Pause => status == Status::Running,
            Self::Resume => status == Status::Paused,
            Self::Stop => matches!(status, Status::Running | Status::Paused),
            Self::Sync | Self::Retry => status != Status::Unknown,
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Pause => "/api/enrichment/pause",
            Self::Resume => "/api/enrichment/resume",
            Self::Stop => "/api/enrichment/stop",
            Self::Sync => "/api/enrichment/sync",
            Self::Retry => "/api/enrichment/retry-failed-and-blocked",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Counter {
    total: i64,
    #[serde(alias = "enriched")]
    completed: i64,
    pending: i64,
}

use crate::api::client::ApiError;
use crate::{
    i18n::{Msg, UiError},
    ui::{Ctx, flag, resource_view},
};
use aether_api_types::auth::MeResponse;
use std::{cell::Cell, rc::Rc};
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Resource, Value, bind, dom, get_driver,
};

const LIMIT: u32 = 20;
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pipeline {
    status: Status,
    current_phase: Option<String>,
    last_error: Option<String>,
    hung: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    artists: Counter,
    track_tags: Counter,
    audio_analysis: Counter,
    clap_embeddings: Counter,
    fingerprints: Counter,
    moods: Counter,
    similarity: Counter,
    #[serde(default)]
    remote_ml: RemoteMl,
}
/// What the ML servers did: vectors stored from them and from this hub (persisted), tracks
/// since the hub started, and the servers listed and answering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteMl {
    servers: u32,
    working: u32,
    tracks: u64,
    #[serde(default)]
    remote_total: u64,
    #[serde(default)]
    local_total: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    id: String,
    entity_name: Option<String>,
    error_message: Option<String>,
    error_code: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Failures {
    failures: Vec<Failure>,
    total: i64,
}
#[derive(Clone, PartialEq)]
struct Snapshot {
    state: Pipeline,
    progress: Progress,
    failures: Failures,
}

impl Status {
    fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopping => "stopping",
            Self::Unknown => "unknown",
        }
    }
    fn label(self) -> Msg {
        match self {
            Self::Idle => Msg::LibraryIdle,
            Self::Running => Msg::LibraryRunning,
            Self::Paused => Msg::LibraryPaused,
            Self::Stopping => Msg::LibraryStopping,
            Self::Unknown => Msg::LibraryUnknown,
        }
    }
}
impl Action {
    fn id(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
            Self::Sync => "sync",
            Self::Retry => "retry",
        }
    }
    fn label(self) -> Msg {
        match self {
            Self::Pause => Msg::LibraryPause,
            Self::Resume => Msg::LibraryResume,
            Self::Stop => Msg::LibraryStop,
            Self::Sync => Msg::LibrarySync,
            Self::Retry => Msg::LibraryRetry,
        }
    }
    fn confirms(self) -> bool {
        matches!(self, Self::Stop | Self::Sync | Self::Retry)
    }
}
#[derive(Clone)]
struct Page {
    ctx: Ctx,
    alive: Rc<Cell<bool>>,
    data: Value<Option<Rc<Snapshot>>>,
    pending_event: Rc<Cell<bool>>,
    reading: Value<bool>,
    busy: Value<bool>,
    error: Value<Option<UiError>>,
    notice: Value<Option<Msg>>,
    confirmed: Value<Option<Action>>,
    offset: Value<u32>,
}
impl Page {
    fn invalidate(&self) {
        if vertigo::transaction(|c| self.reading.get(c)) {
            self.pending_event.set(true);
        } else {
            self.refresh();
        }
    }
    fn refresh(&self) {
        if !self.alive.get() || vertigo::transaction(|c| self.reading.get(c) || self.busy.get(c)) {
            return;
        }
        self.reading.set(true);
        let offset = vertigo::transaction(|c| self.offset.get(c));
        let page = self.clone();
        get_driver().spawn(async move {
            let result: Result<Option<Snapshot>, ApiError> = async {
                let state = page
                    .ctx
                    .client
                    .get::<Pipeline>("/api/enrichment/status")
                    .await?;
                if !page.alive.get() {
                    return Ok(None);
                }
                let progress = page
                    .ctx
                    .client
                    .get::<Progress>("/api/enrichment/progress")
                    .await?;
                if !page.alive.get() {
                    return Ok(None);
                }
                let failures = page
                    .ctx
                    .client
                    .get::<Failures>(&format!(
                        "/api/enrichment/failures?limit={LIMIT}&offset={offset}"
                    ))
                    .await?;
                Ok(Some(Snapshot {
                    state,
                    progress,
                    failures,
                }))
            }
            .await;
            if !page.alive.get() {
                return;
            }
            page.reading.set(false);
            match result {
                Ok(Some(data)) => {
                    page.error.set(None);
                    page.data.set(Some(Rc::new(data)));
                }
                Ok(None) => {}
                Err(e) => page.error.set(Some(UiError::Server(e.message))),
            }
            if page.pending_event.replace(false) {
                page.refresh();
            }
        });
    }
    fn can_act(&self, action: Action) -> bool {
        self.alive.get()
            && vertigo::transaction(|c| {
                !self.reading.get(c)
                    && !self.busy.get(c)
                    && self.error.get(c).is_none()
                    && self
                        .data
                        .get(c)
                        .is_some_and(|s| action.allowed(s.state.status))
            })
    }
    fn command(&self, action: Action) {
        if !self.can_act(action) {
            return;
        }
        if action.confirms() && vertigo::transaction(|c| self.confirmed.get(c)) != Some(action) {
            self.confirmed.set(Some(action));
            return;
        }
        self.busy.set(true);
        self.confirmed.set(None);
        self.error.set(None);
        self.notice.set(None);
        let page = self.clone();
        get_driver().spawn(async move {
            let result = page
                .ctx
                .client
                .post::<_, serde_json::Value>(action.path(), &serde_json::json!({}))
                .await;
            if !page.alive.get() {
                return;
            }
            page.busy.set(false);
            match result {
                Ok(_) => {
                    page.notice.set(Some(Msg::LibraryAccepted));
                    page.refresh();
                }
                Err(e) => {
                    if e.status.is_none_or(|s| s >= 500) {
                        page.notice.set(Some(Msg::LibraryOutcomeUnknown));
                    }
                    page.error.set(Some(UiError::Server(e.message)));
                }
            }
        });
    }
}

pub fn render(ctx: &Ctx, me: Computed<Resource<Rc<MeResponse>>>) -> DomNode {
    resource_view(
        &ctx.prefs,
        me,
        bind!(ctx, |me: Rc<MeResponse>| {
            if !crate::auth::is_admin(&me) {
                return dom! {<span class="hidden" />};
            }
            let page = Page {
                ctx: ctx.clone(),
                alive: Rc::new(Cell::new(true)),
                data: Value::new(None),
                pending_event: Rc::new(Cell::new(false)),
                reading: Value::new(false),
                busy: Value::new(false),
                error: Value::new(None),
                notice: Value::new(None),
                confirmed: Value::new(None),
                offset: Value::new(0),
            };
            let root = DomElement::new("section")
                .attr_static("data-settings", "library-status")
                .attr_static("class", "space-y-4");
            root.append_drop_resource(DropResource::new(bind!(page, || page.alive.set(false))));
            if get_driver().is_browser() {
                root.append_drop_resource(
                    get_driver().set_interval(5000, bind!(page, || page.refresh())),
                );
                get_driver().spawn(bind!(page, async move { page.refresh() }));
            }
            let refresh = bind!(page, |_| page.refresh());
            let disabled =
                Computed::from(bind!(page, |c| { page.reading.get(c) || page.busy.get(c) }));
            let header = dom! {
                <div class="space-y-2">
                    <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::LibraryStatus)}</h2>
                    <p class="t-meta">{ctx.prefs.text(Msg::LibraryStatusHint)}</p>
                    <button type="button" name="refresh-library" class={super::BUTTON} disabled={flag(disabled)} on_click={refresh}>{ctx.prefs.text(Msg::LibraryRefresh)}</button>
                </div>
            };
            let content = page.data.render_value(bind!(page, |data| match data {
                Some(data) => view(&page, &data),
                None => dom! {<span/>},
            }));
            let error = super::message_view(&ctx, page.error.clone());
            let notice=page.notice.render_value(bind!(ctx,|m|match m {Some(m)=>dom!{<p role="status" class="t-meta" data-testid="library-command-notice">{ctx.prefs.text(m)}</p>},None=>dom!{<span/>}}));
            let confirm=page.confirmed.render_value(bind!(page,|action|{
            let Some(action)=action else{return dom!{<span/>};};
            let cancel=bind!(page,|_|page.confirmed.set(None));
            let send=bind!(page,|_|page.command(action));
            let disabled=Computed::from(bind!(page,|c| {page.reading.get(c)||page.busy.get(c)||page.error.get(c).is_some()||!page.data.get(c).is_some_and(|s|action.allowed(s.state.status))}));
            dom!{
                <div class="rounded-lg border border-white/20 p-4 space-y-3" data-testid="library-confirmation">
                    <p>{page.ctx.prefs.text(Msg::LibraryConfirmHint)}</p><p class="font-semibold">{page.ctx.prefs.text(action.label())}</p>
                    <div class="flex flex-wrap gap-2">
                        <button name="cancel-library-command" type="button" class={super::BUTTON} on_click={cancel}>{page.ctx.prefs.text(Msg::Cancel)}</button>
                        <button name="confirm-library-command" type="button" class={super::BUTTON} on_click={send} disabled={flag(disabled)}>{page.ctx.prefs.text(Msg::LibraryConfirm)}</button>
                    </div>
                </div>
            }
        }));
            let maintenance = maintenance::render(&page);
            let events = crate::pages::enrichment_events::subscribe(
                &ctx.client,
                bind!(page, || page.invalidate()),
            );
            root.child(events)
                .child(header)
                .child(error)
                .child(notice)
                .child(confirm)
                .child(content)
                .child(maintenance)
                .child(hidden::render(&ctx))
                .child(upkeep::render(&ctx))
                .into()
        }),
    )
}
fn view(page: &Page, data: &Snapshot) -> DomNode {
    let ctx = &page.ctx;
    let status = data.state.status;
    let phase = data
        .state
        .current_phase
        .clone()
        .unwrap_or_else(|| "—".into());
    let warning = if data.state.hung {
        dom! {<p class="text-sm text-warning">{ctx.prefs.text(Msg::LibraryHung)}</p>}
    } else {
        dom! {<span/>}
    };
    let last_error = data.state.last_error.clone().unwrap_or_default();
    let controls:Vec<DomNode>=[Action::Pause,Action::Resume,Action::Stop,Action::Sync,Action::Retry].into_iter().map(|action| {
        let disabled=Computed::from(bind!(page,|c| {page.reading.get(c)||page.busy.get(c)||page.error.get(c).is_some()||!page.data.get(c).is_some_and(|s|action.allowed(s.state.status))}));
        let send=bind!(page,|_|page.command(action));
        dom!{<button type="button" data-library-action={action.id()} class={super::BUTTON} disabled={flag(disabled)} on_click={send}>{ctx.prefs.text(action.label())}</button>}
    }).collect();
    let p = &data.progress;
    let stages:Vec<DomNode>=[("artists",Msg::LibraryArtists,&p.artists),("trackTags",Msg::LibraryTags,&p.track_tags),("audioAnalysis",Msg::LibraryAudio,&p.audio_analysis),("clapEmbeddings",Msg::LibraryVectors,&p.clap_embeddings),("fingerprints",Msg::LibraryFingerprints,&p.fingerprints),("moods",Msg::LibraryMoods,&p.moods),("similarity",Msg::LibrarySimilarity,&p.similarity)].into_iter().map(|(id,label,c)|{
        let done=c.completed.to_string();let total=c.total.to_string();let pending=c.pending.to_string();
        dom!{<div data-stage={id} data-completed={done.clone()} data-total={total.clone()} class="rounded-lg border border-white/10 p-3 space-y-1">
            <h3 class="font-semibold text-sm">{ctx.prefs.text(label)}</h3>
            <p class="text-sm tabular-nums">{done}<span>" / "</span>{total}</p>
            <p class="t-meta">{ctx.prefs.text(Msg::LibraryPending)}<span>" "</span>{pending}</p>
        </div>}
    }).collect();
    let mut stages = stages;
    let ml = &p.remote_ml;
    if ml.servers > 0 || ml.remote_total > 0 {
        let total = ml.remote_total.to_string();
        let ml = ml.clone();
        let meta = ctx.prefs.format(move |l| {
            format!(
                "{} {} · {} {} · {} {} / {}",
                Msg::LibraryRemoteMlLocal.text(l),
                ml.local_total,
                Msg::LibraryRemoteMlSession.text(l),
                ml.tracks,
                Msg::LibraryRemoteMlUp.text(l),
                ml.working,
                ml.servers,
            )
        });
        stages.push(dom! {<div data-stage="remoteMl" data-completed={total.clone()} class="rounded-lg border border-white/10 p-3 space-y-1">
            <h3 class="font-semibold text-sm">{ctx.prefs.text(Msg::LibraryRemoteMl)}</h3>
            <p class="text-sm tabular-nums">{total}</p>
            <p class="t-meta">{meta}</p>
        </div>});
    }
    let failures:Vec<DomNode>=data.failures.failures.iter().map(|f|{
        let name=f.entity_name.clone().unwrap_or_else(||f.id.clone());let error=f.error_message.clone().unwrap_or_default();let code=f.error_code.clone().unwrap_or_default();
        dom!{<div data-testid="library-failure" class="rounded-lg border border-white/10 p-3 min-w-0"><p class="font-semibold break-words">{name}</p><p class="text-sm break-all">{error}</p><p class="t-meta break-all">{code}</p></div>}
    }).collect();
    let shown = data.failures.failures.len();
    let total = data.failures.total;
    let count = ctx.prefs.format(move |locale| {
        format!(
            "{}: {shown} / {total}",
            Msg::LibraryFailuresShown.text(locale)
        )
    });
    let prev_disabled = Computed::from(bind!(page, |c| {
        page.reading.get(c) || page.busy.get(c) || page.offset.get(c) == 0
    }));
    let next_disabled = Computed::from(bind!(page, |c| {
        page.reading.get(c) || page.busy.get(c) || page.offset.get(c) as i64 + shown as i64 >= total
    }));
    let prev = bind!(page, |_| {
        if !vertigo::transaction(|c| page.reading.get(c) || page.busy.get(c)) {
            page.offset.change(|o| *o = o.saturating_sub(LIMIT));
            page.refresh();
        }
    });
    let next = bind!(page, |_| {
        if !vertigo::transaction(|c| page.reading.get(c) || page.busy.get(c)) {
            page.offset.change(|o| *o = o.saturating_add(LIMIT));
            page.refresh();
        }
    });
    dom! {
        <div class="space-y-5">
            <div data-pipeline-status={status.id()} class="space-y-2">
                <p class="font-semibold">{ctx.prefs.text(status.label())}</p><p class="t-meta">{phase}</p>{warning}<p class="text-sm break-all">{last_error}</p>
            </div>
            <div class="flex flex-wrap gap-2">{..controls}</div>
            <div class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3">{..stages}</div>
            <p class="t-meta">{ctx.prefs.text(Msg::LibraryModelHint)}</p>
            <h3 class="text-lg font-semibold">{ctx.prefs.text(Msg::LibraryFailures)}</h3><p class="t-meta">{count}</p>
            <div class="space-y-3">{..failures}</div>
            <div class="flex flex-wrap gap-2">
                <button name="failures-previous" type="button" class={super::BUTTON} on_click={prev} disabled={flag(prev_disabled)}>{ctx.prefs.text(Msg::PreviousPage)}</button>
                <button name="failures-next" type="button" class={super::BUTTON} on_click={next} disabled={flag(next_disabled)}>{ctx.prefs.text(Msg::NextPage)}</button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ml_totals_are_read_and_default_to_zero_on_older_servers() {
        let new: RemoteMl = serde_json::from_str(
            r#"{"servers":1,"working":1,"tracks":5,"remoteTotal":700,"localTotal":42}"#,
        )
        .unwrap();
        assert_eq!((new.remote_total, new.local_total), (700, 42));
        let old: RemoteMl =
            serde_json::from_str(r#"{"servers":1,"working":0,"tracks":5}"#).unwrap();
        assert_eq!((old.remote_total, old.local_total), (0, 0));
    }
    #[test]
    fn controls_match_server_state_and_unknown_never_allows_writes() {
        assert!(Action::Pause.allowed(Status::Running));
        assert!(!Action::Pause.allowed(Status::Paused));
        assert!(Action::Resume.allowed(Status::Paused));
        assert!(!Action::Resume.allowed(Status::Idle));
        assert!(!Action::Stop.allowed(Status::Idle));
        assert!(Action::Stop.allowed(Status::Running));
        for action in [
            Action::Pause,
            Action::Resume,
            Action::Stop,
            Action::Sync,
            Action::Retry,
        ] {
            assert!(!action.allowed(Status::Unknown));
        }
        assert!(Action::Sync.allowed(Status::Idle));
        assert!(Action::Retry.allowed(Status::Paused));
        assert_eq!(
            Action::Retry.path(),
            "/api/enrichment/retry-failed-and-blocked"
        );
    }
    #[test]
    fn recording_counter_uses_enriched_not_invented_completed_zero() {
        let c: Counter =
            serde_json::from_str(r#"{"total":9,"enriched":4,"pending":2,"waiting":3}"#).unwrap();
        assert_eq!(c.completed, 4);
        assert!(serde_json::from_str::<Counter>(r#"{"total":9,"pending":2}"#).is_err());
    }
}
