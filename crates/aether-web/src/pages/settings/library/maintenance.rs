//! Confirmed stage resets and the existing HTTP-enrichment concurrency setting.
use serde_json::{Value, json};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Identification,
    Artists,
    Analysis,
    Vectors,
    Moods,
    Similarity,
}
impl Step {
    const ALL: [Self; 6] = [
        Self::Identification,
        Self::Artists,
        Self::Analysis,
        Self::Vectors,
        Self::Moods,
        Self::Similarity,
    ];
    fn id(self) -> &'static str {
        match self {
            Self::Identification => "identification",
            Self::Artists => "artists",
            Self::Analysis => "analysis",
            Self::Vectors => "vectors",
            Self::Moods => "moods",
            Self::Similarity => "similarity",
        }
    }
    fn body(self) -> Value {
        json!({"step":self.id()})
    }
}
fn concurrency_body(n: u8) -> Option<Value> {
    (1..=5).contains(&n).then(|| json!({"concurrency":n}))
}
use super::{Action, Page};
use crate::{
    api::client::load,
    i18n::{Msg, UiError},
    ui::{flag, resource_view},
};
use serde::Deserialize;
use std::rc::Rc;
use vertigo::{Computed, DomNode, Value as Signal, bind, dom, get_driver};
#[derive(Clone, PartialEq, Deserialize)]
struct Concurrency {
    concurrency: u8,
}
#[derive(Clone, PartialEq, Eq, Deserialize)]
struct Counts {
    artists: u64,
    tracks: u64,
    vectors: u64,
}
impl Step {
    fn label(self) -> Msg {
        match self {
            Self::Identification => Msg::LibraryTags,
            Self::Artists => Msg::LibraryArtists,
            Self::Analysis => Msg::LibraryAudio,
            Self::Vectors => Msg::LibraryVectors,
            Self::Moods => Msg::LibraryMoods,
            Self::Similarity => Msg::LibrarySimilarity,
        }
    }
    fn clears(self) -> &'static [Self] {
        match self {
            Self::Identification => &Self::ALL,
            Self::Artists => &[Self::Artists, Self::Similarity],
            Self::Analysis => &[Self::Analysis, Self::Vectors, Self::Moods, Self::Similarity],
            Self::Vectors => &[Self::Vectors, Self::Moods, Self::Similarity],
            Self::Moods => &[Self::Moods],
            Self::Similarity => &[Self::Similarity],
        }
    }
}

pub(super) fn render(page: &Page) -> DomNode {
    let revision = Signal::new(0_u32);
    let refresh = bind!(page, revision, |_| {
        if !vertigo::transaction(|c| page.busy.get(c)) {
            revision.change(|n| *n += 1);
        }
    });
    let concurrency = revision.render_value(bind!(page, |_| {
        let data = load(bind!(page, async move {
            page.ctx
                .client
                .get::<Concurrency>("/api/enrichment/concurrency")
                .await
        }));
        resource_view(
            &page.ctx.prefs,
            data,
            bind!(page, |data: Rc<Concurrency>| concurrency_form(
                &page,
                data.concurrency
            )),
        )
    }));
    let selected = Signal::new(None::<Step>);
    let typed = Signal::new(String::new());
    let done = Signal::new(None::<Counts>);
    let choices:Vec<DomNode>=Step::ALL.into_iter().map(|step|{
        let pressed=selected.map(move|s|(s==Some(step)).to_string());
        let disabled=page.busy.to_computed();
        let pick=bind!(page,selected,typed,done,|_|{if !vertigo::transaction(|c|page.busy.get(c)){selected.set(Some(step));typed.set(String::new());done.set(None);}});
        dom!{<button type="button" data-rerun-step={step.id()} class={super::super::BUTTON} aria-pressed={pressed} disabled={flag(disabled)} on_click={pick}>{page.ctx.prefs.text(step.label())}</button>}
    }).collect();
    let confirmation=selected.render_value(bind!(page,typed,done,selected,|step|{
        let Some(step)=step else{return dom!{<span/>};};
        let scope=page.ctx.prefs.format(move|l|step.clears().iter().map(|s|s.label().text(l)).collect::<Vec<_>>().join(", "));
        let token=step.id();
        let scope_ids=step.clears().iter().map(|s|s.id()).collect::<Vec<_>>().join(",");
        let disabled=Computed::from(bind!(page,typed,|c|{page.busy.get(c)||page.reading.get(c)||page.error.get(c).is_some()||typed.get(c)!=token||!page.data.get(c).is_some_and(|d|Action::Retry.allowed(d.state.status))}));
        let submit=bind!(page,typed,done,selected,|_|{
            if !page.can_act(Action::Retry)||vertigo::transaction(|c|typed.get(c)!=token||selected.get(c)!=Some(step)){return;}
            page.busy.set(true);page.confirmed.set(None);page.error.set(None);page.notice.set(None);done.set(None);
            get_driver().spawn(bind!(page,typed,done,async move{
                let result=page.ctx.client.post::<_,Counts>("/api/enrichment/rerun",&step.body()).await;
                if !page.alive.get(){return;}
                typed.set(String::new());page.busy.set(false);
                match result {
                    Ok(counts)=>{done.set(Some(counts));page.notice.set(Some(Msg::LibraryAccepted));page.refresh();}
                    Err(e)=>{if e.status.is_none_or(|s|!(400..500).contains(&s)){page.notice.set(Some(Msg::LibraryOutcomeUnknown));}page.error.set(Some(UiError::Server(e.message)));}
                }
            }));
        });
        dom!{
            <div class="space-y-3 rounded-lg border border-danger/30 p-4" data-testid="rerun-confirmation">
                <p class="font-semibold">{page.ctx.prefs.text(Msg::MaintenanceClears)}</p><p data-testid="rerun-scope" data-reset-scopes={scope_ids}>{scope}</p>
                <p class="t-meta">{page.ctx.prefs.text(Msg::MaintenanceRerunWarning)}</p>
                <label class="block text-sm">{page.ctx.prefs.text(Msg::MaintenanceType)}<span class="font-mono ml-2">{token}</span>
                    <input type="text" name="rerun-confirmation" autocomplete="off" value={typed.clone()} on_input={bind!(typed,|v|typed.set(v))} disabled={flag(page.busy.to_computed())} class={super::super::FIELD}/>
                </label>
                <button type="button" name="confirm-rerun" class={super::super::BUTTON} on_click={submit} disabled={flag(disabled)}>{page.ctx.prefs.text(Msg::MaintenanceRerun)}</button>
            </div>
        }
    }));
    let result = done.render_value(bind!(page, |counts| match counts {
        None => dom! {<span/>},
        Some(counts) => {
            let text = page.ctx.prefs.format(move |l| {
                format!(
                    "{}: {} / {} / {}",
                    Msg::MaintenanceResetCounts.text(l),
                    counts.artists,
                    counts.tracks,
                    counts.vectors
                )
            });
            dom! {<p role="status" data-testid="rerun-result" class="t-meta">{text}</p>}
        }
    }));
    dom! {
        <section data-settings="maintenance" class="space-y-5 border-t border-white/10 pt-6">
            <h2 class="text-lg font-bold">{page.ctx.prefs.text(Msg::MaintenanceTitle)}</h2>
            <div class="space-y-3 rounded-lg border border-white/10 p-4">
                <h3 class="font-semibold">{page.ctx.prefs.text(Msg::MaintenanceConcurrency)}</h3><p class="t-meta">{page.ctx.prefs.text(Msg::MaintenanceConcurrencyHint)}</p>
                <button type="button" name="refresh-concurrency" class={super::super::BUTTON} on_click={refresh} disabled={flag(page.busy.to_computed())}>{page.ctx.prefs.text(Msg::MaintenanceRefresh)}</button>
                {concurrency}
            </div>
            <h3 class="font-semibold">{page.ctx.prefs.text(Msg::MaintenanceRerunTitle)}</h3>
            <div class="flex flex-wrap gap-2">{..choices}</div>
            {confirmation}{result}
        </section>
    }
}
fn concurrency_form(page: &Page, initial: u8) -> DomNode {
    let chosen = Signal::new(initial);
    let stored = Signal::new(initial);
    let buttons:Vec<DomNode>=(1_u8..=5).map(|n|{
        let pressed=chosen.map(move|c|(c==n).to_string());let number=n.to_string();
        let choose=bind!(page,chosen,|_|{if !vertigo::transaction(|c|page.busy.get(c)){chosen.set(n);}});
        dom!{<button type="button" data-concurrency={number.clone()} class={super::super::BUTTON} on_click={choose} aria-pressed={pressed} disabled={flag(page.busy.to_computed())}>{number}</button>}
    }).collect();
    let disabled = Computed::from(bind!(page, chosen, stored, |c| {
        page.busy.get(c)
            || page.reading.get(c)
            || page.error.get(c).is_some()
            || chosen.get(c) == stored.get(c)
    }));
    let save = bind!(page, chosen, stored, |_| {
        if !page.can_act(Action::Retry) {
            return;
        }
        let Some(body) = concurrency_body(vertigo::transaction(|c| chosen.get(c))) else {
            return;
        };
        page.busy.set(true);
        page.error.set(None);
        page.notice.set(None);
        get_driver().spawn(bind!(page, chosen, stored, async move {
            let result = page
                .ctx
                .client
                .put::<_, Concurrency>("/api/enrichment/concurrency", &body)
                .await;
            if !page.alive.get() {
                return;
            }
            match result {
                Ok(_) => {
                    match page
                        .ctx
                        .client
                        .get::<Concurrency>("/api/enrichment/concurrency")
                        .await
                    {
                        Ok(c) if page.alive.get() => {
                            chosen.set(c.concurrency);
                            stored.set(c.concurrency);
                            page.notice.set(Some(Msg::MaintenanceSaved));
                        }
                        Err(e) if page.alive.get() => {
                            page.error.set(Some(UiError::Server(e.message)));
                            page.notice.set(Some(Msg::MaintenanceReadBackFailed));
                        }
                        _ => {}
                    }
                }
                Err(e) => {
                    if e.status.is_none_or(|s| !(400..500).contains(&s)) {
                        page.notice.set(Some(Msg::LibraryOutcomeUnknown));
                    }
                    page.error.set(Some(UiError::Server(e.message)));
                }
            }
            if page.alive.get() {
                page.busy.set(false);
            }
        }));
    });
    let read = stored.map(|n| n.to_string());
    dom! {
        <div class="space-y-3" data-testid="concurrency-controls" data-stored-concurrency={read}>
            <div role="group" aria-label={page.ctx.prefs.text(Msg::MaintenanceConcurrency)} class="flex flex-wrap gap-2">{..buttons}</div>
            <button type="button" name="save-concurrency" class={super::super::BUTTON} on_click={save} disabled={flag(disabled)}>{page.ctx.prefs.text(Msg::ServerSave)}</button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrency_is_one_explicit_bounded_setting() {
        assert_eq!(concurrency_body(1), Some(json!({"concurrency":1})));
        assert_eq!(concurrency_body(5), Some(json!({"concurrency":5})));
        assert_eq!(concurrency_body(0), None);
        assert_eq!(concurrency_body(6), None);
    }
    #[test]
    fn reset_scopes_match_the_backend_dependency_graph() {
        assert_eq!(Step::Identification.clears(), &Step::ALL);
        assert_eq!(Step::Artists.clears(), &[Step::Artists, Step::Similarity]);
        assert_eq!(
            Step::Analysis.clears(),
            &[Step::Analysis, Step::Vectors, Step::Moods, Step::Similarity]
        );
        assert_eq!(
            Step::Vectors.clears(),
            &[Step::Vectors, Step::Moods, Step::Similarity]
        );
        assert_eq!(Step::Moods.clears(), &[Step::Moods]);
        assert_eq!(Step::Similarity.clears(), &[Step::Similarity]);
    }
    #[test]
    fn resets_send_the_exact_existing_step_tokens() {
        assert_eq!(
            Step::ALL.map(Step::id),
            [
                "identification",
                "artists",
                "analysis",
                "vectors",
                "moods",
                "similarity"
            ]
        );
        for step in Step::ALL {
            assert_eq!(step.body(), json!({"step":step.id()}));
        }
    }
}
