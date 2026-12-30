//! Settings → Playback: the profile's 10-band equalizer (D-418). Every change plays at once and is
//! saved for the profile; saves run one at a time, the newest state last.

use crate::api::client::load;
use crate::equalizer::{self, PATH};
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag, resource_view};
use aether_api_types::equalizer::{CUSTOM, Equalizer, MAX_DB, PRESETS};
use std::cell::Cell;
use std::rc::Rc;
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

fn preset_name(id: &str) -> Msg {
    match id {
        "flat" => Msg::EqFlat,
        "bass" => Msg::EqBass,
        "treble" => Msg::EqTreble,
        "vocal" => Msg::EqVocal,
        "rock" => Msg::EqRock,
        "pop" => Msg::EqPop,
        "jazz" => Msg::EqJazz,
        "classical" => Msg::EqClassical,
        "electronic" => Msg::EqElectronic,
        "loudness" => Msg::EqLoudness,
        _ => Msg::EqCustom,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Saved {
    Idle,
    Saving,
    Done,
}

/// Saves one at a time: a change during a save is sent after it, with the state of that moment.
#[derive(Clone)]
struct Saver {
    ctx: Ctx,
    eq: Value<Equalizer>,
    state: Value<Saved>,
    error: Value<Option<UiError>>,
    busy: Rc<Cell<bool>>,
    again: Rc<Cell<bool>>,
}

impl Saver {
    fn change(&self, next: Equalizer) {
        equalizer::apply(Some(&next));
        self.eq.set(next);
        if self.busy.get() {
            self.again.set(true);
            return;
        }
        self.busy.set(true);
        self.state.set(Saved::Saving);
        self.error.set(None);
        let me = self.clone();
        get_driver().spawn(async move {
            loop {
                let body = transaction(|c| me.eq.get(c));
                let result = me.ctx.client.put::<_, Equalizer>(PATH, &body).await;
                if me.again.replace(false) {
                    continue;
                }
                match result {
                    Ok(_) => me.state.set(Saved::Done),
                    Err(e) => {
                        me.state.set(Saved::Idle);
                        me.error.set(Some(UiError::Server(e.message)));
                    }
                }
                break;
            }
            me.busy.set(false);
        });
    }

    fn edit(&self, f: impl Fn(&Equalizer) -> Equalizer) {
        let now = transaction(|c| self.eq.get(c));
        self.change(f(&now));
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let stored = load(bind!(ctx, async move {
        ctx.client.get::<Equalizer>(PATH).await
    }));
    resource_view(
        &ctx.prefs,
        stored,
        bind!(ctx, |stored: Rc<Equalizer>| {
            let saver = Saver {
                ctx: ctx.clone(),
                eq: Value::new((*stored).clone()),
                state: Value::new(Saved::Idle),
                error: Value::new(None),
                busy: Rc::new(Cell::new(false)),
                again: Rc::new(Cell::new(false)),
            };
            section(&ctx, &saver)
        }),
    )
}

fn section(ctx: &Ctx, saver: &Saver) -> DomNode {
    let t = |m: Msg| ctx.prefs.text(m);
    let eq = saver.eq.to_computed();
    let off = eq.map(|e| !e.enabled);

    let toggle = bind!(saver, |_| saver.edit(|e| Equalizer {
        enabled: !e.enabled,
        ..e.clone()
    }));
    let enabled = eq.map(|e| e.enabled);
    let pressed = enabled.map(|on| on.to_string());

    let options: Vec<DomNode> = PRESETS
        .iter()
        .map(|(id, _)| *id)
        .chain([CUSTOM])
        .map(|id| {
            let selected = eq.map(move |e| e.preset == id);
            dom! { <option value={id} selected={flag(selected)} disabled={flag(Computed::from(move |_| id == CUSTOM))}>{ctx.prefs.text(preset_name(id))}</option> }
        })
        .collect();
    let pick = bind!(saver, |id: String| saver
        .edit(|e| equalizer::with_preset(e, &id)));

    let max = MAX_DB.to_string();
    let min = (-MAX_DB).to_string();
    let preamp_value = eq.map(|e| e.preamp.to_string());
    let preamp_text = eq.map(|e| equalizer::db(e.preamp));
    let preamp = bind!(saver, |v: String| {
        if let Some(db) = equalizer::parse_db(&v) {
            saver.edit(|e| Equalizer {
                preamp: db,
                ..e.clone()
            });
        }
    });

    let bands: Vec<DomNode> = aether_api_types::equalizer::FREQUENCIES
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let value = eq.map(move |e| e.bands.get(i).map_or(0.0, |b| b.gain).to_string());
            let text = eq.map(move |e| equalizer::db(e.bands.get(i).map_or(0.0, |b| b.gain)));
            let set = bind!(saver, |v: String| {
                if let Some(db) = equalizer::parse_db(&v) {
                    saver.edit(|e| equalizer::with_gain(e, i, db));
                }
            });
            let band = equalizer::label(f);
            let name = ctx.prefs.text(Msg::EqGain).map(move |g| format!("{g} {band}"));
            dom! {
                <label data-band={f.to_string()} class="flex flex-col items-center gap-1 text-xs">
                    <span class="t-meta tabular-nums whitespace-nowrap">{text}</span>
                    <input type="range" min={min.clone()} max={max.clone()} step="0.5" value={value} aria-label={name}
                        disabled={flag(off.clone())} on_input={set}
                        class="h-32 w-6 [writing-mode:vertical-lr] [direction:rtl] accent-[var(--color-brand)] disabled:opacity-40" />
                    <span class="text-[var(--text-secondary)] whitespace-nowrap">{equalizer::label(f)}</span>
                </label>
            }
        })
        .collect();

    let reset = bind!(saver, |_| saver.edit(equalizer::reset));
    let saved = saver.state.render_value(bind!(ctx, |s| match s {
        Saved::Done => dom! { <p role="status" data-testid="eq-saved" class="t-meta">{ctx.prefs.text(Msg::EqSaved)}</p> },
        _ => dom! { <span class="hidden" /> },
    }));
    let error = super::message_view(ctx, saver.error.clone());

    dom! {
        <section id="equalizer" data-settings="equalizer" class="space-y-3">
            <h2 class="text-lg font-bold">{t(Msg::EqTitle)}</h2>
            <p class="t-meta">{t(Msg::EqHint)}</p>
            <div class="flex flex-wrap items-center gap-3">
                <button type="button" name="eq-enabled" role="switch" aria-checked={pressed.clone()} aria-pressed={pressed} on_click={toggle} class={super::BUTTON}>
                    {t(Msg::EqEnable)}
                </button>
                <label class="flex items-center gap-2 text-sm">
                    {t(Msg::EqPreset)}
                    <select name="eq-preset" on_change={pick} disabled={flag(off.clone())}
                        class="min-h-9 px-3 py-1.5 bg-white/5 border border-white/10 rounded-lg text-white text-sm disabled:opacity-40 [&>option]:bg-(--bg-hover)">
                        {..options}
                    </select>
                </label>
                <button type="button" name="eq-reset" on_click={reset} disabled={flag(off.clone())} class={super::BUTTON}>{t(Msg::EqReset)}</button>
            </div>
            <div class="overflow-x-auto">
                <div data-testid="eq-bands" class="flex items-end gap-3 min-w-max py-2">
                    <label data-band="preamp" class="flex flex-col items-center gap-1 text-xs pr-3 border-r border-white/10">
                        <span class="t-meta tabular-nums whitespace-nowrap">{preamp_text}</span>
                        <input type="range" min={(-MAX_DB).to_string()} max={MAX_DB.to_string()} step="0.5" value={preamp_value} aria-label={t(Msg::EqPreamp)}
                            disabled={flag(off)} on_input={preamp}
                            class="h-32 w-6 [writing-mode:vertical-lr] [direction:rtl] accent-[var(--color-brand)] disabled:opacity-40" />
                        <span class="text-[var(--text-secondary)] whitespace-nowrap">{t(Msg::EqPreamp)}</span>
                    </label>
                    {..bands}
                </div>
            </div>
            <p class="t-meta">{t(Msg::EqIos)}</p>
            {saved}{error}
        </section>
    }
}
