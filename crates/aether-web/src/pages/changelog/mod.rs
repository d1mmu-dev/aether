//! `/changelog`: every release, newest first (upstream `app/changelog/page.tsx`). Each item carries what the
//! server knows: the recorded answer, the action verifiably done, or a quiet "open" until it is. Reading the page
//! writes nothing. Deep links: `/changelog#1.11.0` opens that release's items and lands on it.
//!
//! Every text the server sends is drawn as text nodes (`present::body_blocks` only splits paragraphs and `- `
//! lists); links go only to http(s) addresses or this app's own paths (`present::link_target`).

pub mod present;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use aether_api_types::releases::{ChangelogItem, ChangelogRelease, ChangelogReply, ReleaseLink};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

use crate::api::whats_new;
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::album::{Loader, SMALL_BUTTON};
use crate::pages::library_detail::DetailState;
use crate::prefs::Prefs;
use crate::ui::empty_state;
use present::{Block, ItemState, LinkTarget};

/// Upstream `ReleaseLinks` button.
const LINK_BUTTON: &str = "min-h-11 py-2.5 px-4 rounded-lg bg-white/[0.06] hover:bg-white/[0.1] text-white text-sm font-medium flex items-center gap-2 transition-colors";

/// Which items are open: the reader's own choice once made, else what the deep link opened.
#[derive(Clone)]
struct Opened {
    chosen: Value<Option<BTreeSet<String>>>,
    linked: Rc<BTreeSet<String>>,
}

impl Opened {
    fn new(linked: BTreeSet<String>) -> Self {
        Opened {
            chosen: Value::new(None),
            linked: Rc::new(linked),
        }
    }

    fn is_open(&self, key: &str) -> Computed<bool> {
        let (key, linked) = (key.to_owned(), self.linked.clone());
        self.chosen
            .to_computed()
            .map(move |c| c.as_ref().unwrap_or(&linked).contains(&key))
    }

    fn toggle(&self, key: &str) {
        let now = transaction(|c| self.chosen.get(c));
        self.chosen
            .set(Some(present::toggled(now.as_ref(), &self.linked, key)));
    }

    fn open(&self, key: &str) {
        let now = transaction(|c| self.chosen.get(c));
        self.chosen
            .set(Some(present::opened(now.as_ref(), &self.linked, key)));
    }
}

/// The browser's current location hash (`#1.11.0`), empty on the server.
fn location_hash() -> String {
    if !get_driver().is_browser() {
        return String::new();
    }
    match vertigo::js! { window.location.hash } {
        vertigo::JsJson::String(hash) => hash,
        _ => String::new(),
    }
}

/// `/changelog`.
pub fn render(prefs: &Prefs, client: &crate::api::client::ApiClient) -> DomNode {
    let loader: Loader<ChangelogReply> = Loader::new();
    let load = {
        let (client, loader) = (client.clone(), loader.clone());
        Rc::new(move || {
            let client = client.clone();
            loader.start(async move { whats_new::changelog(&client).await });
        })
    };
    // Read again on every visit (upstream `staleTime: 0`); a synchronous write in render is refused.
    get_driver().spawn(bind!(load, async move { load() }));

    // The deep link lands once, on the first answer; a retry's answer does not scroll again.
    let landed = Rc::new(Cell::new(false));
    let prefs = prefs.clone();
    let body = loader.state.render_value(bind!(prefs, loader, load, landed, |s: DetailState<ChangelogReply>| match s {
        DetailState::Loading => loading_view(&prefs),
        DetailState::Missing | DetailState::Failed(_) => {
            let message = match &s {
                DetailState::Failed(m) => m.clone(),
                _ => String::new(),
            };
            let again = bind!(loader, load, |_| {
                loader.state.set(DetailState::Loading);
                load();
            });
            dom! {
                <div class="py-10 flex flex-col items-start gap-3" data-state="error">
                    <p role="alert" class="text-sm text-[var(--text-secondary)]">{prefs.text(Msg::ChangelogLoadFailed)}</p>
                    <button type="button" class={SMALL_BUTTON} data-testid="changelog-retry" title={message} on_click={again}>
                        {prefs.text(Msg::TryAgain)}
                    </button>
                </div>
            }
        }
        DetailState::Ready(reply) => {
            let hash = location_hash();
            let version = present::fragment(&hash);
            let linked = version
                .as_deref()
                .map(|v| present::linked_keys(&reply, v))
                .unwrap_or_default();
            if !landed.get() {
                landed.set(true);
                // Re-announcing the same address makes Vertigo scroll to its element once it is drawn.
                if version.is_some_and(|v| reply.releases.iter().any(|r| r.version == v)) {
                    get_driver().spawn(async move {
                        get_driver().history_replace(&format!("/changelog{hash}"));
                    });
                }
            }
            ready_view(&prefs, &reply, &Opened::new(linked))
        }
    }));
    let root = loader.root("changelog-page");
    root.child(dom! { <div class="px-5 page-end max-w-3xl mx-auto">{body}</div> })
        .into()
}

fn loading_view(prefs: &Prefs) -> DomNode {
    dom! {
        <div class="py-10 flex items-center gap-2 text-sm text-[var(--text-muted)]" role="status" data-state="loading">
            {icon("loader-circle", "w-4 h-4 animate-spin text-brand")}
            {prefs.text(Msg::ChangelogLoading)}
        </div>
    }
}

fn ready_view(prefs: &Prefs, reply: &ChangelogReply, opened: &Opened) -> DomNode {
    let header = dom! {
        <header class="pt-6 pb-5">
            <h1 class="t-page-title">{prefs.text(Msg::ChangelogTitle)}</h1>
            <p class="mt-2 text-sm text-[var(--text-muted)]">{prefs.text(Msg::ChangelogIntro)}</p>
        </header>
    };
    if reply.releases.is_empty() {
        return dom! {
            <div data-state="ready">
                {header}
                <div data-testid="changelog-empty">
                    {empty_state("history", prefs.text(Msg::ChangelogEmpty), prefs.text(Msg::ChangelogEmptyText))}
                </div>
            </div>
        };
    }
    let releases: Vec<DomNode> = reply
        .releases
        .iter()
        .enumerate()
        .map(|(i, r)| release_view(prefs, r, present::unread(reply, i), opened))
        .collect();
    dom! {
        <div data-state="ready">
            {header}
            {open_section(prefs, reply, opened)}
            <div class="mt-8 flex flex-col">{..releases}</div>
        </div>
    }
}

/// Upstream's "still open" box: what releases asked that the server cannot see done yet.
fn open_section(prefs: &Prefs, reply: &ChangelogReply, opened: &Opened) -> DomNode {
    let rows = present::open_items(reply);
    if rows.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    let n = rows.len();
    let heading = prefs.format(move |l| i18n::changelog_open_heading(l, n));
    let items: Vec<DomNode> = rows
        .into_iter()
        .map(|row| {
            let short = present::short_version(&row.version);
            let from = prefs.format(move |l| i18n::changelog_from(l, &short));
            let click = bind!(opened, row, |_| opened.open(&row.key));
            dom! {
                <li>
                    <a href={present::release_href(&row.version)} on_click={click} data-testid="changelog-open-item"
                        class="flex items-center gap-2 py-2 text-sm text-white hover:underline underline-offset-4 decoration-white/30">
                        <span class="shrink-0 min-[420px]:hidden">"•"</span>
                        {row.title.clone()}
                        <span class="text-xs text-[var(--text-muted)]">{from}</span>
                    </a>
                </li>
            }
        })
        .collect();
    dom! {
        <section aria-label={prefs.text(Msg::ChangelogStillOpen)} data-testid="changelog-open"
            class="mt-6 flex flex-col gap-1 rounded-xl border border-brand/30 bg-brand/[0.05] p-4">
            <h2 class="text-sm font-semibold text-brand">{heading}</h2>
            <p class="text-xs text-[var(--text-muted)]">{prefs.text(Msg::ChangelogOpenHint)}</p>
            <ul class="mt-1 flex flex-col">{..items}</ul>
        </section>
    }
}

fn release_view(prefs: &Prefs, r: &ChangelogRelease, unread: bool, opened: &Opened) -> DomNode {
    let date = r.date.clone();
    let date_line = prefs.format(move |l| i18n::changelog_date_line(l, &date, unread));
    let heading_id = format!("cl-{}", r.version);
    let note = match &r.note {
        Some(note) => {
            let from = note.from.clone();
            let caption = prefs.format(move |l| i18n::changelog_note_from(l, &from));
            dom! {
                <figure class="mt-5 rounded-xl border border-white/10 bg-white/[0.03] p-5" data-testid="changelog-note">
                    <figcaption class="text-sm font-semibold text-white">{caption}</figcaption>
                    {..body_nodes(&note.body)}
                    <p class="pt-2 text-sm font-medium text-white">{note.from.clone()}</p>
                </figure>
            }
        }
        None => dom! { <span class="hidden" /> },
    };
    let items: Vec<DomNode> = r
        .items
        .iter()
        .map(|item| item_view(prefs, item, opened))
        .collect();
    dom! {
        <section id={r.version.clone()} data-testid="changelog-entry" aria-labelledby={heading_id.clone()}
            class="scroll-mt-24 py-8 border-b border-white/[0.06] last:border-b-0">
            <header class="flex items-baseline justify-between gap-3 flex-wrap">
                <h2 id={heading_id} class="text-xl font-bold tracking-tight text-white">{r.title.clone()}</h2>
                <p class="text-xs text-[var(--text-muted)]" data-testid="changelog-date">{date_line}</p>
            </header>
            <p class="mt-1 text-sm leading-relaxed text-[var(--text-secondary)]">{r.summary.clone()}</p>
            {note}
            <ul class="mt-4 flex flex-col divide-y divide-white/[0.06]">{..items}</ul>
        </section>
    }
}

/// Upstream `ReleaseBody` at the page's size: paragraphs and `- ` lists, as text.
fn body_nodes(text: &str) -> Vec<DomNode> {
    present::body_blocks(text)
        .into_iter()
        .map(|block| match block {
            Block::Paragraph(p) => dom! {
                <p class="mt-2 text-sm leading-relaxed text-[var(--text-secondary)] max-w-[62ch]">{p}</p>
            },
            Block::List(lines) => {
                let lines: Vec<DomNode> = lines
                    .into_iter()
                    .map(|l| dom! { <li class="pl-1 text-sm leading-relaxed text-[var(--text-secondary)]">{l}</li> })
                    .collect();
                dom! { <ul class="mt-2 flex flex-col gap-2 pl-5 list-disc marker:text-brand">{..lines}</ul> }
            }
        })
        .collect()
}

fn state_chip(prefs: &Prefs, item: &ChangelogItem) -> DomNode {
    match present::item_state(item) {
        Some(ItemState::Open) => dom! {
            <span class="shrink-0 text-xs font-medium text-brand" data-testid="changelog-state" data-state="open">{prefs.text(Msg::ChangelogStateOpen)}</span>
        },
        Some(ItemState::Done) => dom! {
            <span class="shrink-0 flex items-center gap-1 text-xs text-success" data-testid="changelog-state" data-state="done">
                {icon("check", "w-3.5 h-3.5")}
                {prefs.text(Msg::ChangelogStateDone)}
            </span>
        },
        Some(ItemState::Said { enabled, explicit }) => {
            let said = prefs.format(move |l| i18n::changelog_said(l, enabled, explicit));
            dom! { <span class="shrink-0 text-xs text-[var(--text-muted)]" data-testid="changelog-state" data-state="answered">{said}</span> }
        }
        None => dom! { <span class="hidden" /> },
    }
}

fn item_view(prefs: &Prefs, item: &ChangelogItem, opened: &Opened) -> DomNode {
    let is_open = opened.is_open(&item.key);
    let expanded = is_open.map(|o| o.to_string());
    let chevron = is_open.map(|o| {
        if o {
            "flex shrink-0 text-[var(--text-muted)] transition-transform rotate-180"
        } else {
            "flex shrink-0 text-[var(--text-muted)] transition-transform"
        }
        .to_owned()
    });
    let click = {
        let (opened, key) = (opened.clone(), item.key.clone());
        move |_| opened.toggle(&key)
    };
    let details = is_open.render_value(bind!(prefs, item, |open: bool| {
        if open {
            item_details(&prefs, &item)
        } else {
            dom! { <span class="hidden" /> }
        }
    }));
    let item = item.clone();
    dom! {
        <li id={item.key.clone()} class="scroll-mt-24 py-3" data-testid="changelog-item">
            <button type="button" aria-expanded={expanded} on_click={click} class="w-full flex items-center gap-3 text-left py-1 group">
                <span class="min-w-0 flex-1">
                    <span class="text-sm font-medium text-white">{item.title.clone()}</span>
                    <span class="mt-0.5 block text-sm leading-snug text-[var(--text-secondary)]">{item.summary.clone()}</span>
                </span>
                {state_chip(prefs, &item)}
                <span class={chevron}>{icon("chevron-down", "w-4 h-4")}</span>
            </button>
            {details}
        </li>
    }
}

/// An open item: its body, what an unanswered choice means, what closing an action meant, and its links.
/// Upstream also offers the action's own control here (wipe and re-run, re-file, the mood mix's question);
/// aether's catalog asks none of them (D-267), so none is drawn.
fn item_details(prefs: &Prefs, item: &ChangelogItem) -> DomNode {
    let unanswered = if item.kind == "choice" && item.answer.is_none() {
        dom! { <p class="text-xs text-[var(--text-muted)]">{prefs.text(Msg::ChangelogUnanswered)}</p> }
    } else {
        dom! { <span class="hidden" /> }
    };
    let actionable = item.kind == "action"
        && (item.open == Some(true)
            || item.run == Some(aether_api_types::releases::ActionRun::RefileAlbums));
    let if_closed = match (&item.if_closed, actionable) {
        (Some(text), true) => dom! {
            <p class="text-xs text-[var(--text-muted)] max-w-[62ch]">{text.clone()}</p>
        },
        _ => dom! { <span class="hidden" /> },
    };
    let links = item
        .links
        .as_deref()
        .map(links_view)
        .unwrap_or_else(|| dom! { <span class="hidden" /> });
    dom! {
        <div class="pl-0 sm:pl-1 pb-2 flex flex-col gap-3" data-testid="changelog-item-body">
            <div>{..body_nodes(&item.body)}</div>
            {unanswered}
            {if_closed}
            {links}
        </div>
    }
}

/// Upstream `ReleaseLinks`: one row of buttons; web addresses open in a new tab. Unsafe targets are left out.
fn links_view(links: &[ReleaseLink]) -> DomNode {
    let links: Vec<DomNode> = links
        .iter()
        .filter_map(|link| {
            let label = link.label.clone();
            Some(match present::link_target(&link.href)? {
                LinkTarget::External(href) => dom! {
                    <a href={href} target="_blank" rel="noopener noreferrer" class={LINK_BUTTON} data-testid="changelog-link">
                        {label}
                        {icon("chevron-right", "w-4 h-4")}
                    </a>
                },
                LinkTarget::Internal(href) => dom! {
                    <a href={href} class={LINK_BUTTON} data-testid="changelog-link">
                        {label}
                        {icon("chevron-right", "w-4 h-4")}
                    </a>
                },
            })
        })
        .collect();
    if links.is_empty() {
        return dom! { <span class="hidden" /> };
    }
    dom! { <div class="flex flex-wrap gap-2">{..links}</div> }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::whats_new::tests::{EMPTY, ONE_RELEASE, through};
    use crate::auth::MemoryStorage;
    use crate::i18n::Locale;
    use aether_api_types::releases::{ChoiceAnswer, ReleaseNote};
    use vertigo::dev::inspect::{DomDebugFragment, log_start};

    fn prefs() -> Prefs {
        Prefs::new(Rc::new(MemoryStorage::default()), None)
    }

    /// Draws `view` and returns its debug tree (kept alive while it is read).
    fn draw(view: impl FnOnce() -> DomNode) -> DomDebugFragment {
        log_start();
        let node = view();
        let fragment = DomDebugFragment::from_log();
        drop(node);
        fragment
    }

    fn count(f: &DomDebugFragment, attr: &'static str, value: &str) -> usize {
        f.map
            .values()
            .filter(|n| n.attrs.get(&attr.into()).is_some_and(|v| v == value))
            .count()
    }

    fn texts(f: &DomDebugFragment) -> Vec<String> {
        f.map.values().filter_map(|n| n.text.clone()).collect()
    }

    fn tags(f: &DomDebugFragment) -> Vec<String> {
        f.map.values().map(|n| n.name.as_str().to_owned()).collect()
    }

    fn hostile() -> ChangelogReply {
        let mut reply = through(ONE_RELEASE);
        let r = &mut reply.releases[0];
        r.note = Some(ReleaseNote {
            from: "<b>Dimmu</b>".into(),
            body: "Hi <img src=x onerror=alert(1)>\n\n- one\n- <script>two</script>".into(),
        });
        let item = &mut r.items[0];
        item.key = "k.open".into();
        item.kind = "action".into();
        item.open = Some(true);
        item.body = "<script>alert(1)</script>".into();
        item.if_closed = Some("Closing leaves it <i>off</i>.".into());
        item.links = Some(vec![
            ReleaseLink {
                label: "Settings".into(),
                href: "/settings".into(),
            },
            ReleaseLink {
                label: "Notes".into(),
                href: "https://example.org/n".into(),
            },
            ReleaseLink {
                label: "Evil".into(),
                href: "javascript:alert(1)".into(),
            },
            ReleaseLink {
                label: "Elsewhere".into(),
                href: "//evil.example".into(),
            },
        ]);
        reply
    }

    #[test]
    fn a_release_is_drawn_with_its_date_items_and_answer() {
        let reply = through(ONE_RELEASE);
        let p = prefs();
        let f = draw(|| ready_view(&p, &reply, &Opened::new(BTreeSet::new())));
        assert_eq!(count(&f, "data-testid", "changelog-entry"), 1);
        assert_eq!(count(&f, "id", "0.2.0"), 1);
        assert_eq!(count(&f, "data-testid", "changelog-item"), 2);
        assert_eq!(count(&f, "data-testid", "changelog-empty"), 0);
        assert_eq!(
            count(&f, "data-testid", "changelog-open"),
            0,
            "nothing is open"
        );
        let t = texts(&f);
        for want in [
            "Changelog",
            "Kima 0.2.0",
            "November 1, 2026 · you haven't read it yet",
            "A synthetic release for the wire fixtures.",
            "Mixes and radio",
            "You said on",
        ] {
            assert!(t.iter().any(|s| s == want), "{want:?} in {t:?}");
        }
        // Closed items draw no body.
        assert_eq!(count(&f, "data-testid", "changelog-item-body"), 0);
        assert_eq!(count(&f, "aria-expanded", "false"), 2);
    }

    #[test]
    fn the_empty_catalog_shows_the_empty_state() {
        let reply = through(EMPTY);
        let p = prefs();
        p.set_locale(Locale::Pl);
        let f = draw(|| ready_view(&p, &reply, &Opened::new(BTreeSet::new())));
        assert_eq!(count(&f, "data-testid", "changelog-empty"), 1);
        assert_eq!(count(&f, "data-testid", "changelog-entry"), 0);
        let t = texts(&f);
        assert!(t.iter().any(|s| s == "Brak wydań"), "{t:?}");
        assert!(t.iter().any(|s| s == "Dziennik zmian"), "{t:?}");
    }

    #[test]
    fn server_text_is_drawn_as_text_and_only_safe_links_are_kept() {
        let reply = hostile();
        let p = prefs();
        let opened = Opened::new(present::linked_keys(&reply, "0.2.0"));
        let f = draw(|| ready_view(&p, &reply, &opened));
        let names = tags(&f);
        for bad in ["script", "img", "b", "i"] {
            assert!(
                !names.iter().any(|n| n == bad),
                "<{bad}> element in {names:?}"
            );
        }
        let t = texts(&f);
        for literal in [
            "<script>alert(1)</script>",
            "Hi <img src=x onerror=alert(1)>",
            "<script>two</script>",
            "<b>Dimmu</b>",
            "A note from <b>Dimmu</b>",
            "Closing leaves it <i>off</i>.",
        ] {
            assert!(t.iter().any(|s| s == literal), "{literal:?} in {t:?}");
        }
        assert_eq!(count(&f, "data-testid", "changelog-note"), 1);
        assert_eq!(
            count(&f, "data-testid", "changelog-item-body"),
            2,
            "the deep link opened both"
        );
        // Links: the app path and the web address; `javascript:` and `//host` are dropped.
        assert_eq!(count(&f, "data-testid", "changelog-link"), 2);
        assert_eq!(count(&f, "href", "/settings"), 1);
        assert_eq!(count(&f, "href", "https://example.org/n"), 1);
        assert_eq!(count(&f, "target", "_blank"), 1);
        assert_eq!(count(&f, "rel", "noopener noreferrer"), 1);
        assert!(!f.map.values().any(|n| {
            n.attrs
                .values()
                .any(|v| v.contains("javascript") || v.contains("evil"))
        }));
        assert!(!t.iter().any(|s| s == "Evil" || s == "Elsewhere"));
        // The open item is listed, linking to its release inside the page, and its chip says open.
        assert_eq!(count(&f, "data-testid", "changelog-open"), 1);
        assert_eq!(count(&f, "href", "/changelog#0.2.0"), 1);
        assert_eq!(count(&f, "data-state", "open"), 1);
        assert!(t.iter().any(|s| s == "One thing is still open"), "{t:?}");
    }

    #[test]
    fn opening_an_item_draws_its_body_and_an_unanswered_choice_says_so() {
        let mut reply = through(ONE_RELEASE);
        reply.releases[0].items[1].answer = None;
        reply.releases[0].dismissed = true;
        let p = prefs();
        let opened = Opened::new(BTreeSet::new());
        let f = draw(|| ready_view(&p, &reply, &opened));
        assert_eq!(count(&f, "data-testid", "changelog-item-body"), 0);
        let t = texts(&f);
        assert!(
            t.iter().any(|s| s == "November 1, 2026"),
            "dismissed: no unread note, {t:?}"
        );
        opened.toggle("capture.choice");
        let f = draw(|| ready_view(&p, &reply, &opened));
        assert_eq!(count(&f, "data-testid", "changelog-item-body"), 1);
        assert_eq!(count(&f, "aria-expanded", "true"), 1);
        let t = texts(&f);
        assert!(
            t.iter().any(|s| s == "You haven't answered. It stays off."),
            "{t:?}"
        );
        assert!(t.iter().any(|s| s == "Synthetic text."), "{t:?}");
        opened.toggle("capture.choice");
        let f = draw(|| ready_view(&p, &reply, &opened));
        assert_eq!(count(&f, "data-testid", "changelog-item-body"), 0);
    }

    #[test]
    fn a_dismissed_default_reads_as_unanswered() {
        let mut reply = through(ONE_RELEASE);
        reply.releases[0].items[1].answer = Some(ChoiceAnswer {
            enabled: false,
            decided_by: "DISMISSED".into(),
        });
        let p = prefs();
        let f = draw(|| ready_view(&p, &reply, &Opened::new(BTreeSet::new())));
        assert!(texts(&f).iter().any(|s| s == "Off, unanswered"));
        assert_eq!(count(&f, "data-state", "answered"), 1);
    }
}
