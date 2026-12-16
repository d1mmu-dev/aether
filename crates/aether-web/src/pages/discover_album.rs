//! `/album?mbid=<release group uuid>` (D-406): a MusicBrainz album, library or not, with its
//! tracklist. Each song and the whole album have Soulseek's Download button (admin with Soulseek
//! downloads only); a held album links to its library page.

use std::rc::Rc;

use vertigo::{DomElement, DomNode, bind, dom, get_driver};

use super::album::{
    Hero, Loader, SMALL_BUTTON, hero, loading_view, missing_row, page_message, retry_button,
};
use super::artist::{grab_button, grab_capability, grab_quality_picker};
use crate::api::discover::{self, Album};
use crate::api::soulseek::GrabRequest;
use crate::breadcrumbs::{self, Crumb};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::library_detail::DetailState;
use crate::route::Route;
use crate::ui::Ctx;

pub fn render(ctx: &Ctx, mbid: String) -> DomNode {
    let loader: Loader<Album> = Loader::new();
    let load = {
        let (ctx, mbid, loader) = (ctx.clone(), mbid.clone(), loader.clone());
        Rc::new(move || {
            let (client, mbid) = (ctx.client.clone(), mbid.clone());
            loader.start(async move { discover::album(&client, &mbid).await });
        })
    };
    get_driver().spawn(bind!(load, async move { load() }));
    let body = loader.state.render_value(bind!(ctx, loader, load, mbid, |s: DetailState<Album>| match s {
        DetailState::Loading => loading_view(),
        DetailState::Missing => page_message(
            &ctx,
            "missing",
            Msg::AlbumNotFound,
            Msg::AlbumGone,
            dom! { <a class={SMALL_BUTTON} href={Route::Search.to_string()}>{ctx.prefs.text(Msg::NavSearch)}</a> },
        ),
        DetailState::Failed(message) => {
            let again = bind!(loader, load, || {
                loader.state.set(DetailState::Loading);
                load();
            });
            page_message(&ctx, "error", Msg::AlbumLoadFailed, Msg::ServerNoAnswer, retry_button(&ctx, message, again))
        }
        DetailState::Ready(album) => body(&ctx, &mbid, &album, load.clone()),
    }));
    loader.root("discover-album-page").child(body).into()
}

/// Where the album's artist opens: the library page when held, else its discovery page.
fn artist_route(a: &discover::AlbumArtist) -> Route {
    match &a.library_id {
        Some(id) => Route::Artist { id: id.clone() },
        None => Route::DiscoverArtist {
            mbid: a.mbid.clone(),
        },
    }
}

fn body(ctx: &Ctx, mbid: &str, album: &Rc<Album>, reload: Rc<dyn Fn()>) -> DomNode {
    let mut crumbs = Vec::new();
    if let Some(a) = &album.artist {
        crumbs.push(Crumb::name(&a.name, Some(artist_route(a))));
    }
    crumbs.push(Crumb::name(&album.title, None));
    breadcrumbs::set(
        ctx,
        Route::DiscoverAlbum {
            mbid: mbid.to_owned(),
        },
        crumbs,
    );

    let token = ctx.session.media_token();
    let cover = match crate::pages::podcasts::image_url(
        album.cover_url.as_deref(),
        300,
        token.as_deref(),
    ) {
        Some(src) => {
            let alt = album.title.clone();
            dom! { <img alt={alt} decoding="async" class="absolute inset-0 w-full h-full object-cover" src={src} /> }
        }
        None => icon("music", "w-14 h-14 text-[var(--text-muted)]"),
    };
    let art = dom! {
        <div class="relative flex items-center justify-center w-[160px] h-[160px] md:w-[220px] md:h-[220px] bg-(--bg-hover) rounded-lg shrink-0 overflow-hidden shadow-[0_8px_24px_rgba(0,0,0,0.35)]">
            {icon("music", "w-14 h-14 text-[var(--text-muted)]")}
            {cover}
        </div>
    };
    let who = match &album.artist {
        Some(a) => {
            let href = artist_route(a).to_string();
            let name = if album.credit.is_empty() {
                a.name.clone()
            } else {
                album.credit.clone()
            };
            dom! { <a class="font-medium text-white hover:underline" data-testid="discover-album-artist" href={href}>{name}</a> }
        }
        None => dom! { <span>{album.credit.clone()}</span> },
    };
    let facts = i18n::missing_album_line(album.year, album.kind.as_deref().unwrap_or_default());
    let library_link = match &album.library_album_id {
        Some(id) => {
            let href = Route::Album { id: id.clone() }.to_string();
            dom! { <a data-testid="discover-album-library" class={SMALL_BUTTON} href={href}>{ctx.prefs.text(Msg::DiscoverInLibrary)}</a> }
        }
        None => dom! { <span class="hidden" /> },
    };
    let meta = dom! {
        <div class="flex flex-col gap-3 items-start">
            <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-[var(--text-secondary)]">
                {who}
                <span data-testid="discover-album-facts">{facts}</span>
            </div>
            {library_link}
        </div>
    };

    // The Soulseek search names the lead artist: a joined credit finds fewer folders.
    let artist = album
        .artist
        .as_ref()
        .map_or_else(|| album.credit.clone(), |a| a.name.clone());
    let can_grab = grab_capability(ctx);
    let discs = album.tracks.iter().map(|t| t.disc).max().unwrap_or(1);
    let mut rows: Vec<DomNode> = Vec::new();
    let mut disc = 0;
    for t in &album.tracks {
        if discs > 1 && t.disc != disc {
            disc = t.disc;
            let n = disc;
            let label = ctx.prefs.format(move |l| i18n::disc_label(l, n, None));
            rows.push(dom! {
                <h2 data-testid="album-disc" class="flex items-center gap-2 pt-4 pb-1 px-1 text-sm font-semibold text-[var(--text-secondary)]">
                    {icon("library", "w-4 h-4")}
                    {label}
                </h2>
            });
        }
        let request = GrabRequest {
            artist: artist.clone(),
            album: album.title.clone(),
            track: Some(t.title.clone()),
        };
        rows.push(missing_row(
            ctx,
            t,
            grab_button(ctx, &can_grab, request, None, Some(reload.clone())),
        ));
    }
    let list = if rows.is_empty() {
        dom! { <p class="t-meta" data-testid="discover-album-no-tracks">{ctx.prefs.text(Msg::DiscoverNoTracks)}</p> }
    } else {
        dom! { <div class="space-y-2" data-testid="discover-album-tracks">{..rows}</div> }
    };
    let request = GrabRequest {
        artist,
        album: album.title.clone(),
        track: None,
    };
    DomElement::new("div")
        .attr_static("data-state", "ready")
        .child(hero(
            ctx,
            Hero {
                art,
                eyebrow: Msg::AlbumEyebrow,
                eyebrow_dot: "bg-type-album",
                title: album.title.clone(),
                meta,
                backdrop: None,
                title_extra: dom! { <span class="hidden" /> },
            },
        ))
        .child(dom! {
            <div class="page-shell page-end py-6 space-y-6">
                <div data-testid="album-grab" class="flex flex-wrap items-center gap-3">
                    {grab_button(ctx, &can_grab, request, Some(Msg::GrabAlbum), Some(reload.clone()))}
                    {grab_quality_picker(ctx, &can_grab)}
                </div>
                {list}
            </div>
        })
        .into()
}
