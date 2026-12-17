//! `/duplicates`: the administrator's duplicate songs and albums (D-416). Two tabs (songs, albums) list
//! the groups the server found, best copy first and marked "Keep"; every other copy has a Delete that a
//! first click arms ("Delete the file from disk? Click again") and a second sends, and each group has
//! "Delete the others in the group", armed the same way. Deleting goes through the library delete job
//! with its files (D-382, [`crate::library_delete::wait_delete`]); afterwards the list is read again.
//!
//! Only the administrator's main profile gets the page; nothing is requested before `/api/auth/me` says
//! so (the server's route stays the authority). Late replies are fenced; leaving the page stops them.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Resource, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::duplicates::{self as api, Group, Member, Tab};
use crate::i18n::{self, Msg};
use crate::library_delete;
use crate::pages::identification::present::Fence;
use crate::ui::{Ctx, error_row, flag, format_time, loading_row};

const BUTTON: &str = "inline-flex items-center justify-center rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 disabled:opacity-50 disabled:cursor-not-allowed";
const DANGER: &str = "inline-flex items-center justify-center rounded-lg border border-danger/50 px-3 py-2 text-sm text-danger-light hover:bg-danger/10 disabled:opacity-50 disabled:cursor-not-allowed";
const ARMED: &str = "inline-flex items-center justify-center rounded-lg px-3 py-2 text-sm font-semibold bg-danger text-white hover:bg-danger/80 disabled:opacity-50";
const CHIP: &str = "inline-flex items-center rounded-full border border-white/15 bg-white/5 px-2 py-0.5 text-xs text-[var(--text-secondary)]";
const KEEP: &str =
    "inline-flex items-center rounded-full bg-brand px-3 py-1 text-xs font-semibold text-black";
const MUTED: &str = "text-sm text-[var(--text-muted)]";
const CARD: &str = "rounded-lg border border-white/10 bg-white/5 p-4 space-y-3 min-w-0";
const TAB: &str = "rounded-lg px-4 py-2 text-sm font-medium";

/// The groups loaded so far and how many there are.
#[derive(Clone)]
struct Shown {
    groups: Rc<Vec<Group>>,
    total: i64,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.groups, &other.groups) && self.total == other.total
    }
}

#[derive(Clone, PartialEq)]
enum State {
    Loading,
    Ready(Shown),
    Failed(String),
}

#[derive(Clone)]
struct Dup {
    ctx: Ctx,
    alive: Rc<Cell<bool>>,
    tab: Value<Tab>,
    state: Value<State>,
    fence: Fence,
    busy: Value<bool>,
    /// `one:<member id>` or `rest:<first member id>` after a first click.
    armed: Value<Option<String>>,
    error: Value<Option<String>>,
}

/// How many files deleting `m` removes.
fn files(m: &Member) -> usize {
    if m.album_id.is_some() {
        m.track_ids.len().max(1)
    } else {
        1
    }
}

fn match_msg(tab: Tab, matched: &str) -> Msg {
    match (tab, matched) {
        (_, "recording") => Msg::DupMatchRecording,
        (_, "releaseGroup") => Msg::DupMatchReleaseGroup,
        (_, "release") => Msg::DupMatchRelease,
        (Tab::Albums, _) => Msg::DupMatchAlbum,
        (Tab::Tracks, _) => Msg::DupMatchSong,
    }
}

impl Dup {
    fn spawn(&self, f: impl std::future::Future<Output = ()> + 'static) {
        if self.alive.get() {
            get_driver().spawn(f);
        }
    }

    /// Reads the tab again from the start, at least `want` groups (the ones shown before).
    fn load(&self, want: usize) {
        let ticket = self.fence.begin();
        let o = self.clone();
        self.spawn(async move {
            let tab = transaction(|c| o.tab.get(c));
            let mut groups = Vec::new();
            loop {
                let reply = api::page(&o.ctx.client, tab, groups.len() as i64).await;
                if !o.fence.current(ticket) {
                    return;
                }
                match reply {
                    Ok(page) => {
                        let got = page.groups.len();
                        groups.extend(page.groups);
                        if got == 0 || groups.len() >= want || groups.len() as i64 >= page.total {
                            o.state.set(State::Ready(Shown {
                                groups: Rc::new(groups),
                                total: page.total,
                            }));
                            return;
                        }
                    }
                    Err(e) => {
                        o.state.set(State::Failed(e.message));
                        return;
                    }
                }
            }
        });
    }

    fn shown(&self) -> usize {
        match transaction(|c| self.state.get(c)) {
            State::Ready(s) => s.groups.len(),
            _ => 0,
        }
    }

    fn switch(&self, tab: Tab) {
        if transaction(|c| self.tab.get(c)) == tab {
            return;
        }
        self.tab.set(tab);
        self.armed.set(None);
        self.state.set(State::Loading);
        self.load(0);
    }

    fn more(&self) {
        self.load(self.shown() + api::PAGE as usize);
    }

    /// The first click arms `key`; the second deletes `members` with their files, then reads again.
    fn delete(&self, key: String, members: Vec<Member>) {
        if transaction(|c| self.armed.get(c)).as_deref() != Some(key.as_str()) {
            self.armed.set(Some(key));
            return;
        }
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.armed.set(None);
        self.busy.set(true);
        self.error.set(None);
        let o = self.clone();
        self.spawn(async move {
            let mut queued = false;
            let mut failed = None;
            'all: for m in &members {
                for (kind, id) in m.deletes() {
                    match library_delete::wait_delete(&o.ctx, kind, &id, true).await {
                        Ok(true) => {}
                        Ok(false) => queued = true,
                        Err(e) => {
                            failed = Some(e.text(o.ctx.prefs.current()));
                            break 'all;
                        }
                    }
                }
            }
            if !o.alive.get() {
                return;
            }
            o.busy.set(false);
            match failed {
                Some(message) => o.error.set(Some(message)),
                None => o.ctx.notify(o.ctx.prefs.now(if queued {
                    Msg::DupQueued
                } else {
                    Msg::DupDeleted
                })),
            }
            o.load(o.shown());
        });
    }
}

fn allowed(me: &Resource<Rc<MeResponse>>) -> Option<bool> {
    match me {
        Resource::Ready(me) => Some(crate::auth::is_admin(me)),
        _ => None,
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let me = ctx.me();
    let body = me.render_value(bind!(ctx, |state: Resource<Rc<MeResponse>>| {
        match (allowed(&state), state) {
            (Some(true), _) => page(&ctx),
            (Some(false), _) => {
                dom! { <p role="status" class={MUTED} data-dup="admin-only">{ctx.prefs.text(Msg::DupAdminOnly)}</p> }
            }
            (None, Resource::Error(message)) => error_row(message),
            (None, _) => loading_row(&ctx.prefs),
        }
    }));
    dom! {
        <div class="page-shell py-8 pb-32 space-y-6" data-testid="duplicates-page">
            <header class="space-y-2">
                <h1 class="text-2xl font-bold text-white">{ctx.prefs.text(Msg::DupTitle)}</h1>
                <p class="text-sm text-[var(--text-secondary)] max-w-3xl">{ctx.prefs.text(Msg::DupIntro)}</p>
            </header>
            {body}
        </div>
    }
}

/// The admin's page. Its first request starts here, i.e. only after the role check.
fn page(ctx: &Ctx) -> DomNode {
    let alive = Rc::new(Cell::new(true));
    let o = Dup {
        ctx: ctx.clone(),
        alive: alive.clone(),
        tab: Value::new(Tab::Tracks),
        state: Value::new(State::Loading),
        fence: Fence::new(alive.clone()),
        busy: Value::new(false),
        armed: Value::new(None),
        error: Value::new(None),
    };
    if get_driver().is_browser() {
        o.load(0);
    }
    let tabs: Vec<DomNode> = [(Tab::Tracks, Msg::DupTabTracks), (Tab::Albums, Msg::DupTabAlbums)]
        .into_iter()
        .map(|(tab, msg)| {
            let on = o.tab.map(move |t| t == tab);
            let class = on.map(|on| {
                format!(
                    "{TAB} {}",
                    if on {
                        "bg-white/15 text-white"
                    } else {
                        "text-[var(--text-secondary)] hover:bg-white/5 hover:text-white"
                    }
                )
            });
            dom! {
                <button type="button" role="tab" class={class} aria-selected={on.map(|on| on.to_string())}
                    data-dup-tab={tab.kind()} on_click={bind!(o, |_| o.switch(tab))}>{ctx.prefs.text(msg)}</button>
            }
        })
        .collect();
    let error = o.error.render_value(|e: Option<String>| match e {
        Some(message) => {
            dom! { <p role="alert" class="text-sm text-danger-light break-words" data-dup="error">{message}</p> }
        }
        None => dom! { <span class="hidden" /> },
    });
    let list = Computed::from(bind!(o, |c| (o.state.get(c), o.tab.get(c)))).render_value(bind!(
        o,
        |(state, tab): (State, Tab)| match state {
            State::Loading => loading_row(&o.ctx.prefs),
            State::Failed(message) => error_row(message),
            State::Ready(s) => groups_view(&o, tab, &s),
        }
    ));
    let root = DomElement::new("div").attr_static("class", "space-y-4");
    root.append_drop_resource(DropResource::new(bind!(alive, || alive.set(false))));
    root.child(
        dom! { <div role="tablist" class="flex flex-wrap gap-2" data-dup="tabs">{..tabs}</div> },
    )
    .child(dom! { <p class={MUTED}>{ctx.prefs.text(Msg::DupDeleteNote)}</p> })
    .child(error)
    .child(list)
    .into()
}

fn groups_view(o: &Dup, tab: Tab, s: &Shown) -> DomNode {
    let ctx = &o.ctx;
    if s.groups.is_empty() {
        return dom! { <p role="status" class="text-sm text-white" data-dup="none">{ctx.prefs.text(Msg::DupNone)}</p> };
    }
    let total = s.total;
    let root = DomElement::new("div").attr_static("class", "space-y-3");
    root.add_child(dom! { <p class="text-sm text-[var(--text-secondary)] tabular-nums" data-dup="total">{ctx.prefs.format(move |l| i18n::dup_groups(l, total))}</p> });
    for g in s.groups.iter() {
        root.add_child(group_view(o, tab, g));
    }
    if (s.groups.len() as i64) < s.total {
        root.add_child(dom! { <button type="button" class={BUTTON} on_click={bind!(o, |_| o.more())} data-dup="more">{ctx.prefs.text(Msg::DupMore)}</button> });
    }
    root.into()
}

/// A delete button armed under `key` by a first click. One element whose label and look follow the
/// armed state, so it keeps the focus and leaving it disarms.
fn delete_button(
    o: &Dup,
    key: String,
    members: Vec<Member>,
    label: impl Fn(i18n::Locale, bool) -> String + 'static,
    idle: &'static str,
    testid: &'static str,
) -> DomNode {
    let k = key.clone();
    let armed = o.armed.map(move |a| a.as_deref() == Some(k.as_str()));
    let text = Computed::from(bind!(o, armed, |c| label(
        o.ctx.prefs.locale.get(c),
        armed.get(c)
    )));
    let class = armed.map(move |a| if a { ARMED } else { idle }.to_owned());
    let state = armed.map(|a| a.to_string());
    let click = bind!(o, |_| o.delete(key.clone(), members.clone()));
    dom! { <button type="button" class={class} data-dup={testid} data-armed={state}
    disabled={flag(o.busy.to_computed())} on_click={click}
    on_blur={bind!(o, || o.armed.set(None))}>{text}</button> }
}

fn group_view(o: &Dup, tab: Tab, g: &Group) -> DomNode {
    let ctx = &o.ctx;
    let keep = g.suggested_keep.clone().unwrap_or_default();
    let members: Vec<DomNode> = g
        .members
        .iter()
        .map(|m| member_view(o, m, m.id == keep))
        .collect();
    let others: Vec<Member> = g.others().into_iter().cloned().collect();
    let n: usize = others.iter().map(files).sum();
    let rest = delete_button(
        o,
        format!("rest:{keep}"),
        others,
        move |l, armed| i18n::dup_delete_rest(l, n, armed),
        DANGER,
        "delete-rest",
    );
    dom! {
        <article class={CARD} data-dup="group" data-match={g.matched.clone()} data-keep={keep.clone()}>
            <p><span class={CHIP}>{ctx.prefs.text(match_msg(tab, &g.matched))}</span></p>
            <ul class="divide-y divide-white/5">{..members}</ul>
            <div class="flex flex-wrap justify-end">{rest}</div>
        </article>
    }
}

fn member_view(o: &Dup, m: &Member, keep: bool) -> DomNode {
    let ctx = &o.ctx;
    let subtitle = match (&m.album, &m.album_id) {
        (Some(album), _) => format!("{} · {}", m.artist, album.title),
        _ => m.artist.clone(),
    };
    let mut chips = vec![dom! { <span class={CHIP} data-dup="format">{m.formats()}</span> }];
    if m.lossless {
        chips.push(dom! { <span class={CHIP} data-dup="lossless">{ctx.prefs.text(Msg::DupLossless)}</span> });
    }
    chips.push(dom! { <span class={CHIP}>{format_time(m.duration as f64)}</span> });
    if let Some(songs) = m.tracks {
        chips.push(dom! { <span class={CHIP}>{ctx.prefs.format(move |l| i18n::dup_songs(l, songs))}</span> });
    }
    if m.album_id.is_some() && !m.whole_album {
        chips.push(dom! { <span class={CHIP}>{ctx.prefs.text(Msg::DupFolderCopy)}</span> });
    }
    let plays = m.plays;
    chips.push(dom! { <span class={CHIP} data-dup="plays">{ctx.prefs.format(move |l| i18n::dup_plays(l, plays))}</span> });
    let action = if keep {
        dom! { <span class={KEEP} data-dup="keep">{ctx.prefs.text(Msg::DupKeep)}</span> }
    } else {
        let n = files(m);
        delete_button(
            o,
            format!("one:{}", m.id),
            vec![m.clone()],
            move |l, armed| i18n::dup_delete(l, n, armed),
            DANGER,
            "delete",
        )
    };
    dom! {
        <li class="flex flex-col gap-2 py-3 sm:flex-row sm:items-start min-w-0" data-dup="member" data-member-id={m.id.clone()} data-kept={keep.to_string()}>
            <div class="flex-1 min-w-0 space-y-1">
                <p class="text-sm font-semibold text-white break-words">{m.title.clone()}</p>
                <p class="text-xs text-[var(--text-secondary)] break-words">{subtitle}</p>
                <p class="text-xs text-[var(--text-muted)] break-all font-mono" data-dup="path">{m.place()}</p>
                <div class="flex flex-wrap gap-1">{..chips}</div>
            </div>
            <div class="shrink-0">{action}</div>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_named_per_tab() {
        assert_eq!(match_msg(Tab::Tracks, "recording"), Msg::DupMatchRecording);
        assert_eq!(match_msg(Tab::Tracks, "name"), Msg::DupMatchSong);
        assert_eq!(match_msg(Tab::Albums, "name"), Msg::DupMatchAlbum);
        assert_eq!(
            match_msg(Tab::Albums, "releaseGroup"),
            Msg::DupMatchReleaseGroup
        );
        assert_eq!(match_msg(Tab::Albums, "release"), Msg::DupMatchRelease);
    }

    #[test]
    fn the_armed_labels_name_the_files() {
        use i18n::Locale::Pl;
        assert_eq!(i18n::dup_delete(Pl, 1, false), "Usuń");
        assert_eq!(
            i18n::dup_delete(Pl, 1, true),
            "Usunąć plik z dysku? Kliknij ponownie"
        );
        assert_eq!(
            i18n::dup_delete(Pl, 10, true),
            "Usunąć pliki z dysku (10)? Kliknij ponownie"
        );
        assert_eq!(
            i18n::dup_delete_rest(Pl, 2, false),
            "Usuń pozostałe w grupie"
        );
    }
}
