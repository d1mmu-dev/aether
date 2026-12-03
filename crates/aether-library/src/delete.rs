//! Deleting a song, album or artist from the library on purpose (M10 S16, D-382), a `library`
//! queue job so it never runs beside a scan. The rows go first ([`library::delete`]); then, unless
//! the files are kept (their paths are then excluded from scans), the files are unlinked and the
//! folders they leave empty removed, up to the library root. A file reached through a link is never
//! unlinked: the route refuses such a delete up front, and this only skips one that appeared since.

use std::collections::HashSet;
use std::path::Path;

use aether_core::events::Event;
use aether_db::library::{self, Target};
use tracing::{info, warn};

use crate::scan::{self, LibraryCtx, ScanError};

/// What a delete removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Deleted {
    pub tracks: usize,
    pub files: usize,
}

pub async fn run(ctx: &LibraryCtx, target: Target, keep_files: bool) -> Result<Deleted, ScanError> {
    let cache = ctx.data_dir.join("transcode");
    let retired = library::delete(&ctx.pool, target, keep_files, Some(&cache)).await?;
    let root = ctx.root.get();
    let files = if keep_files {
        0
    } else {
        let paths = retired.paths.clone();
        tokio::task::spawn_blocking(move || unlink(&root, &paths)).await?
    };
    for path in &retired.artifacts {
        if let Err(e) = tokio::fs::remove_file(path).await
            && e.kind() != std::io::ErrorKind::NotFound
        {
            warn!(path = %path.display(), error = %e, "could not unlink a transcode of a deleted track");
        }
    }
    aether_db::genres::prune_unused(&ctx.pool).await?;
    for (owner, playlist) in &retired.playlists {
        ctx.events.publish(Event::for_profile(
            *owner,
            serde_json::json!({"type": "playlist:updated", "playlistId": playlist, "deleted": false}),
        ));
    }
    scan::refresh_albums(&ctx.pool, retired.albums.iter().copied().collect()).await?;
    scan::prune_empty(ctx).await?;
    info!(
        ?target,
        tracks = retired.tracks,
        files,
        keep_files,
        "deleted from the library"
    );
    Ok(Deleted {
        tracks: retired.tracks,
        files,
    })
}

/// Files that only accompany songs (D-382): covers and images, rip notes, playlists, cue sheets,
/// checksums, rip logs and desktop clutter.
const COMPANIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "txt", "nfo", "sfv", "m3u", "m3u8", "cue", "log",
    "md5", "ffp", "accurip", "db", "ini", "ds_store",
];

/// The folder holds only companion files: no song, no subfolder, nothing else.
fn only_companions(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().all(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy().to_lowercase();
        let ext = name.rsplit_once('.').map_or("", |(_, x)| x);
        e.file_type().is_ok_and(|t| t.is_file())
            && !crate::tags::is_audio(Path::new(&name))
            && COMPANIONS.contains(&ext)
    })
}

/// Unlinks the files at `paths` (library-relative) and then each folder they leave empty, up to
/// (not including) `root`. Returns the files unlinked; failures are logged, never undo the delete.
pub fn unlink(root: &Path, paths: &[String]) -> usize {
    let mut removed = 0;
    let mut folders = HashSet::new();
    for rel in paths {
        let Some(full) = scan::library_path(root, rel) else {
            warn!(%rel, "refused to unlink a path outside the library");
            continue;
        };
        if scan::symlinked(root, rel) {
            warn!(%rel, "kept a file reached through a link");
            continue;
        }
        match std::fs::remove_file(&full) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!(%rel, error = %e, "could not unlink a deleted track"),
        }
        let mut dir = Path::new(rel).parent();
        while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
            folders.insert(d.to_path_buf());
            dir = d.parent();
        }
    }
    // Deepest first, so a folder emptied by its emptied subfolder goes too. A folder left with no
    // song loses its companion files (covers, rip notes, playlists, checksums) first; one holding
    // anything else stays.
    let mut folders: Vec<_> = folders.into_iter().collect();
    folders.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in folders {
        let dir = root.join(d);
        if only_companions(&dir) {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|t| t.is_file()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&dir);
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlinks_files_and_the_folders_they_empty_only() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        std::fs::create_dir_all(r.join("A/One")).unwrap();
        std::fs::create_dir_all(r.join("A/Two")).unwrap();
        std::fs::create_dir_all(r.join("B/Three")).unwrap();
        for f in [
            "A/One/1.mp3",
            "A/One/2.mp3",
            "A/Two/1.mp3",
            "B/Three/1.mp3",
            "B/Three/cover.jpg",
        ] {
            std::fs::write(r.join(f), b"x").unwrap();
        }
        let n = unlink(
            r,
            &[
                "A/One/1.mp3".into(),
                "A/One/2.mp3".into(),
                "B/Three/1.mp3".into(),
                "../x.mp3".into(),
                "A/gone.mp3".into(),
            ],
        );
        assert_eq!(n, 3);
        assert!(!r.join("A/One").exists(), "emptied album folder goes");
        assert!(
            r.join("A/Two/1.mp3").exists(),
            "sibling album stays, so does its artist folder"
        );
        assert!(
            !r.join("B").exists(),
            "a cover alone does not keep a folder"
        );
    }

    #[test]
    fn companions_go_only_when_no_song_or_other_file_stays() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        for d in ["A/One", "A/Two", "A/Three"] {
            std::fs::create_dir_all(r.join(d)).unwrap();
        }
        for f in [
            "A/One/1.flac",
            "A/One/cover.jpg",
            "A/One/rip.nfo",
            "A/One/x.sfv",
            "A/One/list.m3u",
            "A/Two/1.flac",
            "A/Two/2.flac",
            "A/Two/cover.jpg",
            "A/Three/1.flac",
            "A/Three/my notes.odt",
        ] {
            std::fs::write(r.join(f), b"x").unwrap();
        }
        unlink(
            r,
            &[
                "A/One/1.flac".into(),
                "A/Two/1.flac".into(),
                "A/Three/1.flac".into(),
            ],
        );
        assert!(
            !r.join("A/One").exists(),
            "only companions left: the folder goes"
        );
        assert!(
            r.join("A/Two/cover.jpg").exists(),
            "a song stays, so its cover stays"
        );
        assert!(
            r.join("A/Three/my notes.odt").exists(),
            "an unknown file keeps the folder"
        );
        assert!(r.join("A").exists());
    }

    #[cfg(unix)]
    #[test]
    fn never_unlinks_through_a_link() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("1.mp3"), b"x").unwrap();
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("L")).unwrap();
        assert_eq!(unlink(root.path(), &["L/1.mp3".into()]), 0);
        assert!(outside.path().join("1.mp3").exists());
    }
}
