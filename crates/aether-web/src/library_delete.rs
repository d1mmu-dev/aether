//! Deleting a song, album or artist from the library (upstream `DeleteLibraryItemDialog` and the tracks
//! tab's trash button), administrators only. Upstream always deletes the files too; here a box decides
//! (owner, D-382): unticked, the files stay on disk and scans pass over them until they are brought back
//! under Settings → Library; ticked, they are deleted for good. The server queues the delete as a library
//! job; the dialog waits for it (`/library/scan/status/{jobId}`) before leaving the page.

use std::rc::Rc;

use aether_api_types::library::ScanStatus;
use serde::Deserialize;
use vertigo::{Computed, DomNode, KeyDownEvent, Value, bind, dom, get_driver, transaction};

use crate::i18n::{self, Msg, UiError};
use crate::icons::icon;
use crate::route::Route;
use crate::ui::{Ctx, flag};

const POLL_MS: u32 = 500;
/// A delete waits behind a running scan; past this the dialog closes and says it will finish later.
const WAIT_POLLS: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Track,
    Album,
    Artist,
}

impl Kind {
    fn segment(self) -> &'static str {
        match self {
            Kind::Track => "tracks",
            Kind::Album => "albums",
            Kind::Artist => "artists",
        }
    }
}

/// The request for deleting `id`, keeping or deleting the files.
pub fn delete_path(kind: Kind, id: &str, delete_files: bool) -> String {
    format!(
        "/api/library/{}/{id}?deleteFiles={delete_files}",
        kind.segment()
    )
}

/// Where the page goes once the item is gone: a song's list stays (it re-reads), an album or artist page
/// returns to the collection.
pub fn after(kind: Kind) -> Option<Route> {
    match kind {
        Kind::Track => None,
        Kind::Album => Some(Route::Albums { artist: None }),
        Kind::Artist => Some(Route::Artists),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Queued {
    job_id: String,
}

/// What a page hands the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
}

/// The item a list's trash button picked; the list draws one [`dialog_host`] for it outside its rows (a row
/// animates with a transform, which would trap a fixed dialog inside the row).
pub type Picked = Value<Option<Rc<Item>>>;

/// The trash button (nothing unless `allowed`: an administrator, [`crate::metadata_editor::can_edit`], asked
/// once per page) with its own dialog. `class`: the button's look.
pub fn button(ctx: &Ctx, allowed: &Computed<bool>, item: Item, class: &'static str) -> DomNode {
    let picked: Picked = Value::new(None);
    let trash = trigger(ctx, allowed, &picked, item, class);
    dom! {
        <div class="contents">
            {trash}
            {dialog_host(ctx, &picked)}
        </div>
    }
}

/// Only the trash button: it puts `item` into `picked`.
pub fn trigger(
    ctx: &Ctx,
    allowed: &Computed<bool>,
    picked: &Picked,
    item: Item,
    class: &'static str,
) -> DomNode {
    let item = Rc::new(item);
    allowed.render_value(bind!(ctx, item, picked, |allowed: bool| {
        if !allowed {
            return dom! { <span class="hidden" /> };
        }
        let show = bind!(picked, item, |_| picked.set(Some(item.clone())));
        let label = ctx.prefs.text(match item.kind {
            Kind::Track => Msg::DeleteTrackTitle,
            Kind::Album => Msg::DeleteAlbumTitle,
            Kind::Artist => Msg::DeleteArtistTitle,
        });
        dom! {
            <button type="button" data-testid="library-delete" title={label.clone()} aria-label={label} on_click={show} class={class}>
                {icon("trash-2", "w-5 h-5")}
            </button>
        }
    }))
}

/// The dialog for whatever `picked` holds.
pub fn dialog_host(ctx: &Ctx, picked: &Picked) -> DomNode {
    picked.render_value(bind!(ctx, picked, |item: Option<Rc<Item>>| match item {
        Some(item) => dialog(&ctx, &item, picked.clone()),
        None => dom! { <span class="hidden" /> },
    }))
}

/// The look of the trash button beside the album/artist title (as the pencil).
pub const HERO_BUTTON: &str = "h-11 w-11 rounded-full hover:bg-danger/10 flex items-center justify-center text-[var(--text-secondary)] hover:text-danger-light transition-all";

fn dialog(ctx: &Ctx, item: &Rc<Item>, open: Picked) -> DomNode {
    let t = |m: Msg| ctx.prefs.text(m);
    let delete_files = Value::new(false);
    let busy = Value::new(false);
    let error: Value<Option<UiError>> = Value::new(None);
    let close = bind!(open, busy, |_| {
        if !transaction(|c| busy.get(c)) {
            open.set(None);
        }
    });
    let toggle = bind!(delete_files, |_| delete_files.change(|v| *v = !*v));
    let confirm = bind!(ctx, item, open, busy, error, delete_files, |_| {
        if transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        error.set(None);
        let files = transaction(|c| delete_files.get(c));
        get_driver().spawn(bind!(ctx, item, open, busy, error, async move {
            let outcome = wait_delete(&ctx, item.kind, &item.id, files).await;
            busy.set(false);
            match outcome {
                Ok(done) => {
                    open.set(None);
                    let l = ctx.prefs.current();
                    ctx.notify(if done {
                        i18n::deleted_item(l, &item.title)
                    } else {
                        i18n::delete_queued(l, &item.title)
                    });
                    match after(item.kind) {
                        Some(route) => ctx.router.set(route),
                        None => ctx.refresh.change(|n| *n += 1),
                    }
                }
                Err(e) => error.set(Some(e)),
            }
        }));
    });
    let note = Computed::from(bind!(ctx, delete_files, |c| {
        let m = if delete_files.get(c) {
            Msg::DeleteFilesWarning
        } else {
            Msg::DeleteKeepNote
        };
        m.text(ctx.prefs.locale.get(c)).to_owned()
    }));
    let note_class = delete_files.to_computed().map(|on| {
        format!(
            "text-sm {}",
            if on {
                "text-danger-light font-medium"
            } else {
                "text-[var(--text-secondary)]"
            }
        )
    });
    let confirm_label = Computed::from(bind!(ctx, busy, |c| {
        let m = if busy.get(c) {
            Msg::Deleting
        } else {
            Msg::Delete
        };
        m.text(ctx.prefs.locale.get(c)).to_owned()
    }));
    let error_view = error.render_value(bind!(ctx, |e| match e {
        Some(e) => dom! { <p role="alert" data-testid="library-delete-error" class="text-sm text-danger-light">{ctx.prefs.format(move |l| e.text(l))}</p> },
        None => dom! { <span class="hidden" /> },
    }));
    let heading = match item.kind {
        Kind::Track => Msg::DeleteTrackTitle,
        Kind::Album => Msg::DeleteAlbumTitle,
        Kind::Artist => Msg::DeleteArtistTitle,
    };
    let body = {
        let (kind, title) = (item.kind, item.title.clone());
        ctx.prefs
            .format(move |l| i18n::delete_body(l, kind == Kind::Track, &title))
    };
    let escape = bind!(open, busy, |e: KeyDownEvent| {
        if e.key == "Escape" && !transaction(|c| busy.get(c)) {
            open.set(None);
            return true;
        }
        false
    });
    dom! {
        <div class="fixed inset-0 z-(--z-modal) flex items-center justify-center bg-black/80 p-4" on_key_down={escape}>
            <div role="alertdialog" aria-modal="true" aria-labelledby="library-delete-title" data-testid="library-delete-dialog"
                class="w-full max-w-md rounded-lg border border-white/10 bg-(--bg-secondary)">
                <div class="space-y-4 p-5">
                    <h2 id="library-delete-title" class="text-xl font-bold text-white">{t(heading)}</h2>
                    <p class="text-sm text-[var(--text-primary)] break-words">{body}</p>
                    <label class="flex items-center gap-3 cursor-pointer min-h-11">
                        <input id="library-delete-files" type="checkbox" checked={flag(delete_files.to_computed())} on_change={toggle}
                            class="w-4 h-4 shrink-0 accent-[var(--color-danger)]" />
                        <span class="text-sm text-white">{t(Msg::DeleteFilesToo)}</span>
                    </label>
                    <p class={note_class} data-testid="library-delete-note">{note}</p>
                    {error_view}
                </div>
                <div class="flex flex-wrap items-center justify-end gap-2 border-t border-white/10 p-4">
                    <button type="button" data-autofocus="" on_click={close} disabled={flag(busy.to_computed())}
                        class="rounded-lg px-4 min-h-11 text-sm font-medium text-[var(--text-secondary)] hover:bg-white/5 hover:text-white disabled:opacity-50">{t(Msg::Cancel)}</button>
                    <button type="button" data-testid="library-delete-confirm" disabled={flag(busy.to_computed())} on_click={confirm}
                        class="rounded-lg bg-danger px-5 min-h-11 text-sm font-semibold text-white hover:bg-danger/80 disabled:opacity-50">{confirm_label}</button>
                </div>
            </div>
        </div>
    }
}

/// Sends the delete of `id` and waits for its job: `Ok(true)` done, `Ok(false)` still queued after the
/// wait. Also used by the duplicates page (D-416).
pub async fn wait_delete(
    ctx: &Ctx,
    kind: Kind,
    id: &str,
    delete_files: bool,
) -> Result<bool, UiError> {
    let queued = ctx
        .client
        .delete::<Queued>(&delete_path(kind, id, delete_files))
        .await
        .map_err(|e| UiError::Server(e.message))?;
    let path = format!("/api/library/scan/status/{}", queued.job_id);
    for _ in 0..WAIT_POLLS {
        get_driver().sleep(POLL_MS).await;
        let Ok(status) = ctx.client.get::<ScanStatus>(&path).await else {
            continue;
        };
        match status.status.as_str() {
            "completed" => return Ok(true),
            "failed" => return Err(UiError::Msg(Msg::DeleteFailed)),
            _ => {}
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_name_the_kind_and_the_files_choice() {
        assert_eq!(
            delete_path(Kind::Album, "a1", false),
            "/api/library/albums/a1?deleteFiles=false"
        );
        assert_eq!(
            delete_path(Kind::Track, "t1", true),
            "/api/library/tracks/t1?deleteFiles=true"
        );
        assert_eq!(
            delete_path(Kind::Artist, "x", false),
            "/api/library/artists/x?deleteFiles=false"
        );
        assert_eq!(after(Kind::Track), None);
        assert_eq!(after(Kind::Artist), Some(Route::Artists));
    }
}
