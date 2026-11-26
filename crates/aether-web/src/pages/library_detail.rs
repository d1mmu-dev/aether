//! Shared, pure presentation for the album and artist pages: load state, display names, disc grouping and
//! artist play order. Kept free of DOM so it is tested natively.

use std::rc::Rc;

use aether_api_types::library::{Album, Track};

use crate::api::client::ApiError;
use crate::api::library::{AlbumDetail, ArtistDetail};

/// What a detail page shows for its request.
#[derive(Debug)]
pub enum DetailState<T> {
    Loading,
    /// 404: no such album / artist (also any id the server cannot parse).
    Missing,
    /// Anything else: the server's message as received (shown in a title attribute, never translated).
    Failed(String),
    Ready(Rc<T>),
}

// Cloning shares the answer; `T` itself need not be `Clone`.
impl<T> Clone for DetailState<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Loading => Self::Loading,
            Self::Missing => Self::Missing,
            Self::Failed(message) => Self::Failed(message.clone()),
            Self::Ready(value) => Self::Ready(value.clone()),
        }
    }
}

// Each reply is a new snapshot: compare by identity, not by walking the DTO graph.
impl<T> PartialEq for DetailState<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loading, Self::Loading) | (Self::Missing, Self::Missing) => true,
            (Self::Failed(a), Self::Failed(b)) => a == b,
            (Self::Ready(a), Self::Ready(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl<T> DetailState<T> {
    pub fn from_result(result: Result<T, ApiError>) -> Self {
        match result {
            Ok(value) => DetailState::Ready(Rc::new(value)),
            Err(err) if err.status == Some(404) => DetailState::Missing,
            Err(err) => DetailState::Failed(err.message),
        }
    }
}

/// The album's shown title: the MetadataEditor override when set, else the tag title.
pub fn album_title(album: &Album) -> &str {
    shown(album.display_title.as_deref(), &album.title)
}

/// The album's shown year: the override when set, else the tag year.
pub fn album_year(album: &Album) -> Option<i32> {
    album.display_year.or(album.year)
}

/// The artist's shown name: the override when set, else the stored name.
pub fn artist_name(detail: &ArtistDetail) -> &str {
    shown(detail.display_name.as_deref(), &detail.artist.name)
}

/// A nonblank override, else the original.
fn shown<'a>(override_: Option<&'a str>, original: &'a str) -> &'a str {
    override_
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(original)
}

/// Where a disc header goes in an album's track list: `(row index, disc number, subtitle)`. Empty unless the
/// tracks span more than one disc (upstream `TrackList`: a missing disc number counts as disc 1).
pub fn disc_headers(tracks: &[Track]) -> Vec<(usize, i32, Option<String>)> {
    let disc = |t: &Track| t.disc_number.unwrap_or(1);
    let mut headers: Vec<(usize, i32, Option<String>)> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        if headers.last().is_none_or(|(_, d, _)| *d != disc(t)) {
            let subtitle = t
                .disc_subtitle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            headers.push((i, disc(t), subtitle));
        }
    }
    let mut discs: Vec<i32> = headers.iter().map(|(_, d, _)| *d).collect();
    discs.sort_unstable();
    discs.dedup();
    if discs.len() < 2 {
        headers.clear();
    }
    headers
}

/// The artist's albums newest first by their shown year ([`album_year`], as the cards show it); year-less
/// albums last, otherwise in the server's order (upstream Discography's default "year" sort).
pub fn newest_first(detail: &ArtistDetail) -> Vec<&AlbumDetail> {
    let mut albums: Vec<&AlbumDetail> = detail.albums.iter().collect();
    // Stable: equal years keep the server's title order.
    albums.sort_by_key(|a| std::cmp::Reverse(album_year(&a.album).map_or(i64::MIN, i64::from)));
    albums
}

/// Everything the artist page's Play queues: albums newest first, each album's tracks in disc / track order
/// (upstream `useArtistActions`).
pub fn artist_queue(detail: &ArtistDetail) -> Vec<Track> {
    newest_first(detail)
        .into_iter()
        .flat_map(|a| a.tracks.iter().cloned())
        .collect()
}

/// A plain-text bio as paragraphs: one per non-blank line, trimmed. Rendered as text nodes (escaped), never as
/// HTML.
pub fn bio_paragraphs(bio: &str) -> Vec<String> {
    bio.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::library::tests::{album_fixture, artist_fixture};

    fn err(status: Option<u32>) -> ApiError {
        ApiError {
            status,
            message: "boom".into(),
        }
    }

    #[test]
    fn only_a_404_means_the_item_is_missing() {
        assert_eq!(
            DetailState::<u8>::from_result(Err(err(Some(404)))),
            DetailState::Missing
        );
        assert_eq!(
            DetailState::<u8>::from_result(Err(err(Some(500)))),
            DetailState::Failed("boom".into())
        );
        assert_eq!(
            DetailState::<u8>::from_result(Err(err(None))),
            DetailState::Failed("boom".into())
        );
        assert!(matches!(
            DetailState::from_result(Ok(3_u8)),
            DetailState::Ready(v) if *v == 3
        ));
    }

    #[test]
    fn overrides_win_over_tags_but_blank_overrides_do_not() {
        let mut album = album_fixture().album;
        assert_eq!(album_title(&album), "Double Album");
        assert_eq!(album_year(&album), Some(2004));
        album.display_title = Some("Twice".into());
        album.display_year = Some(2010);
        assert_eq!(album_title(&album), "Twice");
        assert_eq!(album_year(&album), Some(2010));
        album.display_title = Some("  ".into());
        assert_eq!(album_title(&album), "Double Album");

        let mut artist = artist_fixture();
        assert_eq!(artist_name(&artist), "Disc Band");
        artist.display_name = Some("The Disc Band".into());
        assert_eq!(artist_name(&artist), "The Disc Band");
        artist.display_name = Some(String::new());
        assert_eq!(artist_name(&artist), "Disc Band");
    }

    #[test]
    fn two_discs_get_a_header_each_one_disc_gets_none() {
        let tracks = album_fixture().tracks;
        assert_eq!(disc_headers(&tracks), vec![(0, 1, None), (3, 2, None)]);
        assert!(disc_headers(&tracks[..3]).is_empty());
        assert!(disc_headers(&[]).is_empty());

        // A missing disc number is disc 1; a subtitle rides along.
        let mut mixed = tracks.clone();
        mixed[0].disc_number = None;
        mixed[1].disc_number = None;
        mixed[2].disc_number = None;
        mixed[3].disc_subtitle = Some("Live".into());
        assert_eq!(
            disc_headers(&mixed),
            vec![(0, 1, None), (3, 2, Some("Live".into()))]
        );
        // Only missing numbers: one disc, no header.
        for t in &mut mixed {
            t.disc_number = None;
        }
        assert!(disc_headers(&mixed).is_empty());
    }

    fn with_albums(years: &[Option<i32>]) -> ArtistDetail {
        let mut detail = artist_fixture();
        let template = detail.albums[0].clone();
        detail.albums = years
            .iter()
            .enumerate()
            .map(|(i, year)| {
                let mut a = template.clone();
                a.album.title = format!("A{i}");
                a.album.year = *year;
                a.tracks = vec![a.tracks[i % 6].clone()];
                a.tracks[0].title = format!("T{i}");
                a
            })
            .collect();
        detail
    }

    #[test]
    fn discography_is_newest_first_with_yearless_albums_last() {
        // Server order: year ascending, year-less last.
        let detail = with_albums(&[Some(1999), Some(2004), Some(2004), None]);
        let titles: Vec<&str> = newest_first(&detail)
            .iter()
            .map(|a| a.album.title.as_str())
            .collect();
        assert_eq!(titles, ["A1", "A2", "A0", "A3"]);
    }

    #[test]
    fn discography_and_play_all_follow_the_shown_year() {
        // Tag years say A0 is newest; the edited (shown) years say A1 is.
        let mut detail = with_albums(&[Some(2010), Some(1990), None]);
        detail.albums[1].album.display_year = Some(2020);
        detail.albums[2].album.display_year = Some(2015);
        let titles: Vec<&str> = newest_first(&detail)
            .iter()
            .map(|a| a.album.title.as_str())
            .collect();
        assert_eq!(titles, ["A1", "A2", "A0"]);
        let queue: Vec<String> = artist_queue(&detail).into_iter().map(|t| t.title).collect();
        assert_eq!(queue, ["T1", "T2", "T0"]);
    }

    #[test]
    fn artist_play_order_is_newest_album_first_then_track_order() {
        let detail = with_albums(&[Some(1999), Some(2004), None]);
        let titles: Vec<String> = artist_queue(&detail).into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["T1", "T0", "T2"]);

        let full = artist_fixture();
        let queue = artist_queue(&full);
        assert_eq!(queue.len(), 6);
        assert_eq!(queue, full.albums[0].tracks);
    }

    #[test]
    fn a_bio_becomes_trimmed_paragraphs_kept_as_text() {
        assert_eq!(
            bio_paragraphs("  First line.\n\n Second <b>line</b>. \r\n\n"),
            vec!["First line.".to_owned(), "Second <b>line</b>.".to_owned()]
        );
        assert!(bio_paragraphs(" \n \n").is_empty());
    }
}
