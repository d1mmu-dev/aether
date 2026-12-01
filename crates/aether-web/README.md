# aether-web

Rust/WASM frontend for Aether, built on [vertigo](https://github.com/vertigo-web/vertigo) and served via
server-side rendering from `aether-server`.

**aether-web is the only frontend.** Next.js is in no production, Docker, dev-loop or CI path. The repository
no longer bundles the upstream Next.js app (owner decision 2026-11-18, D-180): the visual/functional reference is an
external kima-hub checkout (`AETHER_UPSTREAM_REFERENCE`), checked clean, on `main` of the canonical upstream remote, pulled
with `--ff-only` and required to equal its upstream by `tools/prepare-kima-hub-reference.sh`, which verifies (or
re-extracts) its `frontend/` from the git objects into an isolated copy and installs it there; the provenance (SHA,
remote URL, branch, pulled, relation to the pin, tree, content manifest) goes into the comparison report, which
refuses to run without it. Next.js never runs from the checkout or in a product path.
The Docker image builds aether-web with `vertigo build aether-web --dest-dir /srv/aether/web` and sets
`AETHER_WEB_BUILD_DIR=/srv/aether/web`, so the embedded SSR is on by default there.

**Toolchain (confirmed in M9 Task 0, not assumed).** Target: `wasm32-unknown-unknown`
(`rustup target add wasm32-unknown-unknown`). The plan named vertigo 0.6.3 and a nightly requirement; both
turned out stale: `vertigo-macro` 0.6.x/0.6.4 fails on current nightly (`Span::source_file` was removed from
`proc_macro`) and `vertigo-cli` < 0.12 has no library target, which the in-process SSR design (spec §3) needs.
vertigo/vertigo-macro/vertigo-cli **0.14.5** (upgraded from 0.13.4): `aether-web` builds for
`wasm32-unknown-unknown` on stable and nightly (verified on the local nightly 1.96 and stable 1.100), so no nightly
is required. The embedded SSR in `aether-server` links `vertigo-cli` 0.14.5, whose wasmtime 50 needs Rust 1.97+
(`aether-server`'s `rust-version`; the rest of the workspace keeps 1.85). `vertigo build` needs `wasm-opt` (binaryen) on `PATH`:
Arch `pacman -S binaryen`, or without root download a release from
<https://github.com/WebAssembly/binaryen/releases> and put `bin/wasm-opt` on `PATH`. Check the whole setup with
`tools/verify-wasm-toolchain.sh`. Install the CLI matching the library version:
`cargo install vertigo-cli --version 0.14.5 --locked`.

**Build.** `tools/verify-aether-web-build.sh` runs `vertigo build` in this crate and checks the output in `build/`
(gitignored): `index.json` (manifest; `vertigo serve` renders the HTML from it), a hashed `aether_web.<hash>.wasm`
and a hashed `wasm_run.<hash>.js`, plus brotli copies (`*.br`, vertigo-cli 0.14.5; `--precompress false` skips them).
vertigo writes no static `index.html` and no unhashed `wasm_run.js`.
Set `VERTIGO=/path/to/vertigo` to pick a CLI that is not first on `PATH`; keep it at the same version as the
`vertigo` crate (`=0.14.5` in `Cargo.toml`).

## Aether brand and Midnight Slate theme (D-284)

The UI shows the product as **Aether** (`src/brand.rs`: name, document title, theme colour, footer) with its own
mark (`assets/aether-mark.svg`, embedded as a mask). Colours come from the central tokens in
`assets/aether-base.css`: ground `#0D1420`, surfaces `#151F2E`, borders `#223047`, accent `#8BAFD1`, text
`#DFE7EF`/`#9AAABA`; Tailwind `black`/`white` follow the palette. Mood, genre, decade, content-type and status
colours keep their meaning. Upstream colour parity is superseded on purpose; layout parity is still the target.
`brand.rs` tests guard the visible name, the tokens, the status colours and (until the technical rename) the
storage keys. The crate, its storage keys and environment variables still carry the `aether` name: that is the
next rebrand stage (`docs/superpowers/plans/2026-11-23-aether-rebrand.md`).

## Account profiles (M-PROF, D-248)

- Login fetches the account-local profile list before entering the app: more than one profile opens
  `/profiles` ("Who's listening?"), one goes directly to the library. The picker is a public SSR shell;
  names and avatars load only in an authenticated browser. Kids badges describe the profile type, not
  content suitability: no kids content filter or PIN is implemented yet.
- Both headers show the current avatar and name, sibling switch buttons, a picker link and Sign out.
  Main profiles also get Manage profiles in Settings.
- Settings › Profiles lists the account's profiles for every profile; only main sees add/edit/delete
  controls or the password-change control (main is independent of the account's admin role).
  Add/edit supports names, any mix of kids/standard up to the server's five-profile limit, all 12 shared
  avatar presets and the initial fallback; main's kind is immutable and main has no delete action.
  Deleting requires the exact stored name and explicitly warns about irreversible personal-data,
  session and app-token deletion. Lists refetch after successful changes; backend errors remain visible.
- Settings › Apps lists/creates/revokes only the active profile's Subsonic app tokens, including on
  kids/standard profiles. The 50-token cap is account-wide and server-authoritative, never inferred
  from the active profile's list. A new secret is kept only in page-local state with Copy token and
  explicit dismissal; lists never contain it and it is never persisted. Copy selects the read-only
  field and uses the browser's copy command (also on HTTP); a denied copy offers manual selection.
  This is a aether-only Settings extension, not a claim of upstream visual parity.
- Settings › Soulseek (via slskd) (M7 Task 5a, D-302) appears, and requests `/api/system-settings`, only
  for an admin on the main profile. It edits the enable switch, origin URL and a write-only API key (blank
  keeps it, an explicit Remove toggle clears it), re-reads the stored state after every save for the
  saved-key indicator and tests the edited address with only a freshly typed key. slskd mode only.
- `/soulseek` (M7 Task 5b, D-304): admin main profile only (sidebar `07`, phone drawer, a link on `/search`);
  controls need the server's narrow `canAcquireSoulseek` (the general `canAcquire` stays false). One bounded
  search at a time (discarded on a new search or when leaving the page), one-file download into explicit,
  editable `<artist>/<album>/` folders checked as typed, the server's stored recent requests with cancel and
  `needs_reconcile` settlement (failed/cancelled only). A missing POST answer is an unknown outcome, never
  retried automatically. Verified against a mocked API only; real slskd acceptance is separate.
- A successful switch pauses audio, retires outstanding API work, replaces both stored credentials
  in one serialized `aether-web.session` record (`token`, `refresh`, `generation`) and replaces the document at `/`. This deliberately discards the
  old queue, podcast marks, search/form state, Resources and timers rather than reusing profile caches.
  A late response, including 401, cannot mutate the replacement session. A failed switch keeps the old
  session and shows the server's error. No token refresh loop is added in this slice.
- The session record is authoritative; the old `aether-web.token` / `aether-web.refresh` pair migrates
  once and is removed. Token-only replacements drop the old refresh credential. A tab keeps its
  own record generation: a deleted profile's 401 invalidates that tab and writes only a
  `aether-web.session.invalid.<generation>` tombstone. It never removes or rewrites the shared
  current record, so even a publication interleaved with invalidation survives (including one
  with identical token strings). Reload rejects a tombstoned generation, not a newer record.
  Publishing the pair is one `setItem`, so observers see a complete old or new pair, never half of
  each. Concurrent publications are last-writer-wins. Explicit Sign out intentionally removes the
  shared current record; concurrent login/logout is last-writer-wins, while loaded tabs keep their
  tab-bound credentials until their next rejection/reload. Tombstones contain no credentials and
  are retained (one per invalidated generation); no cross-tab garbage collection is attempted.
  Tabs running an older invalidation implementation are not coordinated; reload them after upgrading.
- DB-free driver regression: `CHROME=/path/to/chrome node tools/verify-aether-web-e2e.mjs --self-test-sign-out`
  checks closed-menu sign-out in desktop/mobile DOM fixtures. This is not the full application E2E;
  default and `--ssr` acceptance still need an authorized migrated demo stack.
- Library-track resume positions use `aether-web.position.<profileId>`. The old unscoped key is consumed
  once by main and removed; an existing scoped point wins. Podcast progress stays server-side.
- Avatars use the shared preset keys with emoji glyphs on an id-derived colour, falling back to an
  initial for absent/unknown presets. This is aether-only (upstream has no profile picker), not an upstream
  visual-parity claim. Profiles are convenience partitions, **not a security boundary until PINs**.

## Run it locally (dev)

`vertigo build` shells out to `rustup` and `wasm-opt`, so both must be on `PATH`.

```sh
MUSIC_PATH=$HOME/Music VERTIGO=~/.local/opt/vertigo-cli-0.14.5/bin/vertigo tools/run-aether-web-dev.sh
# then open http://127.0.0.1:4444
```

`tools/run-aether-web-dev.sh` starts `aether-server` and the vertigo dev server (`vertigo serve --proxy
/api=http://127.0.0.1:$AETHER_PORT/api`), so the browser sees one origin and `/api/*` (including the
`/api/library/tracks/:id/stream?token=` audio requests) is proxied to aether-server. `--watch` uses
`vertigo watch` (debug wasm, rebuild on change) instead of build + serve.

- **Library location** is the server's `MUSIC_PATH` env var (aether-server default `/music`); the script
  requires it explicitly and passes it through. The UI has no setting for it. aether-server scans the folder at
  start, and the **Scan library** button (admin, `POST /api/library/scan`) rescans.
- **Database**: set `DATABASE_URL` yourself, or leave it unset and the script starts/reuses a dedicated
  Docker postgres: container `aether-web-dev-postgres`, label `aether.run=aether-web-dev`, named volume
  `aether-web-dev-pgdata`, `127.0.0.1:55433` (`AETHER_WEB_DEV_PG_PORT`). It never falls back to the 5456 dev DB.
  Remove it with `docker rm -f aether-web-dev-postgres && docker volume rm aether-web-dev-pgdata`.
- Other env: `AETHER_DATA_DIR` (default `~/.local/share/aether-web-dev`), `AETHER_PORT` (3030), `WEB_PORT` (4444),
  `AETHER_IDENTIFY` (default `off`: no MusicBrainz/AcoustID calls in dev).
- First run: open the page; with no account yet `/login` sends you to `/setup` (create the admin, you are
  signed in and onboarding is marked complete); the library is then browsable and playable.

## Embedded SSR (the production shape, M9 Task 3)

`aether-server` links `vertigo-cli` as a library and runs `vertigo_cli::serve::run` in-process (wasmtime executes
the `aether-web` wasm for every server-rendered page). That server binds **`127.0.0.1` only**; `aether-server`
reverse-proxies the `aether-web` routes to it, so the browser sees one origin: `aether-server`'s.

| Env | Meaning |
|---|---|
| `AETHER_WEB_BUILD_DIR` | The `vertigo build` output (`index.json`, `aether_web.<hash>.wasm`, `wasm_run.<hash>.js`). **Setting it turns the embedded SSR and the proxy on; unset (the default) means neither**, and `aether-server` starts without any aether-web build output, exactly as before. |
| `AETHER_WEB_SSR_PORT` | Loopback port of the embedded server (default `3031`; 1-65535). |

vertigo serves the build directory under the path it is given, so the public asset URLs contain
`AETHER_WEB_BUILD_DIR` as written (an absolute directory shows up in the page's `<script src>`; harmless, but
the URL layout follows the setting). Relative fetches made while rendering resolve against `aether-server`
itself (`http://127.0.0.1:$PORT`), so `/api/...` reaches the real API.

**Proxy allow-list** (`aether_server::web_proxy`): `GET`/`HEAD` of `/` (exactly), `/login`, `/setup`,
`/collection`, `/search`, `/playlists`, `/settings` and anything below those (whole path segments:
`/collection/albums` yes, `/loginx` no), plus the exact public paths of the two build files `index.json`
names. Everything else (`/api`, `/rest`, `/podcasts`, other files of the build directory, non-`GET` methods,
unknown paths) goes to `aether-server`'s normal routing and 404 and never reaches the SSR server; this is
tested (`crates/aether-server/tests/web_ssr_embed.rs`). A page task adds its route to the one constant
`WEB_ROUTES`. When the embedded SSR is on, a aether-web route wins over the legacy export (`AETHER_FRONTEND_DIR`)
for the same path (`/`, `/setup`, ...); the rest of that export keeps being served.

**Liveness: crash and restart.** `aether-server` starts the SSR server first and waits until it accepts
connections (the first start compiles the wasm: seconds) before it opens its own port; a bad build
directory or a busy SSR port fails the start. Afterwards, if the SSR task panics, returns an error (a failed
bind included) or just returns without a shutdown having been requested, `aether-server` stops serving, drains
(at most 10 s) and **exits non-zero**, so a container restart policy recovers it. There is no mode that keeps
the API up while `aether-web` answers 5xx. Tests: `a_panicking_ssr_task_...`, `a_failing_ssr_task_...`,
`an_ssr_task_that_just_returns_...`, `the_process_exits_non_zero_when_the_ssr_server_cannot_start` (real binary).

**Try it.** `MUSIC_PATH=$HOME/Music VERTIGO=~/.local/opt/vertigo-cli-0.14.5/bin/vertigo
tools/run-aether-web-dev.sh --ssr` builds aether-web, starts `aether-server` with the embedded SSR and serves
<http://127.0.0.1:3030/> (single origin; no vertigo dev server; `SSR_PORT` picks the loopback port). Check it
with `curl -s http://127.0.0.1:3030/login` (the sign-in form is in the markup) and
`tools/verify-aether-web-e2e.mjs --ssr`, which targets that origin and adds checks that pages are server-rendered
and that only aether-web's routes are proxied. The dev flow below (`vertigo serve` + `/api` proxy) is unchanged.

**Cost.** `vertigo-cli` pulls wasmtime/cranelift and actix (it is an actix-web server, not axum 0.6/poem as
the plan assumed; aether-server's axum 0.8 stack is independent of it): +169 crates in `Cargo.lock`, about one
extra minute of cold build time, a much larger binary (release `aether`: 41.8 MB to 71.9 MB). Licences: vertigo,
vertigo-cli and vertigo-macro are `MIT OR Apache-2.0`; wasmtime/cranelift are `Apache-2.0 WITH
LLVM-exception`; the new crates are otherwise MIT/Apache/BSD/Unlicense/Zlib/CDLA-Permissive-2.0 (the two
`ittapi` crates are `GPL-2.0-only OR BSD-3-Clause`: the BSD-3-Clause option applies). All can be combined into a
GPL-3.0-only binary (Apache-2.0 is GPLv3-compatible). `actix-proxy`/`actix-tls` link the system OpenSSL
(`libssl.so.3`), so the runtime image needs `libssl3` (the pgvector/Debian bookworm image has it).

## What aether-web contains (M9 Tasks 4-15)

Routes: `/login`, `/setup`, `/collection` (artists), `/collection/albums[?artist=]`,
`/collection/tracks[?album=]`, `/search`, `/playlists`, `/playlists/<uuid>`, `/settings`, `NotFound`. Session
token: `localStorage` record `aether-web.session` (the legacy Next.js app uses `auth_token`). Player: persistent bar,
`<audio>` on the existing stream endpoint (`?token=`), queue persisted through `/api/playback-state`.

- **Search** (`pages/search.rs`): query box (300 ms debounce, Enter searches at once) over `GET /api/search`,
  results grouped artists / albums / tracks. An empty or blank query shows a hint and sends no request. The
  query is page state, not part of the URL. Track results play (queue = the visible tracks) and can be added
  to a playlist.
- **Playlists** (`pages/playlists/`): list with a create form (creating opens the new playlist), detail with
  play all, rename, two-step delete and per-track remove. Every change refetches the playlist (no optimistic
  edits). Every track list (tracks, search, playlist) has a "＋ Playlist" picker (`tracklist.rs`); adding a
  track that is already there answers 200 with `duplicated`, shown as "Already in <name>". Owners reorder
  tracks with up/down buttons (also in reversed display order); every move is persisted and refetched.
  Hide/restore is per profile, with a "Show hidden playlists" list toggle. Hidden playlists are omitted
  from the sidebar and add picker; the picker offers only writable playlists. Public playlists of other
  profiles remain playable/readable but have no edit controls. Share links (M8) and drag reordering are not provided.
- **Settings** (`pages/settings.rs`, `pages/settings/{profiles,apps,soulseek,playback}.rs`): You/Library/Sources hash tabs over implemented sections; administrative tabs require admin+main. Profile playback quality has four choices and explicit Save, applies to the next stream and never restarts current audio. The admin-main Users tab lists accounts and creates them with an explicit role, then deletes other accounts only after exact-name confirmation. Existing-role editing has no backend route; 2FA remains M8. Library now shows processing state, seven stage counters and paged failures, with pause/resume and confirmed stop/sync/retry. Reads are serialized and polled only while mounted; unknown command outcomes are not automatically retried. The fifth Server tab configures update checks and Fanart artwork/credentials, with separate stored/draft probes and explicit secret removal; blank key input preserves the stored key. Public address and stored database root are read-only, and this API cannot report effective MUSIC_PATH. Library maintenance now offers the existing 1–5 metadata-request concurrency setting and six rebuild steps with typed confirmation and explicit dependency warnings. CPU/GPU worker counts are separate and not changed by this setting. Refile, missing cleanup/worker APIs and full settings-parity gates stay open in M10. Username and role from
  `GET /auth/me`, main-only password/profile management, the per-profile podcast AI preference and
  current-profile app tokens (M-PROF, described above). Password changes revoke old tokens and return
  a new pair, which replaces the stored session; the audio element of a track that is already playing
  keeps the old `?token=` until the next track loads.
- **Resume position** (`position.rs`): `POST /api/playback-state` stores the queue, index, track id and
  shuffle, but never the in-track position for web saves (`position` is written only by the Subsonic queue, as
  upstream), so `GET /api/playback-state` reports `position: 0`. aether-web keeps the position itself under
  `localStorage` key `aether-web.position` as `{"id": <track id>, "t": <seconds>}`, written about once a second
  while the position moves (not below 1 s), and applies it after a reload only when `id` is the track the
  restored queue points at and it is not within the last second. It is applied once the audio metadata is
  loaded (setting `currentTime` on a fresh element earlier did not stick in Chromium). The backend is
  unchanged.

Deviations from the plan text, all forced by the real vertigo 0.13.4 API:

- Fetch bodies are `JsJson`, not text: `api::codec` bridges `serde_json` and `JsJson` (the plan's
  `RequestBody::Text` does not exist in 0.13).
- vertigo's fetch mock (`ApiFetch::set_mock_handler`) is `#[cfg(test)]` inside the vertigo crate, and vertigo's
  DOM test harness is not exported, so native `cargo test -p aether-web` covers the pure logic only (codec with
  the real fixtures, response decoding, request building, routing, guard decision, session storage, form
  validation, queue/paging helpers). Fetching, rendering and playback are verified in a real browser
  (`tools/verify-aether-web-e2e.mjs`).
- The dev server runs with hydration enabled; pages render only a shell on the server (no fetches, no
  `localStorage`) and the browser draws the real page.
- The login page shows the backend's `error` text; the `Retry-After` header of a 429 is not visible through
  vertigo's fetch API, so only the message is shown.
- `aether-api` route modules still build their `json!` literals; they are not migrated to the new
  `aether-api-types::library` / `playback_state` DTOs yet. The fixture round-trip tests are the drift guard.

## End-to-end check

`tools/verify-aether-web-e2e.mjs` drives headless Chromium over CDP against a running stack (see the header of
the file): login, browse, playback, seek, resume position after a reload, search (debounce, play), playlists
(create, add, play, rename, remove, delete), password change and re-login, scan, 401 handling. Chromium and
its remote-debugging port are `CHROME` and `DEBUG_PORT`. The run changes the admin password through the
Settings page and changes it back, so it can be repeated.

## Podcasts (M6 Phase G)

`/podcasts` (home), `/podcasts/show?id=` (followed show), `/podcasts/show?itunesId=` (Apple preview) and
`/podcasts/category?id=` (a category's chart); episodes play in the shared player and save their progress. Differences
from upstream (category links instead of per-category shelves, search results inline, no sort selects yet, episodes not
restored after a reload) are listed in `docs/DIVERGENCES.md` D-215. Not yet visually compared.

**Compromises on the podcast pages (M6a close-out, 2026-11-14)**, each also in D-215 or D-207:

- Not measured with `tools/compare-aether-web-visual.mjs`: the podcast pages have no diff/ink/SSIM numbers yet, so their
  look is unverified against v1.12.3 (the legacy reference itself was only smoke-tested against this backend: home,
  category, preview, follow, show page, play with a ranged seek, next episode, unfollow, no failing `/api/podcasts*`).
  **Deferred to M10 visual-parity work** (M6 plan Definition of done 8), not a styling gap fixed in M6a.
- Home: top categories are links to their chart page, not one shelf each (each shelf would be one Apple request through
  the 1-per-3-s limiter); search results render inline under the box, not in a floating dropdown.
- Category page: 24 shows per page with a "more shows" button instead of loading on scroll; no hidden-AI count (the
  chart answer is a bare list).
- Show page: no sort or page-size selects (newest/oldest button, 20 per page); feed descriptions as plain text; a manual
  refresh does not reload the episode list.
- Player: an episode stops at its end — no automatic or "next episode" step to the show's following episode (upstream
  `podcast-next.spec.ts`; the server's `/next` route exists and is tested); an episode is not written to
  `/api/playback-state`, so a reload does not restore it (its progress is kept); switching away or signing out can
  lose up to 15 s of progress.
- Badges: cards name a known AI/human label in their subtitle (no badge slot); no separate explicit ("E") badge.

**AI-content labels (aether-only, M6 Task 8, D-200/D-207).** The show and preview heroes and every episode row carry a badge:
"AI", "Human" (tooltip: declared by the publisher for the show / for this episode, or confirmed by an admin) or "Unlabelled"
(no disclosure; never treated as human). Lists hide AI-labelled shows and episodes; each section says how many it hides, and
a pill (`name="ai-pill"`, on the home, category and show pages) shows or hides them for that view. The pill starts from the
persistent switch in Settings ("Show AI-generated podcasts", `podcastAiContent`). Admins get "mark as AI / confirm human /
clear label" buttons for the show and for each episode; a change shows at once (an episode marked AI leaves the list while
hiding) and the episode page is fetched again, so episodes inheriting a changed show label update too. Paged lists (a show's
episodes, a category's chart, continue listening / new episodes) are fetched with the pill's `?ai=hide|show` and fetched again
when it flips, so the server filters before paging (full pages, a true "x–y of N"); their hidden count is the body's
`aiHidden`, because vertigo 0.13's fetch API exposes no response headers (`X-Aether-Ai-Hidden` cannot be read). Short unpaged
lists (your shows, for-you, similar, search, the home page's top shows) are fetched with `?ai=show` and filtered on the page.
Lists and the pill render only once the Settings value is known (no flash of the hidden view), and the pill keeps its
position when the page re-renders. Compromises: the category chart's answer is a bare list (upstream shape), so that page
shows no hidden count; media cards have no badge slot, so cards name a known label in their subtitle ("Host · AI") and say
nothing for unknown; there is no separate explicit ("E") badge because upstream's wire shapes carry no `explicit` key
(plan S4 lists one; recorded in D-207).

## Vibe (M10, first slice, D-250)

`/vibe`, optionally `/vibe?track=<uuid>` (sidebar item 06 "Vibe" since the radio page took 02, bottom-nav item after Collection). Reference: upstream
`frontend/app/vibe/page.tsx`, `features/vibe/*`, `components/player/VibeToggleButton.tsx` at the external checkout's
`9450c94b`. The page reads `GET /api/system/features` first: with `vibeEmbeddings` off it says so ("Vibe is not
available on this server", the model and analysis it needs) and sends no vibe request. Otherwise it loads
`GET /api/vibe/map`; a 202 `{computing:true}` shows "Charting your library" and is asked again every 4 s while the page is
open (an hour at most, then "Try again"); a failure shows the backend's message with "Try again"; an empty map shows
upstream's "No tracks with vibe analysis yet". A failed `/system/features` also offers "Try again". Only one map loader
runs at a time: opening the page again or "Try again" retires the older one, and every loader stops once the page is
left. The loaded map is kept for the session (`Ctx`) like upstream's React Query cache: for an hour (`staleTime`) a
visit shows it with no request; after that it is shown and asked for again quietly, and the drawing (with the search,
mood and panel) stays unless `computedAt`, the mood signature or the size changed; a 202 or "Try again" drops it.
`/vibe` and `/vibe?track=` are one page (`Route::page`): the player's "match this vibe" on the vibe page opens the
track's panel and matches without rebuilding the map.

What is on the page:

- **Map**: every track as a point at its `x`/`y`, seen from above, coloured by its dominant mood (upstream's mood colours);
  hover shows "title — artist"; clicking a point opens its panel. Lit tracks (a mood, a search, a track's matches) are
  drawn over the dimmed field as one SVG path per mood colour (white outline only up to 1000 lit points); the selected
  track has a white ring and the playing one a brand-coloured ring, each in its own layer so a click redraws one ring.
  Opening another track drops the previous track's lit matches and list (a late answer for it is ignored). The points
  are not keyboard stops; the search box is the keyboard way in. Escape closes the result list, then the panel.
- **Search box** (top centre, full width on phone/tablet): after a 250 ms pause, title/artist matches on the map (every
  word, accents and case ignored, word starts first: upstream `searchLibrary`) are lit and listed at once, then tracks
  that *sound* like the words (`POST /api/vibe/search`, limit 10) are added below them, marked "sounds like it"
  (upstream `useTrackFinder`'s merge) after a further 350 ms pause, cached per phrase for the visit. A newer keystroke
  or a pick drops older answers. Each result: pick (opens its panel), Play, Add to queue. A 503 (no text model) shows a
  quiet "sound search is not available on this server" and no further sound searches are sent during the visit; other
  sound-search errors (504, ...) are shown under the name matches.
- **Mood legend** (bottom left): each dominant mood with its count, moods first; a click lights that mood (another
  click turns it off); the track total below.
- **Track panel** (right; bottom sheet on phone/tablet): cover, title, artist and album links, mood bars and
  positivity from the map (a track not on the map yet, from a sound search or `?track=`, shows its detail with "Not on
  the map yet"), then Play, **Match Vibe** (the track and its up to 50 matches replace the queue and play in order with
  shuffle off, upstream's vibe operation / `replaceOperation`; matches are queued under their `displayTitle`) and **Similar** (`GET /api/vibe/similar/<id>?limit=50`: the matches are lit on the map **and listed in the
  panel** with their similarity, play-from-here, add-to-queue and "Play as vibe queue"). A 404 "No similar tracks found"
  or any error shows in the panel.
- **Player**: the desktop bar has "match this vibe" (audio-waveform icon after repeat) only while `vibeEmbeddings` is
  on, disabled for no track or a podcast episode. It opens `/vibe?track=<current track>`, which shows that track's
  matches; "Match Vibe" / "Play as vibe queue" there replaces the queue.

**Compromises and deferred parts** (each also in D-250):

- No WebGL scene: a flat SVG drawing of `x`/`y` (no `z`, depth, glow shader, rotate/pan/zoom, labels toggle, "show the
  whole library" reset, fly-to on a search pick, constellation lines of the queue). Large libraries draw one SVG circle
  per track.
- No double-click play and no right-click track menu (vertigo 0.13 has no dblclick/contextmenu events here); Play is in
  the panel and the result rows.
- **Song Path** (`POST /vibe/path`) and **Blend** (`POST /vibe/alchemy`) tools are not ported (backend routes exist);
  deferred to the next M10 vibe slice. Mood summary (`/vibe/mood-summary`, the collection's mood band) and per-track mood
  (`/vibe/mood/:id`) are not used here either.
- "Similar" lists the matches in the panel (upstream only lights them on the map); the player button opens the page
  instead of switching the queue to vibe mode at once, and there is no vibe-mode on/off state (upstream
  `activeOperation`, "turn off vibe mode") nor its queue badges/match percentages in the queue panel.
- No sound-features rebuild progress note (`useSoundRebuild`); no onboarding hint persistence (the hint is dismissed for
  the visit only); the mood legend has no hover preview and no compact phone chip/dialog; no phone `VibePanelSheet`
  tabs (the panel becomes a bottom sheet instead).
- The page is gated on `vibeEmbeddings` with its own message (upstream shows the empty-map note instead).
- Search: names after 250 ms, sound after a further 350 ms (upstream 150 ms for names; its sound search runs only inside
  the Song Path/Blend pickers, cached 30 s). The sound cache here lives for the visit and a 503 stops sound searches.
- Selecting another track clears the previous track's similar highlight (upstream keeps it until the mode is reset).
- The result list is a `list` of rows with buttons (not a `listbox`), points are mouse-only, and opening a panel does
  not move keyboard focus into it.
- Mobile/overlay players have no "match this vibe" button yet (desktop bar only).
- Not measured with `tools/compare-aether-web-visual.mjs` and not browser-checked against the reference; the map
  `ETag`/304 gate (D-185, roadmap M10 vibe-page acceptance) is not implemented in this slice.
- Size: measured with a synthetic 15k-point map in headless Chrome (desktop 1440x900): about 2.1-2.5 s to an
  interactive map, ~45k DOM nodes and 15k click listeners, a point click 46-62 ms and a mood toggle 30-115 ms to paint
  (also when all 15k tracks are one mood). A phone-class run (390x844, CPU slowed 4x) takes 7.5-8.6 s to load, then
  125-210 ms per click/toggle. A canvas/WebGL drawing would be the next step for phones.

## Radio (M5b Phase F Task 22, D-282)

`/radio` (sidebar item 02 "Radio", the phone menu's "Quick Links"). Reference: upstream `frontend/app/radio/page.tsx`,
`features/home/radioData.ts`, `features/home/components/StationCard.tsx`, `lib/station-refill.ts` at the external
checkout's `b927e307` (these page files are identical to the M5b backend reference `9450c94b`; the player context,
query hooks and sidebar changed there, with the same radio behaviour; D-282). The stations come first from
`GET /api/library/radio/row?scope=all&tz=<browser zone>&covers=none` (aether, D-290: no cover picked, so it answers
at once even when the server's covers are cold) and their tiles are playable straight away; then one request for the
full row, `GET /api/library/radio/row?scope=all&tz=<browser zone>` (today's covers), lends each shown tile its cover,
matched by type/value and nothing else. Until it answers, or when it fails (no error, no retry), a tile keeps its colour
wash; a covers answer for an older visit, a Retry or another profile's document is dropped. The page shows
"Quick Start" (Shuffle All, Workout, Discovery, Favorites: the ones the server lists), "By Mood", "By Genre" and
"By Decade" (a section without stations is left out), the station total in the header and upstream's footer line. While
the stations load each section shows six pulsing placeholders; failed stations show "Could not load the stations." with
Retry and are asked again every 30 s while the page is open.

A tile starts its station: `GET /api/library/radio?type=&value=&limit=100&tz=&seed=` (one seed per station; once a reply
carries `next`, the next batch asks `offset=<next>`), checks upstream's minimum songs (Shuffle All 10, Discovery 20,
Favorites 10, genre/decade 15, mood/Workout/Wildcard 1) with upstream's toasts, then the player plays the station
(`Player::play_station`, session rules in `station.rs`): when the queue's last entry starts it asks for the next batch,
appends only songs not yet queued (a server-ordered station's batches whole), ends after a batch with nothing new, retries a
failed batch from the same place, and, when the queue had already run out, starts the first new song (also on a press of
play after the end). Starting a station turns shuffle off, and the shuffle button stays disabled ("shuffle is off while a
radio station plays") until the station ends (owner decision 2026-11-22): the station plays in its own order, so it never
repeats a song within its batches and always reaches the refill point. Replacing or
clearing the queue, playing an episode, signing out or switching profile ends the station; a batch that arrives later is
dropped. While mood tiles are listed and the sound features are being built, "By Mood" carries upstream's note
(`/api/enrichment/progress`, every 10 s while the page is open; a failed read keeps the note and tries again). A new
visit or a Retry retires the page's older retry/poll loop, so leaving and coming back never leaves two loops running. Mood and Workout tiles appear only with mood statistics
(owner Q2 = B, D-266), so today's live server shows Quick Start (without Workout), genres and decades.

**Compromises** (each in D-282): no per-day cache of the row (fetched per visit), refill tried on entry start / queue end
/ play press rather than every player change, shuffle off while a station plays (upstream keeps shuffle with a
no-repeat shuffled order; that mode is M10), one-line toasts, numbered rail item, Radio as the only phone quick link, no TV-focus attributes
or image cache, `.t-page-title`/`.page-end` added from the newer reference; accepted by the owner for this slice with
destination M10 (2026-11-22). Checked with native tests and a DB-free mocked
API on the real WASM in headless Chrome (private evidence, wiring only), then on a real aether-server with a synthetic
library (stations, refill at the queue end, shuffle rule, profile switch; private evidence).

## Made for you and mix pages (M5b Phase F Task 23, D-283)

Home radio pages: six tiles per page, two columns on phones, three on tablets, existing single-row carousel on desktop. One set of station controls. Browser 9/9 with a controlled 14-station row (including final partial page), Home tests 11, SSR 12/12. Daily cache and page indicators remain open.

S6b: station shuffle materializes each batch in playback order. Enabling shuffle during playback leaves past/current entries alone. Disabling it keeps the visible queue and leaves new batches in server order. Ordinary queue shuffle unchanged. Server-ordered stations may cycle after exhausting their catalogue.

**Current M10 update (D-368):** the historical baseline below is superseded by the Home/Mood Mixer/cache/source-playback slices and the save handoff. Save200/409 opens the resulting `/playlists/<id>` even after leaving the mix (including a late response), remains locked through its one-second delay, and refuses the handoff after sign-out/session-token change. Failed writes never redirect or automatically retry. Home Refresh already uses POST then GET; the POST reply is not the displayed list. Browser17/17 used intercepted writes (no real playlist created), with native mix4/API4/refresh1 and requiredSSR12. Remaining radio/no-repeat-shuffle and other S6 gaps stay open.

**Historical baseline (2026-11-22/23):**

aether-web has no Home page yet (owner 2026-11-22: a proper Home is M10), so `/` shows the **Made For You** row above the
existing artists collection; `/collection` stays the collection alone, and the logo, the top bar's home button and the
redirect after signing in go to `/`. Reference: upstream `frontend/app/page.tsx` (its "Made For You" section),
`features/home/components/MixesGrid.tsx` and `app/mix/[id]/page.tsx` at the external checkout's `b927e307`.

The row asks `GET /api/mixes?tz=<browser zone>` on its own: six placeholders while it loads, "Could not load your mixes."
with Retry when it fails (the artists below are unaffected), nothing when there are no mixes, otherwise a sideways row
of cards (the first four cover tokens as a mosaic, `N tracks`) linking to `/mix?id=<mix id>`. **Refresh**
(`POST /api/mixes/refresh?tz=`) shows "Refreshing..." and replaces the cards with the reply's mixes; a failure toasts
"Failed to refresh mixes".

`/mix?id=<mix id>` accepts the ids the server generates (1-200 ASCII letters, digits, `-`, `_`; anything else is the
404 page) and asks `GET /api/mixes/<id>?tz=`: a spinner, "Mix not found" (404, link Home), "Couldn't load this mix"
(other failures, Try again), or the mix: hero on the mix's colour with its covers, name, description and
`N songs, H hr M min`; play (the mix from its first song through `Player::play_queue`, an ordinary queue, not a
station), shuffle play, **Save as Playlist** (`POST /api/mixes/<id>/save?tz=`: "Saving...", the playlist list refreshes
and the new playlist opens after a second; when the server answers 409 the toast says "You've already saved this mix
as a playlist." and the existing playlist opens), and the track rows (play from a row, add to the queue).

**Compromises** (each in D-283). Approved by the owner (2026-11-22) until M10: no other Home sections and no Mood
Mixer button (the row sits above the artists at `/`); no 5-minute cache (fetched per visit) and a scrolling flex row
instead of the carousel component; play always restarts the mix from its first song (no pause/resume of the same mix);
rows play from a button (no double-click/double-tap); the row shows an error with Retry instead of hiding; the saved
playlist opens only while the listener is still on the mix. The owner also approved the remaining two differences
until M10 (2026-11-23): Refresh uses the refresh reply instead of refetching; add to queue is the only row action.
Checked with native tests and a DB-free mocked API on the real WASM in headless Chrome (private evidence, wiring
only), then on a real aether-server with a synthetic library (row, Refresh, mix playback, Save 200/409 read back from the
database; private evidence).

**Visual comparison (2026-11-23, reference `b927e307`, same real server for both frontends):**
`tools/compare-aether-web-visual.mjs --page=home,mix,radio` adds section crops beside the whole pages (`home:made-for-you`,
`mix:body`, `radio:quick-start`), because the app shell (M9 rail vs the reference's library sidebar) and the Home page
around the row differ by decision. Sizes copied from M9-era components were brought to the reference's
`SectionHeader`, `CarouselItem`, `PlayDisc`, `TrackRow` and `CoverArt` (D-283); a geometry probe on both frontends
now measures them equal at 1440x900, 1024x768 and 390x844. Measured after the fix (diff% / foreground% / SSIM):
`mix:body` 0.49/1.3/0.87, 0.28/0.6/0.94, 0.70/1.7/0.92 (anti-aliasing of the row icons and the player bar at the crop's
bottom); `radio:quick-start` 0/0/1.00 at all three viewports (at 1024x768 after the shared `.grid-media` took the
reference's column rule, which also gives the collection grids the reference's 4 columns there);
`home:made-for-you` about 5/42/0.8 on desktop and tablet and 11.5/70/0.6 on a phone, the missing
Mood Mixer button (M10) shifting the header and the flex row's 8 px bottom padding. The whole-page numbers stay far over
the thresholds because of the shell and the Home layout; they are not a parity claim.

## Visual parity: compromises and assets

aether-web does **not** reproduce the upstream UI as a finished goal. The target is the upstream kima-hub **v1.12.3** UI,
reached after the M-SYNC milestone. The measured table below was taken against the then-bundled legacy Next.js frontend **v1.11.0**; it
is a historical snapshot, not a goal. Since 2026-11-18 the reference is an external upstream kima-hub checkout (latest
`main`, pulled before each comparison; `report.json` records its SHA, and drift from the pinned `c7527577` is reported,
not hidden); Next.js is not part of any product, Docker or CI path.

`tools/run-aether-web-visual.sh compare` runs `node tools/gen-aether-web-css.mjs --check`, a real `vertigo build` and a
server restart, then screenshots aether-web and the reference app (same backend, same seeded library) at 1440x900, 1024x768 and
390x844 and writes `<page>-<viewport>-{legacy,web,diff}.png` under `target/aether-web-visual/`.

**Why the old numbers were wrong.** The previous tool reported the share of pixels with a channel delta above 24. A
dark UI is mostly flat background, so a page without any utility class scored 2-5% (measured: unstyled login 2.5% against
2.3% for the styled one). The tool now also reports, per page and viewport: **ink** (share of *foreground* pixels, i.e. not
the page's dominant colour in either image, that differ), **SSIM** (mean over non-flat 8x8 luminance blocks), and a DOM
**style probe** (web font actually loaded, at least 100 class rules, no default-styled buttons/links/inputs, body
background set). A page fails on any of: diff > 1%, ink > 8%, SSIM < 0.93, a probe problem. `--negative-control` strips
all class-selector rules from aether-web and requires every page to be detected (done for login, albums, tracks, settings:
all detected, the unstyled albums page looked unstyled in the screenshot). The probe found a real bug on the way: the
server's CSP had `font-src 'self'`, which silently dropped aether-web's embedded Montserrat (data: URI), so every page
used a fallback font; fixed (`font-src 'self' data:`, tested). The e2e now also runs `--check` and asserts the login page
is styled with the font loaded. A second real bug: Tailwind's `max-[1024px]` is false at exactly 1024px, so the desktop
sidebar and player bar appeared on 1024px tablets; replaced by the `tablet` variant.

**Measured table** (diff% / ink% / SSIM; legacy v1.11.0; images inspected by eye for every row):

| page | 1440x900 | 1024x768 | 390x844 |
|---|---|---|---|
| login | 0.00 / 0.0 / 1.00 | 0.00 / 0.0 / 1.00 | 0.00 / 0.0 / 1.00 |
| setup (status mocked to a fresh install) | 8.38 / 32.4 / 0.14 | 13.87 / 39.8 / 0.16 | 16.59 / 51.5 / 0.16 |
| artists | 0.67 / 8.6 / 0.78 | 0.52 / 4.2 / 0.90 | 1.03 / 6.2 / 0.89 |
| albums | 1.19 / 4.9 / 0.84 | 1.36 / 4.0 / 0.92 | 0.81 / 1.7 / 0.96 |
| tracks | 0.80 / 9.0 / 0.86 | 0.64 / 4.7 / 0.94 | 1.74 / 9.2 / 0.88 |
| search (query "blues") | 1.64 / 30.6 / 0.52 | 1.94 / 23.5 / 0.56 | 3.93 / 41.9 / 0.46 |
| playlists | 0.67 / 9.3 / 0.77 | 0.48 / 4.3 / 0.89 | 0.89 / 5.9 / 0.90 |
| playlist | 0.66 / 9.1 / 0.80 | 0.40 / 3.4 / 0.94 | 1.31 / 9.0 / 0.87 |
| settings | 1.40 / 23.6 / 0.59 | 1.43 / 16.5 / 0.64 | 3.35 / 43.5 / 0.53 |
| player (first track loaded) | 1.12 / 7.8 / 0.83 | 0.57 / 1.8 / 0.94 | 1.59 / 4.8 / 0.90 |

Before this round (same tool, new metrics, 1440x900): playlists 6.1 diff / 60 ink, playlist 6.0 / 60, settings 3.6 / 20,
login 2.8 / 35; the 1024px column was 5-28% (the breakpoint bug). **Only login is under every bound; the rest are not
under 1%/8%/0.93 everywhere.** What remains is explained by the exclusions below, and by nothing else that I found in the
diff images. `ssr->hydrated` in the compare output compares JavaScript-disabled output of an *anonymous* request (the
login shell for guarded pages) with the hydrated page, so it is not a layout-shift measure for authenticated pages
(e.g. albums shows 17-34% for that reason); no authenticated SSR comparison exists.

### Deferred to M10 (not a styling gap)

The owner placed these outside M9; they are omitted, not stubbed:

- Sidebar entries queue, vibe, browse, stats (aether-web has collection / search / playlists instead; the playlist stack
  below is therefore ~94px higher). This is the largest block of diff in every desktop table row. **[M10: the vibe entry
  and the player's "match this vibe" now exist, see "Vibe" above.]**
- Player bar: "match this vibe" and "show lyrics" buttons (the transport group is ~32px narrower), keyboard-shortcut
  info button, expand-to-fullscreen button (the volume slider is longer: 150px against 40px).
- Header: bell (notifications) and the version badge shows aether-web's `v0.1.0`, legacy shows its own `v1.11.0`.
- Settings: every section except Account (native apps, playback, scrobbling, admin sections), two-factor, the mobile
  "jump to section" select; setup: the second wizard step "integrations" and the step indicator (about 46px
  shift of everything below the heading); search: the "all results / library / discover" tabs and the soulseek tip.
- Playlists: Import URL, Import File, Browse, share links, hide, reordering (move up/down/drag), pending/failed
  tracks. Albums/tracks/artists: delete buttons and the "Recommended" filter of Refine (the backend has no delete
  routes for library items and no discovery source in aether).

### Differences that are M9 choices

- Create-playlist is an inline panel without the public/private toggle; the playlist detail has a public/private
  toggle instead. Delete uses a dialog (two-step, as before). The password form does not close itself after a
  success and its button is not disabled while the fields are incomplete (so the validation messages can show).
- Refine's sort value is kept across tabs; a sort a tab does not offer (e.g. "year" on tracks) falls back to name on the
  server and no option is highlighted.
- Cover art, generated gradients and font anti-aliasing differ by a few pixels. Text is shown as written (owner
  decision): the legacy `body { text-transform: lowercase }` is not copied, so artist, album and track names keep
  their tagged case and the interface uses the sentence case of its catalogue.
- Styles are a precompiled Tailwind v4 sheet (`assets/aether-base.css` -> `assets/aether.css`, regenerated by
  `tools/gen-aether-web-css.mjs`; **run it whenever classes in `src/` change; `--check` runs in the compare script, the
  e2e and CI (aether-web job; both install the three exact npm packages in an isolated directory with
  `tools/install-aether-web-css-deps.sh`; Node is used only there)**), not `css!` macros. Icons are a fixed subset of lucide (`src/icons_data.rs`; add a name to
  `tools/gen-aether-web-icons.mjs`).
- The player queue is persisted through `/api/playback-state` (now including shuffle); repeat and the sleep timer are
  client-side only; the in-track position is stored in `localStorage` (`aether-web.position`).

Licences of the copied assets are in `assets/NOTICE.md` (Montserrat: OFL 1.1; icons: lucide ISC; logo: project GPL-3.0).

The e2e (`tools/verify-aether-web-e2e.mjs`) compares the page's real text and finds controls by `aria-label` (`Play`,
`Pause`, `Next track`, `Sync library`, `Logout`).
