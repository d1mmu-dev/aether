//! Favourites (aether): the heart button. The server keeps one fixed playlist per profile
//! (`GET /api/favorites` answers its id and track ids); the heart adds to and removes from it
//! through the playlist item routes. Loaded with the sidebar's playlists, so every playlist
//! change (here or on the playlist page) reloads it.

use std::collections::BTreeSet;
use std::rc::Rc;

use serde::Deserialize;
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver};

use crate::i18n::Msg;
use crate::icons::icon;
use crate::ui::Ctx;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    id: String,
    track_ids: Vec<String>,
}

/// The profile's favourites as last loaded, shared by every heart.
#[derive(Clone, Default)]
pub struct Shared {
    id: Value<Option<String>>,
    tracks: Value<Rc<BTreeSet<String>>>,
}

impl Shared {
    /// Asks the server again (after any playlist change).
    pub fn reload(&self, ctx: &Ctx) {
        let (me, client) = (self.clone(), ctx.client.clone());
        get_driver().spawn(async move {
            if let Ok(reply) = client.get::<Reply>("/api/favorites").await {
                vertigo::transaction(|_| {
                    me.id.set(Some(reply.id));
                    me.tracks
                        .set(Rc::new(reply.track_ids.into_iter().collect()));
                });
            }
        });
    }

    fn contains(&self, track: Computed<Option<String>>) -> Computed<bool> {
        let tracks = self.tracks.to_computed();
        Computed::from(move |c| track.get(c).is_some_and(|t| tracks.get(c).contains(&t)))
    }

    /// Adds or removes `track`: the heart changes at once, the server follows, and the
    /// playlists (this set among them) reload.
    fn toggle(&self, ctx: &Ctx, track: String) {
        let Some(id) = vertigo::transaction(|c| self.id.get(c)) else {
            return;
        };
        let mut tracks = (*vertigo::transaction(|c| self.tracks.get(c))).clone();
        let adding = tracks.insert(track.clone());
        if !adding {
            tracks.remove(&track);
        }
        self.tracks.set(Rc::new(tracks));
        let ctx = ctx.clone();
        get_driver().spawn(async move {
            let done = if adding {
                ctx.client
                    .post::<_, serde_json::Value>(
                        &format!("/api/playlists/{id}/items"),
                        &serde_json::json!({ "trackId": track }),
                    )
                    .await
                    .is_ok()
            } else {
                ctx.client
                    .delete::<serde_json::Value>(&format!("/api/playlists/{id}/items/{track}"))
                    .await
                    .is_ok()
            };
            if !done {
                let locale = vertigo::transaction(|c| ctx.prefs.locale.get(c));
                ctx.notify(Msg::FavoritesFailed.text(locale));
            }
            ctx.playlists_rev.change(|n| *n += 1);
        });
    }
}

/// A playlist's shown name: the favourites in the interface language, any other as named.
pub fn playlist_name(is_favorites: bool, name: &str, locale: crate::i18n::Locale) -> String {
    if is_favorites {
        Msg::FavoritesPlaylist.text(locale).to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether `id` is a library track (episodes and radio cannot be favourites).
fn library_track(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// The heart for `track` (`None`: no heart). Filled when it is a favourite. `size` is "md"
/// (player bar), "lg" (full player), or "row" (a track row: small, and an empty heart shows on hover only).
pub fn heart(ctx: &Ctx, track: Computed<Option<String>>, size: &'static str) -> DomNode {
    let track = track.map(|t| t.filter(|id| library_track(id)));
    let on = ctx.favorites.contains(track.clone());
    let prefs = ctx.prefs.clone();
    let label = {
        let on = on.clone();
        Computed::from(move |c| {
            let msg = if on.get(c) {
                Msg::RemoveFromFavorites
            } else {
                Msg::AddToFavorites
            };
            msg.text(prefs.locale.get(c)).to_owned()
        })
    };
    let ctx2 = ctx.clone();
    track.render_value(bind!(ctx2, on, label, size, |t: Option<String>| {
        let Some(t) = t else {
            return dom! { <span /> };
        };
        let press = on.map(|o| o.to_string());
        let small = size == "row";
        let glyph = on.render_value(move |o| match (o, small) {
            (true, true) => icon("heart", "w-4 h-4 fill-current"),
            (true, false) => icon("heart", "w-5 h-5 fill-current"),
            (false, true) => icon("heart", "w-4 h-4"),
            (false, false) => icon("heart", "w-5 h-5"),
        });
        let row = size == "row";
        let class = on.map(move |o| {
            match (o, row) {
                (true, true) => "shrink-0 w-10 h-10 flex items-center justify-center rounded-full text-brand",
                (true, false) if size == "lg" => "shrink-0 w-11 h-11 flex items-center justify-center rounded-full text-brand",
                (false, false) if size == "lg" => "shrink-0 w-11 h-11 flex items-center justify-center rounded-full text-[var(--text-secondary)] hover:text-white",
                (true, false) => "shrink-0 p-1.5 rounded-full text-brand hover:scale-110 transition-transform duration-150",
                (false, false) => "shrink-0 p-1.5 rounded-full text-[var(--text-muted)] hover:text-white hover:scale-110 transition-transform duration-150",
                (false, true) => "shrink-0 w-10 h-10 flex items-center justify-center rounded-full text-[var(--text-muted)] hover:text-white opacity-0 group-hover:opacity-100 focus-visible:opacity-100 touch-reveal transition-all duration-150",
            }
            .to_owned()
        });
        let toggle = bind!(ctx2, t, |_| ctx2.favorites.toggle(&ctx2, t.clone()));
        dom! {
            <button type="button" class={class} title={label.clone()} aria-label={label.clone()} aria-pressed={press} data-testid="favorite-heart" on_click={toggle}>
                {glyph}
            </button>
        }
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_library_tracks_get_a_heart() {
        assert!(super::library_track("01a2655a-ba73-7428-a23f-061e496dc0d1"));
        assert!(!super::library_track("episode:1:2"));
    }
}
