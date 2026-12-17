//! Album grabs over Soulseek (D-401): one search for "<artist> <album>", the answers grouped by
//! peer folder, the best folder that names the album (and, anywhere in its path, the artist)
//! picked, and each of its audio files queued as an ordinary download into `<artist>/<album>/`.
//! Upstream searches track by track against the MusicBrainz tracklist; one folder keeps one rip
//! (same encoder, same tags, gapless) and costs one search instead of one per track.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aether_core::profile::ProfileId;
use aether_net::slskd::{SearchFile, SearchResponse};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Folders with more audio files than this are collections or discographies, not an album.
const MAX_FILES: usize = 60;
/// The most one file may weigh (the download route's limit).
const MAX_FILE_BYTES: u64 = 1 << 30;
/// How long a grab's status is kept for its owner: long enough to follow a slow album's
/// downloads to the end.
const STATUS_TTL: Duration = Duration::from_secs(6 * 3600);
/// The most statuses kept; the oldest go first.
const MAX_GRABS: usize = 50;

/// The folder picked for an album.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub username: String,
    /// Full peer paths, in the peer's order.
    pub files: Vec<SearchFile>,
}

/// Lowercase alphanumeric words.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Every word of `needle` is a word of `hay`.
fn names(hay: &[String], needle: &str) -> bool {
    let n = words(needle);
    !n.is_empty() && n.iter().all(|w| hay.contains(w))
}

fn is_audio(path: &str) -> bool {
    aether_library::tags::is_audio(std::path::Path::new(
        path.rsplit(['\\', '/']).next().unwrap_or(""),
    ))
}

/// No two files start with the same track number: a folder with "05 x.flac" and
/// "05 x (1).flac" holds a duplicate download.
fn is_clean(files: &[SearchFile]) -> bool {
    let mut seen = std::collections::HashSet::new();
    files.iter().all(|f| {
        let leaf = f.filename.rsplit(['\\', '/']).next().unwrap_or("");
        let n: String = leaf.chars().take_while(char::is_ascii_digit).collect();
        n.is_empty() || seen.insert(n)
    })
}

fn is_lossless(path: &str) -> bool {
    let p = path.to_lowercase();
    p.ends_with(".flac") || p.ends_with(".alac") || p.ends_with(".wav") || p.ends_with(".aiff")
}

/// The quality a grab asks for (D-404).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// Lossless when a peer has it, else the best lossy.
    #[default]
    Best,
    /// FLAC, ALAC, WAV or AIFF only.
    Lossless,
    /// MP3 only, 320 kbit/s first (smaller files).
    Mp3,
}

/// The lowest bit rate counted as a 320 kbit/s MP3 (sizes and lengths are rounded).
const MP3_HIGH_KBPS: u64 = 300;

fn is_mp3(path: &str) -> bool {
    path.to_lowercase().ends_with(".mp3")
}

impl Quality {
    /// Whether this quality accepts the file at all.
    fn accepts(self, f: &SearchFile) -> bool {
        match self {
            Quality::Best => true,
            Quality::Lossless => is_lossless(&f.filename),
            Quality::Mp3 => is_mp3(&f.filename),
        }
    }

    /// Whether these files are the preferred kind of this quality.
    fn preferred(self, files: &[&SearchFile]) -> bool {
        match self {
            Quality::Best | Quality::Lossless => files.iter().all(|f| is_lossless(&f.filename)),
            Quality::Mp3 => files.iter().all(|f| f.bitrate >= MP3_HIGH_KBPS),
        }
    }
}

/// Preferred quality, clean, free slot, files, shorter queue, upload speed.
type Rank = (bool, bool, bool, usize, std::cmp::Reverse<u64>, u64);

/// The best folder for `album` by `artist`: its last path part names the album (edition
/// markers aside), its whole path names the artist, it holds 2 to [`MAX_FILES`] audio files
/// that `quality` accepts. With [`Quality::Best`], lossless only when the folder has any.
/// Ranked by the preferred quality, no repeated track number ([`is_clean`]), a free upload
/// slot, more files, a shorter queue, then upload speed.
pub fn pick_folder(
    responses: &[SearchResponse],
    artist: &str,
    album: &str,
    quality: Quality,
) -> Option<Folder> {
    pick_folders(responses, artist, album, quality)
        .into_iter()
        .next()
}

/// Every peer's best folder for [`pick_folder`], best peer first: the next ones are the
/// fallbacks when a peer refuses or cannot be reached (D-412).
pub fn pick_folders(
    responses: &[SearchResponse],
    artist: &str,
    album: &str,
    quality: Quality,
) -> Vec<Folder> {
    let album = aether_ident::text::strip_album_edition(album);
    let mut found: Vec<(Rank, Folder)> = Vec::new();
    for r in responses {
        let mut folders: HashMap<&str, Vec<&SearchFile>> = HashMap::new();
        for f in &r.files {
            if f.size == 0
                || f.size > MAX_FILE_BYTES
                || !is_audio(&f.filename)
                || !quality.accepts(f)
            {
                continue;
            }
            let dir = f
                .filename
                .rfind(['\\', '/'])
                .map_or("", |i| &f.filename[..i]);
            folders.entry(dir).or_default().push(f);
        }
        for (dir, files) in folders {
            let last = dir.rsplit(['\\', '/']).next().unwrap_or("");
            if !names(&words(last), &album) || !names(&words(dir), artist) {
                continue;
            }
            let lossless = files.iter().any(|f| is_lossless(&f.filename));
            let files: Vec<SearchFile> = files
                .into_iter()
                .filter(|f| !lossless || is_lossless(&f.filename))
                .cloned()
                .collect();
            if !(2..=MAX_FILES).contains(&files.len()) {
                continue;
            }
            let rank = (
                quality.preferred(&files.iter().collect::<Vec<_>>()),
                is_clean(&files),
                r.has_free_upload_slot,
                files.len(),
                std::cmp::Reverse(r.queue_length),
                r.upload_speed,
            );
            found.push((
                rank,
                Folder {
                    username: r.username.clone(),
                    files,
                },
            ));
        }
    }
    best_per_peer(found)
}

/// Best first, one per peer (a stable sort keeps the answer order among equals).
fn best_per_peer<R: Ord>(mut found: Vec<(R, Folder)>) -> Vec<Folder> {
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|(_, f)| seen.insert(f.username.clone()))
        .map(|(_, f)| f)
        .collect()
}

/// Words that mark another version of a song when the wanted title lacks them.
const OTHER_VERSION: [&str; 7] = [
    "remix",
    "live",
    "instrumental",
    "karaoke",
    "acoustic",
    "demo",
    "edit",
];

/// The best single file for the track `title` by `artist` (D-404): its file name names the
/// title (bracketed parts such as "(feat. X)" aside) and the same version words
/// ([`OTHER_VERSION`]: a remix only for a remix), its whole path names the artist, `quality` accepts it. Ranked by the
/// preferred quality, a free upload slot, a shorter queue, then upload speed.
pub fn pick_file(
    responses: &[SearchResponse],
    artist: &str,
    title: &str,
    quality: Quality,
) -> Option<Folder> {
    pick_files(responses, artist, title, quality)
        .into_iter()
        .next()
}

/// Every peer's best file for [`pick_file`], best peer first (D-412).
pub fn pick_files(
    responses: &[SearchResponse],
    artist: &str,
    title: &str,
    quality: Quality,
) -> Vec<Folder> {
    let wanted = words(title);
    let bare = title.split(['(', '[']).next().unwrap_or(title).trim();
    let title = if words(bare).is_empty() { title } else { bare };
    type FileRank = (bool, bool, std::cmp::Reverse<u64>, u64);
    let mut found: Vec<(FileRank, Folder)> = Vec::new();
    for r in responses {
        for f in &r.files {
            if f.size == 0
                || f.size > MAX_FILE_BYTES
                || !is_audio(&f.filename)
                || !quality.accepts(f)
            {
                continue;
            }
            let leaf = words(f.filename.rsplit(['\\', '/']).next().unwrap_or(""));
            let other = OTHER_VERSION
                .iter()
                .any(|w| leaf.iter().any(|l| l == w) != wanted.iter().any(|t| t == w));
            if other || !names(&leaf, title) || !names(&words(&f.filename), artist) {
                continue;
            }
            let rank = (
                quality.preferred(&[f]),
                r.has_free_upload_slot,
                std::cmp::Reverse(r.queue_length),
                r.upload_speed,
            );
            found.push((
                rank,
                Folder {
                    username: r.username.clone(),
                    files: vec![f.clone()],
                },
            ));
        }
    }
    best_per_peer(found)
}

/// Where a grab is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Status {
    Searching,
    /// `files` downloads were queued (`skipped` were already held by another request). Of the
    /// downloads followed (`ids`), `done` are in the library, `failed` gave up and `pending`
    /// still run; the status route counts them when asked.
    Queued {
        files: usize,
        skipped: usize,
        #[serde(skip)]
        ids: Vec<Uuid>,
        done: usize,
        failed: usize,
        pending: usize,
    },
    /// No folder named the album.
    NotFound,
    /// The search or the queueing failed.
    Failed,
}

struct Grab {
    profile: ProfileId,
    created: Instant,
    status: Status,
}

/// The process's album grabs, by id, for their owners.
#[derive(Clone, Default)]
pub struct Grabs(Arc<Mutex<HashMap<Uuid, Grab>>>);

impl Grabs {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Grab>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new grab in [`Status::Searching`]; expired ones go, then the oldest while full.
    pub fn open(&self, profile: ProfileId) -> Uuid {
        let id = Uuid::new_v4();
        let mut grabs = self.lock();
        grabs.retain(|_, g| g.created.elapsed() <= STATUS_TTL);
        while grabs.len() >= MAX_GRABS {
            let Some(oldest) = grabs.iter().min_by_key(|(_, g)| g.created).map(|(k, _)| *k) else {
                break;
            };
            grabs.remove(&oldest);
        }
        grabs.insert(
            id,
            Grab {
                profile,
                created: Instant::now(),
                status: Status::Searching,
            },
        );
        id
    }

    pub fn set(&self, id: Uuid, status: Status) {
        if let Some(g) = self.lock().get_mut(&id) {
            g.status = status;
        }
    }

    /// The grab's status for its owner.
    pub fn status(&self, id: Uuid, profile: ProfileId) -> Option<Status> {
        let grabs = self.lock();
        let g = grabs.get(&id)?;
        (g.profile == profile && g.created.elapsed() <= STATUS_TTL).then(|| g.status.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> SearchFile {
        SearchFile {
            filename: path.into(),
            size: 30_000_000,
            length: Some(300),
            sample_rate: None,
            bit_depth: None,
            bitrate: 0,
        }
    }

    fn peer(name: &str, free: bool, paths: &[&str]) -> SearchResponse {
        SearchResponse {
            username: name.into(),
            has_free_upload_slot: free,
            upload_speed: 1000,
            queue_length: 0,
            files: paths.iter().map(|p| file(p)).collect(),
        }
    }

    #[test]
    fn the_lossless_folder_naming_the_album_wins() {
        let mp3 = peer(
            "mp3",
            true,
            &[
                "@@a\\Music\\Bathory\\1995 - Octagon\\01 - Immaculate Pinetreeroad.mp3",
                "@@a\\Music\\Bathory\\1995 - Octagon\\02 - Psychopath.mp3",
                "@@a\\Music\\Bathory\\1995 - Octagon\\02 - Psychopath.mp3",
            ],
        );
        let flac = peer(
            "flac",
            false,
            &[
                "music/Bathory - Octagon (Remaster) [FLAC]/01.flac",
                "music/Bathory - Octagon (Remaster) [FLAC]/02.flac",
                "music/Bathory - Octagon (Remaster) [FLAC]/cover.jpg",
                "music/Bathory - Octagon (Remaster) [FLAC]/02.log",
            ],
        );
        let wrong = peer(
            "wrong",
            true,
            &[
                "x/Bathory - Hammerheart/01.flac",
                "x/Bathory - Hammerheart/02.flac",
                "x/Bathory - Hammerheart/03.flac",
            ],
        );
        let pick = pick_folder(&[mp3, wrong, flac], "Bathory", "Octagon", Quality::Best).unwrap();
        assert_eq!(pick.username, "flac");
        assert_eq!(
            pick.files
                .iter()
                .map(|f| f.filename.as_str())
                .collect::<Vec<_>>(),
            [
                "music/Bathory - Octagon (Remaster) [FLAC]/01.flac",
                "music/Bathory - Octagon (Remaster) [FLAC]/02.flac"
            ]
        );
    }

    #[test]
    fn a_folder_without_the_artist_one_file_or_another_album_is_never_picked() {
        let peers = [
            peer("a", true, &["Octagon/01.flac", "Octagon/02.flac"]),
            peer("b", true, &["Bathory/Octagon/01.flac"]),
            peer(
                "c",
                true,
                &[
                    "Bathory/Octagonal Stuff/01.flac",
                    "Bathory/Octagonal Stuff/02.flac",
                ],
            ),
        ];
        assert_eq!(
            pick_folder(&peers, "Bathory", "Octagon", Quality::Best),
            None
        );
        let words = [peer(
            "e",
            true,
            &[
                "P/Perturbator/2014 - Dangerous Days/01.flac",
                "P/Perturbator/2014 - Dangerous Days/02.flac",
            ],
        )];
        assert_eq!(
            pick_folder(
                &words,
                "Perturbator",
                "Dangerous Days (Deluxe Edition)",
                Quality::Best
            )
            .unwrap()
            .username,
            "e"
        );
        let nested = [peer(
            "d",
            true,
            &["Bathory/Octagon/01.flac", "Bathory/Octagon/02.flac"],
        )];
        assert_eq!(
            pick_folder(&nested, "Bathory", "Octagon", Quality::Best)
                .unwrap()
                .username,
            "d"
        );
        let twice = peer(
            "twice",
            true,
            &[
                "Bathory/Octagon/01 A.flac",
                "Bathory/Octagon/01 A (1).flac",
                "Bathory/Octagon/02 B.flac",
            ],
        );
        let once = peer(
            "once",
            false,
            &["Bathory/Octagon/01 A.flac", "Bathory/Octagon/02 B.flac"],
        );
        assert_eq!(
            pick_folder(&[twice, once], "Bathory", "Octagon", Quality::Best)
                .unwrap()
                .username,
            "once"
        );
    }

    fn rated(path: &str, kbps: u64) -> SearchFile {
        SearchFile {
            bitrate: kbps,
            ..file(path)
        }
    }

    #[test]
    fn the_quality_choice_filters_and_ranks_the_folders() {
        let flac = peer(
            "flac",
            false,
            &["Bathory/Octagon/01.flac", "Bathory/Octagon/02.flac"],
        );
        let mut low = peer("low", true, &[]);
        low.files = vec![
            rated("Bathory/Octagon/01.mp3", 192),
            rated("Bathory/Octagon/02.mp3", 192),
        ];
        let mut high = peer("high", false, &[]);
        high.files = vec![
            rated("Bathory/Octagon/01.mp3", 320),
            rated("Bathory/Octagon/02.mp3", 319),
        ];
        let all = [low.clone(), flac.clone(), high.clone()];
        let pick = |peers: &[SearchResponse], q| {
            pick_folder(peers, "Bathory", "Octagon", q).map(|f| f.username)
        };
        assert_eq!(pick(&all, Quality::Best).as_deref(), Some("flac"));
        assert_eq!(pick(&all, Quality::Lossless).as_deref(), Some("flac"));
        assert_eq!(pick(&all, Quality::Mp3).as_deref(), Some("high"));
        assert_eq!(pick(&[low.clone(), high], Quality::Lossless), None);
        // Best without any lossless: the free slot of the 192 kbit/s peer still counts.
        assert_eq!(pick(&[low], Quality::Best).as_deref(), Some("low"));
    }

    #[test]
    fn a_track_grab_picks_one_file_naming_the_title_and_artist() {
        let peers = [
            peer("remix", true, &["Daft Punk/RAM/08 Get Lucky (Remix).flac"]),
            peer("other", true, &["Pharrell/08 Get Lucky.flac"]),
            peer(
                "mp3",
                true,
                &["Daft Punk - Random Access Memories/08 - Get Lucky.mp3"],
            ),
            peer(
                "flac",
                false,
                &[
                    "Music/Daft Punk/Random Access Memories/08 - Get Lucky.flac",
                    "Music/Daft Punk/Random Access Memories/09 - Beyond.flac",
                ],
            ),
        ];
        let pick = pick_file(
            &peers,
            "Daft Punk",
            "Get Lucky (feat. Pharrell Williams)",
            Quality::Best,
        )
        .unwrap();
        assert_eq!(pick.username, "flac");
        assert_eq!(pick.files.len(), 1);
        assert!(pick.files[0].filename.ends_with("08 - Get Lucky.flac"));
        assert_eq!(
            pick_file(&peers, "Daft Punk", "Get Lucky", Quality::Mp3)
                .unwrap()
                .username,
            "mp3"
        );
        assert_eq!(
            pick_file(&peers, "Daft Punk", "Get Lucky (Remix)", Quality::Best)
                .unwrap()
                .username,
            "remix"
        );
        assert_eq!(pick_file(&peers, "Daft Punk", "Touch", Quality::Best), None);
    }

    #[test]
    fn a_status_is_only_its_owners() {
        let grabs = Grabs::default();
        let (ana, ben) = (
            ProfileId::new(Uuid::new_v4()),
            ProfileId::new(Uuid::new_v4()),
        );
        let id = grabs.open(ana);
        assert_eq!(grabs.status(id, ana), Some(Status::Searching));
        assert_eq!(grabs.status(id, ben), None);
        grabs.set(
            id,
            Status::Queued {
                files: 3,
                skipped: 1,
                ids: vec![Uuid::new_v4()],
                done: 0,
                failed: 0,
                pending: 1,
            },
        );
        assert_eq!(
            serde_json::to_value(grabs.status(id, ana).unwrap()).unwrap(),
            serde_json::json!({"state": "queued", "files": 3, "skipped": 1, "done": 0, "failed": 0, "pending": 1})
        );
    }
}
