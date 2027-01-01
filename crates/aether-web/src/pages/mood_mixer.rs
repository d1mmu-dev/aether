//! Home's Mood Mixer (upstream `components/MoodMixer.tsx`): five moods, each a fresh mix of the library's songs
//! that sound that way. Picking one plays it at once and keeps it as a Home mix; the dialog then closes and the
//! "Made For You" row is asked again so the new mix shows.
//!
//! The presets endpoint gives each mood's song count (fewer than eight: the mood is disabled) and how many songs
//! still await mood analysis.

use std::future::Future;
use std::rc::Rc;

use aether_api_types::playback_state::QueueItem;
use vertigo::{DomNode, Value, bind, dom, get_driver};

use crate::api::client::ApiError;
use crate::api::mixes::{self, MoodBucketMix, MoodPreset, mix_item};
use crate::i18n::{self, Locale, Msg};
use crate::icons::icon;
use crate::pages::identification::present::Fence;
use crate::ui::{Ctx, flag};

/// Upstream: a mood needs at least eight songs.
pub const MIN_TRACKS: i64 = 8;

/// One mood as the mixer draws it (upstream `MOOD_CONFIG`); `id` is the server's mood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mood {
    pub id: &'static str,
    pub icon: &'static str,
    pub gradient: &'static str,
    pub label: Msg,
    pub hint: Msg,
}

/// Upstream `MOOD_ORDER`.
pub const MOODS: [Mood; 5] = [
    Mood {
        id: "happy",
        icon: "smile",
        gradient: "from-yellow-500 to-orange-500",
        label: Msg::MoodUpbeat,
        hint: Msg::MoodUpbeatHint,
    },
    Mood {
        id: "party",
        icon: "party-popper",
        gradient: "from-pink-500 to-rose-600",
        label: Msg::MoodEnergetic,
        hint: Msg::MoodEnergeticHint,
    },
    Mood {
        id: "chill",
        icon: "coffee",
        gradient: "from-teal-500 to-cyan-600",
        label: Msg::MoodCalm,
        hint: Msg::MoodCalmHint,
    },
    Mood {
        id: "sad",
        icon: "frown",
        gradient: "from-blue-600 to-indigo-700",
        label: Msg::MoodMelancholic,
        hint: Msg::MoodMelancholicHint,
    },
    Mood {
        id: "aggressive",
        icon: "flame",
        gradient: "from-red-600 to-rose-700",
        label: Msg::MoodIntense,
        hint: Msg::MoodIntenseHint,
    },
];

/// A mood's song count (upstream `getTrackCount`: 0 when the presets have no entry for it).
pub fn mood_count(presets: &[MoodPreset], id: &str) -> i64 {
    presets
        .iter()
        .find(|p| p.id == id)
        .map_or(0, |p| p.track_count)
}

/// Songs still waiting for analysis (upstream reads the first preset's `pendingTracks`).
pub fn pending(presets: &[MoodPreset]) -> i64 {
    presets.first().map_or(0, |p| p.pending_tracks)
}

/// What a mood tile's tooltip says.
pub fn tooltip(locale: Locale, mood: &Mood, count: i64, pending: i64) -> String {
    if count >= MIN_TRACKS {
        mood.hint.text(locale).to_owned()
    } else if pending > 0 {
        i18n::mood_not_analysed(locale, pending)
    } else {
        i18n::mood_need_more(locale, count)
    }
}

/// How picking a mood ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Played and kept: close and ask the row again.
    Saved,
    /// The mood answered without songs.
    NotEnough,
    /// The mix did not come: the server's message.
    Failed(String),
    /// It plays, but keeping it failed: the server's message (may be empty).
    NotSaved(String),
}

/// Upstream `generateMix`: fetch the mood's mix, play it, then save exactly the songs played. Nothing plays or is
/// saved without songs.
pub async fn generate<F, P, S, SF>(fetch: F, play: P, save: S) -> Outcome
where
    F: Future<Output = Result<MoodBucketMix, ApiError>>,
    P: FnOnce(Vec<QueueItem>),
    S: FnOnce(Vec<String>) -> SF,
    SF: Future<Output = Result<serde_json::Value, ApiError>>,
{
    let mix = match fetch.await {
        Ok(mix) => mix,
        Err(err) => return Outcome::Failed(err.message),
    };
    if mix.tracks.is_empty() {
        return Outcome::NotEnough;
    }
    let ids = mix.tracks.iter().map(|t| t.id.clone()).collect();
    play(mix.tracks.iter().map(mix_item).collect());
    match save(ids).await {
        Ok(_) => Outcome::Saved,
        Err(err) => Outcome::NotSaved(err.message),
    }
}

/// The toast for an outcome (title and message in one line, D-282), or none.
pub fn outcome_toast(locale: Locale, outcome: &Outcome) -> Option<String> {
    let line = |title: Msg, message: &str| format!("{}: {message}", title.text(locale));
    match outcome {
        Outcome::Saved => None,
        Outcome::NotEnough => Some(Msg::MoodNotEnough.text(locale).to_owned()),
        Outcome::Failed(message) if message.is_empty() => {
            Some(Msg::MoodMixFailed.text(locale).to_owned())
        }
        Outcome::Failed(message) => Some(line(Msg::MoodMixFailed, message)),
        Outcome::NotSaved(message) if message.is_empty() => Some(line(
            Msg::MoodMixNotSaved,
            Msg::MoodMixNoPlayable.text(locale),
        )),
        Outcome::NotSaved(message) => Some(line(Msg::MoodMixNotSaved, message)),
    }
}

/// The presets while the dialog is open: `None` until they answer.
type Presets = Option<Rc<Vec<MoodPreset>>>;

/// The header button that opens the mixer (upstream `Button variant="primary" size="sm"`).
pub fn button(ctx: &Ctx, open: &Value<bool>) -> DomNode {
    let show = bind!(open, |_| open.set(true));
    dom! {
        <button type="button" data-testid="home-mood-mixer-open" on_click={show}
            class="inline-flex items-center justify-center gap-2 min-h-[36px] rounded-lg font-semibold transition-colors duration-200 bg-brand hover:bg-brand-hover text-[var(--color-on-brand)] px-3 text-xs">
            {icon("audio-waveform", "w-3.5 h-3.5")}
            <span class="hidden sm:inline">{ctx.prefs.text(Msg::MoodMixer)}</span>
        </button>
    }
}

/// The dialog, shown while `open`; `on_saved` runs after a mix was kept.
pub fn dialog(ctx: &Ctx, open: &Value<bool>, fence: &Fence, on_saved: Rc<dyn Fn()>) -> DomNode {
    let (ctx, open, fence) = (ctx.clone(), open.clone(), fence.clone());
    open.render_value(bind!(ctx, open, fence, on_saved, |shown: bool| {
        if !shown {
            return dom! { <span class="hidden" /> };
        }
        let presets: Value<Presets> = Value::new(None);
        let generating: Value<Option<&'static str>> = Value::new(None);
        load_presets(&ctx, &fence, &presets);
        panel(&ctx, &open, &fence, &presets, &generating, &on_saved)
    }))
}

fn load_presets(ctx: &Ctx, fence: &Fence, presets: &Value<Presets>) {
    if !get_driver().is_browser() {
        return;
    }
    let ticket = fence.begin();
    let (ctx, fence, presets) = (ctx.clone(), fence.clone(), presets.clone());
    get_driver().spawn(async move {
        let answer = mixes::presets(&ctx.client).await;
        if !fence.current(ticket) {
            return;
        }
        let list = answer.unwrap_or_else(|_| {
            // Upstream: the toast, then the moods without counts (all disabled).
            ctx.notify(ctx.prefs.now(Msg::MoodPresetsFailed));
            Vec::new()
        });
        presets.set(Some(Rc::new(list)));
    });
}

fn pick(
    ctx: &Ctx,
    open: &Value<bool>,
    generating: &Value<Option<&'static str>>,
    on_saved: &Rc<dyn Fn()>,
    mood: &'static str,
) {
    if vertigo::transaction(|c| generating.get(c)).is_some() || !get_driver().is_browser() {
        return;
    }
    generating.set(Some(mood));
    let (ctx, open, generating, on_saved) = (
        ctx.clone(),
        open.clone(),
        generating.clone(),
        on_saved.clone(),
    );
    get_driver().spawn(async move {
        let client = ctx.client.clone();
        let player = ctx.player.clone();
        let outcome = generate(
            mixes::bucket(&ctx.client, mood),
            move |queue| player.play_queue(queue, 0),
            move |ids| async move { mixes::save_bucket(&client, mood, &ids).await },
        )
        .await;
        if let Some(message) = outcome_toast(ctx.prefs.current(), &outcome) {
            ctx.notify(message);
        }
        generating.set(None);
        if outcome == Outcome::Saved {
            on_saved();
            open.set(false);
        }
    });
}

fn panel(
    ctx: &Ctx,
    open: &Value<bool>,
    fence: &Fence,
    presets: &Value<Presets>,
    generating: &Value<Option<&'static str>>,
    on_saved: &Rc<dyn Fn()>,
) -> DomNode {
    let close = bind!(open, fence, |_| {
        // A late presets answer for this opening is dropped.
        fence.begin();
        open.set(false);
    });
    let body = presets.render_value(bind!(ctx, open, generating, on_saved, |p: Presets| {
        let Some(list) = p else {
            return dom! {
                <div class="flex items-center justify-center py-12" data-testid="mood-mixer-loading">
                    {icon("loader-circle", "w-8 h-8 animate-spin text-brand")}
                </div>
            };
        };
        let waiting = pending(&list);
        let tiles: Vec<DomNode> = MOODS
            .iter()
            .enumerate()
            .map(|(i, mood)| mood_tile(&ctx, &open, &generating, &on_saved, mood, mood_count(&list, mood.id), waiting, i))
            .collect();
        let note = if waiting > 0 {
            ctx.prefs.format(move |l| i18n::mood_pending_note(l, waiting))
        } else {
            ctx.prefs.text(Msg::MoodsFromAnalysis)
        };
        dom! {
            <div>
                <div class="grid grid-cols-3 gap-3">{..tiles}</div>
                <p class="text-center text-xs text-[var(--text-muted)] mt-4">{note}</p>
            </div>
        }
    }));
    let close_backdrop = close.clone();
    let escape = bind!(open, fence, |e: vertigo::KeyDownEvent| {
        let closes = e.key == "Escape";
        if closes {
            fence.begin();
            open.set(false);
        }
        closes
    });
    dom! {
        <div class="fixed inset-0 z-(--z-modal) flex items-center justify-center p-4" data-testid="home-mood-mixer"
            role="dialog" aria-modal="true" aria-label={ctx.prefs.text(Msg::MoodMixer)} on_key_down={escape}>
            <div class="absolute inset-0 bg-black/80" on_click={close_backdrop}></div>
            <div class="relative bg-gradient-to-b from-[var(--bg-secondary)] to-[var(--bg-primary)] rounded-2xl max-w-lg w-full max-h-[85vh] overflow-hidden border border-white/10 animate-pop">
                <div class="p-6 border-b border-white/10 flex items-center justify-between">
                    <div class="flex items-center gap-3">
                        <div class="w-10 h-10 rounded-full bg-gradient-to-br from-brand to-amber-600 flex items-center justify-center">
                            {icon("audio-waveform", "w-5 h-5 text-black")}
                        </div>
                        <div>
                            <h2 class="text-xl font-bold text-white">{ctx.prefs.text(Msg::MoodMixer)}</h2>
                            <p class="text-sm text-[var(--text-secondary)]">{ctx.prefs.text(Msg::PickYourVibe)}</p>
                        </div>
                    </div>
                    <button type="button" class="p-2 rounded-full hover:bg-white/10 transition-colors" aria-label={ctx.prefs.text(Msg::Close)}
                        on_click={close}>
                        {icon("x", "w-5 h-5 text-[var(--text-secondary)]")}
                    </button>
                </div>
                <div class="p-6 overflow-y-auto max-h-[calc(85vh-100px)]">{body}</div>
            </div>
        </div>
    }
}

#[allow(clippy::too_many_arguments)]
fn mood_tile(
    ctx: &Ctx,
    open: &Value<bool>,
    generating: &Value<Option<&'static str>>,
    on_saved: &Rc<dyn Fn()>,
    mood: &Mood,
    count: i64,
    waiting: i64,
    index: usize,
) -> DomNode {
    let class = format!(
        "relative group aspect-square rounded-xl overflow-hidden bg-gradient-to-br {} border border-white/10 hover:border-white/30 transition-all duration-200 hover:scale-[1.03] active:scale-[0.97] disabled:opacity-40 disabled:cursor-not-allowed disabled:hover:scale-100 flex flex-col items-center justify-center gap-2 p-3 animate-rise [animation-delay:calc(var(--i)*45ms)]",
        mood.gradient
    );
    let style = format!("--i: {index};");
    let too_few = count < MIN_TRACKS;
    let disabled = flag(generating.map(move |g| g.is_some() || too_few));
    let id = mood.id;
    let busy = generating.map(move |g| g == Some(id));
    let glyph = mood.icon;
    let symbol = busy.render_value(move |busy| {
        if busy {
            icon("loader-circle", "w-8 h-8 text-white animate-spin")
        } else {
            icon(glyph, "w-8 h-8 text-white")
        }
    });
    let play_hint = busy.render_value(move |busy| {
        if busy || too_few {
            dom! { <span class="hidden" /> }
        } else {
            dom! {
                <div class="w-12 h-12 rounded-full bg-white/20 backdrop-blur-sm flex items-center justify-center">
                    {icon("play", "w-6 h-6 text-white ml-0.5 fill-current")}
                </div>
            }
        }
    });
    let mood_copy = *mood;
    let title = ctx
        .prefs
        .format(move |l| tooltip(l, &mood_copy, count, waiting));
    let shown = count.to_string();
    let start = bind!(ctx, open, generating, on_saved, |_| pick(
        &ctx,
        &open,
        &generating,
        &on_saved,
        id
    ));
    dom! {
        <button type="button" class={class} style={style} title={title} disabled={disabled} on_click={start} data-mood={id}>
            <div class="relative z-(--z-raised)">{symbol}</div>
            <span class="relative z-(--z-raised) text-sm font-semibold text-white">{ctx.prefs.text(mood.label)}</span>
            <span class="absolute top-2 right-2 text-micro font-medium text-[var(--text-secondary)] bg-black/30 px-1.5 py-0.5 rounded-full">{shown}</span>
            <div class="absolute inset-0 bg-black/40 opacity-0 group-hover:opacity-100 transition-opacity flex items-center justify-center">
                {play_hint}
            </div>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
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

    fn presets() -> Vec<MoodPreset> {
        serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/m5b_heads_presets_response.json"
        ))
        .unwrap()
    }

    fn bucket() -> MoodBucketMix {
        serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/m5b_heads_bucket_response.json"
        ))
        .unwrap()
    }

    fn preset(id: &str, count: i64, pending: i64) -> MoodPreset {
        serde_json::from_value(json!({"id": id, "trackCount": count, "pendingTracks": pending}))
            .unwrap()
    }

    #[test]
    fn moods_keep_upstreams_order_and_server_ids() {
        let ids: Vec<_> = MOODS.iter().map(|m| m.id).collect();
        assert_eq!(ids, ["happy", "party", "chill", "sad", "aggressive"]);
        let list = presets();
        for mood in &MOODS {
            assert!(list.iter().any(|p| p.id == mood.id), "{}", mood.id);
        }
        assert_eq!(mood_count(&list, "party"), 14);
        assert_eq!(mood_count(&list, "nope"), 0);
        assert_eq!(pending(&[]), 0);
    }

    #[test]
    fn a_mood_needs_eight_songs_and_says_why_it_is_disabled() {
        let happy = &MOODS[0];
        assert_eq!(tooltip(Locale::En, happy, 8, 0), "Bright & uplifting");
        assert_eq!(
            tooltip(Locale::En, happy, 7, 0),
            "Need at least 8 tracks (have 7)"
        );
        assert_eq!(
            tooltip(Locale::En, happy, 7, 1234),
            "Not analysed yet — 1,234 tracks still being analysed"
        );
        assert_eq!(pending(&[preset("happy", 3, 12), preset("sad", 3, 99)]), 12);
    }

    #[test]
    fn picking_a_mood_plays_then_saves_exactly_the_songs_played() {
        let mix = bucket();
        let played: RefCell<Vec<String>> = RefCell::default();
        let saved: RefCell<Vec<String>> = RefCell::default();
        let outcome = run(generate(
            std::future::ready(Ok(mix.clone())),
            |queue| *played.borrow_mut() = queue.into_iter().map(|q| q.id).collect(),
            |ids| {
                *saved.borrow_mut() = ids;
                std::future::ready(Ok(json!({"success": true})))
            },
        ));
        assert_eq!(outcome, Outcome::Saved);
        let ids: Vec<String> = mix.tracks.iter().map(|t| t.id.clone()).collect();
        assert_eq!(*played.borrow(), ids);
        assert_eq!(*saved.borrow(), ids);
        assert_eq!(outcome_toast(Locale::En, &outcome), None);
    }

    #[test]
    fn nothing_plays_or_saves_without_songs_and_a_failed_save_still_plays() {
        let touched = Cell::new(false);
        let empty = run(generate(
            std::future::ready(Ok(MoodBucketMix { tracks: vec![] })),
            |_| touched.set(true),
            |_| {
                touched.set(true);
                std::future::ready(Ok(json!({})))
            },
        ));
        assert_eq!(empty, Outcome::NotEnough);
        assert!(!touched.get());

        let failed = run(generate(
            std::future::ready(Err(ApiError {
                status: Some(400),
                message: "Not enough tracks for mood: chill".into(),
            })),
            |_| touched.set(true),
            |_| std::future::ready(Ok(json!({}))),
        ));
        assert_eq!(
            failed,
            Outcome::Failed("Not enough tracks for mood: chill".into())
        );
        assert!(!touched.get());
        assert_eq!(
            outcome_toast(Locale::En, &failed).as_deref(),
            Some("Failed to generate mix: Not enough tracks for mood: chill")
        );

        let played = Cell::new(false);
        let unsaved = run(generate(
            std::future::ready(Ok(bucket())),
            |_| played.set(true),
            |_| {
                std::future::ready(Err(ApiError {
                    status: Some(400),
                    message: String::new(),
                }))
            },
        ));
        assert!(played.get());
        assert_eq!(unsaved, Outcome::NotSaved(String::new()));
        assert_eq!(
            outcome_toast(Locale::En, &unsaved).as_deref(),
            Some("This mix could not be saved: None of its songs can be played.")
        );
    }
}
