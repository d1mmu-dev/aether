//! The trail at the top of every signed-in page (D-406): the section from the route, then the
//! names only the page knows (an artist's, an album's) once it has loaded them.

use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::brand::DOCUMENT_TITLE;
use crate::i18n::{Locale, Msg};
use crate::icons::icon;
use crate::route::Route;
use crate::ui::Ctx;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Msg(Msg),
    Text(String),
}

/// One step; without `href` it is plain text (the page itself, or a group with no page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: Label,
    pub href: Option<String>,
}

impl Crumb {
    pub fn link(msg: Msg, route: Route) -> Self {
        Crumb {
            label: Label::Msg(msg),
            href: Some(route.to_string()),
        }
    }

    pub fn here(msg: Msg) -> Self {
        Crumb {
            label: Label::Msg(msg),
            href: None,
        }
    }

    pub fn name(text: &str, route: Option<Route>) -> Self {
        Crumb {
            label: Label::Text(text.to_owned()),
            href: route.map(|r| r.to_string()),
        }
    }
}

/// The page's own steps, kept with the page they belong to so a stale page's names never show.
pub type Tail = Value<(Route, Vec<Crumb>)>;

pub fn tail() -> Tail {
    Value::new((Route::NotFound, Vec::new()))
}

/// Called by a page once it knows its names.
pub fn set(ctx: &Ctx, route: Route, crumbs: Vec<Crumb>) {
    let tail = ctx.crumbs.clone();
    get_driver().spawn(async move { tail.set((route.page(), crumbs)) });
}

/// The route's own steps.
pub fn base(route: &Route) -> Vec<Crumb> {
    use Crumb as C;
    let collection = || C::link(Msg::NavCollection, Route::Artists);
    let search = || C::link(Msg::NavSearch, Route::Search);
    match route {
        Route::Artists => vec![C::here(Msg::NavCollection)],
        Route::Albums { .. } => vec![collection(), C::here(Msg::TabAlbums)],
        Route::Tracks { .. } => vec![collection(), C::here(Msg::TabTracks)],
        Route::Artist { .. } | Route::Album { .. } => vec![collection()],
        Route::Search => vec![C::here(Msg::NavSearch)],
        Route::DiscoverArtist { .. } | Route::DiscoverAlbum { .. } => {
            vec![search(), C::here(Msg::SearchDiscoverMode)]
        }
        Route::Playlists => vec![C::here(Msg::NavPlaylists)],
        Route::Playlist { .. } => vec![C::link(Msg::NavPlaylists, Route::Playlists)],
        Route::Podcasts => vec![C::here(Msg::NavPodcasts)],
        Route::PodcastShow { .. }
        | Route::PodcastPreview { .. }
        | Route::PodcastCategory { .. } => {
            vec![C::link(Msg::NavPodcasts, Route::Podcasts)]
        }
        Route::Vibe { .. } => vec![C::here(Msg::NavVibe)],
        Route::Radio => vec![C::here(Msg::NavRadio)],
        Route::Stats => vec![C::here(Msg::NavStats)],
        Route::Soulseek => vec![C::here(Msg::NavSoulseek)],
        Route::Settings => vec![C::here(Msg::SettingsTitle)],
        Route::Changelog => vec![C::here(Msg::ChangelogTitle)],
        Route::Identification { .. } => vec![C::here(Msg::IdentTitle)],
        Route::Organizer => vec![C::here(Msg::OrgTitle)],
        Route::Duplicates => vec![C::here(Msg::DupTitle)],
        Route::LibraryHealth => vec![C::here(Msg::HealthTitle)],
        Route::Mix { .. } => vec![C::here(Msg::MixEyebrow)],
        Route::Home
        | Route::Login
        | Route::Setup
        | Route::Onboarding
        | Route::Sync
        | Route::Profiles
        | Route::NotFound => Vec::new(),
    }
}

/// The whole trail of `route`: Home, its own steps, then the page's when they are for this
/// page. Empty on Home and the pages outside the app.
pub fn trail(route: &Route, tail: &(Route, Vec<Crumb>)) -> Vec<Crumb> {
    let own = base(route);
    if own.is_empty() {
        return own;
    }
    let mut steps = vec![Crumb::link(Msg::Home, Route::Home)];
    steps.extend(own);
    if tail.0 == route.page() {
        steps.extend(tail.1.iter().cloned());
    }
    steps
}

/// The browser tab's title: the page's most specific name, then the product.
pub fn title(route: &Route, tail: &(Route, Vec<Crumb>), locale: Locale) -> String {
    let name = match (route, trail(route, tail).pop()) {
        (Route::NotFound, _) => Msg::PageNotFound.text(locale).to_owned(),
        (_, None) => return DOCUMENT_TITLE.to_owned(),
        (_, Some(step)) => match step.label {
            Label::Msg(m) => m.text(locale).to_owned(),
            Label::Text(t) => t,
        },
    };
    format!("{name} · {DOCUMENT_TITLE}")
}

pub fn view(ctx: &Ctx, route: Computed<Route>) -> DomNode {
    let tail = ctx.crumbs.clone();
    let steps = Computed::from(move |c| trail(&route.get(c), &tail.get(c)));
    steps.render_value(bind!(ctx, |steps: Vec<Crumb>| {
        if steps.is_empty() {
            return dom! { <span class="hidden" /> };
        }
        let last = steps.len() - 1;
        let items: Vec<DomNode> = steps
            .into_iter()
            .enumerate()
            .map(|(i, step)| {
                if i == 0 {
                    // Home, as the house of the navigation.
                    let href = step.href.unwrap_or_default();
                    return dom! {
                        <li class="flex items-center shrink-0">
                            <a href={href} data-testid="breadcrumbs-home" aria-label={ctx.prefs.text(Msg::Home)} title={ctx.prefs.text(Msg::Home)}
                                class="rounded p-0.5 hover:text-white focus-visible:ring-2 focus-visible:ring-brand/60">
                                {icon("house", "w-3.5 h-3.5")}
                            </a>
                        </li>
                    };
                }
                let text = match step.label {
                    Label::Msg(m) => ctx.prefs.text(m),
                    Label::Text(t) => Computed::from(move |_| t.clone()),
                };
                let sep = icon("chevron-right", "w-3 h-3 shrink-0 opacity-50");
                let step = match step.href {
                    Some(href) => dom! {
                        <a href={href} class="hover:text-white hover:underline truncate max-w-[12rem] md:max-w-[20rem]">{text}</a>
                    },
                    None if i == last => dom! {
                        <span aria-current="page" class="font-medium text-[var(--text-secondary)] truncate max-w-[16rem] md:max-w-[28rem]">{text}</span>
                    },
                    None => dom! { <span class="truncate">{text}</span> },
                };
                dom! { <li class="flex items-center gap-1.5 min-w-0">{sep}{step}</li> }
            })
            .collect();
        dom! {
            <nav data-testid="breadcrumbs" aria-label={ctx.prefs.text(Msg::Breadcrumbs)}
                class="relative z-(--z-raised) page-shell pt-3 text-xs text-[var(--text-muted)]">
                <ol class="flex flex-wrap items-center gap-1.5">{..items}</ol>
            </nav>
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0f2c0a11-1111-4111-8111-111111111111";

    #[test]
    fn a_page_name_follows_its_section_only_on_its_own_page() {
        let album = Route::DiscoverAlbum { mbid: ID.into() };
        let names = vec![Crumb::name("Mrozu", None)];
        let steps = trail(&album, &(album.clone(), names.clone()));
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].href.as_deref(), Some("/"));
        assert_eq!(steps[1].href.as_deref(), Some("/search"));
        assert_eq!(steps[3].label, Label::Text("Mrozu".into()));
        // A name set by the page before is not this page's.
        assert_eq!(trail(&album, &(Route::Search, names)).len(), 3);
    }

    #[test]
    fn the_tab_title_names_the_page() {
        let none = (Route::NotFound, vec![]);
        let album = Route::Album { id: ID.into() };
        let named = (album.clone(), vec![Crumb::name("Mrozu", None)]);
        for (route, tail, expected) in [
            (Route::Home, &none, "aether"),
            (Route::Login, &none, "aether"),
            (Route::Radio, &none, "Radio · aether"),
            (album.clone(), &none, "Kolekcja · aether"),
            (album, &named, "Mrozu · aether"),
            (Route::NotFound, &none, "Nie znaleziono strony · aether"),
        ] {
            assert_eq!(title(&route, tail, Locale::Pl), expected);
        }
    }

    #[test]
    fn home_and_sign_in_have_no_trail() {
        for route in [Route::Home, Route::Login, Route::NotFound] {
            assert!(trail(&route, &(route.clone(), vec![Crumb::name("x", None)])).is_empty());
        }
    }
}
