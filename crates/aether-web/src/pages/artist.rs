//! `/artist?id=<uuid>`: one library artist (upstream `app/artist/[id]/page.tsx`, functional subset: hero with image,
//! name and album count; Play all and Shuffle; About; the discography as album cards).
//!
//! `GET /api/library/artists/{id}` carries every album with all its tracks, so Play all needs no further request
//! (upstream fetches each album). One fenced request per page instance.

use std::rc::Rc;

use vertigo::{DomNode, bind, dom, get_driver};

use super::album::{
    Loader, SMALL_BUTTON, hero, loading_view, page_message, play_buttons, retry_button,
};
use crate::api::library::{self, ArtistDetail};
use crate::components::{Card, Kind, media_card, media_grid, section_header};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::library_detail::{
    DetailState, album_title, album_year, artist_name, artist_queue, bio_paragraphs, newest_first,
};
use crate::player::queue_item;
use crate::route::Route;
use crate::ui::{Ctx, cover_url};

/// `/artist?id=<id>`.
pub fn render(ctx: &Ctx, id: String) -> DomNode {
    let loader: Loader<ArtistDetail> = Loader::new();
    let load = {
        let (ctx, id, loader) = (ctx.clone(), id.clone(), loader.clone());
        Rc::new(move || {
            let (client, id) = (ctx.client.clone(), id.clone());
            loader.start(async move { library::artist(&client, &id).await });
        })
    };
    get_driver().spawn(bind!(load, async move { load() }));

    let body = loader.state.render_value(bind!(ctx, loader, load, |s: DetailState<ArtistDetail>| match s {
        DetailState::Loading => loading_view(),
        DetailState::Missing => page_message(
            &ctx,
            "missing",
            Msg::ArtistNotFound,
            Msg::ArtistGone,
            dom! { <a class={SMALL_BUTTON} href={Route::Artists.to_string()}>{ctx.prefs.text(Msg::TabArtists)}</a> },
        ),
        DetailState::Failed(message) => {
            let again = bind!(loader, load, || {
                loader.state.set(DetailState::Loading);
                load();
            });
            page_message(&ctx, "error", Msg::ArtistLoadFailed, Msg::ServerNoAnswer, retry_button(&ctx, message, again))
        }
        DetailState::Ready(detail) => artist_body(&ctx, &detail, load.clone()),
    }));
    loader.root("artist-page").child(body).into()
}

fn artist_body(ctx: &Ctx, detail: &Rc<ArtistDetail>, reload: Rc<dyn Fn()>) -> DomNode {
    let token = ctx.session.current_token();
    let name = artist_name(detail).to_owned();
    let image = detail
        .artist
        .cover_art
        .as_deref()
        .and_then(|art| cover_url(art, 600, token.as_deref()));
    let art = match image {
        Some(src) => {
            let alt = name.clone();
            dom! { <img alt={alt} decoding="async" data-testid="artist-image" class="absolute inset-0 w-full h-full object-cover" src={src} /> }
        }
        None => icon("user", "w-14 h-14 text-[var(--text-muted)]"),
    };
    let art = dom! {
        <div class="relative flex items-center justify-center w-[160px] h-[160px] md:w-[220px] md:h-[220px] bg-(--bg-hover) rounded-full shrink-0 overflow-hidden shadow-[0_8px_24px_rgba(0,0,0,0.35)]">
            {art}
        </div>
    };
    let albums = detail.albums.len() as i64;
    let meta = dom! {
        <p class="text-sm text-[var(--text-secondary)]" data-testid="artist-facts">{ctx.prefs.format(move |l| i18n::album_count(l, albums))}</p>
    };

    let about = match detail.bio.as_deref().map(bio_paragraphs) {
        Some(paragraphs) if !paragraphs.is_empty() => {
            // Text nodes: whatever the stored text contains is shown, never interpreted as markup.
            let paragraphs: Vec<DomNode> = paragraphs
                .into_iter()
                .map(|p| dom! { <p>{p}</p> })
                .collect();
            dom! {
                <section data-testid="artist-about">
                    {section_header_plain(ctx, Msg::ArtistAbout)}
                    <div class="bg-[var(--bg-tertiary)] rounded-md p-4 space-y-3 text-sm md:text-base leading-relaxed text-[var(--text-secondary)] break-words">
                        {..paragraphs}
                    </div>
                </section>
            }
        }
        _ => dom! { <span class="hidden" /> },
    };

    let ordered = newest_first(detail);
    let discography = if ordered.is_empty() {
        dom! { <p class="text-sm text-[var(--text-muted)]" data-testid="artist-no-albums">{ctx.prefs.text(Msg::ArtistNoAlbums)}</p> }
    } else {
        let locale = ctx.prefs.locale.to_computed();
        let cards: Vec<DomNode> = ordered
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let queue: Vec<_> = a.tracks.iter().map(queue_item).collect();
                let on_play: Option<Rc<dyn Fn()>> = (!queue.is_empty()).then(|| {
                    let ctx = ctx.clone();
                    Rc::new(move || ctx.player.play_queue(queue.clone(), 0)) as Rc<dyn Fn()>
                });
                let (year, tracks) = (album_year(&a.album), a.album.track_count);
                let card = media_card(
                    locale.clone(),
                    Card {
                        href: Route::Album {
                            id: a.album.id.to_string(),
                        }
                        .to_string(),
                        covers: cover_url(&a.album.cover_art, 300, token.as_deref())
                            .into_iter()
                            .collect(),
                        title: album_title(&a.album).to_owned(),
                        subtitle: ctx
                            .prefs
                            .format(move |l| i18n::album_card_line(l, year, tracks)),
                        kind: Kind::Album,
                        on_play,
                        index: i,
                    },
                );
                dom! { <div data-testid="artist-album-card">{card}</div> }
            })
            .collect();
        media_grid(cards)
    };

    let queue = artist_queue(detail);
    dom! {
        <div data-state="ready">
            {hero(art, Msg::ArtistEyebrow, "bg-type-artist", ctx, name.clone(), meta)}
            <div class="page-shell py-4 flex items-center gap-4">{play_buttons(ctx, &name, &queue, "artist-play", crate::player::QueueSource::Artist(detail.artist.id.to_string()))}{artist_editor(ctx, detail, reload)}</div>
            <div class="page-shell page-end space-y-10">
                {about}
                <section data-testid="artist-discography">
                    {section_header(Kind::Album, ctx.prefs.text(Msg::Discography), albums)}
                    {discography}
                </section>
            </div>
        </div>
    }
}

/// The administrator's metadata pencil for this artist (upstream `MetadataEditor type="artist"`).
fn artist_editor(ctx: &Ctx, detail: &ArtistDetail, reload: Rc<dyn Fn()>) -> DomNode {
    use crate::metadata_editor::{self as editor, Editor, Form};
    let artist = &detail.artist;
    let shown_name = detail
        .display_name
        .clone()
        .unwrap_or_else(|| artist.name.clone());
    crate::metadata_editor::button(
        ctx,
        Editor {
            kind: editor::Kind::Artist,
            id: artist.id.to_string(),
            shown: Form {
                name: shown_name.clone(),
                bio: detail.bio.clone().unwrap_or_default(),
                genres: detail.genres.join(", "),
                mbid: artist.mbid.clone().unwrap_or_default(),
                ..Form::default()
            },
            original_name: (detail.display_name.is_some() && shown_name != artist.name)
                .then(|| artist.name.clone()),
            original_year: None,
            has_overrides: detail.has_user_overrides,
            saved: reload,
        },
    )
}

/// A section header without a count (upstream `SectionHeader type="artist"`).
fn section_header_plain(ctx: &Ctx, title: Msg) -> DomNode {
    dom! {
        <div class="flex items-center gap-3 mb-4">
            <span aria-hidden="true" class="w-1 rounded-full shrink-0 h-7 bg-type-artist"></span>
            <h2 class="font-bold tracking-tight text-white text-xl">{ctx.prefs.text(title)}</h2>
            <span class="flex-1 border-t border-white/10"></span>
        </div>
    }
}
