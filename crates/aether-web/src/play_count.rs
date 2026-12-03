//! Upstream `PlayCountLine` + `useTrackPlays`: a small note under the title in the players, "45th play", a link
//! to the stats page. The count (`/stats/track/{id}/plays`, completed listens before this one) is fetched when
//! the track changes and not refreshed while it plays, so the number stays true for the whole song; it is left
//! out on a first listen and for podcast episodes. Before it, a dot in the colour of the track's mood on the map
//! (`/vibe/mood/{id}`, M12), left out until the track has been analysed.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::stats::TrackPlays;
use aether_api_types::vibe::TrackMood;
use vertigo::{DomNode, Value, bind, dom, get_driver};

use crate::i18n;
use crate::player::episode_ids;
use crate::route::Route;
use crate::ui::Ctx;

/// What the line knows about the current track: the listens before this one and its mood on the map.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Count {
    id: String,
    before: i64,
    mood: Option<String>,
}

/// The mood worth a dot: one of the five, not "no single mood" or "not analysed yet".
pub fn dot_mood(mood: &str) -> Option<&str> {
    crate::pages::vibe::logic::is_mood(mood).then_some(mood)
}

/// What the line says, if anything: the play now heard is the next one after `before`.
pub fn shown(before: i64) -> Option<i64> {
    (before >= 1).then_some(before + 1)
}

pub fn play_count_line(ctx: &Ctx, testid: &'static str, class: &'static str) -> DomNode {
    let count: Value<Option<Count>> = Value::new(None);
    // One request per track change; an answer for a track no longer current is dropped.
    let asked = Rc::new(Cell::new(0_u64));
    let current = ctx.player.now_playing().map(|(id, _)| id);
    let follow = current.subscribe(bind!(ctx, count, asked, |id: Option<String>| {
        let ticket = asked.get() + 1;
        asked.set(ticket);
        let Some(id) = id.filter(|id| episode_ids(id).is_none()) else {
            get_driver().spawn(bind!(count, async move { count.set(None) }));
            return;
        };
        let (ctx, count, asked) = (ctx.clone(), count.clone(), asked.clone());
        get_driver().spawn(async move {
            count.set(None);
            let path = format!("/api/stats/track/{id}/plays");
            let before = ctx
                .client
                .get::<TrackPlays>(&path)
                .await
                .map_or(0, |r| r.plays);
            let mood = ctx
                .client
                .get::<TrackMood>(&format!("/api/vibe/mood/{id}"))
                .await
                .ok()
                .and_then(|m| dot_mood(&m.dominant_mood).map(str::to_owned));
            if asked.get() == ticket {
                count.set(Some(Count { id, before, mood }));
            }
        });
    }));
    let line = count.render_value(bind!(ctx, |count: Option<Count>| {
        let Some(count) = count else {
            return dom! { <span class="hidden" /> };
        };
        let nth = shown(count.before);
        if nth.is_none() && count.mood.is_none() {
            return dom! { <span class="hidden" /> };
        }
        let dot = crate::library_moods::dot(
            ctx.prefs.locale.to_computed(),
            vertigo::Value::new(count.mood.clone()).to_computed(),
        );
        let link = match nth {
            Some(nth) => dom! {
                <a href={Route::Stats.to_string()} data-testid={testid} title={ctx.prefs.text(i18n::Msg::StatsOpen)}
                    class="truncate hover:text-[var(--text-secondary)] hover:underline">
                    {ctx.prefs.format(move |l| i18n::stats_nth_play(l, nth))}
                </a>
            },
            None => dom! { <span class="hidden" /> },
        };
        dom! {
            <span class={format!("flex max-w-full min-w-0 items-center gap-1.5 text-micro leading-tight text-[var(--text-muted)] {class}")}>
                {dot}
                {link}
            </span>
        }
    }));
    let root = vertigo::DomElement::new("div").attr_static("class", "min-w-0");
    root.append_drop_resource(follow);
    root.child(line).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_five_moods_get_a_dot() {
        assert_eq!(dot_mood("moodSad"), Some("moodSad"));
        assert_eq!(dot_mood("neutral"), None);
        assert_eq!(dot_mood("unanalyzed"), None);
    }

    #[test]
    fn a_first_listen_says_nothing_and_later_ones_count_this_play() {
        assert_eq!(shown(0), None);
        assert_eq!(shown(1), Some(2));
        assert_eq!(shown(44), Some(45));
    }
}
