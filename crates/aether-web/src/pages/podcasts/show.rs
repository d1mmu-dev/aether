//! `/podcasts/show?id=<uuid>`: a show stored on this server, with follow/unfollow and its
//! episodes a page at a time, newest or oldest first (upstream `app/podcasts/[id]/page.tsx`,
//! `PodcastHero`, `PodcastActionBar`, `EpisodeList`).
//! `/podcasts/show?itunesId=<n>`: an Apple show before it is followed, with its newest episodes
//! and a follow button (upstream `PreviewEpisodes`); a show already followed opens its page.

use std::rc::Rc;

use aether_api_types::podcasts::{
    AiLabel, AiLabelSource, DiscoveryItem, EpisodePage, EpisodeRow, Preview, ShowDetail,
};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use super::ai::{
    ShowAi, admin_buttons, badge, hidden_note, pill, row_visible, show_ai_state, visible,
    when_known,
};
use super::{ShowInfo, discovery_card, episode_item, image_url, resume_point};
use crate::api::client::load;
use crate::api::podcasts::{self as api, Order};
use crate::components::{Kind, media_grid, section_header};
use crate::i18n::{self, Locale, Msg};
use crate::icons::icon;
use crate::prefs::Prefs;
use crate::route::Route;
use crate::ui::{Ctx, flag, flag_now, format_time, resource_view};

pub const PAGE: u32 = 20;

const ACTION: &str = "inline-flex items-center gap-2 px-4 py-2 rounded-lg text-xs font-semibold transition-all disabled:opacity-50";
const PRIMARY: &str = "bg-brand text-black hover:bg-brand-hover";
const SECONDARY: &str = "bg-white/5 border border-white/10 text-white hover:bg-white/10";

/// The meta line under an episode title: date, length and how far the listener got.
pub fn episode_meta(locale: Locale, e: &EpisodeRow) -> String {
    let mut parts = vec![e.published_at.get(..10).unwrap_or_default().to_owned()];
    if e.duration > 0 {
        parts.push(format_time(e.duration as f64));
    }
    match &e.progress {
        Some(p) if p.is_finished => parts.push(Msg::EpisodePlayed.text(locale).to_owned()),
        Some(p) if p.progress > 0.0 => {
            parts.push(i18n::percent_played(locale, p.progress.round() as i64))
        }
        _ => {}
    }
    parts.join(" · ")
}

type Label = (AiLabel, Option<AiLabelSource>);

/// The toast after checking one show: the typed `newEpisodesCount` when the answer has one, else
/// the server's message as received.
pub fn refresh_text(locale: Locale, done: &serde_json::Value) -> String {
    match done["newEpisodesCount"].as_i64() {
        Some(n) => i18n::found_new_episodes(locale, n),
        None => done["message"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| Msg::CheckedForNewEpisodes.text(locale).to_owned()),
    }
}

/// A label badge that follows `label` (an admin's change shows at once).
fn live_badge(prefs: &Prefs, label: &Value<Label>) -> DomNode {
    label.render_value(bind!(prefs, |(l, s)| badge(&prefs, l, s)))
}

fn hero(
    prefs: &Prefs,
    cover: Option<String>,
    title: String,
    author: String,
    genres: String,
    label: DomNode,
    actions: DomNode,
) -> DomNode {
    let art = match cover {
        Some(src) => dom! { <img alt="" class="w-full h-full object-cover" src={src} /> },
        None => icon("mic-vocal", "w-16 h-16 text-[var(--text-muted)]"),
    };
    dom! {
        <div class="page-shell pt-8 pb-6 flex flex-col sm:flex-row gap-6">
            <div class="w-48 h-48 md:w-[192px] md:h-[192px] shrink-0 rounded-lg overflow-hidden bg-(--bg-tertiary) ring-1 ring-white/10 flex items-center justify-center">
                {art}
            </div>
            <div class="flex flex-col justify-end min-w-0">
                <div class="flex items-center gap-2 mb-2">
                    <p class="t-eyebrow">{prefs.text(Msg::PodcastEyebrow)}</p>
                    {label}
                </div>
                <h1 class="text-3xl md:text-5xl font-bold tracking-tight text-white">{title}</h1>
                <p class="t-body mt-2">{author}</p>
                <p class="t-meta mt-1">{genres}</p>
                <div class="flex flex-wrap gap-2 mt-4">{actions}</div>
            </div>
        </div>
    }
}

fn description(text: Option<String>) -> DomNode {
    match text
        .map(|t| super::plain_text(&t))
        .filter(|t| !t.is_empty())
    {
        Some(text) => {
            dom! { <div class="page-shell"><p class="t-body max-w-3xl mb-8 line-clamp-2">{text}</p></div> }
        }
        None => dom! { <span class="hidden" /> },
    }
}

fn episode_rows(
    ctx: &Ctx,
    show: &Rc<ShowInfo>,
    rows: &[EpisodeRow],
    admin: &Computed<bool>,
    show_ai: &ShowAi,
    reload: &Value<u32>,
) -> DomNode {
    let rows: Vec<DomNode> = rows
        .iter()
        .map(|e| {
            let label = Value::new((e.ai_label, e.ai_label_source));
            let label_badge = live_badge(&ctx.prefs, &label);
            // An admin's change shows at once; marked AI while hiding, the row leaves the page.
            let wrap = Computed::from(bind!(label, show_ai, |c| {
                if row_visible(show_ai.get(c), label.get(c).0) {
                    String::new()
                } else {
                    "hidden".to_owned()
                }
            }));
            let (show_id, episode_id) = (show.id.clone(), e.id.to_string());
            let controls = admin.render_value(bind!(ctx, show_id, episode_id, label, reload, |on| {
                if on {
                    admin_buttons(
                        &ctx,
                        show_id.clone(),
                        Some(episode_id.clone()),
                        label.clone(),
                        reload.clone(),
                    )
                } else {
                    dom! { <span class="hidden" /> }
                }
            }));
            let row = e.clone();
            let (title, meta) = (
                e.title.clone(),
                ctx.prefs.format(move |l| episode_meta(l, &row)),
            );
            let item = episode_item(show, &e.id.to_string(), &e.title, e.duration, e.image_url.as_deref());
            let resume = resume_point(e.progress.as_ref());
            let named = e.title.clone();
            let label = ctx.prefs.format(move |l| i18n::play_named(l, &named));
            let play = bind!(ctx, |_| ctx.player.play_episode(item.clone(), resume));
            dom! {
                <div class={wrap}>
                    <div class="flex items-center gap-3 py-3 px-2 border-b border-white/5" data-episode="row">
                        <button type="button" name="play-episode" aria-label={label} on_click={play}
                            class="w-9 h-9 shrink-0 rounded-full bg-brand text-black flex items-center justify-center hover:bg-brand-hover">
                            {icon("play", "w-4 h-4 fill-current ml-0.5")}
                        </button>
                        <div class="flex-1 min-w-0">
                            <p class="text-sm font-medium text-white truncate">{title}</p>
                            <p class="t-meta">{meta}</p>
                        </div>
                        {label_badge}
                        {controls}
                    </div>
                </div>
            }
        })
        .collect();
    dom! { <div>{..rows}</div> }
}

fn order_text(order: Order) -> Msg {
    match order {
        Order::Newest => Msg::NewestFirst,
        Order::Oldest => Msg::OldestFirst,
    }
}

/// A show's episodes a page at a time. Each page is asked for with the pill's position, so the
/// server hides AI-labelled episodes before paging (full pages, a true `x–y of N`) and says how
/// many it hid; flipping the pill starts again at the first page.
fn episodes(
    ctx: &Ctx,
    detail: &ShowDetail,
    show_ai: &ShowAi,
    admin: &Computed<bool>,
    reload: &Value<u32>,
) -> DomNode {
    let id = detail.id.to_string();
    let show = Rc::new(ShowInfo {
        id: id.clone(),
        title: detail.title.clone(),
        cover_url: detail.cover_url.clone(),
    });
    let order = Value::new(Order::Newest);
    let body = when_known(
        show_ai,
        bind!(ctx, id, show, show_ai, admin, reload, order, |on| {
            let offset = Value::new(0u32);
            let key = Computed::from(bind!(order, offset, reload, |c| {
                (order.get(c), offset.get(c), reload.get(c))
            }));
            key.render_value(bind!(ctx, id, show, show_ai, admin, reload, order, offset, on, |(sort, at, _): (Order, u32, u32)| {
            let page = load(bind!(ctx, id, async move {
                api::episodes(&ctx.client, &id, at, PAGE, sort, on).await
            }));
            resource_view(&ctx.prefs, page, bind!(ctx, show, show_ai, admin, reload, order, offset, |page: Rc<EpisodePage>| {
                let (from, shown, total) = (page.offset, page.episodes.len(), page.total);
                let label = ctx.prefs.format(move |l| i18n::page_range(l, from, shown, total));
                let has_prev = page.offset > 0;
                let has_next = page.offset + (page.episodes.len() as i64) < page.total;
                let prev = bind!(offset, |_| offset.change(|o| *o = o.saturating_sub(PAGE)));
                let next = bind!(offset, |_| offset.change(|o| *o += PAGE));
                let flip = bind!(order, offset, |_| {
                    order.change(|o| {
                        *o = match o {
                            Order::Newest => Order::Oldest,
                            Order::Oldest => Order::Newest,
                        }
                    });
                    offset.set(0);
                });
                let order_label = ctx.prefs.text(order_text(vertigo::transaction(|c| order.get(c))));
                let header = section_header(Kind::Podcast, ctx.prefs.text(Msg::EpisodesHeading), page.total);
                let rows = episode_rows(&ctx, &show, &page.episodes, &admin, &show_ai, &reload);
                let note = hidden_note(&ctx.prefs, page.ai_hidden.max(0) as usize);
                dom! {
                    <div>
                        {header}
                        <div class="flex justify-end mb-2">
                            <button name="order" class={format!("{ACTION} {SECONDARY}")} on_click={flip}>{order_label}</button>
                        </div>
                        {note}
                        {rows}
                        <div class="flex items-center justify-between mt-4">
                            <span class="t-meta">{label}</span>
                            <div class="flex gap-2">
                                <button name="previous" class={format!("{ACTION} {SECONDARY}")} disabled={flag_now(!has_prev)} on_click={prev}>{ctx.prefs.text(Msg::EpisodesPrevious)}</button>
                                <button name="next" class={format!("{ACTION} {SECONDARY}")} disabled={flag_now(!has_next)} on_click={next}>{ctx.prefs.text(Msg::EpisodesNext)}</button>
                            </div>
                        </div>
                    </div>
                }
            }))
        }))
        }),
    );
    dom! { <section class="page-shell page-end">{body}</section> }
}

fn similar(ctx: &Ctx, id: String, show_ai: &ShowAi) -> DomNode {
    let found = load(bind!(
        ctx,
        async move { api::similar(&ctx.client, &id).await }
    ));
    resource_view(
        &ctx.prefs,
        found,
        bind!(ctx, show_ai, |all: Rc<Vec<DiscoveryItem>>| {
            when_known(
                &show_ai,
                bind!(ctx, all, |on| {
                    let (items, hidden) = visible(&all, on, |i| i.ai_label);
                    if items.is_empty() && hidden == 0 {
                        return dom! { <span class="hidden" /> };
                    }
                    let cards = items
                        .iter()
                        .enumerate()
                        .map(|(i, item)| discovery_card(&ctx, item, i))
                        .collect();
                    let header = section_header(
                        Kind::Podcast,
                        ctx.prefs.text(Msg::SimilarShows),
                        items.len() as i64,
                    );
                    let note = hidden_note(&ctx.prefs, hidden);
                    dom! { <section class="page-shell page-end">{header}{note}{media_grid(cards)}</section> }
                }),
            )
        }),
    )
}

fn show_page(ctx: &Ctx, detail: Rc<ShowDetail>, show_ai: &ShowAi, reload: &Value<u32>) -> DomNode {
    crate::breadcrumbs::set(
        ctx,
        Route::PodcastShow {
            id: detail.id.to_string(),
        },
        vec![crate::breadcrumbs::Crumb::name(&detail.title, None)],
    );
    let token = ctx.session.media_token();
    let following = Value::new(detail.is_subscribed);
    let busy = Value::new(false);
    let id = detail.id.to_string();
    let itunes = detail.itunes_id.clone();
    let feed = detail.feed_url.clone();
    let toggle = bind!(ctx, following, busy, id, itunes, feed, |_| {
        let now = vertigo::transaction(|c| following.get(c));
        busy.set(true);
        get_driver().spawn(bind!(ctx, following, busy, id, itunes, feed, async move {
            let result = if now {
                api::unfollow(&ctx.client, &id).await.map(|_| false)
            } else {
                // Upstream follows by Apple id when there is one, else by the feed address.
                match itunes {
                    Some(itunes) => api::follow(&ctx.client, &itunes).await.map(|_| true),
                    None => api::follow_feed(&ctx.client, &feed).await.map(|_| true),
                }
            };
            match result {
                // Upstream leaves the page of a show that is no longer followed.
                Ok(false) => ctx.router.set(Route::Podcasts),
                Ok(state) => following.set(state),
                Err(err) => ctx.notify(err.message),
            }
            busy.set(false);
        }));
    });
    let locale = ctx.prefs.locale.clone();
    let follow_label = Computed::from(bind!(following, locale, |c| {
        let msg = if following.get(c) {
            Msg::Following
        } else {
            Msg::Follow
        };
        msg.text(locale.get(c)).to_owned()
    }));
    let follow_class =
        following.map(|f| format!("{ACTION} {}", if f { SECONDARY } else { PRIMARY }));
    let refreshing = Value::new(false);
    let refresh = bind!(ctx, refreshing, id, |_| {
        refreshing.set(true);
        get_driver().spawn(bind!(ctx, refreshing, id, async move {
            match ctx
                .client
                .get::<serde_json::Value>(&format!("/api/podcasts/{id}/refresh"))
                .await
            {
                Ok(done) => ctx.notify(refresh_text(ctx.prefs.current(), &done)),
                Err(err) => ctx.notify(err.message),
            }
            refreshing.set(false);
        }));
    });
    let actions = dom! {
        <div class="flex flex-wrap gap-2">
            <button name="follow" class={follow_class} on_click={toggle} disabled={flag(busy.to_computed())}>{follow_label}</button>
            <button name="refresh" class={format!("{ACTION} {SECONDARY}")} on_click={refresh} disabled={flag(refreshing.to_computed())}>
                {icon("refresh-cw", "w-3.5 h-3.5")}
                {ctx.prefs.text(Msg::CheckForNewEpisodes)}
            </button>
        </div>
    };
    let genres = detail.genres.join(" · ");
    // Admins set AI labels; the server checks too.
    let admin = ctx.is_admin();
    let label = Value::new((detail.ai_label, detail.ai_label_source));
    let show_controls = admin.render_value(bind!(ctx, id, label, reload, |on| {
        if on {
            // `reload`: the episodes that inherit the show's label are fetched again.
            admin_buttons(&ctx, id.clone(), None, label.clone(), reload.clone())
        } else {
            dom! { <span class="hidden" /> }
        }
    }));
    let ai_pill = pill(&ctx.prefs, show_ai);
    let actions = dom! {
        <div class="flex flex-wrap items-center gap-2">
            {actions}
            {ai_pill}
            {show_controls}
        </div>
    };
    let hero = hero(
        &ctx.prefs,
        image_url(detail.cover_url.as_deref(), 600, token.as_deref()),
        detail.title.clone(),
        detail.author.clone().unwrap_or_default(),
        genres,
        live_badge(&ctx.prefs, &label),
        actions,
    );
    let episodes = episodes(ctx, &detail, show_ai, &admin, reload);
    let similar = similar(ctx, detail.id.to_string(), show_ai);
    dom! {
        <div class="min-h-screen animate-rise">
            {hero}
            {description(detail.description.clone())}
            {episodes}
            {similar}
        </div>
    }
}

pub fn render(ctx: &Ctx, id: String) -> DomNode {
    let detail = load(bind!(
        ctx,
        id,
        async move { api::show(&ctx.client, &id).await }
    ));
    // Made once for the page, so a re-render of the show keeps the pill where it was put.
    let show_ai = show_ai_state(ctx);
    let reload = Value::new(0u32);
    resource_view(
        &ctx.prefs,
        detail,
        bind!(ctx, show_ai, reload, |d| show_page(
            &ctx, d, &show_ai, &reload
        )),
    )
}

fn preview_page(ctx: &Ctx, p: Rc<Preview>) -> DomNode {
    crate::breadcrumbs::set(
        ctx,
        Route::PodcastPreview {
            itunes_id: p.itunes_id.clone(),
        },
        vec![crate::breadcrumbs::Crumb::name(&p.title, None)],
    );
    if let Some(id) = p.subscribed_podcast_id {
        // Already followed: open its page in place of the preview (upstream `router.replace`).
        // Deferred: a route write is not allowed while this view renders.
        let url = Route::PodcastShow { id: id.to_string() }.to_string();
        get_driver().spawn(async move { get_driver().history_replace(&url) });
    }
    let token = ctx.session.media_token();
    let busy = Value::new(false);
    let itunes = p.itunes_id.clone();
    let follow = bind!(ctx, busy, itunes, |_| {
        busy.set(true);
        get_driver().spawn(bind!(ctx, busy, itunes, async move {
            match api::follow(&ctx.client, &itunes).await {
                Ok(done) => ctx.router.set(Route::PodcastShow {
                    id: done.podcast.id.to_string(),
                }),
                Err(err) => ctx.notify(err.message),
            }
            busy.set(false);
        }));
    });
    let actions = dom! {
        <button name="follow" class={format!("{ACTION} {PRIMARY}")} on_click={follow} disabled={flag(busy.to_computed())}>
            {icon("plus", "w-4 h-4")}
            {ctx.prefs.text(Msg::Follow)}
        </button>
    };
    let hero = hero(
        &ctx.prefs,
        image_url(p.cover_url.as_deref(), 600, token.as_deref()),
        p.title.clone(),
        p.author.clone().unwrap_or_default(),
        p.genres.join(" · "),
        badge(&ctx.prefs, p.ai_label, p.ai_label_source),
        actions,
    );
    let rows: Vec<DomNode> = p
        .preview_episodes
        .iter()
        .map(|e| {
            let title = e.title.clone();
            let mut meta = e
                .published_at
                .as_deref()
                .and_then(|d| d.get(..10))
                .unwrap_or_default()
                .to_owned();
            if let Some(d) = e.duration.filter(|d| *d > 0) {
                meta = format!("{meta} · {}", format_time(d as f64));
            }
            dom! {
                <div class="flex items-center gap-3 py-3 px-2 border-b border-white/5">
                    {icon("mic-vocal", "w-4 h-4 text-[var(--text-muted)] shrink-0")}
                    <div class="flex-1 min-w-0">
                        <p class="text-sm font-medium text-white truncate">{title}</p>
                        <p class="t-meta">{meta}</p>
                    </div>
                </div>
            }
        })
        .collect();
    let count = p.episode_count.unwrap_or(rows.len() as i64);
    let header = section_header(Kind::Podcast, ctx.prefs.text(Msg::LatestEpisodes), count);
    dom! {
        <div class="min-h-screen animate-rise">
            {hero}
            {description(p.description.clone())}
            <section class="page-shell page-end">{header}<div>{..rows}</div></section>
        </div>
    }
}

pub fn preview(ctx: &Ctx, itunes_id: String) -> DomNode {
    let found = load(bind!(ctx, itunes_id, async move {
        api::preview(&ctx.client, &itunes_id).await
    }));
    resource_view(&ctx.prefs, found, bind!(ctx, |p| preview_page(&ctx, p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(progress: Option<(f64, bool)>) -> EpisodeRow {
        let progress = progress.map(|(p, done)| {
            serde_json::json!({"currentTime": 1, "progress": p, "isFinished": done,
                "lastPlayedAt": "2026-11-13T05:12:00.000Z"})
        });
        serde_json::from_value(serde_json::json!({
            "id": "01a1d3a4-6a42-7a3e-b6a8-1b1c9b1e1f00", "title": "E", "description": null,
            "duration": 3725, "publishedAt": "2026-11-11T05:12:00.000Z", "episodeNumber": null,
            "season": null, "imageUrl": null, "isDownloaded": false, "progress": progress
        }))
        .unwrap()
    }

    #[test]
    fn episode_meta_shows_date_length_and_progress() {
        let unplayed = episode_meta(Locale::En, &row(None));
        assert!(unplayed.starts_with("2026-11-11 · "), "{unplayed}");
        assert!(!unplayed.contains("played"));
        assert!(episode_meta(Locale::En, &row(Some((42.6, false)))).ends_with("43% played"));
        assert!(episode_meta(Locale::En, &row(Some((100.0, true)))).ends_with("played"));
        assert!(episode_meta(Locale::Pl, &row(Some((42.6, false)))).ends_with("odsłuchano 43%"));
        assert!(episode_meta(Locale::Pl, &row(Some((100.0, true)))).ends_with("odsłuchany"));
    }

    #[test]
    fn show_refresh_toast_uses_the_typed_count_else_the_server_text() {
        let typed = serde_json::json!({"newEpisodesCount": 2, "message": "Found 2 new episodes"});
        assert_eq!(
            refresh_text(Locale::Pl, &typed),
            "Znaleziono 2 nowe odcinki"
        );
        assert_eq!(
            refresh_text(Locale::En, &serde_json::json!({"newEpisodesCount": 1})),
            "Found 1 new episode"
        );
        let other = serde_json::json!({"message": "Something else"});
        assert_eq!(refresh_text(Locale::Pl, &other), "Something else");
        assert_eq!(
            refresh_text(Locale::Pl, &serde_json::json!({})),
            "Sprawdzono nowe odcinki"
        );
    }

    #[test]
    fn episode_order_labels_follow_the_order() {
        assert_eq!(order_text(Order::Newest).text(Locale::Pl), "Od najnowszych");
        assert_eq!(order_text(Order::Oldest).text(Locale::En), "Oldest first");
    }
}
