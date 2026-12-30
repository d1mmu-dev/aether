//! The route table. Hand-written enum with a `From<String>` / `Display` pair (vertigo's router pattern).
//!
//! Login, setup (onboarding), the library browse root with its albums / tracks drill-downs, search,
//! playlists (list and detail), settings and podcasts (home, a followed show or an Apple preview,
//! a category's chart), the vibe map, radio, Soulseek downloads, and the Home page `/` with a mix's page
//! `/mix?id=<mix id>`.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Login,
    Setup,
    /// `/onboarding`: the first-run integrations step after the account is made (upstream step 2).
    Onboarding,
    /// `/sync`: the first library scan after setup (upstream `app/sync`).
    Sync,
    Profiles,
    /// `/`: the Home page (greeting, Library radio, Continue listening, Recently added, Made for you,
    /// Recommended; upstream `app/page.tsx`).
    Home,
    /// `/collection`: the browse root (artists).
    Artists,
    /// `/collection/albums`, optionally `?artist=<uuid>`.
    Albums {
        artist: Option<String>,
    },
    /// `/collection/tracks`, optionally `?album=<uuid>`.
    Tracks {
        album: Option<String>,
    },
    /// `/search`; the query lives in the page, not in the URL.
    Search,
    /// `/playlists`.
    Playlists,
    /// `/playlists/<uuid>`.
    Playlist {
        id: String,
    },
    /// `/settings` (account slice).
    Settings,
    /// `/podcasts`: followed shows, listening shelves, discovery.
    Podcasts,
    /// `/podcasts/show?id=<uuid>`: a show stored on this server.
    PodcastShow {
        id: String,
    },
    /// `/podcasts/show?itunesId=<digits>`: a show from Apple's catalogue, not followed yet.
    PodcastPreview {
        itunes_id: String,
    },
    /// `/podcasts/category?id=<n>`: one Apple category's chart.
    PodcastCategory {
        id: u32,
    },
    /// `/vibe`, optionally `?track=<uuid>` (the track whose matches are shown; the player's
    /// "match this vibe" opens it).
    Vibe {
        track: Option<String>,
    },
    /// `/radio`: every station (upstream `app/radio/page.tsx`).
    Radio,
    /// `/stats`: read-only listening totals and rankings for the current profile.
    Stats,
    /// `/soulseek`: Soulseek search and downloads through slskd (admin on the main profile; the page
    /// itself checks, the route is only signed-in).
    Soulseek,
    /// `/identification`, optionally `?album=<uuid>`: the administrator's read-only review of stored
    /// metadata identification proposals (admin on the main profile; the page itself checks).
    Identification {
        album: Option<String>,
    },
    /// `/organizer`: the administrator's library organizer, folder pattern, preview, apply and undo
    /// (D-414; admin on the main profile, the page itself checks).
    Organizer,
    /// `/duplicates`: the administrator's duplicate songs and albums with the copy to keep (D-416; admin
    /// on the main profile, the page itself checks).
    Duplicates,
    /// `/library-health`: the administrator's library health, missing covers, lyrics, MusicBrainz matches and
    /// files with their fixes (D-417; admin on the main profile, the page itself checks).
    LibraryHealth,
    /// `/mix?id=<mix id>`: one Home mix (upstream `app/mix/[id]/page.tsx`). Mix ids are generated per day and
    /// profile (`deep-cuts-2026-11-22`, `genre-<uuid>-<day>`, `your-mood-mix-<ms>`), not UUIDs.
    Mix {
        id: String,
    },
    /// `/album?id=<uuid>`: one library album (upstream `app/album/[id]/page.tsx`).
    Album {
        id: String,
    },
    /// `/artist?id=<uuid>`: one library artist (upstream `app/artist/[id]/page.tsx`).
    Artist {
        id: String,
    },
    /// `/artist?mbid=<uuid>`: an artist found by the search, library or not (D-403; upstream
    /// opens the same page by MBID).
    DiscoverArtist {
        mbid: String,
    },
    /// `/album?mbid=<release group uuid>`: a MusicBrainz album with its tracklist, to grab songs
    /// from (D-406).
    DiscoverAlbum {
        mbid: String,
    },
    /// `/changelog`: every release, newest first (upstream `app/changelog/page.tsx`). Its fragment
    /// (`/changelog#<version>`) is a deep link the page reads itself.
    Changelog,
    NotFound,
}

impl Route {
    /// The page this route shows: routes that differ only in the page's own state (`/vibe` and
    /// `/vibe?track=`) are one page, which keeps its state while that changes.
    pub fn page(&self) -> Route {
        match self {
            Route::Vibe { .. } => Route::Vibe { track: None },
            Route::Identification { .. } => Route::Identification { album: None },
            other => other.clone(),
        }
    }

    pub fn requires_auth(&self) -> bool {
        !matches!(self, Route::Login | Route::Setup | Route::NotFound)
    }

    pub fn new(url: &str) -> Route {
        // The router hands over path + query + hash.
        let url = url.split('#').next().unwrap_or("");
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let path = if path.len() > 1 {
            path.trim_end_matches('/')
        } else {
            path
        };
        let param = |name: &str| -> Result<Option<String>, ()> {
            match query
                .split('&')
                .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
            {
                None | Some("") => Ok(None),
                Some(id) if is_id(id) => Ok(Some(id.to_owned())),
                Some(_) => Err(()),
            }
        };
        match path {
            "" | "/" => Route::Home,
            "/collection" => Route::Artists,
            "/mix" => match raw(query, "id") {
                Some(id) if is_mix_id(id) => Route::Mix { id: id.to_owned() },
                _ => Route::NotFound,
            },
            "/login" => Route::Login,
            "/setup" => Route::Setup,
            "/onboarding" => Route::Onboarding,
            "/sync" => Route::Sync,
            "/profiles" => Route::Profiles,
            "/collection/albums" => {
                param("artist").map_or(Route::NotFound, |artist| Route::Albums { artist })
            }
            "/collection/tracks" => {
                param("album").map_or(Route::NotFound, |album| Route::Tracks { album })
            }
            "/search" => Route::Search,
            "/playlists" => Route::Playlists,
            "/settings" => Route::Settings,
            "/podcasts" => Route::Podcasts,
            "/radio" => Route::Radio,
            "/stats" => Route::Stats,
            "/changelog" => Route::Changelog,
            "/soulseek" => Route::Soulseek,
            "/organizer" => Route::Organizer,
            "/duplicates" => Route::Duplicates,
            "/library-health" => Route::LibraryHealth,
            "/identification" => {
                param("album").map_or(Route::NotFound, |album| Route::Identification { album })
            }
            "/vibe" => param("track").map_or(Route::NotFound, |track| Route::Vibe { track }),
            "/album" => match (param("id"), param("mbid")) {
                (Ok(Some(id)), _) => Route::Album { id },
                (Ok(None), Ok(Some(mbid))) => Route::DiscoverAlbum { mbid },
                _ => Route::NotFound,
            },
            "/artist" => match (param("id"), param("mbid")) {
                (Ok(Some(id)), _) => Route::Artist { id },
                (Ok(None), Ok(Some(mbid))) => Route::DiscoverArtist { mbid },
                _ => Route::NotFound,
            },
            "/podcasts/show" => match (param("id"), raw(query, "itunesId")) {
                (Ok(Some(id)), _) => Route::PodcastShow { id },
                (Ok(None), Some(itunes)) if is_number(itunes) => Route::PodcastPreview {
                    itunes_id: itunes.to_owned(),
                },
                _ => Route::NotFound,
            },
            "/podcasts/category" => match raw(query, "id").filter(|v| is_number(v)) {
                Some(id) => id
                    .parse()
                    .map_or(Route::NotFound, |id| Route::PodcastCategory { id }),
                None => Route::NotFound,
            },
            _ => match path.strip_prefix("/playlists/") {
                Some(id) if is_id(id) => Route::Playlist { id: id.to_owned() },
                _ => Route::NotFound,
            },
        }
    }
}

/// The raw value of `name` in a query string, if present and non-empty.
fn raw<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
        .filter(|v| !v.is_empty())
}

/// Apple ids and category ids: decimal digits only, short enough for any id Apple uses.
fn is_number(s: &str) -> bool {
    !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit())
}

/// A mix id: what the server generates (ASCII letters, digits, `-`, `_`), bounded, so a query value can never
/// smuggle anything into a URL or an API path.
fn is_mix_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Ids are UUIDs; accept only their alphabet so a query value can never smuggle anything into a URL.
fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Route::Login => f.write_str("/login"),
            Route::Setup => f.write_str("/setup"),
            Route::Onboarding => f.write_str("/onboarding"),
            Route::Sync => f.write_str("/sync"),
            Route::Profiles => f.write_str("/profiles"),
            Route::Home => f.write_str("/"),
            Route::Artists => f.write_str("/collection"),
            Route::Albums { artist: None } => f.write_str("/collection/albums"),
            Route::Albums { artist: Some(id) } => write!(f, "/collection/albums?artist={id}"),
            Route::Tracks { album: None } => f.write_str("/collection/tracks"),
            Route::Tracks { album: Some(id) } => write!(f, "/collection/tracks?album={id}"),
            Route::Search => f.write_str("/search"),
            Route::Playlists => f.write_str("/playlists"),
            Route::Playlist { id } => write!(f, "/playlists/{id}"),
            Route::Settings => f.write_str("/settings"),
            Route::Podcasts => f.write_str("/podcasts"),
            Route::PodcastShow { id } => write!(f, "/podcasts/show?id={id}"),
            Route::PodcastPreview { itunes_id } => write!(f, "/podcasts/show?itunesId={itunes_id}"),
            Route::PodcastCategory { id } => write!(f, "/podcasts/category?id={id}"),
            Route::Vibe { track: None } => f.write_str("/vibe"),
            Route::Vibe { track: Some(id) } => write!(f, "/vibe?track={id}"),
            Route::Radio => f.write_str("/radio"),
            Route::Stats => f.write_str("/stats"),
            Route::Soulseek => f.write_str("/soulseek"),
            Route::Organizer => f.write_str("/organizer"),
            Route::Duplicates => f.write_str("/duplicates"),
            Route::LibraryHealth => f.write_str("/library-health"),
            Route::Identification { album: None } => f.write_str("/identification"),
            Route::Identification { album: Some(id) } => write!(f, "/identification?album={id}"),
            Route::Mix { id } => write!(f, "/mix?id={id}"),
            Route::Album { id } => write!(f, "/album?id={id}"),
            Route::Artist { id } => write!(f, "/artist?id={id}"),
            Route::DiscoverArtist { mbid } => write!(f, "/artist?mbid={mbid}"),
            Route::DiscoverAlbum { mbid } => write!(f, "/album?mbid={mbid}"),
            Route::Changelog => f.write_str("/changelog"),
            Route::NotFound => f.write_str("/404"),
        }
    }
}

impl From<String> for Route {
    fn from(url: String) -> Self {
        Route::new(&url)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stats_is_an_authenticated_page() {
        for url in ["/stats", "/stats/", "/stats?period=30d"] {
            let route = Route::new(url);
            assert_eq!(route.to_string(), "/stats");
            assert!(route.requires_auth());
        }
    }

    use super::*;

    #[test]
    fn identification_is_an_authenticated_page_with_an_optional_album() {
        for url in ["/identification", "/identification/", "/identification?q=x"] {
            let route = Route::new(url);
            assert_eq!(route, Route::Identification { album: None }, "{url}");
            assert_eq!(route.to_string(), "/identification");
            assert!(route.requires_auth());
        }
        let selected = Route::new(&format!("/identification?album={ID}"));
        assert_eq!(
            selected,
            Route::Identification {
                album: Some(ID.into())
            }
        );
        assert_eq!(selected.to_string(), format!("/identification?album={ID}"));
        // Choosing another album keeps the same page mounted (its list, filter and page survive).
        assert_eq!(selected.page(), Route::Identification { album: None });
        for bad in [
            "/identification?album=../x",
            "/identification?album=%2F",
            "/identifications",
        ] {
            assert_eq!(Route::new(bad), Route::NotFound, "{bad}");
        }
    }

    const ID: &str = "01a1aad3-f0c4-710b-b701-36f9f6b6972e";

    #[test]
    fn organizer_is_an_authenticated_page() {
        for url in ["/organizer", "/organizer/", "/organizer?x=1"] {
            let route = Route::new(url);
            assert_eq!(route, Route::Organizer, "{url}");
            assert_eq!(route.to_string(), "/organizer");
            assert_eq!(route.page(), Route::Organizer);
            assert!(route.requires_auth());
        }
        assert_eq!(Route::new("/organizers"), Route::NotFound);
    }

    #[test]
    fn duplicates_is_an_authenticated_page() {
        for url in ["/duplicates", "/duplicates/", "/duplicates?kind=albums"] {
            let route = Route::new(url);
            assert_eq!(route, Route::Duplicates, "{url}");
            assert_eq!(route.to_string(), "/duplicates");
            assert!(route.requires_auth());
        }
        assert_eq!(Route::new("/duplicate"), Route::NotFound);
    }

    #[test]
    fn library_health_is_an_authenticated_page() {
        for url in [
            "/library-health",
            "/library-health/",
            "/library-health?issue=noCover",
        ] {
            let route = Route::new(url);
            assert_eq!(route, Route::LibraryHealth, "{url}");
            assert_eq!(route.to_string(), "/library-health");
            assert!(route.requires_auth());
        }
        assert_eq!(Route::new("/library_health"), Route::NotFound);
        assert_eq!(Route::new("/health"), Route::NotFound);
    }

    #[test]
    fn profiles_picker_is_guarded_and_round_trips() {
        assert_eq!(Route::new("/profiles/"), Route::Profiles);
        assert_eq!(Route::Profiles.to_string(), "/profiles");
        assert!(Route::Profiles.requires_auth());
        assert_eq!(Route::new("/profiles/manage"), Route::NotFound);
    }

    fn table() -> Vec<(&'static str, Route)> {
        vec![
            ("/login", Route::Login),
            ("/setup", Route::Setup),
            ("/onboarding", Route::Onboarding),
            ("/sync", Route::Sync),
            ("/collection", Route::Artists),
            ("/collection/albums", Route::Albums { artist: None }),
            ("/collection/tracks", Route::Tracks { album: None }),
            ("/search", Route::Search),
            ("/playlists", Route::Playlists),
            ("/settings", Route::Settings),
            ("/podcasts", Route::Podcasts),
            ("/radio", Route::Radio),
            ("/soulseek", Route::Soulseek),
            ("/organizer", Route::Organizer),
            ("/duplicates", Route::Duplicates),
            ("/library-health", Route::LibraryHealth),
        ]
    }

    #[test]
    fn every_route_round_trips_through_its_path() {
        for (path, route) in table() {
            assert_eq!(Route::from(path.to_string()), route, "{path}");
            assert_eq!(route.to_string(), path);
        }
        for route in [
            Route::Albums {
                artist: Some(ID.into()),
            },
            Route::Tracks {
                album: Some(ID.into()),
            },
            Route::Playlist { id: ID.into() },
            Route::PodcastShow { id: ID.into() },
            Route::PodcastPreview {
                itunes_id: "1450241676".into(),
            },
            Route::PodcastCategory { id: 1303 },
        ] {
            assert_eq!(Route::from(route.to_string()), route);
        }
        assert_eq!(
            Route::Albums {
                artist: Some(ID.into())
            }
            .to_string(),
            format!("/collection/albums?artist={ID}")
        );
    }

    #[test]
    fn root_and_trailing_slashes_land_on_the_browse_root() {
        for url in ["/collection/", "/collection#x"] {
            assert_eq!(Route::new(url), Route::Artists, "{url:?}");
        }
        assert_eq!(Route::new("/login/"), Route::Login);
    }

    #[test]
    fn the_root_is_home_with_the_artists_and_mixes() {
        for url in ["", "/", "/#x", "/?x=1"] {
            assert_eq!(Route::new(url), Route::Home, "{url:?}");
        }
        assert_eq!(Route::Home.to_string(), "/");
        assert!(Route::Home.requires_auth());
        assert_eq!(Route::Home.page(), Route::Home);
    }

    #[test]
    fn a_mix_page_takes_a_generated_mix_id() {
        for id in [
            "deep-cuts-2026-11-22",
            "genre-01a2027e-4f00-740a-90cf-167d671a4839-2026-11-22-1795338182252",
            "your-mood-mix-1795338182354",
            "top-tracks",
            "era_2000",
        ] {
            let route = Route::Mix { id: id.into() };
            assert_eq!(route.to_string(), format!("/mix?id={id}"));
            assert_eq!(Route::from(route.to_string()), route, "{id}");
            assert!(route.requires_auth());
        }
        let long = "a".repeat(200);
        assert_eq!(
            Route::new(&format!("/mix?id={long}")),
            Route::Mix { id: long }
        );
        for url in [
            "/mix",
            "/mix?id=",
            "/mix?id=<script>",
            "/mix?id=a/b",
            "/mix?id=a%2Fb",
            "/mix?id=a.b",
            "/mix?id=a b",
            "/mix?id=zażółć",
            "/mix/deep-cuts",
        ] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
        assert_eq!(
            Route::new(&format!("/mix?id={}", "a".repeat(201))),
            Route::NotFound
        );
    }

    #[test]
    fn anything_else_is_not_found() {
        for url in [
            "/podcasts/nope",
            "/podcasts/show",
            "/podcasts/show?id=<script>",
            "/podcasts/show?itunesId=12a",
            "/podcasts/category",
            "/podcasts/category?id=-1",
            "/podcasts/category?id=99999999999",
            "/collection/nope",
            "/playlists/not-an-id!",
            "/playlists/x/y",
            "/collection/albums?artist=<script>",
            "/404",
        ] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
    }

    #[test]
    fn podcast_pages_use_query_params_like_the_rest_of_aether_web() {
        assert_eq!(
            Route::PodcastShow { id: ID.into() }.to_string(),
            format!("/podcasts/show?id={ID}")
        );
        assert_eq!(
            Route::PodcastPreview {
                itunes_id: "555".into()
            }
            .to_string(),
            "/podcasts/show?itunesId=555"
        );
        assert_eq!(
            Route::PodcastCategory { id: 1303 }.to_string(),
            "/podcasts/category?id=1303"
        );
        // A followed show's id wins over a preview's Apple id when both are given.
        assert_eq!(
            Route::new(&format!("/podcasts/show?itunesId=555&id={ID}")),
            Route::PodcastShow { id: ID.into() }
        );
        assert!(Route::Podcasts.requires_auth());
        assert!(Route::PodcastCategory { id: 1 }.requires_auth());
    }

    #[test]
    fn vibe_page_takes_an_optional_track_query_param() {
        assert_eq!(Route::new("/vibe"), Route::Vibe { track: None });
        assert_eq!(Route::new("/vibe/"), Route::Vibe { track: None });
        assert_eq!(Route::Vibe { track: None }.to_string(), "/vibe");
        let with = Route::Vibe {
            track: Some(ID.into()),
        };
        assert_eq!(with.to_string(), format!("/vibe?track={ID}"));
        assert_eq!(Route::from(with.to_string()), with);
        assert!(with.requires_auth());
        for url in ["/vibe?track=<script>", "/vibe/map", "/vibe?track=a b"] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
    }

    #[test]
    fn vibe_track_changes_stay_on_the_same_page() {
        let with = Route::Vibe {
            track: Some(ID.into()),
        };
        assert_eq!(with.page(), Route::Vibe { track: None });
        assert_eq!(
            Route::Vibe { track: None }.page(),
            Route::Vibe { track: None }
        );
        // Other params still make different pages.
        let album = Route::Tracks {
            album: Some(ID.into()),
        };
        assert_eq!(album.page(), album);
        assert_ne!(album.page(), Route::Tracks { album: None }.page());
        assert_eq!(Route::Artists.page(), Route::Artists);
    }

    #[test]
    fn album_and_artist_pages_take_a_uuid_query_param() {
        let album = Route::Album { id: ID.into() };
        assert_eq!(album.to_string(), format!("/album?id={ID}"));
        assert_eq!(Route::new(&format!("/album?id={ID}")), album);
        assert_eq!(Route::new(&format!("/album/?id={ID}#x")), album);
        let found = Route::DiscoverArtist { mbid: ID.into() };
        assert_eq!(found.to_string(), format!("/artist?mbid={ID}"));
        assert_eq!(Route::new(&found.to_string()), found);
        assert_eq!(Route::new("/artist?mbid=../x"), Route::NotFound);
        let found = Route::DiscoverAlbum { mbid: ID.into() };
        assert_eq!(found.to_string(), format!("/album?mbid={ID}"));
        assert_eq!(Route::new(&found.to_string()), found);
        assert_eq!(Route::new(&format!("/album?mbid={ID}&id={ID}")), album);
        let artist = Route::Artist { id: ID.into() };
        assert_eq!(artist.to_string(), format!("/artist?id={ID}"));
        assert_eq!(Route::new(&format!("/artist?x=1&id={ID}")), artist);
        for route in [&album, &artist] {
            assert!(route.requires_auth(), "{route}");
            assert_eq!(&route.page(), route, "{route}");
            assert_eq!(&Route::from(route.to_string()), route);
        }
        for url in [
            "/album",
            "/album?id=",
            "/album?id=<script>",
            "/album?id=a/b",
            "/album?id=%2F",
            "/album/x",
            "/albums",
            "/artist",
            "/artist?id=",
            "/artist?id=../x",
            "/artist?id=zażółć",
            "/artists",
        ] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
    }

    #[test]
    fn changelog_is_a_guarded_page_whose_fragment_stays_in_the_page() {
        for url in [
            "/changelog",
            "/changelog/",
            "/changelog#1.11.0",
            "/changelog?x=1",
        ] {
            assert_eq!(Route::new(url), Route::Changelog, "{url}");
        }
        assert_eq!(Route::Changelog.to_string(), "/changelog");
        assert_eq!(Route::from(Route::Changelog.to_string()), Route::Changelog);
        assert_eq!(Route::Changelog.page(), Route::Changelog);
        assert!(Route::Changelog.requires_auth());
        for url in ["/changelogs", "/changelog/1.11.0", "/whats-new"] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
    }

    #[test]
    fn radio_page_is_guarded_and_takes_no_params() {
        assert_eq!(Route::new("/radio/"), Route::Radio);
        assert_eq!(Route::new("/radio?x=1"), Route::Radio);
        assert_eq!(Route::Radio.to_string(), "/radio");
        assert_eq!(Route::Radio.page(), Route::Radio);
        assert!(Route::Radio.requires_auth());
        assert_eq!(Route::new("/radio/stations"), Route::NotFound);
    }

    #[test]
    fn soulseek_page_is_guarded_and_takes_no_params() {
        assert_eq!(Route::new("/soulseek/"), Route::Soulseek);
        assert_eq!(Route::new("/soulseek?q=x"), Route::Soulseek);
        assert_eq!(Route::Soulseek.to_string(), "/soulseek");
        assert_eq!(Route::Soulseek.page(), Route::Soulseek);
        assert!(Route::Soulseek.requires_auth());
        for url in ["/soulseek/search", "/soulseek/downloads", "/soulseeks"] {
            assert_eq!(Route::new(url), Route::NotFound, "{url}");
        }
    }

    #[test]
    fn everything_but_login_setup_and_404_is_guarded() {
        for r in [
            Route::Artists,
            Route::Search,
            Route::Playlists,
            Route::Playlist { id: ID.into() },
            Route::Settings,
        ] {
            assert!(r.requires_auth(), "{r}");
        }
        assert!(Route::Artists.requires_auth());
        assert!(!Route::Login.requires_auth());
        assert!(!Route::Setup.requires_auth());
        assert!(!Route::NotFound.requires_auth());
    }
}
