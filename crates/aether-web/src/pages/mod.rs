//! One module per page.

pub mod album;
pub mod albums;
pub mod artist;
pub mod artists;
pub mod changelog;
pub mod discover_album;
pub mod discover_artist;
pub mod duplicates;
mod enrichment_events;
pub mod full_player;
pub mod home;
pub mod home_cache;
pub mod identification;
pub mod library_detail;
pub mod library_health;
pub mod login;
pub mod mixes;
pub mod mood_mixer;
pub mod onboarding;
pub mod organizer;
pub mod playlists;
pub mod podcasts;
pub mod profiles;
pub mod radio;
pub mod search;
pub mod settings;
pub mod soulseek;
pub mod stats;
pub mod sync;
pub mod tracks;
pub mod vibe;

use vertigo::{DomNode, dom};

use crate::i18n::Msg;
use crate::prefs::Prefs;
use crate::route::Route;

/// Unknown URL, inside the shell.
pub fn not_found(prefs: &Prefs) -> DomNode {
    dom! {
        <div class="page-shell py-12">
            <h1 class="text-2xl font-semibold mb-3 tracking-tight">{prefs.text(Msg::PageNotFound)}</h1>
            <a class="text-brand hover:underline" href={Route::Artists.to_string()}>{prefs.text(Msg::BackToLibrary)}</a>
        </div>
    }
}
