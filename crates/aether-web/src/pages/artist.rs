//! `/artist?id=<uuid>`: one library artist (upstream `app/artist/[id]/page.tsx`, functional subset: hero with image,
//! name and album count; Play all and Shuffle; About; the discography as album cards).
//!
//! `GET /api/library/artists/{id}` carries every album with all its tracks, so Play all needs no further request
//! (upstream fetches each album). One fenced request per page instance.

use std::rc::Rc;

use vertigo::{Computed, DomElement, DomNode, Value, bind, dom, get_driver};

use super::album::{
    Hero, Loader, SMALL_BUTTON, edited_mark, hero, loading_view, page_message, play_buttons,
    retry_button, tint_scope,
};
use crate::api::library::{self, ArtistDetail, SimilarArtist};
use crate::components::{Card, Kind, media_card, media_grid, section_header};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::library_detail::{
    AlbumSort, DetailState, album_title, album_year, artist_name, artist_queue, bio_paragraphs,
    sorted_albums,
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
    let token = ctx.session.media_token();
    let name = artist_name(detail).to_owned();
    crate::breadcrumbs::set(
        ctx,
        Route::Artist {
            id: detail.artist.id.to_string(),
        },
        vec![crate::breadcrumbs::Crumb::name(&name, None)],
    );
    let image = detail
        .artist
        .cover_art
        .as_deref()
        .and_then(|art| cover_url(art, 600, token.as_deref()));
    let art = match image.clone() {
        Some(src) => {
            let alt = name.clone();
            dom! { <img alt={alt} decoding="async" data-testid="artist-image" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> }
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

    let sort = Value::new(AlbumSort::Year);
    let discography = sort.render_value(bind!(ctx, detail, token, |sort: AlbumSort| discography(
        &ctx,
        &detail,
        sort,
        token.as_deref()
    )));
    // Upstream plays the albums in the chosen order.
    let actions = sort.render_value(bind!(ctx, detail, name, reload, |sort: AlbumSort| {
        let queue = artist_queue(&detail, sort);
        dom! {
            <div class="flex items-center gap-4">
                {play_buttons(&ctx, &name, &queue, "artist-play", crate::player::QueueSource::Artist(detail.artist.id.to_string()))}
                {radio_button(&ctx, &detail)}
            </div>
        }
    }));
    let count = detail.albums.len() as i64;
    let sort_select = if detail.albums.len() > 1 {
        sort_select(ctx, &sort)
    } else {
        dom! { <span class="hidden" /> }
    };
    let title_extra = dom! {
        <div class="flex items-center gap-2 shrink-0">
            {edited_mark(ctx, detail.has_user_overrides)}
            {artist_editor(ctx, detail, reload.clone())}
            {crate::library_delete::button(ctx, &ctx.is_admin(), crate::library_delete::Item { kind: crate::library_delete::Kind::Artist, id: detail.artist.id.to_string(), title: name.clone() }, crate::library_delete::HERO_BUTTON)}
            {crate::kids_allow::chips(ctx, "artist", detail.artist.id)}
        </div>
    };
    let root = tint_scope(
        DomElement::new("div").attr_static("data-state", "ready"),
        image.as_deref(),
    );
    root.child(hero(
            ctx,
            Hero {
                art,
                eyebrow: Msg::ArtistEyebrow,
                eyebrow_dot: "bg-type-artist",
                title: name.clone(),
                meta,
                backdrop: image.clone(),
                title_extra,
            },
        ))
        .child(dom! {
        <div>
            <div class="page-shell py-4">{actions}</div>
            <div class="page-shell page-end space-y-10">
                {about}
                <section data-testid="artist-discography">
                    // A phone has no room for the heading and the select side by side: the
                    // select wraps below.
                    <div class="flex flex-wrap items-end justify-between gap-x-3">
                        <div class="min-w-60 flex-1">{section_header(Kind::Album, ctx.prefs.text(Msg::Discography), count)}</div>
                        {sort_select}
                    </div>
                    {discography}
                </section>
                {not_in_library(ctx, detail, token.as_deref(), &reload)}
                {similar_artists(ctx, &detail.similar_artists, token.as_deref())}
            </div>
        </div>
        })
        .into()
}

/// Upstream `Discography`'s sort select: year (newest) or date added (recent).
fn sort_select(ctx: &Ctx, sort: &Value<AlbumSort>) -> DomNode {
    let change = bind!(sort, |key: String| sort.set(AlbumSort::parse(&key)));
    let options: Vec<DomNode> = [(AlbumSort::Year, Msg::SortYearNewest), (AlbumSort::DateAdded, Msg::SortDateAdded)]
        .into_iter()
        .map(|(s, m)| {
            let selected = sort.to_computed().map(move |now| now == s);
            dom! { <option value={s.key()} selected={crate::ui::flag(selected)}>{ctx.prefs.text(m)}</option> }
        })
        .collect();
    dom! {
        <select data-testid="artist-sort" aria-label={ctx.prefs.text(Msg::SortDiscography)} on_change={change}
            class="mb-4 min-h-9 px-3 py-1.5 bg-white/5 border border-white/10 rounded-full text-white text-xs focus:outline-none focus:border-white/20 [&>option]:bg-(--bg-hover)">
            {..options}
        </select>
    }
}

/// Upstream `ArtistActionBar`'s radio button (library artists): the artist station.
fn radio_button(ctx: &Ctx, detail: &ArtistDetail) -> DomNode {
    if detail.albums.iter().all(|a| a.tracks.is_empty()) {
        return dom! { <span class="hidden" /> };
    }
    let loading: Value<Option<String>> = Value::new(None);
    let id = detail.artist.id.to_string();
    let start = bind!(ctx, loading, |_| super::radio::start_artist_radio(
        &ctx, &id, &loading
    ));
    let busy: Computed<bool> = loading.to_computed().map(|l| l.is_some());
    let label = ctx.prefs.text(Msg::ArtistRadio);
    dom! {
        <button type="button" data-testid="artist-radio" aria-label={label.clone()} title={label} on_click={start}
            disabled={crate::ui::flag(busy)}
            class="h-11 w-11 rounded-md bg-white/5 hover:bg-white/10 flex items-center justify-center text-[var(--text-secondary)] hover:text-white transition-all disabled:opacity-50">
            {icon("radio", "w-5 h-5")}
        </button>
    }
}

/// Upstream `SimilarArtists` ("Fans also like"): library artists link to their page; others are shown without a
/// link (there is no page here for an artist outside the library).
fn similar_artists(ctx: &Ctx, similar: &[SimilarArtist], token: Option<&str>) -> DomNode {
    if similar.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let locale = ctx.prefs.locale.to_computed();
    let cards: Vec<DomNode> = similar
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (owned, weight) = (s.owned_album_count, s.weight);
            let card = media_card(
                locale.clone(),
                Card {
                    href: if s.in_library { Route::Artist { id: s.id.clone() }.to_string() } else { String::new() },
                    covers: s.cover_art.as_deref().and_then(|art| cover_url(art, 300, token)).into_iter().collect(),
                    title: s.name.clone(),
                    subtitle: ctx.prefs.format(move |l| i18n::similar_artist_line(l, owned, weight)),
                    kind: Kind::Artist,
                    on_play: None,
                    index: i,
                },
            );
            let in_library = s.in_library.to_string();
            dom! { <div data-testid="similar-artist-card" data-in-library={in_library}>{card}</div> }
        })
        .collect();
    dom! {
        <section data-testid="artist-similar">
            {section_header_plain(ctx, Msg::FansAlsoLike)}
            {media_grid(cards)}
        </section>
    }
}

/// The discography grid in `sort` order.
/// The artist's MusicBrainz albums and EPs the library lacks (D-399), dimmed and without a page.
fn not_in_library(
    ctx: &Ctx,
    detail: &ArtistDetail,
    token: Option<&str>,
    reload: &Rc<dyn Fn()>,
) -> DomNode {
    if detail.available_albums.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let locale = ctx.prefs.locale.to_computed();
    let can_grab = grab_capability(ctx);
    let artist = detail.artist.name.clone();
    let cards: Vec<DomNode> = detail
        .available_albums
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let line = i18n::missing_album_line(a.year, &a.kind);
            let card = media_card(
                locale.clone(),
                Card {
                    href: String::new(),
                    covers: crate::pages::podcasts::image_url(a.cover_url.as_deref(), 300, token)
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
            let action = grab_action(ctx, &can_grab, &artist, &a.title, Some(reload.clone()));
            dom! {
                <div data-testid="artist-missing-album" data-rg={rg} class="flex flex-col gap-1">
                    <div class="opacity-55 grayscale hover:opacity-100 hover:grayscale-0 transition duration-200">{card}</div>
                    {action}
                </div>
            }
        })
        .collect();
    let count = detail.available_albums.len() as i64;
    dom! {
        <section data-testid="artist-not-in-library">
            <div class="flex flex-wrap items-center justify-between gap-2">
                {section_header(Kind::Album, ctx.prefs.text(Msg::ArtistNotInLibrary), count)}
                {grab_quality_picker(ctx, &can_grab)}
            </div>
            {media_grid(cards)}
        </section>
    }
}

/// Whether this caller may grab albums: only an admin with Soulseek downloads gets
/// `canAcquireSoulseek` (D-304). False until the server answers.
pub(crate) fn grab_capability(ctx: &Ctx) -> Value<bool> {
    let can_grab = Value::new(false);
    get_driver().spawn(bind!(ctx, can_grab, async move {
        if let Ok(cap) = ctx
            .client
            .get::<crate::api::soulseek::Capability>(crate::api::soulseek::PUBLIC_CONFIG_PATH)
            .await
        {
            can_grab.set(cap.soulseek);
        }
    }));
    can_grab
}

/// Where the chosen grab quality is kept (this browser, D-404).
const GRAB_QUALITY_KEY: &str = "aether.grabQuality";

fn grab_quality() -> crate::api::soulseek::GrabQuality {
    use crate::auth::Storage;
    crate::auth::BrowserStorage
        .get(GRAB_QUALITY_KEY)
        .map(|q| crate::api::soulseek::GrabQuality::parse(&q))
        .unwrap_or_default()
}

/// The grab quality choice (best, lossless only, MP3), kept in this browser; hidden without
/// the grab capability.
pub(crate) fn grab_quality_picker(ctx: &Ctx, can: &Value<bool>) -> DomNode {
    use crate::api::soulseek::GrabQuality;
    can.render_value(bind!(ctx, |can| {
        if !can {
            return dom! { <span class="hidden" /> };
        }
        let current = grab_quality();
        let options: Vec<DomNode> = GrabQuality::ALL
            .into_iter()
            .map(|q| {
                let msg = match q {
                    GrabQuality::Best => Msg::GrabQualityBest,
                    GrabQuality::Lossless => Msg::GrabQualityLossless,
                    GrabQuality::Mp3 => Msg::GrabQualityMp3,
                };
                let option = DomElement::new("option")
                    .attr("value", q.name())
                    .child(dom! { <span>{ctx.prefs.text(msg)}</span> });
                if q == current {
                    option.attr("selected", "selected").into()
                } else {
                    option.into()
                }
            })
            .collect();
        let on_change = |value: String| {
            use crate::auth::Storage;
            crate::auth::BrowserStorage.set(GRAB_QUALITY_KEY, GrabQuality::parse(&value).name());
        };
        dom! {
            <label class="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
                {ctx.prefs.text(Msg::GrabQuality)}
                <select data-testid="grab-quality" on_change={on_change}
                    class="rounded-md border border-white/15 bg-(--bg-hover) px-2 py-1 text-xs text-white focus-visible:ring-2 focus-visible:ring-brand/60">
                    {..options}
                </select>
            </label>
        }
    }))
}

/// The "Download" button of a missing album (D-401) or song (D-404) and the grab's answer
/// after it. Without a `label`, the icon-only button of a track row.
pub(crate) fn grab_action(
    ctx: &Ctx,
    can: &Value<bool>,
    artist: &str,
    album: &str,
    on_done: Option<Rc<dyn Fn()>>,
) -> DomNode {
    let request = crate::api::soulseek::GrabRequest {
        artist: artist.to_owned(),
        album: album.to_owned(),
        track: None,
    };
    grab_button(ctx, can, request, Some(Msg::ArtistGrab), on_done)
}

/// Runs `reload` once the downloads settled, and again later: the library takes the new files
/// in shortly after they land.
fn reload_after_import(reload: Rc<dyn Fn()>) {
    get_driver().spawn(async move {
        for wait in [3_000, 30_000] {
            get_driver().sleep(wait).await;
            reload();
        }
    });
}

pub(crate) fn grab_button(
    ctx: &Ctx,
    can: &Value<bool>,
    request: crate::api::soulseek::GrabRequest,
    label: Option<Msg>,
    on_done: Option<Rc<dyn Fn()>>,
) -> DomNode {
    use crate::api::soulseek::{Grab, grab, grab_status};
    // `None`: not asked yet; `Some(None)`: the POST is out.
    let state: Value<Option<Option<Grab>>> = Value::new(None);
    can.render_value(bind!(ctx, state, request, on_done, |can| {
        if !can {
            return dom! { <span class="hidden" /> };
        }
        state.render_value(bind!(ctx, state, request, on_done, |now| {
            let note = |msg: Computed<String>| dom! {
                <p data-testid="artist-grab-state" class="px-1 text-xs text-white/60">{msg}</p>
            };
            match now {
                None => {
                    let start = bind!(ctx, state, request, on_done, |_| {
                        state.set(Some(None));
                        get_driver().spawn(bind!(ctx, state, request, on_done, async move {
                            let Ok(id) = grab(&ctx.client, &request, grab_quality()).await else {
                                state.set(Some(Some(Grab::Failed)));
                                return;
                            };
                            // A search runs up to 30 s (2 s apart), then the files download:
                            // followed 5 s apart until all settled, within the server's 6 h.
                            let (mut searching, mut searches) = (true, 0);
                            loop {
                                if searching && searches == 40 {
                                    return state.set(Some(Some(Grab::Failed)));
                                }
                                searches += 1;
                                get_driver().sleep(if searching { 2000 } else { 5000 }).await;
                                match grab_status(&ctx.client, &id).await {
                                    Ok(Grab::Searching) => {}
                                    Ok(g @ Grab::Queued { pending: 1.., .. }) => {
                                        searching = false;
                                        state.set(Some(Some(g)));
                                    }
                                    Ok(end) => {
                                        let settled = matches!(end, Grab::Queued { done: 1.., .. });
                                        state.set(Some(Some(end)));
                                        if let (true, Some(reload)) = (settled, on_done.clone()) {
                                            reload_after_import(reload);
                                        }
                                        return;
                                    }
                                    // Expired or unreachable: the last answer stays shown.
                                    Err(_) if !searching => return,
                                    Err(_) => return state.set(Some(Some(Grab::Failed))),
                                }
                            }
                        }));
                    });
                    if let Some(label) = label {
                        dom! {
                            <button type="button" data-testid="artist-grab" on_click={start}
                                class="self-start rounded-full border border-white/15 px-3 py-1 text-xs hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-brand/60">
                                {ctx.prefs.text(label)}
                            </button>
                        }
                    } else {
                        dom! {
                            <button type="button" data-testid="track-grab" on_click={start}
                                title={ctx.prefs.text(Msg::GrabTrack)} aria-label={ctx.prefs.text(Msg::GrabTrack)}
                                class="rounded-full p-1.5 text-[var(--text-secondary)] hover:text-white hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-brand/60">
                                {icon("download", "w-4 h-4")}
                            </button>
                        }
                    }
                }
                Some(None | Some(Grab::Searching)) => note(ctx.prefs.text(Msg::ArtistGrabSearching)),
                Some(Some(Grab::Queued { files, done, failed, pending, .. })) => note(
                    ctx.prefs
                        .locale
                        .to_computed()
                        .map(move |l| i18n::grab_progress(l, files, done, failed, pending)),
                ),
                Some(Some(Grab::NotFound)) => note(ctx.prefs.text(Msg::ArtistGrabNotFound)),
                Some(Some(Grab::Failed)) => note(ctx.prefs.text(Msg::ArtistGrabFailed)),
            }
        }))
    }))
}

fn discography(ctx: &Ctx, detail: &ArtistDetail, sort: AlbumSort, token: Option<&str>) -> DomNode {
    let ordered = sorted_albums(detail, sort);
    if ordered.is_empty() {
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
                        covers: cover_url(
                            a.album.cover_art.as_deref().unwrap_or_default(),
                            300,
                            token,
                        )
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
