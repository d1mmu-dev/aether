//! Upstream `PlayCountLine` + `useTrackPlays`: a small note under the title in the players, "45th play", a link
//! to the stats page. The count (`/stats/track/{id}/plays`, completed listens before this one) is fetched when
//! the track changes and not refreshed while it plays, so the number stays true for the whole song; it is left
//! out on a first listen and for podcast episodes. The mood dot before it waits for the mood models (M12).

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::stats::TrackPlays;
use vertigo::{DomNode, Value, bind, dom, get_driver};

use crate::i18n;
use crate::player::episode_ids;
use crate::route::Route;
use crate::ui::Ctx;

/// The listens before the current one for `id`, or nothing to show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Count {
    id: String,
    before: i64,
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
            if let Ok(reply) = ctx.client.get::<TrackPlays>(&path).await
                && asked.get() == ticket
            {
                count.set(Some(Count {
                    id,
                    before: reply.plays,
                }));
            }
        });
    }));
    let line = count.render_value(bind!(ctx, |count: Option<Count>| {
        match count.and_then(|c| shown(c.before)) {
            Some(nth) => dom! {
                <a href={Route::Stats.to_string()} data-testid={testid} title={ctx.prefs.text(i18n::Msg::StatsOpen)}
                    class={format!("block truncate text-micro leading-tight text-[var(--text-muted)] hover:text-[var(--text-secondary)] hover:underline {class}")}>
                    {ctx.prefs.format(move |l| i18n::stats_nth_play(l, nth))}
                </a>
            },
            None => dom! { <span class="hidden" /> },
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
    fn a_first_listen_says_nothing_and_later_ones_count_this_play() {
        assert_eq!(shown(0), None);
        assert_eq!(shown(1), Some(2));
        assert_eq!(shown(44), Some(45));
    }
}
