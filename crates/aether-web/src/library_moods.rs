//! The library's mood picture (M12; upstream `useLibraryVibe` and `CollectionMasthead`'s band): each mood's share
//! of the analysed tracks as a thin band under the collection title, and the mood each album and artist shares with
//! its tracks as a dot on its card. One `GET /vibe/mood-summary` feeds both; while the map is still being laid out
//! (202) the band is a quiet track and no card is marked, and the page asks again every few seconds.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::vibe::{Computing, MoodSummary};
use serde::Deserialize;
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::i18n::{Locale, Msg};
use crate::pages::vibe::logic::{MOOD_KEYS, is_mood, mood_label, mood_rgb};
use crate::ui::{Ctx, flag};

/// How often a summary still being computed is asked for again, and how many times.
const POLL_MS: u32 = 4000;
const POLLS: u32 = 45;

/// What the collection pages share: the last summary, kept across visits.
#[derive(Clone)]
pub struct Shared {
    summary: Value<Option<Rc<MoodSummary>>>,
    fetching: Rc<Cell<bool>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            summary: Value::new(None),
            fetching: Rc::new(Cell::new(false)),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Answer {
    Ready(MoodSummary),
    Computing(#[allow(dead_code)] Computing),
}

/// Asks for the summary (again) unless a request is already out; the last one stays on screen meanwhile.
fn refresh(ctx: &Ctx) {
    let shared = ctx.moods.clone();
    if shared.fetching.replace(true) {
        return;
    }
    let client = ctx.client.clone();
    get_driver().spawn(async move {
        for _ in 0..POLLS {
            match client.get::<Answer>("/api/vibe/mood-summary").await {
                Ok(Answer::Ready(summary)) => {
                    shared.summary.set(Some(Rc::new(summary)));
                    break;
                }
                Ok(Answer::Computing(_)) => get_driver().sleep(POLL_MS).await,
                Err(_) => break,
            }
        }
        shared.fetching.set(false);
    });
}

/// Which card a mood dot is for.
#[derive(Clone, Copy)]
pub enum Owner {
    Album,
    Artist,
}

/// The mood `id` shares with its tracks, once the summary is in (`None` for no single mood).
pub fn mood_of(ctx: &Ctx, owner: Owner, id: String) -> Computed<Option<String>> {
    ctx.moods.summary.to_computed().map(move |s| {
        let s = s?;
        let map = match owner {
            Owner::Album => &s.albums,
            Owner::Artist => &s.artists,
        };
        map.get(&id).filter(|k| is_mood(k)).cloned()
    })
}

fn rgb(key: &str) -> String {
    let (r, g, b) = mood_rgb(key);
    format!("rgb({r} {g} {b})")
}

/// Songs that stand out on no single mood still have all five scores: a blend of the five colours.
fn blend() -> String {
    let stops: Vec<String> = MOOD_KEYS.iter().map(|k| rgb(k)).collect();
    format!("linear-gradient(90deg, {})", stops.join(", "))
}

fn share_name(locale: Locale, key: &str) -> String {
    if key == "neutral" {
        Msg::MoodBlend.text(locale).to_owned()
    } else {
        mood_label(key).text(locale).to_owned()
    }
}

/// The band's spoken label: every share with its percentage.
pub fn band_label(locale: Locale, summary: &MoodSummary) -> String {
    let parts: Vec<String> = summary
        .shares
        .iter()
        .map(|s| {
            format!(
                "{} {}%",
                share_name(locale, &s.key),
                (s.fraction * 100.0).round()
            )
        })
        .collect();
    format!("{}: {}", Msg::MoodBandLabel.text(locale), parts.join(", "))
}

const TRACK: &str = "h-1 w-full overflow-hidden rounded-full";
const TRACK_STYLE: &str = "background: rgba(255, 240, 214, 0.06);";

/// The masthead band. A tap or click spells out what makes a song a mood under it, for touch screens, where the hover
/// tooltip never shows.
pub fn band(ctx: &Ctx) -> DomNode {
    refresh(ctx);
    let explained = Value::new(false);
    ctx.moods.summary.render_value(bind!(ctx, explained, |summary: Option<Rc<MoodSummary>>| {
        let Some(summary) = summary.filter(|s| !s.shares.is_empty()) else {
            return dom! { <div class="mt-3" data-mood-band="empty"><div class={TRACK} style={TRACK_STYLE}></div></div> };
        };
        let segments: Vec<DomNode> = summary
            .shares
            .iter()
            .map(|s| {
                let background = if s.key == "neutral" { blend() } else { rgb(&s.key) };
                let style = format!("width: {:.3}%; background: {background};", s.fraction * 100.0);
                let key = s.key.clone();
                dom! { <div class="h-full transition-[width] duration-500" data-mood={key} style={style}></div> }
            })
            .collect();
        let label = ctx.prefs.format(bind!(summary, |l| band_label(l, &summary)));
        let hint = ctx.prefs.text(Msg::MoodBandHint);
        let toggle = bind!(explained, |_| explained.change(|open| *open = !*open));
        let expanded = explained.to_computed().map(|open| open.to_string());
        let hidden = flag(explained.to_computed().map(|open| !open));
        dom! {
            <div data-mood-band="ready">
                <button type="button" title={hint.clone()} aria-label={label} aria-expanded={expanded} on_click={toggle}
                    class="group -mb-5 -mt-2 block w-full py-5 focus-visible:outline-none">
                    <div class="h-1 w-full overflow-hidden rounded-full group-focus-visible:outline-2 group-focus-visible:outline-offset-4 group-focus-visible:outline-brand" style={TRACK_STYLE}>
                        <div class="flex h-full w-full">{..segments}</div>
                    </div>
                </button>
                <p class="mt-2 max-w-prose text-xs text-[var(--text-muted)]" hidden={hidden} data-mood-band-hint="true">{hint}</p>
            </div>
        }
    }))
}

/// A card's mood dot before its subtitle, or nothing.
pub fn dot(locale: Computed<Locale>, mood: Computed<Option<String>>) -> DomNode {
    mood.render_value(move |m| match m {
        Some(key) => {
            let style = format!("background: {};", rgb(&key));
            let k = key.clone();
            let label = locale.map(move |l| mood_label(&k).text(l).to_owned());
            dom! { <span role="img" aria-label={label.clone()} title={label} data-mood-dot={key} class="size-1.5 shrink-0 rounded-full" style={style}></span> }
        }
        None => dom! { <span class="hidden" /> },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vertigo::transaction;

    fn summary() -> MoodSummary {
        MoodSummary {
            shares: vec![
                aether_api_types::vibe::MoodShare {
                    key: "neutral".into(),
                    fraction: 0.546,
                },
                aether_api_types::vibe::MoodShare {
                    key: "moodRelaxed".into(),
                    fraction: 0.1225,
                },
            ],
            albums: Default::default(),
            artists: Default::default(),
        }
    }

    #[test]
    fn the_band_label_names_every_share() {
        assert_eq!(
            band_label(Locale::En, &summary()),
            "Moods: A mix of moods 55%, Calm 12%"
        );
        assert_eq!(
            band_label(Locale::Pl, &summary()),
            "Nastroje: Mieszanka nastrojów 55%, Spokojny 12%"
        );
    }

    #[test]
    fn a_computing_answer_is_told_apart() {
        assert!(matches!(
            serde_json::from_str::<Answer>(r#"{"computing":true}"#),
            Ok(Answer::Computing(_))
        ));
        assert!(matches!(
            serde_json::from_str::<Answer>(r#"{"shares":[],"albums":{},"artists":{}}"#),
            Ok(Answer::Ready(_))
        ));
    }

    #[test]
    fn the_blend_uses_the_five_colours() {
        assert_eq!(blend().matches("rgb(").count(), 5);
    }

    #[test]
    fn the_mood_of_a_card_comes_from_its_map() {
        let shared = Shared::default();
        let mut s = summary();
        s.albums.insert("a1".into(), "moodSad".into());
        s.albums.insert("a2".into(), "neutral".into());
        shared.summary.set(Some(Rc::new(s)));
        let get = |id: &str| {
            let id = id.to_owned();
            transaction(|c| {
                shared
                    .summary
                    .get(c)
                    .and_then(|s| s.albums.get(&id).filter(|k| is_mood(k)).cloned())
            })
        };
        assert_eq!(get("a1").as_deref(), Some("moodSad"));
        assert_eq!(get("a2"), None);
        assert_eq!(get("a3"), None);
    }
}
