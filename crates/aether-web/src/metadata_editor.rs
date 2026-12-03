//! Upstream `components/MetadataEditor.tsx`: an administrator's pencil on the album and artist pages that
//! opens a dialog to correct the name/title, year, biography, genres, image and MusicBrainz id, and to
//! restore the original values. The server (`PUT /enrichment/{kind}/{id}/metadata`, `POST .../reset`)
//! validates and stores the overrides; the original tags stay untouched.
//!
//! Only the fields the person changed are sent (upstream `changedFields`): the form starts from what the
//! page shows, so sending all of it would turn every shown value into an override.

use std::rc::Rc;

use serde_json::{Map, Value as Json, json};
use vertigo::{Computed, DomNode, KeyDownEvent, Value, bind, dom, get_driver, transaction};

use crate::api::client::load;
use crate::i18n::{Msg, UiError};
use crate::icons::icon;
use crate::ui::{Ctx, flag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Artist,
    Album,
}

impl Kind {
    fn segment(self) -> &'static str {
        match self {
            Kind::Artist => "artists",
            Kind::Album => "albums",
        }
    }

    /// The JSON keys of the name, image and MusicBrainz fields (an album's id is its release group's).
    fn keys(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::Artist => ("name", "heroUrl", "mbid"),
            Kind::Album => ("title", "coverUrl", "rgMbid"),
        }
    }
}

pub fn save_path(kind: Kind, id: &str) -> String {
    format!("/api/enrichment/{}/{id}/metadata", kind.segment())
}

pub fn reset_path(kind: Kind, id: &str) -> String {
    format!("/api/enrichment/{}/{id}/reset", kind.segment())
}

/// The form as text boxes. `year` and `bio` are used by one kind each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub year: String,
    pub bio: String,
    /// Comma separated.
    pub genres: String,
    pub image_url: String,
    pub mbid: String,
}

fn genre_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(str::to_owned)
        .collect()
}

/// An empty year box clears the override (null); anything else must be a year 1-9999 (the server's rule).
fn year_value(text: &str) -> Result<Json, Msg> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Json::Null);
    }
    match text.parse::<i32>() {
        Ok(y) if (1..=9999).contains(&y) => Ok(json!(y)),
        _ => Err(Msg::MetaYearInvalid),
    }
}

/// What the person changed, as the request body. Text is compared trimmed; a cleared text sends `null`
/// (the override goes, the original shows again); genres compare as lists.
pub fn changes(kind: Kind, before: &Form, after: &Form) -> Result<Map<String, Json>, Msg> {
    let (name_key, image_key, mbid_key) = kind.keys();
    let mut out = Map::new();
    let mut text = |key: &str, a: &str, b: &str| {
        let (a, b) = (a.trim(), b.trim());
        if a != b {
            out.insert(
                key.to_owned(),
                if b.is_empty() { Json::Null } else { json!(b) },
            );
        }
    };
    text(name_key, &before.name, &after.name);
    text(image_key, &before.image_url, &after.image_url);
    if kind == Kind::Artist {
        text("bio", &before.bio, &after.bio);
    }
    // An emptied MusicBrainz box is no change: the server keeps the id it has.
    let (a, b) = (before.mbid.trim(), after.mbid.trim());
    if a != b && !b.is_empty() {
        out.insert(mbid_key.to_owned(), json!(b));
    }
    if kind == Kind::Album && before.year.trim() != after.year.trim() {
        out.insert("year".to_owned(), year_value(&after.year)?);
    }
    let (ga, gb) = (genre_list(&before.genres), genre_list(&after.genres));
    if ga != gb {
        out.insert("genres".to_owned(), json!(gb));
    }
    Ok(out)
}

/// Whether the signed-in account may edit (admins; the server checks too).
pub fn can_edit(ctx: &Ctx) -> Computed<bool> {
    let me = load(bind!(ctx, async move {
        ctx.client
            .get::<aether_api_types::auth::MeResponse>("/api/auth/me")
            .await
    }));
    me.map(|state| matches!(state, vertigo::Resource::Ready(me) if crate::auth::is_admin(&me)))
}

/// What a page hands the editor: the item, the values it shows, the originals behind overrides (shown under
/// the boxes) and what to do after a save or restore (re-read the page).
pub struct Editor {
    pub kind: Kind,
    pub id: String,
    pub shown: Form,
    pub original_name: Option<String>,
    pub original_year: Option<String>,
    pub has_overrides: bool,
    pub saved: Rc<dyn Fn()>,
}

const INPUT: &str = "w-full px-3 py-2 bg-white/5 border border-white/10 rounded-lg text-white placeholder:text-[var(--text-muted)] focus:outline-none focus:ring-2 focus:ring-brand/30";
const LABEL: &str = "block text-sm font-medium text-[var(--text-primary)] mb-1.5";

/// The pencil (nothing for a non-admin) and its dialog.
pub fn button(ctx: &Ctx, editor: Editor) -> DomNode {
    let allowed = can_edit(ctx);
    let editor = Rc::new(editor);
    allowed.render_value(bind!(ctx, editor, |allowed: bool| {
        if !allowed {
            return dom! { <span class="hidden" /> };
        }
        let open = Value::new(false);
        let show = bind!(open, |_| open.set(true));
        let label = ctx.prefs.text(match editor.kind {
            Kind::Artist => Msg::MetaEditArtist,
            Kind::Album => Msg::MetaEditAlbum,
        });
        let dialog = open.render_value(bind!(ctx, editor, open, |shown: bool| {
            if shown {
                dialog(&ctx, &editor, open.clone())
            } else {
                dom! { <span class="hidden" /> }
            }
        }));
        dom! {
            <div class="contents">
                <button type="button" data-testid="metadata-edit" title={label.clone()} aria-label={label} on_click={show}
                    class="h-11 w-11 rounded-full hover:bg-white/10 flex items-center justify-center text-[var(--text-secondary)] hover:text-white transition-all">
                    {icon("pencil", "w-5 h-5")}
                </button>
                {dialog}
            </div>
        }
    }))
}

fn field(
    label: Msg,
    ctx: &Ctx,
    id: &'static str,
    value: Value<String>,
    original: Option<String>,
) -> DomNode {
    let hint = match original {
        Some(o) => {
            let text = ctx.prefs.format(move |l| crate::i18n::meta_original(l, &o));
            dom! { <p class="mt-1 text-xs text-[var(--text-muted)]" data-testid="metadata-original">{text}</p> }
        }
        None => dom! { <span class="hidden" /> },
    };
    let set = bind!(value, |v: String| value.set(v));
    dom! {
        <div>
            <label for={id} class={LABEL}>{ctx.prefs.text(label)}</label>
            <input id={id} type="text" class={INPUT} value={value.to_computed()} on_input={set} />
            {hint}
        </div>
    }
}

fn dialog(ctx: &Ctx, editor: &Rc<Editor>, open: Value<bool>) -> DomNode {
    let t = |m: Msg| ctx.prefs.text(m);
    let s = &editor.shown;
    let (name, year, bio, genres, image, mbid) = (
        Value::new(s.name.clone()),
        Value::new(s.year.clone()),
        Value::new(s.bio.clone()),
        Value::new(s.genres.clone()),
        Value::new(s.image_url.clone()),
        Value::new(s.mbid.clone()),
    );
    let busy = Value::new(false);
    let confirm_reset = Value::new(false);
    let error: Value<Option<UiError>> = Value::new(None);
    let close = bind!(open, |_| open.set(false));
    let form = {
        let (name, year, bio, genres, image, mbid) = (
            name.clone(),
            year.clone(),
            bio.clone(),
            genres.clone(),
            image.clone(),
            mbid.clone(),
        );
        move || {
            transaction(|c| Form {
                name: name.get(c),
                year: year.get(c),
                bio: bio.get(c),
                genres: genres.get(c),
                image_url: image.get(c),
                mbid: mbid.get(c),
            })
        }
    };
    let save = bind!(ctx, editor, open, busy, error, |_| {
        if transaction(|c| busy.get(c)) {
            return;
        }
        let body = match changes(editor.kind, &editor.shown, &form()) {
            Ok(body) => body,
            Err(msg) => {
                error.set(Some(UiError::Msg(msg)));
                return;
            }
        };
        if body.is_empty() {
            open.set(false);
            return;
        }
        busy.set(true);
        error.set(None);
        get_driver().spawn(bind!(ctx, editor, open, busy, error, async move {
            let answer = ctx
                .client
                .put::<_, Json>(&save_path(editor.kind, &editor.id), &Json::Object(body))
                .await;
            busy.set(false);
            match answer {
                Ok(_) => {
                    open.set(false);
                    ctx.notify(ctx.prefs.now(Msg::MetaSaved));
                    (editor.saved)();
                }
                Err(err) => error.set(Some(UiError::Server(err.message))),
            }
        }));
    });
    let reset = bind!(ctx, editor, open, busy, error, confirm_reset, |_| {
        if !transaction(|c| confirm_reset.get(c)) {
            confirm_reset.set(true);
            return;
        }
        if transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        error.set(None);
        get_driver().spawn(bind!(ctx, editor, open, busy, error, async move {
            let answer = ctx
                .client
                .post_empty::<Json>(&reset_path(editor.kind, &editor.id))
                .await;
            busy.set(false);
            match answer {
                Ok(_) => {
                    open.set(false);
                    ctx.notify(ctx.prefs.now(Msg::MetaRestored));
                    (editor.saved)();
                }
                Err(err) => error.set(Some(UiError::Server(err.message))),
            }
        }));
    });
    let reset_button = if editor.has_overrides {
        let label = {
            let locale = ctx.prefs.locale.clone();
            Computed::from(bind!(confirm_reset, |c| {
                let m = if confirm_reset.get(c) {
                    Msg::MetaConfirmRestore
                } else {
                    Msg::MetaRestore
                };
                m.text(locale.get(c)).to_owned()
            }))
        };
        dom! {
            <button type="button" data-testid="metadata-reset" disabled={flag(busy.to_computed())} on_click={reset}
                class="mr-auto rounded-lg px-4 min-h-11 text-sm font-medium text-danger-light hover:bg-danger/10 disabled:opacity-50">{label}</button>
        }
    } else {
        dom! { <span class="mr-auto" /> }
    };
    let error_view = error.render_value(bind!(ctx, |e| match e {
        Some(e) => dom! { <p role="alert" class="text-sm text-danger-light">{ctx.prefs.format(move |l| e.text(l))}</p> },
        None => dom! { <span class="hidden" /> },
    }));
    let (title, name_label, image_label, mbid_label) = match editor.kind {
        Kind::Artist => (
            Msg::MetaEditArtist,
            Msg::MetaArtistName,
            Msg::MetaImageUrl,
            Msg::MetaMbid,
        ),
        Kind::Album => (
            Msg::MetaEditAlbum,
            Msg::MetaAlbumTitle,
            Msg::MetaCoverUrl,
            Msg::MetaRgMbid,
        ),
    };
    let kind_fields = match editor.kind {
        Kind::Artist => {
            let set = bind!(bio, |v: String| bio.set(v));
            dom! {
                <div>
                    <label for="metadata-bio" class={LABEL}>{t(Msg::MetaBio)}</label>
                    <textarea id="metadata-bio" rows="6" class={format!("{INPUT} resize-y")} value={bio.to_computed()} on_input={set}></textarea>
                </div>
            }
        }
        Kind::Album => field(
            Msg::MetaYear,
            ctx,
            "metadata-year",
            year.clone(),
            editor.original_year.clone(),
        ),
    };
    let escape = bind!(open, |e: KeyDownEvent| {
        if e.key == "Escape" {
            open.set(false);
            return true;
        }
        false
    });
    dom! {
        <div class="fixed inset-0 z-(--z-modal) flex items-center justify-center bg-black/80 p-4" on_key_down={escape}>
            <div role="dialog" aria-modal="true" aria-labelledby="metadata-editor-title" data-testid="metadata-dialog"
                class="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-lg border border-white/10 bg-(--bg-secondary)">
                <div class="flex items-center justify-between border-b border-white/10 p-5">
                    <h2 id="metadata-editor-title" class="text-xl font-bold text-white">{t(title)}</h2>
                    <button type="button" aria-label={t(Msg::Close)} on_click={close.clone()} class="rounded-full p-2 hover:bg-white/10">
                        {icon("x", "h-5 w-5 text-white")}
                    </button>
                </div>
                <div class="flex-1 space-y-4 overflow-y-auto p-5">
                    {field(name_label, ctx, "metadata-name", name, editor.original_name.clone())}
                    {kind_fields}
                    <div>
                        {field(Msg::IdentFieldGenres, ctx, "metadata-genres", genres, None)}
                        <p class="mt-1 text-xs text-[var(--text-muted)]">{t(Msg::MetaGenresHint)}</p>
                    </div>
                    {field(image_label, ctx, "metadata-image", image, None)}
                    {field(mbid_label, ctx, "metadata-mbid", mbid, None)}
                    {error_view}
                </div>
                <div class="flex flex-wrap items-center justify-end gap-2 border-t border-white/10 p-4">
                    {reset_button}
                    <button type="button" on_click={close} class="rounded-lg px-4 min-h-11 text-sm font-medium text-[var(--text-secondary)] hover:bg-white/5 hover:text-white">{t(Msg::Cancel)}</button>
                    <button type="button" data-testid="metadata-save" disabled={flag(busy.to_computed())} on_click={save}
                        class="rounded-lg bg-brand px-5 min-h-11 text-sm font-semibold text-black hover:bg-brand-hover disabled:opacity-50">{t(Msg::MetaSave)}</button>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        Form {
            name: "Album".into(),
            year: "1999".into(),
            bio: String::new(),
            genres: "Rock, Jazz".into(),
            image_url: String::new(),
            mbid: String::new(),
        }
    }

    #[test]
    fn nothing_changed_sends_nothing_even_with_spacing() {
        let mut after = form();
        after.name = " Album ".into();
        after.genres = "Rock,Jazz , ".into();
        assert!(changes(Kind::Album, &form(), &after).unwrap().is_empty());
    }

    #[test]
    fn only_changed_fields_go_with_the_kind_s_keys() {
        let mut after = form();
        after.name = "Other".into();
        after.year = String::new();
        after.image_url = "https://example.org/c.jpg".into();
        after.mbid = "0b1c2d3e-0000-4000-8000-000000000000".into();
        let body = changes(Kind::Album, &form(), &after).unwrap();
        assert_eq!(
            Json::Object(body),
            json!({"title": "Other", "year": null, "coverUrl": "https://example.org/c.jpg",
                   "rgMbid": "0b1c2d3e-0000-4000-8000-000000000000"})
        );
        let artist = changes(
            Kind::Artist,
            &form(),
            &Form {
                bio: "Bio".into(),
                name: String::new(),
                ..form()
            },
        )
        .unwrap();
        assert_eq!(Json::Object(artist), json!({"name": null, "bio": "Bio"}));
    }

    #[test]
    fn genres_compare_as_lists_and_a_bad_year_is_refused() {
        let after = Form {
            genres: "Jazz, Rock".into(),
            ..form()
        };
        assert_eq!(
            Json::Object(changes(Kind::Album, &form(), &after).unwrap()),
            json!({"genres": ["Jazz", "Rock"]})
        );
        for bad in ["0", "10000", "199x"] {
            let after = Form {
                year: bad.into(),
                ..form()
            };
            assert_eq!(
                changes(Kind::Album, &form(), &after),
                Err(Msg::MetaYearInvalid)
            );
        }
        // The year box belongs to albums only.
        let after = Form {
            year: "abc".into(),
            ..form()
        };
        assert!(changes(Kind::Artist, &form(), &after).unwrap().is_empty());
    }

    #[test]
    fn an_emptied_musicbrainz_box_is_no_change() {
        let before = Form {
            mbid: "0b1c2d3e-0000-4000-8000-000000000000".into(),
            ..form()
        };
        assert!(changes(Kind::Artist, &before, &form()).unwrap().is_empty());
        assert_eq!(
            save_path(Kind::Artist, "a"),
            "/api/enrichment/artists/a/metadata"
        );
        assert_eq!(
            reset_path(Kind::Album, "b"),
            "/api/enrichment/albums/b/reset"
        );
    }
}
