//! `/podcasts`: continue listening, new episodes, followed shows, for-you rows, top shows and the
//! category list (upstream `app/podcasts/page.tsx`). Category shelves are links to the category
//! page instead of one chart request per category: Apple allows one request every three seconds
//! (D-202), so a dozen background shelves would hold the page for half a minute.

use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use aether_api_types::podcasts::{
    Category, DiscoveryItem, FollowedShow, ForYouRow, Listening, ListeningRow, RefreshAll,
};
use vertigo::{Computed, DomNode, Resource, Value, bind, dom, get_driver};

use super::ai::{hidden_note, labelled, pill, show_ai_state, visible, when_known};
use super::country::{self, Generation, Scope, fenced};
use super::{
    ShowInfo, category_rows, discovery_card, episode_item, heading, image_url, resume_point,
};
use crate::api::client::load;
use crate::api::podcasts as api;
use crate::components::{Card, Kind, media_card, media_grid, section_header};
use crate::i18n::{self, Locale, Msg, UiError};
use crate::icons::icon;
use crate::prefs::Prefs;
use crate::route::Route;
use crate::ui::{Ctx, empty_state, fixed_text, flag, resource_view};

const BUTTON: &str = "inline-flex items-center gap-2 px-3 py-2 rounded-lg text-xs font-semibold transition-all bg-white/5 border border-white/10 text-white hover:bg-white/10 disabled:opacity-50";
const INPUT: &str = "flex-1 min-w-[180px] px-3 py-2 rounded-lg bg-white/5 border border-white/10 text-sm text-white placeholder:text-[var(--text-muted)] focus:outline-none focus:border-brand/50 focus:ring-1 focus:ring-brand/30";

/// Followed shows in title order, as the page shows them by default (upstream `sortShows`).
pub fn by_title(shows: &[FollowedShow]) -> Vec<&FollowedShow> {
    let mut sorted: Vec<&FollowedShow> = shows.iter().collect();
    sorted.sort_by_key(|s| s.title.to_lowercase());
    sorted
}

/// The text under an in-progress episode: its show and how far the listener got.
pub fn progress_line(row: &ListeningRow) -> String {
    match &row.episode.progress {
        Some(p) => format!("{} · {}%", row.podcast.title, p.progress.round() as i64),
        None => row.podcast.title.clone(),
    }
}

/// The toast after "check for new episodes" on every show, from the typed answer (the server's
/// English `message` is not shown): no total means the profile follows nothing.
pub fn refresh_all_text(locale: Locale, done: &RefreshAll) -> String {
    if done.queued == 0 && done.total.is_none() {
        Msg::NoSubscribedPodcasts.text(locale).to_owned()
    } else {
        i18n::queued_podcasts(locale, done.queued)
    }
}

/// A catalogue shelf's heading and reason: a for-you row names its category (metadata, as
/// received); the top-shows row is interface text.
#[derive(Clone)]
enum Shelf {
    ForYou { category: String, because: String },
    Top,
}

impl Shelf {
    fn title(&self, prefs: &Prefs) -> Computed<String> {
        match self {
            Shelf::ForYou { category, .. } => fixed_text(category.clone()),
            Shelf::Top => prefs.text(Msg::TopShows),
        }
    }

    fn because(&self, prefs: &Prefs) -> Computed<String> {
        match self {
            Shelf::ForYou { because, .. } => {
                let because = because.clone();
                prefs.format(move |l| i18n::because_you_listen(l, &because))
            }
            Shelf::Top => prefs.text(Msg::TopShowsBecause),
        }
    }
}

fn show_href(id: impl ToString) -> String {
    Route::PodcastShow { id: id.to_string() }.to_string()
}

/// Continue listening and new episodes, as the server filtered them for the pill (it picks each
/// show's newest visible episode, so they are not filtered again here; D-207).
fn listening_view(ctx: &Ctx, data: Rc<Listening>) -> DomNode {
    let token = ctx.session.current_token();
    let mut sections = Vec::new();
    let hidden = data.ai_hidden.max(0) as usize;
    if hidden > 0 {
        sections.push(hidden_note(&ctx.prefs, hidden));
    }
    let (in_progress, new_episodes) = (&data.in_progress, &data.new_episodes);
    if !in_progress.is_empty() {
        let cards = in_progress
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let cover = row
                    .episode
                    .cover_url
                    .as_deref()
                    .or(row.podcast.cover_url.as_deref());
                let show = ShowInfo {
                    id: row.podcast.id.to_string(),
                    title: row.podcast.title.clone(),
                    cover_url: row.podcast.cover_url.clone(),
                };
                let item = episode_item(
                    &show,
                    &row.episode.id.to_string(),
                    &row.episode.title,
                    row.episode.duration,
                    row.episode.cover_url.as_deref(),
                );
                let resume = resume_point(row.episode.progress.as_ref());
                let player = ctx.player.clone();
                let play: Rc<dyn Fn()> = Rc::new(move || player.play_episode(item.clone(), resume));
                media_card(
                    ctx.prefs.locale.to_computed(),
                    Card {
                        href: show_href(row.podcast.id),
                        covers: image_url(cover, 300, token.as_deref())
                            .into_iter()
                            .collect(),
                        title: row.episode.title.clone(),
                        subtitle: labelled(&ctx.prefs, progress_line(row), row.episode.ai_label),
                        kind: Kind::Podcast,
                        on_play: Some(play),
                        index,
                    },
                )
            })
            .collect();
        let header = section_header(
            Kind::Podcast,
            ctx.prefs.text(Msg::ContinueListening),
            in_progress.len() as i64,
        );
        sections.push(dom! { <section>{header}{media_grid(cards)}</section> });
    }
    if !new_episodes.is_empty() {
        let rows: Vec<DomNode> = new_episodes
            .iter()
            .take(10)
            .map(|row| {
                let (title, show) = (row.episode.title.clone(), row.podcast.title.clone());
                let date = row.episode.published_at.get(..10).unwrap_or_default().to_owned();
                dom! {
                    <a class="flex items-center gap-3 py-2 px-2 rounded-lg hover:bg-white/5" href={show_href(row.podcast.id)}>
                        {icon("mic-vocal", "w-4 h-4 text-[var(--text-muted)] shrink-0")}
                        <span class="flex-1 min-w-0">
                            <span class="block text-sm font-medium text-white truncate">{title}</span>
                            <span class="block t-meta truncate">{show}</span>
                        </span>
                        <span class="t-meta shrink-0">{date}</span>
                    </a>
                }
            })
            .collect();
        let header = section_header(
            Kind::Podcast,
            ctx.prefs.text(Msg::NewFromYourShows),
            rows.len() as i64,
        );
        sections.push(dom! { <section>{header}<div class="space-y-1">{..rows}</div></section> });
    }
    dom! { <div class="section-stack">{..sections}</div> }
}

fn followed_view(
    ctx: &Ctx,
    all: Rc<Vec<FollowedShow>>,
    refresh_all: DomNode,
    show_ai: bool,
) -> DomNode {
    let (shows, hidden) = visible(&all, show_ai, |s| s.ai_label);
    let shows: Vec<FollowedShow> = shows.into_iter().cloned().collect();
    if shows.is_empty() && hidden == 0 {
        return empty_state(
            "mic-vocal",
            ctx.prefs.text(Msg::NoShowsYet),
            ctx.prefs.text(Msg::NoShowsYetHint),
        );
    }
    let token = ctx.session.current_token();
    let cards = by_title(&shows)
        .into_iter()
        .enumerate()
        .map(|(index, show)| {
            media_card(
                ctx.prefs.locale.to_computed(),
                Card {
                    href: show_href(show.id),
                    covers: image_url(show.cover_url.as_deref(), 300, token.as_deref())
                        .into_iter()
                        .collect(),
                    title: show.title.clone(),
                    subtitle: labelled(
                        &ctx.prefs,
                        show.author.clone().unwrap_or_default(),
                        show.ai_label,
                    ),
                    kind: Kind::Podcast,
                    on_play: None,
                    index,
                },
            )
        })
        .collect();
    let header = section_header(
        Kind::Podcast,
        ctx.prefs.text(Msg::YourShows),
        shows.len() as i64,
    );
    let note = hidden_note(&ctx.prefs, hidden);
    dom! {
        <section>
            {header}
            {note}
            <div class="flex justify-end mb-4">{refresh_all}</div>
            {media_grid(cards)}
        </section>
    }
}

fn catalogue_rows(ctx: &Ctx, rows: &[(Shelf, Vec<DiscoveryItem>)], show_ai: bool) -> DomNode {
    let sections: Vec<DomNode> = rows
        .iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(shelf, items)| {
            let (items, hidden) = visible(items, show_ai, |i| i.ai_label);
            let cards = items
                .iter()
                .enumerate()
                .map(|(i, item)| discovery_card(ctx, item, i))
                .collect();
            let header = section_header(Kind::Podcast, shelf.title(&ctx.prefs), items.len() as i64);
            let because = shelf.because(&ctx.prefs);
            let note = hidden_note(&ctx.prefs, hidden);
            dom! { <section>{header}<p class="t-meta -mt-4 mb-4">{because}</p>{note}{media_grid(cards)}</section> }
        })
        .collect();
    dom! { <div class="section-stack">{..sections}</div> }
}

fn categories_view(prefs: &Prefs, categories: Rc<Vec<Category>>, shown: Vec<i32>) -> DomNode {
    let chips: Vec<DomNode> = category_rows(&categories, &shown)
        .into_iter()
        .map(|c| {
            let (href, name) = (Route::PodcastCategory { id: c.id as u32 }.to_string(), c.name.clone());
            dom! {
                <a class="px-3 py-1.5 rounded-full text-xs font-semibold bg-white/5 border border-white/10 text-white hover:bg-white/10" href={href}>{name}</a>
            }
        })
        .collect();
    if chips.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let header = section_header(
        Kind::Podcast,
        prefs.text(Msg::BrowseByCategory),
        chips.len() as i64,
    );
    dom! { <section>{header}<div class="flex flex-wrap gap-2">{..chips}</div></section> }
}

/// The chart-dependent sections (for-you rows, top shows, categories): loaded together and loaded
/// again after the chart country changes. Only the newest generation's replies are written.
#[derive(Clone)]
struct Charts {
    generation: Generation,
    for_you: Value<Resource<Rc<Vec<ForYouRow>>>>,
    top: Value<Resource<Rc<Vec<DiscoveryItem>>>>,
    categories: Value<Resource<Rc<Vec<Category>>>>,
}

impl Charts {
    fn new() -> Self {
        Charts {
            generation: Generation::default(),
            for_you: Value::new(Resource::Loading),
            top: Value::new(Resource::Loading),
            categories: Value::new(Resource::Loading),
        }
    }

    /// Starts a generation. `reset` shows the sections loading again (not allowed while rendering,
    /// where they already are).
    fn load(&self, ctx: &Ctx, reset: bool) {
        let ticket = self.generation.begin();
        if reset {
            self.for_you.set(Resource::Loading);
            self.top.set(Resource::Loading);
            self.categories.set(Resource::Loading);
        }
        if !get_driver().is_browser() {
            return;
        }
        let (g, target) = (self.generation.clone(), self.for_you.clone());
        get_driver().spawn(bind!(ctx, async move {
            fenced(g, ticket, target, api::for_you(&ctx.client)).await
        }));
        let (g, target) = (self.generation.clone(), self.top.clone());
        get_driver().spawn(bind!(ctx, async move {
            let fetch = api::chart(&ctx.client, None, 0, 24, true, true);
            fenced(g, ticket, target, fetch).await
        }));
        let (g, target) = (self.generation.clone(), self.categories.clone());
        get_driver().spawn(bind!(ctx, async move {
            fenced(g, ticket, target, api::categories(&ctx.client)).await
        }));
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    // Bumped after following a feed or checking every show, so the lists refetch.
    let rev = Value::new(0u32);
    // Whether this view shows AI-labelled shows and episodes (the pill; D-207).
    let show_ai = show_ai_state(ctx);

    let feed = Value::new(String::new());
    let feed_error: Value<Option<UiError>> = Value::new(None);
    let busy = Value::new(false);
    let follow_feed = bind!(ctx, feed, feed_error, busy, || {
        let url = vertigo::transaction(|c| feed.get(c)).trim().to_owned();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            feed_error.set(Some(UiError::Msg(Msg::InvalidFeedAddress)));
            return;
        }
        feed_error.set(None);
        busy.set(true);
        get_driver().spawn(bind!(ctx, feed_error, busy, async move {
            match api::follow_feed(&ctx.client, &url).await {
                Ok(done) => ctx.router.set(Route::PodcastShow {
                    id: done.podcast.id.to_string(),
                }),
                // The server's reason as received.
                Err(err) => feed_error.set(Some(UiError::Server(err.message))),
            }
            busy.set(false);
        }));
    });
    let feed_error_view = feed_error.render_value(bind!(ctx, |e| match e {
        Some(e) => {
            let message = ctx.prefs.format(move |l| e.text(l));
            dom! { <p class="w-full text-xs text-danger-light mt-1" data-feed-error="true">{message}</p> }
        }
        None => dom! { <span class="hidden" /> },
    }));
    let search = super::search::render(ctx, show_ai.clone());
    let ai_pill = pill(&ctx.prefs, &show_ai);
    let feed_label = ctx.prefs.text(Msg::RssFeedAddress);
    let add_feed = dom! {
        <div class="page-shell mb-8 flex flex-col gap-3">
            <div class="flex flex-wrap items-center gap-2">{ai_pill}</div>
            {search}
            <form class="flex flex-wrap items-center gap-2 max-w-xl" on_submit={follow_feed}>
                <input class={INPUT} type="url" name="feed" aria-label={feed_label}
                    placeholder="https://example.com/feed.xml" value={feed.clone()}
                    on_input={bind!(feed, |v: String| feed.set(v))} />
                <button class={BUTTON} type="submit" disabled={flag(busy.to_computed())}>
                    {icon("plus", "w-4 h-4")}
                    {ctx.prefs.text(Msg::FollowRssFeed)}
                </button>
                {feed_error_view}
            </form>
        </div>
    };

    let checking = Value::new(false);
    let check_all = bind!(ctx, checking, rev, |_| {
        checking.set(true);
        get_driver().spawn(bind!(ctx, checking, rev, async move {
            match api::refresh_all(&ctx.client).await {
                Ok(done) => ctx.notify(refresh_all_text(ctx.prefs.current(), &done)),
                Err(err) => ctx.notify(i18n::refresh_podcasts_failed(
                    ctx.prefs.current(),
                    &err.message,
                )),
            }
            checking.set(false);
            rev.change(|n| *n += 1);
        }));
    });
    let locale = ctx.prefs.locale.clone();
    let check_label = Computed::from(bind!(checking, locale, |c| {
        let msg = if checking.get(c) {
            Msg::CheckingEpisodes
        } else {
            Msg::CheckForNewEpisodes
        };
        msg.text(locale.get(c)).to_owned()
    }));

    let mine = rev.render_value(bind!(ctx, check_all, check_label, checking, show_ai, |_rev: u32| {
        // Asked for with the pill's position and fetched again when it flips.
        let listening = when_known(&show_ai, bind!(ctx, |on| {
            let listening = load(bind!(ctx, async move { api::listening(&ctx.client, on).await }));
            resource_view(&ctx.prefs, listening, bind!(ctx, |data: Rc<Listening>| listening_view(&ctx, data)))
        }));
        let followed = load(bind!(ctx, async move { api::followed(&ctx.client).await }));
        let followed = resource_view(
            &ctx.prefs,
            followed,
            bind!(ctx, check_all, check_label, checking, show_ai, |shows: Rc<Vec<FollowedShow>>| {
                when_known(&show_ai, bind!(ctx, check_all, check_label, checking, shows, |on| {
                    let button = dom! {
                        <button class={BUTTON} name="refresh-all" on_click={check_all.clone()}
                            disabled={flag(checking.to_computed())}>
                            {icon("refresh-cw", "w-3.5 h-3.5")}
                            {check_label.clone()}
                        </button>
                    };
                    followed_view(&ctx, shows.clone(), button, on)
                }))
            }),
        );
        dom! { <div class="section-stack">{listening}{followed}</div> }
    }));

    let charts = Charts::new();
    charts.load(ctx, false);
    let for_you = charts.for_you.to_computed();
    let top = charts.top.to_computed();
    let categories = charts.categories.to_computed();
    // Every profile chooses its own chart country (D-319); a saved country starts a new chart
    // generation.
    let me = load(bind!(ctx, async move {
        ctx.client.get::<MeResponse>("/api/auth/me").await
    }));
    let reload: Rc<dyn Fn()> = Rc::new(bind!(ctx, charts, || charts.load(&ctx, true)));
    let chart_country = me
        .map(|me| Scope::Profile.shown_to(&me))
        .render_value(bind!(ctx, reload, |shown: bool| if shown {
            country::picker(
                &ctx,
                country::Picker::new(Scope::Profile),
                "podcast-chart-country",
                reload.clone(),
            )
        } else {
            dom! { <span class="hidden" /> }
        }));

    // Three independent requests: a failing one (e.g. Apple down for for-you) hides only its own
    // section. Category links leave out the categories a for-you row already shows.
    let shown = for_you.map(|state| match state {
        vertigo::Resource::Ready(rows) => rows.iter().map(|r| r.category.id).collect(),
        _ => Vec::<i32>::new(),
    });
    let for_you_view = for_you.render_value(bind!(ctx, show_ai, |state| match state {
        vertigo::Resource::Ready(rows) => {
            let shelves: Vec<(Shelf, Vec<DiscoveryItem>)> = rows
                .iter()
                .map(|r: &ForYouRow| {
                    let shelf = Shelf::ForYou {
                        category: r.category.name.clone(),
                        because: r.because.join(", "),
                    };
                    (shelf, r.podcasts.clone())
                })
                .collect();
            when_known(
                &show_ai,
                bind!(ctx, shelves, |on| catalogue_rows(&ctx, &shelves, on)),
            )
        }
        _ => dom! { <span class="hidden" /> },
    }));
    let top_view = resource_view(
        &ctx.prefs,
        top,
        bind!(ctx, show_ai, |items: Rc<Vec<DiscoveryItem>>| {
            when_known(
                &show_ai,
                bind!(ctx, items, |on| catalogue_rows(
                    &ctx,
                    &[(Shelf::Top, items.to_vec())],
                    on
                )),
            )
        }),
    );
    let categories_view = resource_view(
        &ctx.prefs,
        categories,
        bind!(ctx, shown, |c: Rc<Vec<Category>>| {
            shown.render_value(bind!(ctx, |ids: Vec<i32>| categories_view(
                &ctx.prefs,
                c.clone(),
                ids
            )))
        }),
    );
    let discover = dom! { <div class="section-stack">{chart_country}{for_you_view}{top_view}{categories_view}</div> };

    let head = heading(
        ctx.prefs.text(Msg::NavPodcasts),
        ctx.prefs.text(Msg::PodcastsHeading),
        ctx.prefs.text(Msg::PodcastsSubtitle),
    );
    dom! {
        <div class="min-h-screen">
            {head}
            {add_feed}
            <div class="page-shell section-stack page-end pt-2 animate-rise">
                {mine}
                {discover}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(title: &str) -> FollowedShow {
        serde_json::from_value(serde_json::json!({
            "id": "01a1d3a4-6a42-7a3e-b6a8-1b1c9b1e1f01", "title": title, "author": null,
            "description": null, "coverUrl": null, "episodeCount": 0, "autoDownloadEpisodes": false,
            "latestEpisodeAt": null, "episodes": []
        }))
        .unwrap()
    }

    #[test]
    fn followed_shows_sort_by_title_ignoring_case() {
        let shows = [show("beta"), show("Alpha"), show("gamma")];
        let titles: Vec<&str> = by_title(&shows).iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Alpha", "beta", "gamma"]);
    }

    #[test]
    fn refresh_all_toast_comes_from_the_typed_answer() {
        let done = |queued, total| RefreshAll {
            queued,
            total,
            message: "server English".into(),
        };
        assert_eq!(
            refresh_all_text(Locale::Pl, &done(0, None)),
            "Nie obserwujesz żadnych podcastów"
        );
        assert_eq!(
            refresh_all_text(Locale::En, &done(2, Some(2))),
            "Queued 2 podcasts for refresh"
        );
        assert_eq!(
            refresh_all_text(Locale::Pl, &done(5, Some(6))),
            "Do odświeżenia w kolejce: 5 podcastów"
        );
    }

    #[test]
    fn progress_line_rounds_the_percentage() {
        let row: ListeningRow = serde_json::from_value(serde_json::json!({
            "episode": {"id": "01a1d3a4-6a42-7a3e-b6a8-1b1c9b1e1f00", "title": "E", "description": null,
                "duration": 100, "publishedAt": "2026-11-11T05:12:00.000Z", "coverUrl": null,
                "progress": {"currentTime": 25.4, "progress": 25.4, "isFinished": false,
                    "lastPlayedAt": "2026-11-13T05:12:00.000Z"}},
            "podcast": {"id": "01a1d3a4-6a42-7a3e-b6a8-1b1c9b1e1f01", "title": "Show", "coverUrl": null}
        }))
        .unwrap();
        assert_eq!(progress_line(&row), "Show · 25%");
    }
}
