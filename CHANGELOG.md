# Changelog

Every difference from upstream kima-hub is recorded in [docs/DIVERGENCES.md](docs/DIVERGENCES.md) under the
`D-…` number given here.

## Unreleased

- Equalizer in the web player: ten bands, presets and a pre-amp in Settings > Playback and from a button in the
  player, applied at once and saved for each profile; your own slider settings stay under "Custom"
  (`/api/settings/equalizer`, D-418).
- Phones: one tap on a song plays it, also in the search results. All pages are in the bottom navigation, the ones
  without a tab under "More"; the side menu is gone (D-419).
- Phones: the page no longer stays zoomed in after a double tap or after typing in a field (D-419).
- The search field has a button that clears it; Escape does the same (D-419).
- Search offers Soulseek with one button, at once when the library has no such music, instead of mode buttons
  (D-420).
- Interface fixes from a review of every page: readable radio tiles, avatars and warnings in the light theme; dialogs
  take the keyboard focus, so Escape closes them; long album titles in a mix no longer run over the duration; the
  browser tab names the page; an unknown address shows "Page not found"; a phone held sideways keeps clear of the
  notch; the open tab of Statistics stays in view and its "Tracks analysed" counts.
- Songs look and work the same in every list: cover, title, artist, length and the heart, with everything else in one
  menu. Playlists are arranged in a "Change order" mode. The full player can like a song and add it to a playlist
  (D-421).
- vertigo 0.15.4 (from 0.14.5) with wasmtime 52. It brings upstream security fixes for text in `<style>` and
  `<script>` in server-rendered pages. The patched copy of vertigo-cli is gone: loading the SSR module compiled
  ahead is upstream now (D-407). Building from source needs Rust 1.98.

## 0.3.0 — 2026-12-17

The first release under the Aether name, and the first with the Rust/WASM web app (kima-web) as the only
frontend. 437 commits since 0.2.0.

### Library tidy-up (beets-like)
- Organizer page with an editable folder pattern using `$variables` (`$albumartist/$album ($year)/$track $title`
  by default, a separate pattern for compilations), move preview, apply and undo (D-414).
- Metadata identification page: search MusicBrainz for an album, compare candidates, write the tags into the
  files, skip, undo, then organize that album (D-415).
- Duplicate songs and albums, with a suggested copy to keep; deletion only after a double confirm (D-416).
- Library health: albums without a cover, lyrics or MusicBrainz id, missing and unreadable files, with one-click
  fixes where a job exists (D-417).
- Delete songs, albums and artists, optionally keeping their files (D-382).

### Soulseek and discovery
- Managed slskd: settings, network state, account, search, downloads with safe publication into the library
  (D-291..D-307).
- Grab a whole missing album or single songs from an album page, by quality; an artist's albums the library
  lacks; missing tracks shown greyed out (D-402..D-409).
- A grab falls back to the next peer (up to 3) when a peer is busy or unreachable; lost creations are settled
  from slskd instead of waiting for a person (D-412).
- Search finds artists, albums and songs outside the library on MusicBrainz; the library answers first (D-410,
  D-411).

### Listening
- Home page, radio, mixes and "Made for you" (D-260..D-283); mood heads built from text with CLAP (D-386, D-387).
- Vibe map as a 3-D WebGL star field, song paths and blends.
- Expanded player with synchronised lyrics, queue panel, keyboard shortcuts and OS media controls; favourites
  shared with Subsonic stars.
- Listening statistics as chapters (coverage, decades, listening clock, play sources).
- Installable app: manifest, icons, a service worker caching cover art (D-376).

### Machine learning
- Remote ML servers listed in settings, with local fallback and an optional API key (D-395); each track read and
  sent once; a GPU image for CUDA (D-394).
- Analysis copies when reflinks are impossible (NFS/SMB libraries).

### Security and hardening
- Two-factor sign-in with recovery codes (D-391); sign-in sessions stored with refresh rotation (D-396); profile
  PINs (D-397); stream-only tokens in media URLs (D-389).
- CSP without `unsafe-inline` (D-398), trusted proxies (`AETHER_TRUSTED_PROXIES`), per-address request limits,
  ffmpeg confined with Landlock, app tokens as `X-API-Key`.
- Kids profiles: explicit music hidden, approved music only.
- Alerts tray for downloads, enrichment errors and unreadable secrets (D-393).

### Web app
- Polish and English interface, themes Midnight Slate, Abyss, Graphite and Daylight (D-286, D-287).
- Album and artist pages with editable details, settings for users, library processing, enrichment, updates and
  Fanart.tv.

### Subsonic
- Podcast channels carry the `status` attribute, so Amperfy lists them (D-413).

### Fixes worth knowing
- Tag writing no longer refuses files with empty fields such as `ARRANGER=` (D-415).
- iPhone installed app: the top bar stays below the status bar; a replaced song stops instead of playing on.
- wasmtime 50.0.5 (RUSTSEC-2026-0691..0693).

### Upgrade
Back up the database first (`pg_dump -Fc`, see README). Migrations run on start.

### Not in this release
Audiobooks, Chromecast/AirPlay, native apps, radio in Subsonic clients, Lidarr, share links and offline
listening in the web app are planned for later versions.
