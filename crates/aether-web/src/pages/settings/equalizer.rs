//! Settings → Playback: the profile's 10-band equalizer (D-418). Every change plays at once and is
//! saved for the profile; saves run one at a time, the newest state last.

use crate::api::client::load;
use crate::equalizer::{self, PATH};
use crate::i18n::{Msg, UiError};
use crate::icons::icon;
use crate::ui::{Ctx, flag, resource_view};
use aether_api_types::equalizer::{CUSTOM, Equalizer, MAX_DB, PRESETS};
use std::cell::Cell;
use std::rc::Rc;
use vertigo::{DomNode, Value, bind, dom, get_driver, transaction};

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

/// The equalizer's player button and popup (D-418): above the button in the desktop player bar,
/// or as a bottom sheet (`sheet`) in the full player on phones. It reads the stored equalizer on
/// every opening, so it matches what Settings saved.
pub fn button(ctx: &Ctx, sheet: bool) -> DomNode {
    let open = Value::new(false);
    let toggle = bind!(open, |_| {
        let now = transaction(|c| open.get(c));
        open.set(!now);
    });
    let expanded = open.to_computed().map(|o| o.to_string());
    let popup = open.render_value(bind!(ctx, open, |shown| {
        if !shown {
            return dom! { <span /> };
        }
        let close = bind!(open, |_| open.set(false));
        let class = if sheet {
            "animate-panel-up fixed inset-x-0 bottom-0 max-h-[85vh] overflow-y-auto p-4 bg-[var(--bg-hover)] border-t border-white/10 rounded-t-2xl z-(--z-dropdown)"
        } else {
            "animate-panel-up absolute bottom-full right-0 mb-3 w-[38rem] max-w-[92vw] p-4 bg-[var(--bg-hover)] border border-white/10 rounded-xl shadow-xl z-(--z-dropdown)"
        };
        let pad = if sheet { "padding-bottom: max(1rem, env(safe-area-inset-bottom));" } else { "" };
        dom! {
            <div>
                <div class="fixed inset-0 z-(--z-dropdown)" on_click={close.clone()}></div>
                <div role="dialog" data-testid="eq-popup" aria-label={ctx.prefs.text(Msg::EqTitle)} class={class} style={pad}>
                    <button type="button" data-testid="eq-popup-close" aria-label={ctx.prefs.text(Msg::Close)} on_click={close}
                        class="absolute top-3 right-3 w-9 h-9 flex items-center justify-center rounded-lg hover:bg-white/10">{icon("x", "w-5 h-5")}</button>
                    {panel(&ctx, true)}
                </div>
            </div>
        }
    }));
    dom! {
        <div class="relative">
            <button type="button" data-testid="eq-button" aria-haspopup="dialog" aria-expanded={expanded}
                aria-label={ctx.prefs.text(Msg::EqTitle)} title={ctx.prefs.text(Msg::EqTitle)} on_click={toggle}
                class="transition-all duration-200 hover:scale-110 text-[var(--text-secondary)] hover:text-white flex items-center justify-center">
                {icon("sliders-horizontal", if sheet { "w-6 h-6" } else { "w-4 h-4" })}
            </button>
            {popup}
        </div>
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    panel(ctx, false)
}

/// The equalizer controls; `compact` (the player popup) leaves out the Settings introduction.
fn panel(ctx: &Ctx, compact: bool) -> DomNode {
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
            section(&ctx, &saver, compact)
        }),
    )
}

fn section(ctx: &Ctx, saver: &Saver, compact: bool) -> DomNode {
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
            // Nothing to go back to until a slider was moved once.
            let unset = eq.map(move |e| id == CUSTOM && e.custom.is_none());
            dom! { <option value={id} selected={flag(selected)} disabled={flag(unset)}>{ctx.prefs.text(preset_name(id))}</option> }
        })
        .collect();
    let pick = bind!(saver, |id: String| saver
        .edit(|e| equalizer::with_preset(e, &id)));

    let max = MAX_DB.to_string();
    let min = (-MAX_DB).to_string();
    let preamp_value = eq.map(|e| e.preamp.to_string());
    let preamp_text = eq.map(|e| equalizer::db(e.preamp));
    let preamp_short = eq.map(|e| equalizer::db_short(e.preamp));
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
            let short = eq.map(move |e| equalizer::db_short(e.bands.get(i).map_or(0.0, |b| b.gain)));
            let set = bind!(saver, |v: String| {
                if let Some(db) = equalizer::parse_db(&v) {
                    saver.edit(|e| equalizer::with_gain(e, i, db));
                }
            });
            let band = equalizer::label(f);
            let name = ctx.prefs.text(Msg::EqGain).map(move |g| format!("{g} {band}"));
            dom! {
                <label data-band={f.to_string()} class="flex flex-col items-center gap-1 text-[10px] sm:text-xs">
                    <span class="t-meta tabular-nums whitespace-nowrap"><span class="sm:hidden">{short}</span><span class="hidden sm:inline">{text}</span></span>
                    <input type="range" min={min.clone()} max={max.clone()} step="0.5" value={value} aria-label={name}
                        disabled={flag(off.clone())} on_input={set}
                        class="h-32 w-6 [writing-mode:vertical-lr] [direction:rtl] accent-[var(--color-brand)] disabled:opacity-40" />
                    <span class="text-[var(--text-secondary)] whitespace-nowrap"><span class="sm:hidden">{equalizer::label_short(f)}</span><span class="hidden sm:inline">{equalizer::label(f)}</span></span>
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

    let intro = if compact {
        dom! { <span class="hidden" /> }
    } else {
        dom! { <p class="t-meta">{t(Msg::EqHint)}</p> }
    };
    let id = if compact {
        "equalizer-popup"
    } else {
        "equalizer"
    };
    dom! {
        <section id={id} data-settings="equalizer" class="space-y-3">
            <h2 class="text-lg font-bold">{t(Msg::EqTitle)}</h2>
            {intro}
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
                <div data-testid="eq-bands" class="flex items-end gap-1 sm:gap-3 min-w-max py-2">
                    <label data-band="preamp" class="flex flex-col items-center gap-1 text-[10px] sm:text-xs pr-1 sm:pr-3 border-r border-white/10">
                        <span class="t-meta tabular-nums whitespace-nowrap"><span class="sm:hidden">{preamp_short}</span><span class="hidden sm:inline">{preamp_text}</span></span>
                        <input type="range" min={(-MAX_DB).to_string()} max={MAX_DB.to_string()} step="0.5" value={preamp_value} aria-label={t(Msg::EqPreamp)}
                            disabled={flag(off)} on_input={preamp}
                            class="h-32 w-6 [writing-mode:vertical-lr] [direction:rtl] accent-[var(--color-brand)] disabled:opacity-40" />
                        <span class="text-[var(--text-secondary)] whitespace-nowrap"><span class="sm:hidden">{t(Msg::EqPreampShort)}</span><span class="hidden sm:inline">{t(Msg::EqPreamp)}</span></span>
                    </label>
                    {..bands}
                </div>
            </div>
            <p class="t-meta">{t(Msg::EqIos)}</p>
            {saved}{error}
        </section>
    }
}
