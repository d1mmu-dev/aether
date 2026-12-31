# Aether

Aether is a self-hosted music server inspired by
[Chevron7Locked's kima-hub](https://github.com/Chevron7Locked/kima-hub).

It combines a single Rust `aether` binary and Postgres with `aether-web`, a Rust/WASM
frontend (Vertigo) rendered on the server. `aether-web` is the only frontend: no Next.js or Node
runs in the Docker image, the production server or CI. Functional and visual comparisons use an
external kima-hub checkout (`tools/prepare-kima-hub-reference.sh`, `tools/run-aether-web-visual.sh`,
configured by `AETHER_UPSTREAM_REFERENCE`); see [`crates/aether-web/README.md`](crates/aether-web/README.md)
and [`docs/DIVERGENCES.md`](docs/DIVERGENCES.md) for implementation details and differences.
Licensed under GPL-3.0-only; see [`LICENSE`](LICENSE) and the
[third-party notices for bundled web assets](crates/aether-web/assets/NOTICE.md).

## Status

Release candidate for 1.0. Library and playback, Subsonic, identification and the autotagger,
audio analysis and the vibe engine (CLAP, on the CPU, a local GPU or a remote machine-learning
server), mixes and radio, podcasts, listening statistics, profiles with a PIN, sign-in sessions
with two-factor authentication, notifications and Soulseek downloads are in. Audiobooks, casting
to TVs and the remaining integrations come in the next version. The current state, with commits
and test evidence, is in [`docs/STATUS.md`](docs/STATUS.md) (Polish).

## How it fits together

![Aether components and deployment options](docs/architecture.svg)

One image runs everything a small setup needs; each other box is optional or has alternatives:

- **Database:** the bundled PostgreSQL with pgvector (default), or your own through `DATABASE_URL`.
- **Audio analysis:** the local CPU (default), the GPU image, or one or more remote `aether ml` servers; the hub
  falls back to its CPU when none answers.
- **Music:** a local disk (reflink snapshots on btrfs or XFS) or a NAS over NFS or SMB (see
  [Library on a NAS](#library-on-a-nas)).
- **Outside your LAN:** a TLS reverse proxy in front, with `AETHER_PUBLIC_URL` and `AETHER_TRUSTED_PROXIES`.
- **Soulseek:** off by default; a managed or your own slskd, optionally behind a VPN container.
- **Lookups:** every public service can be switched off at once with `AETHER_NET_DENY_REAL`.

## Quick start

```bash
docker compose up
```

Then open <http://localhost:3030> and register. The first account becomes the admin. The image
bundles Postgres, `ffmpeg` and the `aether` binary; state lives in the `aether_data` volume (`/data`).
The bundled Postgres gets a random password on first start (`/data/postgres-password`, readable by
root only) and aether connects as an unprivileged `aether` role. Put your
music in `./music` or set `MUSIC_DIR` to its location (mounted read-write at `/music`; embeddings keep a private snapshot directory `/music/.aether-snapshots` on the same mount, see [docs/m4-input-snapshots.md](docs/m4-input-snapshots.md)); the `.aether-snapshots` directory is visible in the library on the host. A library on NFS, SMB or another filesystem without reflinks (or mounted read-only) works too: see [Library on a NAS](#library-on-a-nas).

### Docker Compose example

No clone needed: save this as `compose.yml` in an empty directory, set the music path, and run
`docker compose up -d`. The first start builds the image from this repository (about 20–40 minutes,
it compiles the Rust code); later starts take seconds. Then open <http://localhost:3030> and register:
the first account becomes the admin.

```yaml
services:
  aether:
    build: https://github.com/d1mmu-dev/aether.git#main
    image: aether:local
    ports:
      # This machine only. For other devices on a trusted LAN use "3030:3030"; on the internet keep
      # this line and put a TLS reverse proxy in front (see "Exposing it").
      - "127.0.0.1:3030:3030"
    volumes:
      # Your music, read-write: embeddings keep a private snapshot directory on the same mount.
      # Music on NFS/SMB: mount it read-only and see "Library on a NAS".
      - /path/to/music:/music
      - aether_data:/data
      # Optional: the CLAP model (clap/) and vibe assets (vibe/), see "Vibe engine".
      # - /path/to/models:/models:ro
    environment:
      - AETHER_SNAPSHOT_DIR=/music/.aether-snapshots
      - TZ=Europe/Warsaw
      # - AETHER_CLAP_MODEL_DIR=/models/clap
      # - AETHER_VIBE_ASSET_DIR=/models/vibe
      # Behind a reverse proxy: its address, and the public URL.
      # - AETHER_TRUSTED_PROXIES=172.16.0.0/12
      # - AETHER_PUBLIC_URL=https://music.example.com
    # Hardening: a read-only image, no privilege gain, only the capabilities the entrypoint needs
    # (start Postgres, fix volume owners, drop to the aether user, forward the stop signal).
    read_only: true
    tmpfs:
      - /tmp
      - /run/postgresql:mode=1777
    security_opt:
      - no-new-privileges:true
    cap_drop: [ALL]
    cap_add: [CHOWN, DAC_OVERRIDE, FOWNER, SETUID, SETGID, KILL]
    pids_limit: 1024
    # Raise for big libraries with CLAP analysis on the CPU.
    mem_limit: 8g
    restart: unless-stopped
    # aether drains for up to 10 s, then the bundled Postgres needs time to stop cleanly.
    stop_grace_period: 30s

volumes:
  aether_data: {}
```

Upgrade with `docker compose build --pull && docker compose up -d` (back up first, see below).
The image bundles Postgres, so this one service is the whole server.

### Backups and upgrades

Back up the database before every upgrade: a new image runs its migrations on start, and there
is no downgrade. With the bundled Postgres (run in the directory of your compose file):

```bash
# backup (the server can keep running)
(umask 077; docker compose exec -T aether gosu postgres pg_dump -Fc aether > aether.dump)

# upgrade (a clone of this repository; with the example above: docker compose build --pull)
git pull && docker compose up -d --build

# restore (stops aether, loads the dump into /data/postgres, starts aether again)
docker compose stop aether
docker compose run --rm --no-deps -T --entrypoint bash aether -c 'gosu postgres pg_ctl -D /data/postgres -w start >/dev/null && gosu postgres pg_restore --clean --if-exists -d aether; rc=$?; gosu postgres pg_ctl -D /data/postgres -w stop >/dev/null; exit $rc' < aether.dump
docker compose start aether
```

The dump holds accounts, playlists, plays and analysis results; the music, the cover cache and the
models stay where they are. Saved secrets (API keys, 2FA) are encrypted with the key in
`/data/secrets.json`: keep the `aether_data` volume, or a copy of that file, with the dump.

### Exposing it

Compose publishes port 3030 on loopback only, over plain HTTP. For a trusted LAN publish it on
every interface (`ports: ["3030:3030"]`). On the internet keep loopback and put a TLS reverse proxy
(Caddy, nginx, Traefik) in front. Behind HTTPS the sign-in cookie gets `Secure`, and answers carry HSTS when a
trusted proxy sends `X-Forwarded-Proto: https`. The sign-in limiter counts attempts per client address: set
`AETHER_TRUSTED_PROXIES` to the proxy's address (a proxy on the host or in the compose network
reaches the container from a Docker bridge address: `172.16.0.0/12`), or every client shares the proxy's address and one person guessing at a username
blocks its password sign-in for everyone. `X-Forwarded-For` from any other peer is ignored.

### Library on a NAS

A library on NFS or SMB (a Synology, say) works; the hub copies each track while it analyses it, because a network
mount cannot make the free copy-on-write snapshots a local Btrfs/XFS library uses:

```yaml
    volumes:
      - /mnt/music:/music:ro          # the NAS share; read-only is enough
      - aether_data:/data             # keep on a LOCAL disk: Postgres lives here
      - ./snapshots:/snapshots        # LOCAL disk: one temporary copy per track being analysed
      - ./models:/models:ro
    environment:
      - AETHER_SNAPSHOT_DIR=/snapshots
      - AETHER_CLAP_MODEL_DIR=/models/clap
      - AETHER_VIBE_ASSET_DIR=/models/vibe
```

- The snapshot directory must be on a local disk (ext4, Btrfs, XFS). NFS and SMB cannot hold its unnamed temporary
  files; startup logs `snapshot directory validated ... copy=true` when it is right and blocks audio analysis with the
  reason when it is not. Only the tracks being analysed are there at once (a few files).
- Keep `/data` on a local disk as well: the bundled Postgres does not belong on NFS (a dropped mount or a NAS reboot can
  corrupt it, and every write waits for the network). Back the database up to the NAS instead (see "Backups and
  upgrades").
- Read-only music turns off writing tags into files and the organizer's move mode; everything else works.
- With a remote ML server (see "Remote machine learning") the hub reads each file once and sends it to that server.

## Library

The library is whatever is under `MUSIC_PATH` (`/music` in the image). Tags are read from the
files; missing fields fall back to the folder names. Albums are grouped per album artist, title
and year, so a remaster stays a separate album while CD1/CD2 folders still merge.

**Watching.** aether watches the folder and picks up added, changed, renamed and removed files
without a full rescan; a file still being copied is read once it stops changing. A full
reconcile also runs at startup.

- `AETHER_WATCH_MODE=auto` (default) uses native file events and falls back to polling if they
  fail. `poll` always polls, every `AETHER_WATCH_POLL_SECS` seconds (default `60`, must be
  greater than 0). `off` watches nothing.
- On Linux, native watching can hit the inotify limit on large libraries (the watcher status,
  `GET /api/library/watch-status`, then
  names `fs.inotify.max_user_watches`). Raise it on the host, for example
  `sudo sysctl fs.inotify.max_user_watches=524288`, or use `poll`. Network mounts (SMB/NFS)
  usually do not deliver events, so use `poll` there.
- Files that disappear are flagged missing and retired only after 7 days. A mass-missing guard
  (at least 10 missing tracks and more than 10% of the library) prevents retirement; when a
  same-slot copy exists, history is handed over. `GET /api/library/removals` is an admin-only,
  newest-first audit of retired tracks (`count`, `removals`; optional `limit` and `offset`).
  Restoring a file before retirement clears its missing flag. There is no `RECONCILE_MODE`
  switch as upstream has: the 7-day grace is fixed, and `AETHER_WATCH_MODE=off` stops the
  event-driven scans (D-161).
- `POST /api/library/scan` (admin) requests a normal reconcile, which skips files whose size and
  modification time are unchanged; it answers with the `jobId` that
  `GET /api/library/scan/status/:jobId` reports on.
- `POST /api/library/refile` (admin) queues a one-off re-file: a forced full reconcile that
  re-reads every present file, unchanged ones included, and files each album again under the
  artist elected from all its songs. It answers 202 `{"message":"Re-filing albums by their tags"}`,
  or 409 while a re-file is already queued or running. Albums or artists a person edited and
  folders with an unreadable file or disc subfolder are left as they are; row ids, plays and
  playlists are kept. The outcome is logged (`library re-file finished`), not returned (D-168).

**Streaming.** `GET /api/library/tracks/:id/stream?quality=...` supports `original` (the file as
is, with range requests for seeking), `high` (MP3 320 kbps), `medium` (MP3 192 kbps) and `low`
(MP3 128 kbps). Transcodes need `ffmpeg` on the `PATH` (the Docker image
bundles it) and are cached under `AETHER_DATA_DIR/transcode`, up to
`AETHER_TRANSCODE_CACHE_MB`.

**Needs attention.** Settings > Library Tools > Needs attention (admin) lists albums whose
details were guessed from folder names or look wrong: missing artist, album or year,
conflicting years, missing or duplicate track numbers, and tracks reached through symlinks.

### Organizer

Settings > Library Tools > Organize library (admin) previews and applies a clean layout:
`Album artist/Year - Album/NN - Title.ext` (multi-disc `D-NN`, compilations under
`Various Artists`). Nothing is changed until you apply a previewed run, files are never
overwritten, and every step is journaled in Postgres, so a run resumes after a crash.
Previews may cover selected albums, and are grouped by album. `.lrc` and `.nfo` sidecars
travel with their album; a scoped move leaves sidecars in a folder shared with an out-of-scope album.

- **Copy** (default, safe): writes the organized tree to `AETHER_ORGANIZE_TARGET` and leaves the
  originals alone. Mount a writable folder for it, for example uncomment the `/organized`
  volume in `docker-compose.yml` and set `AETHER_ORGANIZE_TARGET=/organized`. Without it, copy
  mode is unavailable. Once happy, use **Switch library to the organized copy** to make that
  folder the library root; plays and playlists carry over. A copy that has not been switched
  to can be undone (the copies are deleted).
- **Move**: renames files inside `MUSIC_PATH`, which must be mounted writable (the default compose file already does).
  Undo restores every original path from the journal.

### Autotagger

Settings > Library Tools > Match albums lets an admin search MusicBrainz for album releases,
review stored candidates, track mappings and proposed changes, and apply a match. Stored snapshots
can be applied or undone even with `AETHER_IDENTIFY=off`; searching needs identification enabled.
Choose a target:

- **Database (`db`)** stores overrides without changing music files, including on a read-only library.
- **Files (`files`)** writes tags to the library only when it is writable and the files are supported;
  optionally reorganize the album after tagging.
- **Copy (`copy`)** writes tags only to a writable organized copy, after a qualifying whole-library
  copy run covers the album. The original library files are not written.

The compose file mounts the library read-write, so all three modes are available; a read-only
library offers database-only and, after a qualifying copy run, copy. Writes are journaled and checked to preserve audio; unsupported
or unsafe files are refused. Undo restores the previous values where safe, but can be refused if files
changed or identities collide. Resolve such collisions before retrying; no accept-as-is operation is
currently provided. Automatic application of strong matches (`autotagAutoApply`) is off by default;
when enabled it targets `db` or writable `files`, never reorganizing automatically.

### Identification

Once a library is scanned, aether identifies it on its own, with no button to press: each track's
MusicBrainz recording (from file tags first, then an AcoustID fingerprint match), then
artist photos, biographies, similar artists and genres, album cover fallbacks and synced lyrics.
Progress shows under Settings > Library Tools; new files are picked up as they arrive. Identification
itself only fills the database; the separate autotagger can write tags when explicitly configured.

Admins can `POST /api/enrichment/rerun` with `{"step":"<step>"}` to reset that step and its
dependent answers, where `<step>` is one of upstream's six: `identification`, `artists`, `analysis`,
`vectors`, `moods`, `similarity` (the clear matrix is upstream's, D-188); the reply includes
`artists`, `tracks`, `vectors` and `message`, and an unknown step returns 400 (D-112).

- **Switch it off.** `AETHER_IDENTIFY=off` stops every outbound lookup for the whole server. An admin can
  also turn "Auto enrich metadata" off in Settings > Artwork; the environment switch wins and
  the toggle then says so.
- **AcoustID key.** No AcoustID key ships with aether. Register an application at
  <https://acoustid.org/new-application> and enter the key in Settings > Artwork (or set
  `ACOUSTID_CLIENT_KEY`). Without one, fingerprints are still made but nothing is asked of AcoustID;
  tracks with usable tags are matched by MusicBrainz id or name. A fanart.tv key is optional and entered
  the same way (or `FANART_API_KEY`). Saved keys are never shown again; the page says "Saved".
- **First run on a big library is slow.** MusicBrainz is asked at most once every 1.1 seconds, and
  an untagged track takes one to three requests: about 6-18 hours for 20 000 untagged tracks.
  Tagged files cost nothing, and later runs reuse a cache. Progress survives restarts. For a large library
  point `MUSICBRAINZ_BASE_URL` at a local MusicBrainz mirror.
- Fingerprinting uses half the CPU cores by default; set `AETHER_FINGERPRINT_WORKERS` to change that.

## Vibe engine (M5)

The upstream vibe engine is ported (matching formula, library state, map layout, learned moods, similar
tracks, alchemy, song path, text search, CLAP zero-shot readings, similar-artist re-rank and Subsonic
`getSimilarSongs`/`getSimilarSongs2`). It runs on the native music CLAP checkpoint (`laion-clap-music-onnx-v1`:
`music_audio.onnx`, `music_text.onnx` and RoBERTa's `tokenizer.json` in `AETHER_CLAP_MODEL_DIR`, SHA-256-pinned; D-194)
and the private feel probe below. Without them `/api/system/features` answers `"vibeEmbeddings": false`, nothing is
eligible, and the routes degrade as spec §4.4 and D-182 describe; the server starts normally. The model files are
not distributed (noncommercial, private): the Docker image and CI do not contain them.

**Vectors from M4's general CLAP model** are never used by the vibe engine. Once the music model is available (checked
at startup; models added later count after a restart), enrichment re-embeds those tracks by itself, without deleting
anything: each old vector is kept until its replacement is written, and the library's similarity and mood state stay
as they are while the tracks are re-embedded (D-194). The enrichment re-run from the `vectors` step
(`POST /api/enrichment/rerun {"step":"vectors"}`) is a different, destructive tool: it deletes every stored vector,
including correct music vectors, together with the similarity and mood state, and re-embeds the whole library. It is
never run automatically; use it only when you want that.

A real-model end-to-end run on 30 generated tracks passed (`docs/testing/vibe-e2e.md`); the 20-real-track parity and
recall gates have not been run.

### GPU image

Audio analysis (the CLAP audio encoder) can run on an NVIDIA GPU. Build the GPU image and start it with the GPU
override (linux/amd64 only; the host needs an NVIDIA driver for CUDA 12 and the NVIDIA Container Toolkit):

```sh
AETHER_MODELS_DIR=/path/to/models docker compose -f docker-compose.yml -f docker-compose.gpu.yml up -d --build
```

The image bundles ONNX Runtime GPU 1.22 with the CUDA 12 and cuDNN 9 libraries it needs (the image is about 6 GB, the CPU
image 1.4 GB), each pinned by SHA-256 in `scripts/provision-ort-gpu.py`; their licences are in `/opt/aether/gpu/notices`.
The models are not in the image: `AETHER_MODELS_DIR` must hold the CLAP model in `clap/` and the vibe assets in
`vibe/`. Without a usable GPU the server runs the analysis on the CPU and says why in its log (`cpu_fallback`).
`AETHER_ONNX_PROVIDER=cpu` forces the CPU.

### Remote machine learning

Like Immich's machine-learning server, the audio analysis can run on another machine, typically one with a GPU.
Start the ML server there (it needs only the CLAP model, no library and no database):

```sh
AETHER_MODELS_DIR=/path/to/models docker compose -f docker-compose.ml.yml up -d --build
# or, without Docker: AETHER_CLAP_MODEL_DIR=/path/to/models/clap aether ml   (port AETHER_ML_PORT, default 3033)
```

Then list `http://<that-machine>:3033` in **Settings → Library → Remote machine learning**, one URL per line. The hub
sends each whole track once to the first server that answers (protocol 3, `POST /file`); the server decodes it and
answers the CLAP vector and the loudness, key and tempo readings together, so a small hub (an N100, say) reads each file
once and only stores results. The analysis stage then finds the readings stored and does not touch the file again
(MusiCNN, when configured, still runs on the hub). Hub and ML server must run the same version: an older server answers
"protocol N is not supported". The server decodes a file with ffmpeg when its own decoder cannot (HE-AAC and the like); a file neither decodes gets 422 and the hub analyses it itself;
a server that fails is skipped for the next one; with none answering the hub analyses locally (its GPU, else the CPU),
shows the error next to the URL and alerts the administrators until the server is back. The library progress shows
how many tracks the ML servers computed since the hub started.

The hub still needs the CLAP model files (`AETHER_CLAP_MODEL_DIR`) and the vibe assets: it checks that the ML server
runs the same model (SHA-256), runs text search itself and falls back to local analysis. Without them audio analysis
stays off and nothing is sent. Protect the server with a key (required unless it listens on loopback only): start it with
`AETHER_ML_API_KEY` (16-200 visible ASCII characters, e.g. `openssl rand -hex 32`, in a `.env` file) and enter the same key under the URLs in Settings; it is stored
encrypted, sent as `Authorization: Bearer`, and a server refusing it shows "the API key is missing or wrong". The
traffic is plain HTTP unless you put the server behind TLS, so keep its port on a trusted network either way.

**CLAP audio speed (D-252).** Unset values are chosen from the CPU cores and the provider; out-of-range values or
combinations that cannot be admitted stop the server with the allowed range in the message.

| Variable | Default | Range / meaning |
|---|---|---|
| `AETHER_ONNX_PROVIDER` | `cpu` | `cpu` or `cuda`; `cuda` needs a CUDA build of ONNX Runtime 1.22 at `ORT_DYLIB_PATH` and falls back to the CPU (logged with `ML capability status`) when CUDA cannot create or run a warm-up inference |
| `AETHER_CUDA_DEVICE_ID` | 0 | GPU ordinal (CUDA only) |
| `AETHER_CUDA_LIB_DIR` | unset | absolute directory with the CUDA 12 / cuDNN 9 libraries to preload (CUDA only) |
| `AETHER_CUDA_MEM_LIMIT_MIB` | unlimited | per-session CUDA memory limit, 1..=1048576 (CUDA only; with `cpu` these three are ignored with a warning) |
| `AETHER_CLAP_POOL_SIZE` | CPU 1, CUDA 2 | audio ONNX sessions, 1..=8 |
| `AETHER_CLAP_INTRA_THREADS` | CPU cores/8 (1..=4), CUDA 1 | threads per audio session, 1..=16; pool × threads at most 48 |
| `AETHER_EMBEDDING_WORKERS` | CPU cores/8 (1..=4), CUDA cores/4 (2..=8) | tracks decoded and embedded at once, 1..=20 |
| `AETHER_ANALYSIS_WORKERS` | 2 (upstream `NUM_WORKERS`) | tracks decoded and analysed (DSP, MusiCNN) at once, 1..=20, clamped to the cores; each worker adds about 35-60 MiB of memory while it decodes (measured peak RSS, DSP only, 240 s track: one worker +36 MiB Opus, +51 MiB MP3/FLAC; 20 workers 0.6-0.85 GiB in total) and takes one snapshot slot; the MusiCNN models are loaded once and shared, so they do not grow with the count |
| `AETHER_ONNX_HOST_BUDGET_MIB` | 4096 | host-memory estimate for all ONNX sessions, 1..=65536; each CPU audio session needs ~1100 MiB, the text session ~1940 MiB |
| `AETHER_SNAPSHOT_MAX_CONCURRENT` | embedding + analysis workers | input snapshots at once; workers beyond it wait for a slot |

If CUDA falls back to the CPU, the CPU defaults apply. A CUDA error while embedding (for example another program took
the GPU memory) turns audio embedding off until a restart without using up any track's attempts.

Endpoints (signed in, any profile; library-global): `GET /api/vibe/map` (202 while a first layout is pending,
gzip when accepted), `GET /api/vibe/mood-summary`, `GET /api/vibe/mood/:trackId`, `GET /api/vibe/similar/:trackId`,
`POST /api/vibe/alchemy`, `POST /api/vibe/path`, `POST /api/vibe/search`. Enrichment gains the `mood` and
`similarity` phases, `moods`/`similarity` progress and the real re-run steps (D-188). Differences: D-181–D-193.

**Assets.** Two files go into the directory named by `AETHER_VIBE_ASSET_DIR`, each opened without following
symlinks, size-bounded and checked against a SHA-256 compiled into the server; the verified bytes are what
gets parsed. Missing, unpinned or mismatching files never stop startup; they turn off only what depends on them:

| File | Upstream source (v1.12.3, `c7527577`) | SHA-256 of that upstream file | Turns on | Rights |
|---|---|---|---|---|
| `feel_probe.json` | `backend/src/services/matching/feelProbe.json` (25 710 bytes) | `13707b5107a591d2c7d5ca7c143005477db41d5cec18eced78a9503902044e2d` | `vibe_assets`: the formula, similar/alchemy/path, map and mood summary, `vibeEmbeddings` (text search needs only the music text model and stored music vectors) | CC BY-NC (derived from DEAM), separate from the GPL code: private, noncommercial use; not in this repository |
| `mood_heads.json` | `backend/src/services/moods/moodHeads.json` (238 610 bytes) | `335edd4dfe57b3683440367cf0effceec94ad9f5b6dfc36ddafab93dcd427110` | `vibe_mood_heads`: the 22 learned moods, mood summary | No licence statement; training-data licences not checked. Not used until they are (owner decision Q3) |

Take the files from the pinned upstream commit itself (no mirrors), and compare their SHA-256 with the
values above, which were computed from that commit's Git objects. The pin table compiled into aether
(`crates/aether-ident/src/stages/vibe_assets.rs`, `VibePins::compiled`) pins `feel_probe.json`; `mood_heads.json`
stays unpinned, so it is never read and the moods report unavailable until its licences are cleared. The MusicBrainz genre list
(`mbGenres.json`, CC0) is bundled in `crates/aether-vibe/assets/`.

## Mixes, radio and what's new (M5b)

The upstream daily mixes, mood mixes, radio stations, decades, the what's-new window and the for-you artist
recommendations are served (22 routes, upstream v1.12.3 shapes; `/api/system/features` answers `"mixes": true`):

- `/api/mixes`: the day's five mixes (recipes, genres, decades, discovery, night plays), `GET /api/mixes/{id}`,
  `POST /api/mixes/refresh`, `POST /api/mixes/{id}/save` (as a playlist), mood presets and the mood-bucket mix
  (`/api/mixes/mood/buckets/*`, saving it as "Your … Mix").
- `/api/library/decades`, `/api/library/radio/stations`, `/api/library/radio/row`, `/api/library/radio` (discovery,
  favorites, decade, genre, mood, workout, artist and all-library stations with upstream's play order).
- `/api/whats-new/*`: the release window, changelog, open items, choices and dismissals, the saved mood mix's
  question and the update check; `GET /api/recommendations/for-you`.

Everything personal (mix lists, station sessions, saved mixes, release answers) belongs to the profile. Listener
state that upstream keeps in Redis lives in the server's memory and is lost on a restart (D-260). While the
mood heads are blocked (see [Vibe engine](#vibe-engine-m5)), recipe and mood mixes fall back or answer empty, and the
mood and Workout radio tiles stay hidden (D-266). Aether ships its own release catalog, empty for now, so the
what's-new window shows nothing and `/system/features` answers `"changelog": false` until its first entry (D-267).

**Time zone.** A mix day is the server's calendar date, as upstream (owner Q11 = A). The container and the server
run in UTC unless told otherwise, so mixes would roll over at 01:00/02:00 Polish time: set `TZ=Europe/Warsaw` (or
your own zone) in the container's environment or the service unit. The night mix reads the listener's zone from
the request (`?tz=`).

**Update check.** `GET /api/whats-new/update-status` asks the latest release of `d1mmu-dev/aether` on GitHub at
most once a day (shared by concurrent callers, stored in `system_settings`); an admin turns it off with
`updateChecksEnabled: false` in `POST /api/system-settings`. Like upstream it is not stopped by `AETHER_IDENTIFY=off`;
with `AETHER_NET_DENY_REAL=1` it answers like a failed check without sending anything (D-270). Differences:
D-260–D-281.

## Podcasts

Follow shows from Apple's charts, categories and search or by RSS feed URL, play their episodes (with resume and
"next episode") in `aether-web` or any Subsonic app. Served route groups (upstream v1.12.3 shapes, wire fixtures in
`crates/aether-api-types/tests/fixtures/podcasts_*`):

- `/api/podcasts/*`: all 24 upstream routes — the followed list, subscribe/unsubscribe, show detail and episode pages,
  next episode, continue listening, categories, charts, for-you, discover top/genre(s), preview with its sample
  episode and similar shows, manual refresh and refresh-all, episode stream (one range passed through to the host),
  progress save/clear, show and episode covers.
- aether-only: `PUT /api/podcasts/:id/ai-label` and `PUT /api/podcasts/:podcastId/episodes/:episodeId/ai-label` (admin).
- Podcast parts of existing groups: `/api/search` (`podcasts`/`episodes`/`all`), `/api/search/discover?type=podcasts`
  (music part empty until M7), `/api/library/recently-listened`, `/api/library/cover-art?url=` (external image proxy),
  `/api/stats` `spoken.podcasts`, `/api/system-settings` `podcastChartCountry`, `/api/enrichment/failures` rows of type
  `podcast`, `/api/system/features` `"podcasts": true`.
- Subsonic: `getPodcasts`, `getNewestPodcasts`, `getPodcastEpisode`, `refreshPodcasts`, and the podcast branches of
  `getTranscodeDecision` (direct play only) and `getTranscodeStream` (302 to the episode's audio URL on its host, as upstream).

Background work: followed feeds are checked every 15 minutes (a show is refreshed when its last refresh is over an hour
old; two refreshes at a time, three attempts), independently of `AETHER_IDENTIFY`; cached episodes older than 30 days are
removed at start and daily at 04:00 UTC. **AI-generated content** is labelled from the feed's Podcasting 2.0
`podcast:txt purpose="ai-content"` tag (show and episode) or an admin's label and hidden by default; a pill on the pages
and a Settings switch show it (D-200, D-207). Audiobooks (Audiobookshelf) are M6b and stay off (`"audiobooks": false`).
A played episode is cached in the background (one download per episode) and later plays are served from the cache
(D-214); shows Apple knows but that have no categories get them at startup (D-211). Known gaps: none recorded for
M6a's jobs; audiobooks and the stream's CORS headers wait for M6b.

## Local development

Requirements: Rust 1.98+ with the `wasm32-unknown-unknown` target, `vertigo-cli` 0.15.4 and `wasm-opt` (for
`aether-web`, see [`crates/aether-web/README.md`](crates/aether-web/README.md)), Docker (for the dev database). Node.js is
needed only for the stale-CSS check and the visual comparison tooling, never to run or build the product. Building or testing `aether-ml` (and `aether-ident`, which links it) needs libsoxr development files (Debian/Ubuntu: `libsoxr-dev`; Arch: `soxr`).

libsoxr is LGPL-2.1-or-later; see [upstream source and license](https://sourceforge.net/projects/soxr/) and the license notices shipped by the OS package. Distributors must provide the applicable notices and corresponding library source and preserve users' ability to replace the shared library, among other LGPL obligations. The Dockerfile builds libsoxr 0.1.3 from a SHA-256-pinned source with aether's patch (`scripts/build-soxr.sh`, `native/soxr`) and ships it as a replaceable shared library with its notices. Check the exact distribution and its obligations separately; this is not legal advice.

1. Start the dev Postgres (listens on `localhost:5456`):
   ```bash
   docker compose -f docker-compose.dev.yml up -d
   ```
2. Copy the environment file: `cp .env.example .env`
3. Run the server (nothing loads `.env` for you, so export it into the shell first):
   ```bash
   set -a; source .env; set +a; cargo run -p aether-server
   ```
   Migrations run on startup; it listens on port 3030 unless `PORT` is set.
   `.env.example` sets `AETHER_DATA_DIR=./.data`, so a non-root run doesn't need a writable `/data`.
4. Frontend dev loop (`aether-web`): `MUSIC_PATH=$HOME/Music tools/run-aether-web-dev.sh` starts the server and the
   vertigo dev server on <http://127.0.0.1:4444> (`/api` is proxied to the server); `--ssr` instead serves the
   production shape (embedded server-side rendering) on the server's own port. Details and env vars are in
   [`crates/aether-web/README.md`](crates/aether-web/README.md).

Checks: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`; for `aether-web` also
`cargo clippy -p aether-web --target wasm32-unknown-unknown -- -D warnings` and `cargo test -p aether-web`.
CI builds with `SQLX_OFFLINE=true`; after changing any `sqlx::query!` macro run
`cargo sqlx prepare --workspace -- --all-targets` and commit `.sqlx/`.

## Environment variables

Upstream's names are kept.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | none | Postgres connection string. In the all-in-one image, setting it skips the bundled Postgres. |
| `MUSIC_PATH` | `/music` | Music library directory. |
| `PORT` | `3030` | HTTP port. |
| `LOG_LEVEL` | `info` | `debug`, `info`, `warn`, `error` or `silent`. |
| `ALLOWED_ORIGINS` | unset (any origin) | Comma-separated CORS origins. |
| `AETHER_TRUSTED_PROXIES` | unset | Reverse proxies (IPs or CIDRs, comma-separated) whose `X-Forwarded-For` names the client for the sign-in limiter. |
| `SESSION_SECRET` | generated | JWT signing secret; overrides the generated one. At least 32 bytes (`openssl rand -base64 32`), or startup stops. |
| `SETTINGS_ENCRYPTION_KEY` | generated | Key for encrypted settings; overrides the generated one. |

New in aether:

| Variable | Default | Meaning |
|---|---|---|
| `AETHER_DATA_DIR` | `/data` | State directory. Holds `secrets.json` (mode 0600), which stores the generated secrets. |
| `AETHER_WEB_BUILD_DIR` | unset (set to `/srv/aether/web` in the Docker image) | `vertigo build` output of `aether-web`. Setting it turns on the embedded server-side rendering of the web UI; unset means the server serves the API only. |
| `AETHER_WEB_SSR_PORT` | `3031` | Loopback port of the embedded SSR server (never exposed). |
| `AETHER_BIND_HOST` | `0.0.0.0` | Address to bind. |
| `AETHER_WATCH_MODE` | `auto` | Library watching: `auto` (native events, fall back to polling), `poll` or `off`. |
| `AETHER_WATCH_POLL_SECS` | `60` | Poll interval in seconds (must be > 0) for `poll` mode and the `auto` fallback. |
| `AETHER_ORGANIZE_TARGET` | unset | Writable directory for the organizer's copy mode. Unset means copy mode is unavailable. |
| `AETHER_LIBRARY_SYNC_CRON` | `0 4 * * *` | Five-field cron (UTC) of the daily safety-net reconcile. `off` disables it. An invalid expression stops startup. |
| `AETHER_PUBLIC_URL` | unset | Where clients reach this server, such as `https://music.example.com`. Must start with `http://` or `https://`; a trailing `/` is stripped. Used in the `hls` playlist and shown on the settings page. |
| `AETHER_CONTACT` | `https://github.com/d1mmu-dev/aether` | Contact sent in the User-Agent of every outbound request (`aether/<version> ( <contact> )`), as MusicBrainz asks. |
| `AETHER_IDENTIFY` | `on` | `off` turns off every outbound lookup (MusicBrainz, AcoustID, Wikidata, fanart.tv, Deezer, ListenBrainz, Cover Art Archive, LRCLIB) and wins over the Settings toggle; fingerprinting still runs. Any other value stops startup. |
| `MUSICBRAINZ_BASE_URL` | `https://musicbrainz.org/ws/2` | MusicBrainz or a mirror (upstream's name). Must start with `http://` or `https://`; a trailing `/` is stripped. |
| `AETHER_FINGERPRINT_WORKERS` | half the cores, at least 1 | How many files are fingerprinted at once (ffmpeg decodes, chromaprint runs in-process). Must be a whole number of at least 1. |
| `ACOUSTID_CLIENT_KEY` | unset | AcoustID client key (upstream's name), used when no key is stored in Settings. A secret: do not commit it. |
| `FANART_API_KEY` | unset | fanart.tv key (upstream's name), used when no key is stored in Settings. A secret: do not commit it. |
| `ACOUSTID_DISABLED` | `false` | `true` (any case) turns off fingerprinting and AcoustID lookups (upstream's name); `/api/system/features` then answers `fpcalc: false`. |
| `AETHER_ITUNES_BASE_URL` | `https://itunes.apple.com` | Apple's iTunes API for podcast charts, categories, search and lookups (upstream `ITUNES_BASE_URL`). Must start with `http://` or `https://`. |
| `AETHER_NET_ALLOW_LOOPBACK` | unset | Test/capture hook only: `127.0.0.1:<port>[,...]` loopback sockets the podcast feed, audio and image fetches may reach. Refused unless `AETHER_NET_DENY_REAL=1` is also set (D-216). Never set it in production. |
| `AETHER_NET_DENY_REAL` | unset | `1` makes any outbound request to a host other than this machine panic. Set in CI so no test reaches the network. |
| `AETHER_TRANSCODE_CACHE_MB` | `2048` | Size cap of the transcode cache under `AETHER_DATA_DIR`, in MB. |
| `AETHER_ARTWORK_CACHE_MB` | `512` | Size cap of the cover-art cache under `AETHER_DATA_DIR/artwork`, in MB. The oldest albums are dropped first. `0` means nothing is kept, so every request rebuilds. |
| `AETHER_SLSKD_COMPLETED_DIR` | unset | Absolute directory where slskd completes downloads (`<dir>/<batch id>/<file>`). Unset: no download worker is registered. Must exist and not overlap the music root. |
| `AETHER_VIBE_ASSET_DIR` | unset | Directory with the private vibe assets `feel_probe.json` and `mood_heads.json` (see [Vibe engine](#vibe-engine-m5)). Unset, missing or unpinned files turn off only the vibe capabilities. |
| `TZ` | unset (UTC) | Server time zone (standard C library variable). The day of the daily mixes follows it; set `TZ=Europe/Warsaw` so mixes roll over at local midnight (M5b, owner Q11 = A). |
| `AETHER_SNAPSHOT_DIR` | unset (`/music/.aether-snapshots` in compose) | Private directory for analysis input snapshots (see [docs/m4-input-snapshots.md](docs/m4-input-snapshots.md)). On the library's mount with reflinks (Btrfs, XFS) a snapshot costs no space; anywhere else each track is copied there while it is analysed. The directory itself must be on a local disk (ext4, Btrfs, XFS): NFS and SMB cannot hold its unnamed files, and startup says so. Unset: embeddings stop with `SNAPSHOT_UNAVAILABLE`. |
| `AETHER_SNAPSHOT_MAX_BYTES` | `aether-ml` default | Largest file that is snapshotted, in bytes. Larger files are not embedded. |
| `AETHER_MUSICNN_MODEL_DIR` | unset | Directory with the pinned MusiCNN analysis models (core and 10 heads). Unset: analysis runs DSP only. |
| `DISABLE_MUSICNN` | `false` | `true` (any case) skips the MusiCNN models: analysis runs DSP only. |
| `DISABLE_CLAP` | `false` | `true` (any case) skips the CLAP model: no audio embeddings, vibe search or similar tracks by sound. |
| `AETHER_SLSKD_MANAGED_CONFIG` | unset | Absolute path of the local slskd's config file whose Soulseek account Aether may edit (D-307). Set together with `AETHER_SLSKD_MANAGED_ORIGIN`. Deployment only; never settable through the API. |
| `AETHER_SLSKD_MANAGED_ORIGIN` | unset | `http://<loopback IP>:<port>` of that slskd. |
| `AETHER_ML_PORT` | `3033` | Port of the machine-learning server (`aether ml`, see [Remote machine learning](#remote-machine-learning)). |
| `AETHER_VIBE_EXACT_MAX` | `200000` | Vibe text search scans exactly up to this many eligible tracks and uses the HNSW index above it (D-184). A whole number; `0` always uses the index; anything else stops startup. |

Keep `secrets.json` (or the two secret variables) safe: losing it makes stored encrypted settings
unreadable. A corrupt file stops startup rather than being replaced.

## Differences from upstream

Every place where aether differs from upstream Kima is logged in
[`docs/DIVERGENCES.md`](docs/DIVERGENCES.md), with the reason and a status, so each can be revisited.
