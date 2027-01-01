//! Notifications (M8, D-393; upstream `ActivityPanelToggle` + `NotificationsTab`): a bell in the top bar
//! with a dot while something is unread, and a panel listing the profile's alerts with "mark as read",
//! "dismiss", "mark all as read" and "clear all". The app reads no server events, so the unread count
//! is asked for at start, every minute and after each change. Alerts the server knows (downloads,
//! enrichment failures, unreadable secrets) are worded in the interface language from their data;
//! any other alert shows the server's text as it is.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::notifications::{Notification, UnreadCount};
use serde_json::Value as Json;
use vertigo::{DomNode, Value, bind, dom, get_driver};

use crate::i18n::{self, Locale, Msg};
use crate::icons::icon;
use crate::ui::Ctx;

/// How often the unread count is asked for.
const POLL_MS: u32 = 60_000;

/// What both top bars share: one count, one list, one open panel.
#[derive(Clone)]
pub struct Shared {
    unread: Value<i64>,
    list: Value<Option<Rc<Vec<Notification>>>>,
    open: Value<bool>,
    polling: Rc<Cell<bool>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            unread: Value::new(0),
            list: Value::new(None),
            open: Value::new(false),
            polling: Rc::new(Cell::new(false)),
        }
    }
}

fn signed_in(ctx: &Ctx) -> bool {
    vertigo::transaction(|c| ctx.session.token().get(c)).is_some()
}

/// Asks for the count, and the list while the panel is open.
fn reload(ctx: &Ctx) {
    if !signed_in(ctx) {
        return;
    }
    let (client, shared) = (ctx.client.clone(), ctx.alerts.clone());
    get_driver().spawn(async move {
        if let Ok(n) = client
            .get::<UnreadCount>("/api/notifications/unread-count")
            .await
        {
            shared.unread.set(n.count);
        }
        if vertigo::transaction(|c| shared.open.get(c))
            && let Ok(rows) = client.get::<Vec<Notification>>("/api/notifications").await
        {
            shared.list.set(Some(Rc::new(rows)));
        }
    });
}

/// Starts the once-a-minute count (once per page load, in the browser only).
pub fn start(ctx: &Ctx) {
    let shared = ctx.alerts.clone();
    if !get_driver().is_browser() || shared.polling.replace(true) {
        return;
    }
    let ctx = ctx.clone();
    get_driver().spawn(async move {
        loop {
            reload(&ctx);
            get_driver().sleep(POLL_MS).await;
        }
    });
}

/// A change, then a fresh count and list.
fn act(ctx: &Ctx, path: String) {
    let ctx = ctx.clone();
    get_driver().spawn(async move {
        let _ = ctx.client.post::<_, Json>(&path, &()).await;
        reload(&ctx);
    });
}

/// The bell. `compact` is the phone's top bar.
pub fn bell(ctx: &Ctx, compact: bool) -> DomNode {
    let shared = ctx.alerts.clone();
    let toggle = bind!(ctx, shared, |_| {
        let open = !vertigo::transaction(|c| shared.open.get(c));
        shared.open.set(open);
        if open {
            reload(&ctx);
        }
    });
    let dot = shared.unread.render_value(|n| {
        if n > 0 {
            dom! { <span aria-hidden="true" data-testid="notifications-dot" class="absolute top-2 right-2.5 w-1.5 h-1.5 rounded-full bg-brand"></span> }
        } else {
            dom! { <span class="hidden" /> }
        }
    });
    let label = {
        let (unread, locale) = (shared.unread.clone(), ctx.prefs.locale.clone());
        vertigo::Computed::from(move |c| i18n::notifications_label(locale.get(c), unread.get(c)))
    };
    let class = if compact {
        "relative w-11 h-11 ml-1 flex shrink-0 items-center justify-center rounded-full text-[var(--text-secondary)] hover:text-white transition-colors duration-200"
    } else {
        "relative w-11 h-11 flex items-center justify-center rounded-full text-[var(--text-secondary)] hover:text-white transition-colors duration-200"
    };
    dom! {
        <button type="button" name="notifications" class={class} aria-label={label.clone()} title={label}
            aria-controls="notifications-panel" aria-expanded={shared.open.map(|o| o.to_string())} on_click={toggle}>
            {icon("bell", "w-5 h-5")}
            {dot}
        </button>
    }
}

/// The alert as shown: title and message in the interface language when the server's data allows.
pub fn wording(locale: Locale, n: &Notification) -> (String, Option<String>) {
    let meta = n.metadata.as_ref();
    let text = |k: &str| meta.and_then(|m| m.get(k)).and_then(Json::as_str);
    let num = |k: &str| meta.and_then(|m| m.get(k)).and_then(Json::as_i64);
    match n.kind.as_str() {
        "download_complete" | "download_failed" => {
            if let (Some(artist), Some(album), Some(files)) =
                (text("artist"), text("album"), num("files"))
            {
                let done = n.kind == "download_complete";
                return (
                    Msg::text(
                        if done {
                            Msg::DownloadComplete
                        } else {
                            Msg::DownloadFailed
                        },
                        locale,
                    )
                    .to_owned(),
                    Some(i18n::download_alert(
                        locale,
                        done,
                        album,
                        artist,
                        files,
                        text("reason"),
                    )),
                );
            }
        }
        _ if n.group_key.as_deref() == Some("enrichment-failures") => {
            if let Some(c) = meta.and_then(|m| m.get("counts")) {
                let get = |k: &str| c.get(k).and_then(Json::as_i64).unwrap_or(0);
                return (
                    Msg::text(Msg::EnrichmentFailuresTitle, locale).to_owned(),
                    Some(i18n::enrichment_failures(
                        locale,
                        get("total"),
                        &[
                            ("artist", get("artist")),
                            ("track", get("track")),
                            ("audio", get("audio")),
                            ("vibe", get("vibe")),
                            ("scan", get("scan")),
                            ("podcast", get("podcast")),
                        ],
                    )),
                );
            }
        }
        _ if text("remoteMl").is_some() => {
            let (url, error) = (text("remoteMl").unwrap_or(""), text("error").unwrap_or(""));
            return (
                Msg::text(Msg::RemoteMlUnavailableTitle, locale).to_owned(),
                Some(format!("{url}: {}", i18n::remote_ml_error(locale, error))),
            );
        }
        _ => {
            if let Some(secret) = text("secret") {
                return (
                    i18n::unreadable_secret(locale, secret),
                    Some(Msg::text(Msg::UnreadableSecretHint, locale).to_owned()),
                );
            }
        }
    }
    (n.title.clone(), n.message.clone())
}

/// Unix milliseconds of an RFC 3339 UTC time (`2026-12-03T20:15:00.123Z`), or `None`.
fn unix_ms(s: &str) -> Option<i64> {
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000)
}

fn icon_for(kind: &str, read: bool) -> DomNode {
    let (name, class) = match kind {
        "download_complete" => ("check", "w-3.5 h-3.5 text-success"),
        "download_failed" | "error" => ("circle-alert", "w-3.5 h-3.5 text-danger-light"),
        _ => ("bell", "w-3.5 h-3.5 text-[var(--text-muted)]"),
    };
    let ring = if read {
        "relative mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-white/5"
    } else {
        "relative mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-white/5 ring-1 ring-brand/60"
    };
    dom! { <span class={ring}>{icon(name, class)}</span> }
}

const ROW_BUTTON: &str = "flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-white/[0.08] hover:text-white transition-colors";
const HEAD_BUTTON: &str = "text-xs text-[var(--text-muted)] hover:text-white transition-colors";

fn row(ctx: &Ctx, n: &Notification, locale: Locale) -> DomNode {
    let (title, message) = wording(locale, n);
    let age = unix_ms(&n.created_at)
        .map(|at| i18n::time_ago(locale, (get_driver().utc_now() as i64 - at) / 1000))
        .unwrap_or_default();
    let href = n
        .metadata
        .as_ref()
        .and_then(|m| m.get("href"))
        .and_then(Json::as_str)
        .filter(|h| {
            h.starts_with('/')
                && !h.starts_with("//")
                && !h.starts_with("/\\")
                && !h.chars().any(char::is_control)
        })
        .map(str::to_owned);
    let id = n.id;
    let close = bind!(ctx, |_| ctx.alerts.open.set(false));
    let link = match href {
        Some(href) => dom! {
            <a href={href} class="text-brand hover:underline" on_click={close}>{Msg::text(Msg::View, locale)}</a>
        },
        None => dom! { <span class="hidden" /> },
    };
    let read_button = if n.read {
        dom! { <span class="hidden" /> }
    } else {
        let mark = bind!(ctx, |_| act(&ctx, format!("/api/notifications/{id}/read")));
        dom! {
            <button type="button" name="notification-read" class={ROW_BUTTON} on_click={mark}
                title={Msg::text(Msg::MarkAsRead, locale)} aria-label={format!("{}: {title}", Msg::text(Msg::MarkAsRead, locale))}>
                {icon("check", "w-3.5 h-3.5")}
            </button>
        }
    };
    let dismiss = bind!(ctx, |_| act(&ctx, format!("/api/notifications/{id}/clear")));
    let dismiss_label = format!("{}: {title}", Msg::text(Msg::Dismiss, locale));
    let title_class = if n.read {
        "text-[13px] leading-5 text-[var(--text-secondary)] break-words"
    } else {
        "text-[13px] leading-5 text-white break-words"
    };
    let new_mark = if n.read {
        dom! { <span class="hidden" /> }
    } else {
        dom! { <span class="sr-only">{Msg::text(Msg::NewAlert, locale)}</span> }
    };
    let message = match message {
        Some(m) => {
            dom! { <p class="text-xs leading-4 text-[var(--text-muted)] break-words">{m}</p> }
        }
        None => dom! { <span class="hidden" /> },
    };
    dom! {
        <li data-notification-id={id.to_string()} data-read={n.read.to_string()} class="flex items-start gap-2.5 px-3 py-2 hover:bg-white/[0.04]">
            {icon_for(&n.kind, n.read)}
            <div class="min-w-0 flex-1">
                <p class={title_class}>{new_mark}{title.clone()}</p>
                {message}
                <p class="mt-1 flex items-center gap-2 text-[11px] tabular-nums text-[var(--text-muted)]">{age}{link}</p>
            </div>
            <div class="flex shrink-0 items-center">
                {read_button}
                <button type="button" name="notification-clear" class={ROW_BUTTON} on_click={dismiss}
                    title={Msg::text(Msg::Dismiss, locale)} aria-label={dismiss_label}>
                    {icon("x", "w-3.5 h-3.5")}
                </button>
            </div>
        </li>
    }
}

/// The panel, drawn once by the shell: under the top bar's right side on a computer, the whole width
/// below the top bar on a phone.
pub fn panel(ctx: &Ctx) -> DomNode {
    let shared = ctx.alerts.clone();
    let body = {
        let (list, locale) = (shared.list.clone(), ctx.prefs.locale.clone());
        let ctx = ctx.clone();
        vertigo::Computed::from(move |c| (list.get(c), locale.get(c))).render_value(move |(rows, locale)| {
            let Some(rows) = rows else {
                return dom! { <p class="px-3 py-4 text-xs text-[var(--text-muted)]">{Msg::text(Msg::Loading, locale)}</p> };
            };
            if rows.is_empty() {
                return dom! { <p data-testid="notifications-empty" class="px-3 py-4 text-xs text-[var(--text-muted)]">{Msg::text(Msg::NoAlerts, locale)}</p> };
            }
            let unread = rows.iter().filter(|n| !n.read).count();
            let items: Vec<DomNode> = rows.iter().map(|n| row(&ctx, n, locale)).collect();
            let read_all = bind!(ctx, |_| act(&ctx, "/api/notifications/read-all".into()));
            let clear_all = bind!(ctx, |_| act(&ctx, "/api/notifications/clear-all".into()));
            let read_all_button = if unread > 0 {
                dom! { <button type="button" name="notifications-read-all" class={HEAD_BUTTON} on_click={read_all}>{Msg::text(Msg::MarkAllAsRead, locale)}</button> }
            } else {
                dom! { <span class="hidden" /> }
            };
            dom! {
                <div>
                    <div class="flex items-center justify-between gap-3 px-3 py-2 border-b border-white/5">
                        <span class="text-xs text-[var(--text-muted)]">{i18n::alerts_count(locale, rows.len(), unread)}</span>
                        <span class="flex items-center gap-3">
                            {read_all_button}
                            <button type="button" name="notifications-clear-all" class={HEAD_BUTTON} on_click={clear_all}>{Msg::text(Msg::ClearAll, locale)}</button>
                        </span>
                    </div>
                    <ul class="pb-1">{..items}</ul>
                </div>
            }
        })
    };
    let close = bind!(shared, |_| shared.open.set(false));
    let class = shared.open.map(|open| {
        if open {
            "fixed z-(--z-panel) inset-x-0 pl-[env(safe-area-inset-left)] pr-[env(safe-area-inset-right)] top-[var(--topbar-h)] bottom-0 min-[1025px]:inset-x-auto min-[1025px]:bottom-auto min-[1025px]:top-16 min-[1025px]:right-3 min-[1025px]:w-[380px] min-[1025px]:max-h-[70vh] flex flex-col bg-[var(--bg-secondary)] border border-white/10 min-[1025px]:rounded-lg shadow-2xl"
        } else {
            "hidden"
        }
        .to_owned()
    });
    dom! {
        <section id="notifications-panel" class={class} aria-label={ctx.prefs.text(Msg::Notifications)}>
            <div class="flex items-center justify-between px-3 py-2">
                <h2 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::Notifications)}</h2>
                <button type="button" name="notifications-close" class={ROW_BUTTON} on_click={close}
                    aria-label={ctx.prefs.text(Msg::Close)} title={ctx.prefs.text(Msg::Close)}>
                    {icon("x", "w-4 h-4")}
                </button>
            </div>
            <div class="flex-1 overflow-y-auto">{body}</div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn alert(kind: &str, metadata: Json, group: Option<&str>) -> Notification {
        Notification {
            id: uuid::Uuid::nil(),
            kind: kind.into(),
            title: "Server title".into(),
            message: Some("Server message".into()),
            metadata: Some(metadata),
            read: false,
            group_key: group.map(str::to_owned),
            created_at: "2026-12-03T20:15:00Z".into(),
        }
    }

    #[test]
    fn rfc3339_times_read_as_unix_milliseconds() {
        assert_eq!(unix_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_ms("2026-12-03T20:15:07.5Z"), Some(1_796_328_907_000));
        assert_eq!(unix_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(unix_ms("nope"), None);
    }

    #[test]
    fn known_alerts_are_worded_in_the_interface_language() {
        let done = alert(
            "download_complete",
            json!({"artist": "Bjork", "album": "Post", "files": 3}),
            None,
        );
        let (title, message) = wording(Locale::Pl, &done);
        assert_eq!(title, "Pobieranie zakończone");
        assert_eq!(
            message.as_deref(),
            Some("Post – Bjork: 3 pliki dodane do biblioteki")
        );
        let failed = alert(
            "download_failed",
            json!({"artist": "A", "album": "B", "files": 1, "reason": "timed_out"}),
            None,
        );
        assert_eq!(
            wording(Locale::En, &failed).1.as_deref(),
            Some("B by A: 1 file could not be downloaded (timed out)")
        );
        let enrich = alert(
            "error",
            json!({"counts": {"total": 5, "artist": 0, "track": 2, "audio": 0, "vibe": 0, "scan": 0, "podcast": 3}}),
            Some("enrichment-failures"),
        );
        assert_eq!(
            wording(Locale::Pl, &enrich).1.as_deref(),
            Some("Nie udało się wzbogacić 5 pozycji: utwory 2, podcasty 3.")
        );
        assert_eq!(
            wording(Locale::En, &enrich).1.as_deref(),
            Some("5 items could not be enriched: 2 tracks, 3 podcasts.")
        );
        let secret = alert(
            "system",
            json!({"secret": "slskdApiKey"}),
            Some("unreadable-credential:slskdApiKey"),
        );
        assert_eq!(
            wording(Locale::Pl, &secret).0,
            "Nie można odczytać klucza API slskd"
        );
        let ml = alert(
            "error",
            json!({"remoteMl": "http://gpu:3033", "error": "cannot connect"}),
            Some("remote-ml:http://gpu:3033"),
        );
        assert_eq!(
            wording(Locale::Pl, &ml),
            (
                "Serwer uczenia maszynowego niedostępny".into(),
                Some("http://gpu:3033: Nie działa: nie można się połączyć. Do tego czasu analiza działa na tym serwerze.".into())
            )
        );
        // Anything else: the server's text as it is.
        let other = alert("system", json!({}), Some("client:x"));
        assert_eq!(
            wording(Locale::Pl, &other),
            ("Server title".into(), Some("Server message".into()))
        );
    }
}
