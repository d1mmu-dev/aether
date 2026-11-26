//! Pure presentation of the identification review: catalogue labels for the server's codes, the
//! changed-field filter, value/duration text and the request fence. Unit-tested natively.
use std::cell::Cell;
use std::rc::Rc;

use serde_json::Value;

use crate::api::identification::{AlbumDetail, Change};
use crate::i18n::{Locale, Msg};
use crate::ui::format_time;

/// A review state's label; `None` for a code this build does not know (shown as received).
pub fn state_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "new" => Msg::IdentStateNew,
        "queued" => Msg::IdentStateQueued,
        "searching" => Msg::IdentStateSearching,
        "proposed" => Msg::IdentStateProposed,
        "no_candidates" => Msg::IdentStateNoCandidates,
        "failed" => Msg::IdentStateFailed,
        "applying" => Msg::IdentStateApplying,
        "applied" => Msg::IdentStateApplied,
        "skipped" => Msg::IdentStateSkipped,
        _ => return None,
    })
}

pub fn recommendation_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "strong" => Msg::IdentRecStrong,
        "medium" => Msg::IdentRecMedium,
        // The server's `none` is its weakest level, not a missing value.
        "none" => Msg::IdentRecWeak,
        _ => return None,
    })
}

/// An attention issue (`aether-db` attention report codes).
pub fn issue_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "artistFromPath" => Msg::IdentIssueArtistFromPath,
        "albumFromPath" => Msg::IdentIssueAlbumFromPath,
        "unknownArtist" => Msg::IdentIssueUnknownArtist,
        "unknownAlbum" => Msg::IdentIssueUnknownAlbum,
        "missingYear" => Msg::IdentIssueMissingYear,
        "conflictingYears" => Msg::IdentIssueConflictingYears,
        "missingTrackNumbers" => Msg::IdentIssueMissingTrackNumbers,
        "duplicateTrackNumbers" => Msg::IdentIssueDuplicateTrackNumbers,
        "folderSplit" => Msg::IdentIssueFolderSplit,
        "symlink" => Msg::IdentIssueSymlink,
        _ => return None,
    })
}

pub fn origin_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "tag" => Msg::IdentOriginTag,
        "search" => Msg::IdentOriginSearch,
        "recording" => Msg::IdentOriginRecording,
        "manual" => Msg::IdentOriginManual,
        _ => return None,
    })
}

/// A proposed-change field (`aether-ident` proposal fields).
pub fn field_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "album" => Msg::IdentFieldAlbum,
        "albumArtist" => Msg::IdentFieldAlbumArtist,
        "albumArtistSort" => Msg::IdentFieldAlbumArtistSort,
        "albumArtistMbids" => Msg::IdentFieldAlbumArtistMbids,
        "releaseMbid" => Msg::IdentFieldReleaseMbid,
        "releaseGroupMbid" => Msg::IdentFieldReleaseGroupMbid,
        "date" => Msg::IdentFieldDate,
        "originalDate" => Msg::IdentFieldOriginalDate,
        "year" => Msg::IdentFieldYear,
        "compilation" => Msg::IdentFieldCompilation,
        "genres" => Msg::IdentFieldGenres,
        "disc" => Msg::IdentFieldDisc,
        "discTotal" => Msg::IdentFieldDiscTotal,
        "trackNo" => Msg::IdentFieldTrackNo,
        "trackTotal" => Msg::IdentFieldTrackTotal,
        "title" => Msg::IdentFieldTitle,
        "artist" => Msg::IdentFieldArtist,
        "artistSort" => Msg::IdentFieldArtistSort,
        "artistMbids" => Msg::IdentFieldArtistMbids,
        "recordingMbid" => Msg::IdentFieldRecordingMbid,
        "releaseTrackMbid" => Msg::IdentFieldReleaseTrackMbid,
        _ => return None,
    })
}

/// A code's label in `locale`, or the code itself when the catalogue does not know it.
pub fn label(locale: Locale, code: &str, msg: fn(&str) -> Option<Msg>) -> String {
    msg(code).map_or_else(|| code.to_owned(), |m| m.text(locale).to_owned())
}

/// Only the fields whose proposed value differs from the current one (the server lists every field an
/// apply would set, unchanged ones included).
pub fn changed(changes: &[Change]) -> Vec<&Change> {
    changes.iter().filter(|c| c.current != c.proposed).collect()
}

/// A stored value as text: `—` for nothing, flags in the interface language, lists comma-separated.
pub fn value_text(locale: Locale, value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::Bool(true) => Msg::IdentYes.text(locale).to_owned(),
        Value::Bool(false) => Msg::IdentNo.text(locale).to_owned(),
        Value::String(s) if s.is_empty() => "—".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) if items.is_empty() => "—".to_owned(),
        Value::Array(items) => items
            .iter()
            .map(|v| value_text(locale, v))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => value.to_string(),
    }
}

/// A release length in milliseconds as `m:ss`; `—` when MusicBrainz has none.
pub fn length_text(ms: Option<u64>) -> String {
    ms.map_or_else(|| "—".to_owned(), |ms| format_time(ms as f64 / 1000.0))
}

/// A distance (0 = identical) with three decimals.
pub fn distance_text(distance: f64) -> String {
    format!("{distance:.3}")
}

/// Which local track a change or mapping row is about: `disc-track title`, or the id when the album no
/// longer lists it.
pub fn track_label(detail: &AlbumDetail, track_id: &str) -> String {
    detail
        .album
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .map_or_else(
            || track_id.to_owned(),
            |t| format!("{}-{:02} {}", t.disc, t.track_no, t.title),
        )
}

/// Late-reply fence for one kind of request on one page instance. Every load takes a ticket; only the
/// newest ticket of a still-mounted page may write its answer.
#[derive(Clone)]
pub struct Fence {
    alive: Rc<Cell<bool>>,
    generation: Rc<Cell<u64>>,
}

impl Fence {
    /// A fence sharing the page's `alive` flag (cleared when the page is removed).
    pub fn new(alive: Rc<Cell<bool>>) -> Self {
        Fence {
            alive,
            generation: Rc::new(Cell::new(0)),
        }
    }

    /// Starts a request; any earlier ticket stops being current.
    pub fn begin(&self) -> u64 {
        let ticket = self.generation.get() + 1;
        self.generation.set(ticket);
        ticket
    }

    /// Whether the answer for `ticket` may still be shown.
    pub fn current(&self, ticket: u64) -> bool {
        self.alive.get() && self.generation.get() == ticket
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn proposed() -> AlbumDetail {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/identification_album_proposed_response.json"
        ))
        .unwrap()
    }

    #[test]
    fn empty_proposals_never_claim_musicbrainz_was_not_queried() {
        // An empty list also follows a search that found nothing (`no_candidates`) or failed.
        for l in [Locale::En, Locale::Pl] {
            let text = Msg::IdentNoProposals.text(l);
            assert!(!text.contains("has not been queried"), "{text}");
            assert!(!text.contains("nie przeszukano"), "{text}");
        }
    }

    #[test]
    fn server_codes_are_translated_and_unknown_codes_shown_as_received() {
        assert_eq!(
            label(Locale::En, "conflictingYears", issue_msg),
            "Tracks disagree on the year"
        );
        assert_eq!(
            label(Locale::Pl, "conflictingYears", issue_msg),
            "Utwory mają różne lata"
        );
        // `folderSplit` (aether-db attention.rs): one folder's tracks land in several albums.
        assert_eq!(
            label(Locale::Pl, "folderSplit", issue_msg),
            "Folder zawiera kilka albumów"
        );
        assert_eq!(
            label(Locale::En, "folderSplit", issue_msg),
            "Folder holds several albums"
        );
        assert_eq!(
            label(Locale::En, "no_candidates", state_msg),
            "No candidates found"
        );
        assert_eq!(label(Locale::En, "none", recommendation_msg), "Weak match");
        assert_eq!(
            label(Locale::En, "search", origin_msg),
            "From a MusicBrainz search"
        );
        assert_eq!(label(Locale::Pl, "year", field_msg), "Rok");
        assert_eq!(
            label(Locale::En, "brandNewIssue", issue_msg),
            "brandNewIssue"
        );
        for code in crate::api::identification::STATES {
            assert!(state_msg(code).is_some(), "{code}");
        }
        for code in crate::api::identification::RECOMMENDATIONS {
            assert!(recommendation_msg(code).is_some(), "{code}");
        }
        for code in [
            "artistFromPath",
            "albumFromPath",
            "unknownArtist",
            "unknownAlbum",
            "missingYear",
            "missingTrackNumbers",
            "duplicateTrackNumbers",
            "symlink",
        ] {
            assert!(issue_msg(code).is_some(), "{code}");
        }
        for code in ["tag", "recording", "manual"] {
            assert!(origin_msg(code).is_some(), "{code}");
        }
    }

    #[test]
    fn every_proposal_field_has_a_label() {
        for field in [
            "album",
            "albumArtist",
            "albumArtistSort",
            "albumArtistMbids",
            "releaseMbid",
            "releaseGroupMbid",
            "date",
            "originalDate",
            "year",
            "compilation",
            "genres",
            "disc",
            "discTotal",
            "trackNo",
            "trackTotal",
            "title",
            "artist",
            "artistSort",
            "artistMbids",
            "recordingMbid",
            "releaseTrackMbid",
        ] {
            assert!(field_msg(field).is_some(), "{field}");
        }
    }

    #[test]
    fn only_changed_fields_are_listed_in_order() {
        let detail = proposed();
        let changes = &detail.selected.as_ref().unwrap().changes;
        let fields: Vec<(Option<&str>, &str)> = changed(changes)
            .iter()
            .map(|c| (c.track_id.as_deref(), c.field.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                (None, "album"),
                (None, "year"),
                (None, "genres"),
                (Some("01a2167e-a93f-75e9-a04b-2bf3942fe950"), "title"),
            ]
        );
    }

    #[test]
    fn values_render_without_json_syntax() {
        assert_eq!(value_text(Locale::En, &Value::Null), "—");
        assert_eq!(value_text(Locale::En, &json!("")), "—");
        assert_eq!(value_text(Locale::En, &json!([])), "—");
        assert_eq!(value_text(Locale::En, &json!("Title")), "Title");
        assert_eq!(value_text(Locale::En, &json!(2003)), "2003");
        assert_eq!(value_text(Locale::Pl, &json!(true)), "tak");
        assert_eq!(value_text(Locale::En, &json!(false)), "no");
        assert_eq!(
            value_text(Locale::En, &json!(["rock", "progressive rock"])),
            "rock, progressive rock"
        );
    }

    #[test]
    fn lengths_distances_and_track_labels() {
        assert_eq!(length_text(Some(181_000)), "3:01");
        assert_eq!(length_text(Some(0)), "0:00");
        assert_eq!(length_text(None), "—");
        assert_eq!(distance_text(0.0812), "0.081");
        let detail = proposed();
        assert_eq!(
            track_label(&detail, "01a2167e-a93f-75e9-a04b-2bf3942fe951"),
            "1-02 Bonus"
        );
        assert_eq!(track_label(&detail, "gone"), "gone");
    }

    #[test]
    fn only_the_newest_request_of_a_mounted_page_may_answer() {
        let alive = Rc::new(Cell::new(true));
        let list = Fence::new(alive.clone());
        let detail = Fence::new(alive.clone());
        let first = list.begin();
        assert!(list.current(first));
        // A newer filter/page/selection wins over the reply still in flight.
        let second = list.begin();
        assert!(!list.current(first));
        assert!(list.current(second));
        // List and detail requests do not cancel each other.
        let shown = detail.begin();
        assert!(list.current(second) && detail.current(shown));
        // Leaving the page discards every late reply, including a request started afterwards.
        alive.set(false);
        assert!(!list.current(second) && !detail.current(shown));
        let late = detail.begin();
        assert!(!detail.current(late));
    }
}
