//! `/artist?mbid=<uuid>` (D-403): an artist found by the search, library or not. Its
//! MusicBrainz albums and EPs: the ones the library holds open their album page, the others are
//! dimmed with Soulseek's Download button (admin with Soulseek downloads only) and open their
//! MusicBrainz tracklist (D-406).

use std::rc::Rc;

use vertigo::{Computed, DomElement, DomNode, bind, dom, get_driver};

use super::album::{Hero, Loader, SMALL_BUTTON, hero, loading_view, page_message, retry_button};
use super::artist::{grab_action, grab_capability, grab_quality_picker};
use crate::api::discover::{self, Artist};
use crate::components::{Card, Kind, media_card, media_grid, section_header};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::library_detail::DetailState;
use crate::route::Route;
use crate::ui::Ctx;

pub fn render(ctx: &Ctx, mbid: String) -> DomNode {
    let loader: Loader<Artist> = Loader::new();
    let load = {
        let (ctx, mbid, loader) = (ctx.clone(), mbid.clone(), loader.clone());
        Rc::new(move || {
            let (client, mbid) = (ctx.client.clone(), mbid.clone());
            loader.start(async move { discover::artist(&client, &mbid).await });
        })
    };
    get_driver().spawn(bind!(load, async move { load() }));
    let body = loader.state.render_value(bind!(ctx, loader, load, |s: DetailState<Artist>| match s {
        DetailState::Loading => loading_view(),
        DetailState::Missing => page_message(
            &ctx,
            "missing",
            Msg::ArtistNotFound,
            Msg::ArtistGone,
            dom! { <a class={SMALL_BUTTON} href={Route::Search.to_string()}>{ctx.prefs.text(Msg::NavSearch)}</a> },
        ),
        DetailState::Failed(message) => {
            let again = bind!(loader, load, || {
                loader.state.set(DetailState::Loading);
                load();
            });
            page_message(&ctx, "error", Msg::ArtistLoadFailed, Msg::ServerNoAnswer, retry_button(&ctx, message, again))
        }
        DetailState::Ready(artist) => body(&ctx, &artist, load.clone()),
    }));
    loader.root("discover-artist-page").child(body).into()
}

fn body(ctx: &Ctx, artist: &Rc<Artist>, reload: Rc<dyn Fn()>) -> DomNode {
    crate::breadcrumbs::set(
        ctx,
        Route::DiscoverArtist {
            mbid: artist.mbid.clone(),
        },
        vec![crate::breadcrumbs::Crumb::name(&artist.name, None)],
    );
    let token = ctx.session.media_token();
    let art = dom! {
        <div class="relative flex items-center justify-center w-[160px] h-[160px] md:w-[220px] md:h-[220px] bg-(--bg-hover) rounded-full shrink-0 overflow-hidden">
            {icon("user", "w-14 h-14 text-[var(--text-muted)]")}
        </div>
    };
    // MusicBrainz's own words ("Polish singer") and country, shown as received.
    let facts: String = [artist.disambiguation.clone(), artist.country.clone()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");
    let library_link = match &artist.library_id {
        Some(id) => {
            let href = Route::Artist { id: id.clone() }.to_string();
            dom! { <a data-testid="discover-artist-library" class={SMALL_BUTTON} href={href}>{ctx.prefs.text(Msg::DiscoverInLibrary)}</a> }
        }
        None => dom! { <span class="hidden" /> },
    };
    let meta = dom! {
        <div class="flex flex-col gap-3 items-start">
            <p class="text-sm text-[var(--text-secondary)]" data-testid="discover-artist-facts">{facts}</p>
            {library_link}
        </div>
    };
    let can_grab = grab_capability(ctx);
    let locale = ctx.prefs.locale.to_computed();
    let cards: Vec<DomNode> = artist
        .albums
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let line = i18n::missing_album_line(a.year, &a.kind);
            let card = media_card(
                locale.clone(),
                Card {
                    href: match &a.library_album_id {
                        Some(id) => Route::Album { id: id.clone() },
                        None => Route::DiscoverAlbum { mbid: a.rg_mbid.clone() },
                    }
                    .to_string(),
                    covers: crate::pages::podcasts::image_url(a.cover_url.as_deref(), 300, token.as_deref())
                        .into_iter()
                        .collect(),
                    title: a.title.clone(),
                    subtitle: Computed::from(move |_| line.clone()),
                    kind: Kind::Album,
                    on_play: None,
                    index: i,
                },
            );
            let rg = a.rg_mbid.clone();
            if a.library_album_id.is_some() {
                return dom! { <div data-testid="discover-album" data-rg={rg} data-held="true">{card}</div> };
            }
            let action = grab_action(ctx, &can_grab, &artist.name, &a.title, Some(reload.clone()));
            dom! {
                <div data-testid="discover-album" data-rg={rg} data-held="false" class="flex flex-col gap-1">
                    <div class="opacity-55 grayscale hover:opacity-100 hover:grayscale-0 transition duration-200">{card}</div>
                    {action}
                </div>
            }
        })
        .collect();
    let count = artist.albums.len() as i64;
    let albums = if cards.is_empty() {
        dom! { <p class="t-meta">{ctx.prefs.text(Msg::DiscoverNoAlbums)}</p> }
    } else {
        media_grid(cards)
    };
    DomElement::new("div")
        .attr_static("data-state", "ready")
        .child(hero(
            ctx,
            Hero {
                art,
                eyebrow: Msg::ArtistEyebrow,
                eyebrow_dot: "bg-type-artist",
                title: artist.name.clone(),
                meta,
                backdrop: None,
                title_extra: dom! { <span class="hidden" /> },
            },
        ))
        .child(dom! {
            <div class="page-shell page-end py-6 space-y-10">
                <section data-testid="discover-artist-albums">
                    <div class="flex flex-wrap items-center justify-between gap-2">
                        {section_header(Kind::Album, ctx.prefs.text(Msg::Discography), count)}
                        {grab_quality_picker(ctx, &can_grab)}
                    </div>
                    {albums}
                </section>
            </div>
        })
        .into()
}
