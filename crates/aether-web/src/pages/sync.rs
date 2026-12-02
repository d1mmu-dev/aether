//! `/sync` (upstream `app/sync/page.tsx`): the first library scan after setup. It starts a scan, follows
//! its job and opens the library when it is done; Skip leaves at once (the scan goes on on the server).
//!
//! The server reports a running scan without a percentage (`progress` 0 until done), so the bar runs
//! as an indeterminate stripe and upstream's four step ticks fill in together on completion, where
//! upstream estimates them from its percentage.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::library::{ScanStarted, ScanStatus};
use vertigo::{DomNode, DropResource, Value, bind, dom, get_driver};

use crate::brand::PRODUCT_NAME;
use crate::i18n::Msg;
use crate::icons::icon;
use crate::route::Route;
use crate::shell::aether_mark;
use crate::ui::Ctx;

/// Upstream polls every 500 ms.
const POLL_MS: u32 = 500;
/// Upstream waits 1.5 s on "All set" before going home.
const DONE_PAUSE_MS: u32 = 1500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Scanning,
    Done,
    /// The scan could not start (the server's answer is shown under the message).
    StartFailed(String),
    /// The scan job failed.
    ScanFailed(Option<String>),
}

/// What a status answer means for the page; `None` while the scan is still queued or running.
pub fn phase_of(status: &ScanStatus) -> Option<Phase> {
    match status.status.as_str() {
        "completed" => Some(Phase::Done),
        "failed" => Some(Phase::ScanFailed(status.error.clone())),
        _ => None,
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let phase = Value::new(Phase::Scanning);
    let alive = Rc::new(Cell::new(true));
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, phase, alive, async move {
            run(&ctx, &phase, &alive).await
        }));
    }
    let t = |m: Msg| ctx.prefs.text(m);
    let skip = bind!(ctx, |_| ctx.router.set(Route::Home));
    let body = phase.render_value(bind!(ctx, |phase: Phase| {
        let t = |m: Msg| ctx.prefs.text(m);
        let (title, line) = match &phase {
            Phase::StartFailed(_) | Phase::ScanFailed(_) => (Msg::SyncDidNotFinish, None),
            Phase::Done => (Msg::SyncSettingUp, Some(Msg::SyncAllSet)),
            Phase::Scanning => (Msg::SyncSettingUp, Some(Msg::SyncScanning)),
        };
        let line = match line {
            Some(m) => dom! { <p class="text-[var(--text-secondary)]">{t(m)}</p> },
            None => dom! { <span class="hidden" /> },
        };
        let middle = match &phase {
            Phase::StartFailed(reason) | Phase::ScanFailed(Some(reason)) => {
                let msg = if matches!(phase, Phase::StartFailed(_)) {
                    Msg::SyncStartFailed
                } else {
                    Msg::SyncScanFailed
                };
                let reason = reason.clone();
                dom! {
                    <div role="alert" data-testid="sync-error" class="p-4 bg-danger/10 border border-danger/20 rounded-lg">
                        <p class="text-danger-light text-sm">{t(msg)}</p>
                        <p class="mt-1 text-xs text-[var(--text-muted)]">{reason}</p>
                    </div>
                }
            }
            Phase::ScanFailed(None) => dom! {
                <div role="alert" data-testid="sync-error" class="p-4 bg-danger/10 border border-danger/20 rounded-lg">
                    <p class="text-danger-light text-sm">{t(Msg::SyncScanFailed)}</p>
                </div>
            },
            Phase::Done => dom! {
                <div class="space-y-2">
                    <div class="w-full bg-white/10 rounded-full h-1.5 overflow-hidden">
                        <div class="h-full w-full bg-brand rounded-full"></div>
                    </div>
                    <p class="text-xs text-[var(--text-muted)] text-center">{ctx.prefs.format(|l| crate::i18n::percent_complete(l, 100))}</p>
                </div>
            },
            Phase::Scanning => dom! {
                <div class="space-y-2">
                    <div role="progressbar" aria-label={t(Msg::SyncScanning)} class="relative w-full bg-white/10 rounded-full h-1.5 overflow-hidden">
                        <div class="absolute inset-y-0 w-1/3 bg-brand rounded-full animate-[sync-stripe_1.4s_ease-in-out_infinite] motion-reduce:animate-none motion-reduce:w-full motion-reduce:opacity-50"></div>
                    </div>
                </div>
            },
        };
        let done = phase == Phase::Done;
        let steps: Vec<DomNode> = [Msg::SyncStepTracks, Msg::SyncStepLibrary, Msg::SyncStepAlbums, Msg::SyncStepIndexes]
            .into_iter()
            .map(|m| {
                let (dot, text) = if done {
                    ("w-4 h-4 rounded-full flex items-center justify-center shrink-0 bg-brand/20", "text-[var(--text-secondary)] font-medium")
                } else {
                    ("w-4 h-4 rounded-full flex items-center justify-center shrink-0 bg-white/10", "text-[var(--text-muted)]")
                };
                let tick = if done { icon("check", "w-2.5 h-2.5 text-brand") } else { dom! { <span class="hidden" /> } };
                dom! {
                    <div class="flex items-center gap-2 text-sm" data-testid="sync-step" data-done={done.to_string()}>
                        <div class={dot}>{tick}</div>
                        <span class={text}>{t(m)}</span>
                    </div>
                }
            })
            .collect();
        let state = match &phase {
            Phase::Scanning => "scanning",
            Phase::Done => "done",
            _ => "failed",
        };
        dom! {
            <div class="p-6 md:p-8 space-y-6" data-testid="sync-card" data-state={state}>
                <div>
                    <h2 class="text-2xl font-bold text-white mb-1">{t(title)}</h2>
                    {line}
                </div>
                {middle}
                <div class="grid grid-cols-2 gap-3 pt-4 border-t border-white/10">{..steps}</div>
            </div>
        }
    }));
    let root = vertigo::dom_element! {
        <div class="min-h-screen w-full relative overflow-hidden" data-testid="sync-page">
            <div class="absolute inset-0 bg-black">
                <div class="absolute inset-0 bg-gradient-to-br from-brand/5 via-transparent to-transparent"></div>
            </div>
            <div class="relative z-(--z-raised) min-h-screen flex items-center justify-center p-6">
                <div class="w-full max-w-lg">
                    <div class="text-center mb-8">
                        <div class="inline-flex items-center gap-4 mb-4">
                            {aether_mark(48, "aether-mark inline-block shrink-0")}
                            <h1 class="text-4xl font-bold text-white">{PRODUCT_NAME}</h1>
                        </div>
                    </div>
                    <div class="bg-(--bg-secondary)/90 rounded-lg border border-white/10 overflow-hidden">{body}</div>
                    <div class="flex justify-end mt-4">
                        <button type="button" data-testid="sync-skip" on_click={skip}
                            class="px-4 py-2 text-sm text-[var(--text-secondary)] hover:text-white/70 transition-colors focus:outline-none focus:ring-2 focus:ring-brand/30 rounded">{t(Msg::SkipForNow)}</button>
                    </div>
                    <p class="text-center text-[var(--text-muted)] text-xs mt-6">{t(Msg::SyncBackground)}</p>
                </div>
            </div>
        </div>
    };
    root.append_drop_resource(DropResource::new(move || alive.set(false)));
    root.into()
}

/// Starts the scan and follows it while the page is open; on success the library opens after a pause.
async fn run(ctx: &Ctx, phase: &Value<Phase>, alive: &Rc<Cell<bool>>) {
    let started = match ctx
        .client
        .post_empty::<ScanStarted>("/api/library/scan")
        .await
    {
        Ok(s) => s,
        Err(err) => {
            if alive.get() {
                phase.set(Phase::StartFailed(err.message));
            }
            return;
        }
    };
    let path = format!("/api/library/scan/status/{}", started.job_id);
    loop {
        if !alive.get() {
            return;
        }
        // A failed read is retried: the scan itself may well be fine.
        if let Ok(status) = ctx.client.get::<ScanStatus>(&path).await
            && let Some(next) = phase_of(&status)
        {
            if !alive.get() {
                return;
            }
            let done = next == Phase::Done;
            phase.set(next);
            if done {
                get_driver().sleep(DONE_PAUSE_MS).await;
                if alive.get() {
                    ctx.refresh.change(|n| *n += 1);
                    ctx.router.set(Route::Home);
                }
            }
            return;
        }
        get_driver().sleep(POLL_MS).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(s: &str, error: Option<&str>) -> ScanStatus {
        ScanStatus {
            status: s.to_owned(),
            progress: 0,
            result: None,
            error: error.map(str::to_owned),
        }
    }

    #[test]
    fn only_an_ended_job_settles_the_page() {
        assert_eq!(phase_of(&status("waiting", None)), None);
        assert_eq!(phase_of(&status("active", None)), None);
        assert_eq!(phase_of(&status("completed", None)), Some(Phase::Done));
        assert_eq!(
            phase_of(&status("failed", Some("disk"))),
            Some(Phase::ScanFailed(Some("disk".into())))
        );
    }
}
