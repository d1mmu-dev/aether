//! The server-wide podcast chart country (`podcastChartCountry`, upstream Settings > Podcasts):
//! a select shown on the podcasts page and in Settings to an administrator on the main profile
//! only. Nobody else sees it, and nothing is asked of `/api/system-settings` for them.
//!
//! One save at a time; a failed save puts the select back on the stored country and shows the
//! server's message as received. The podcasts page refetches its chart sections after a save,
//! fenced by [`Generation`] so a late reply for the old country never replaces the new one.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DomText, Resource, Value, bind, dom, get_driver, transaction,
};

use crate::api::client::ApiError;
use crate::api::system_settings as api;
use crate::country::{self as countries, Country};
use crate::i18n::{Msg, UiError};
use crate::ui::Ctx;

const SELECT: &str = "max-w-full bg-white/5 text-white text-sm px-3 py-2 rounded-lg border border-white/10 outline-none focus:ring-2 focus:ring-brand/30 disabled:opacity-50 disabled:cursor-not-allowed";

/// Whether the picker exists for this account: admin role AND the main profile, never while unknown.
pub fn visible(me: &Resource<Rc<MeResponse>>) -> bool {
    matches!(me, Resource::Ready(me) if crate::auth::is_admin(me))
}

/// Request generations of one page: a reply is written only while its ticket is the newest.
#[derive(Clone, Default)]
pub struct Generation(Rc<Cell<u64>>);

impl Generation {
    /// Starts a load; every earlier ticket stops being current.
    pub fn begin(&self) -> u64 {
        let ticket = self.0.get() + 1;
        self.0.set(ticket);
        ticket
    }

    pub fn current(&self, ticket: u64) -> bool {
        self.0.get() == ticket
    }
}

/// Awaits `fut` and writes its result into `target` only if `ticket` is still current.
pub async fn fenced<T: PartialEq + 'static>(
    generation: Generation,
    ticket: u64,
    target: Value<Resource<Rc<T>>>,
    fut: impl Future<Output = Result<T, ApiError>>,
) {
    let result = fut.await;
    if generation.current(ticket) {
        target.set(match result {
            Ok(data) => Resource::Ready(Rc::new(data)),
            Err(err) => Resource::Error(err.message),
        });
    }
}

/// The picker's state. `shown` is what the select displays: the stored code, or the one being saved.
#[derive(Clone)]
pub struct Picker {
    /// The stored code once read; `None` before (or after a failed read).
    pub stored: Value<Option<String>>,
    pub load_error: Value<Option<String>>,
    pub shown: Value<String>,
    pub saving: Value<bool>,
    pub error: Value<Option<UiError>>,
    /// The last save succeeded (cleared by the next choice).
    pub saved: Value<bool>,
}

impl Default for Picker {
    fn default() -> Self {
        Picker {
            stored: Value::new(None),
            load_error: Value::new(None),
            shown: Value::new(String::new()),
            saving: Value::new(false),
            error: Value::new(None),
            saved: Value::new(false),
        }
    }
}

impl Picker {
    /// The stored code was read (or the read failed with the server's message).
    pub fn loaded(&self, result: Result<String, String>) {
        match result {
            Ok(code) => {
                self.shown.set(code.clone());
                self.stored.set(Some(code));
                self.load_error.set(None);
            }
            Err(message) => {
                self.stored.set(None);
                self.load_error.set(Some(message));
            }
        }
    }

    /// A choice in the select: `Some(code)` to save (lowercase) when the stored code is known, no
    /// save is running and the choice differs; the select then shows it while saving.
    pub fn choose(&self, code: &str) -> Option<String> {
        let code = code.trim().to_lowercase();
        let (stored, saving) = transaction(|c| (self.stored.get(c), self.saving.get(c)));
        let stored = stored?;
        if saving || code.is_empty() || code == stored {
            return None;
        }
        self.error.set(None);
        self.saved.set(false);
        self.shown.set(code.clone());
        self.saving.set(true);
        Some(code)
    }

    /// The save of `code` finished: stored on success; back on the stored code with the server's
    /// message on failure.
    pub fn finish(&self, code: String, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.shown.set(code.clone());
                self.stored.set(Some(code));
                self.saved.set(true);
            }
            Err(message) => {
                let stored = transaction(|c| self.stored.get(c)).unwrap_or_default();
                self.shown.set(stored);
                self.error.set(Some(UiError::Server(message)));
            }
        }
        self.saving.set(false);
    }
}

/// The `<select>` for `shown` over `options` (re-rendered on every change, so the `selected`
/// attribute always names the current choice).
fn select(
    test_id: &'static str,
    label: Computed<String>,
    options: &[Country],
    shown: &str,
    disabled: bool,
    on_change: impl Fn(String) + 'static,
) -> DomNode {
    let mut select = DomElement::new("select")
        .attr("class", SELECT)
        .attr("name", "podcast-chart-country")
        .attr("data-testid", test_id)
        .attr("aria-label", label)
        .on_change(on_change);
    if disabled {
        select = select.attr("disabled", "true");
    }
    for country in countries::with_current(options, shown) {
        let mut option = DomElement::new("option").attr("value", country.code.clone());
        if country.code == shown {
            option = option.attr("selected", "true");
        }
        select.add_child(option.child(DomText::new(country.label)));
    }
    select.into()
}

/// The labelled select, the server-wide hint and the save feedback. Reads the stored country once
/// (browser only); `on_saved` runs after each successful save.
pub fn picker(ctx: &Ctx, test_id: &'static str, on_saved: Rc<dyn Fn()>) -> DomNode {
    let p = Picker::default();
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, p, async move {
            let read = api::load_chart_country(&ctx.client).await;
            p.loaded(read.map_err(|err| err.message));
        }));
    }
    let change = bind!(ctx, p, on_saved, |value: String| {
        let Some(code) = p.choose(&value) else {
            return;
        };
        get_driver().spawn(bind!(ctx, p, on_saved, async move {
            let result = api::save_chart_country(&ctx.client, &code).await;
            let ok = result.is_ok();
            p.finish(code, result.map_err(|err| err.message));
            if ok {
                on_saved();
            }
        }));
    });
    let state = {
        let (p, locale) = (p.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            (
                p.stored.get(c).is_some(),
                p.shown.get(c),
                p.saving.get(c),
                locale.get(c),
            )
        })
    };
    let control = state.render_value(bind!(ctx, p, change, |(known, shown, saving, locale)| {
        if !known {
            return p.load_error.render_value(bind!(ctx, |failed: Option<String>| match failed {
                Some(message) => dom! { <p role="alert" class="text-sm text-danger-light">{message}</p> },
                None => dom! { <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
            }));
        }
        select(
            test_id,
            ctx.prefs.text(Msg::PodcastChartCountry),
            &countries::options(locale),
            &shown,
            saving,
            change.clone(),
        )
    }));
    let feedback = {
        let (p, locale) = (p.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            let l = locale.get(c);
            if let Some(error) = p.error.get(c) {
                Some((true, error.text(l)))
            } else if p.saving.get(c) {
                Some((false, Msg::PodcastChartCountrySaving.text(l).to_owned()))
            } else if p.saved.get(c) {
                Some((false, Msg::PodcastChartCountrySaved.text(l).to_owned()))
            } else {
                None
            }
        })
    }
    .render_value(|state| match state {
        Some((true, text)) => dom! { <p role="alert" class="text-xs text-danger-light">{text}</p> },
        Some((false, text)) => {
            dom! { <p role="status" class="text-xs text-[var(--text-muted)]">{text}</p> }
        }
        None => dom! { <span class="hidden" /> },
    });
    dom! {
        <div class="flex flex-col gap-1.5" data-chart-country={test_id}>
            <div class="flex flex-wrap items-center gap-3">
                <span class="text-sm font-medium text-white">{ctx.prefs.text(Msg::PodcastChartCountry)}</span>
                {control}
            </div>
            <p class="text-xs text-[var(--text-muted)] max-w-2xl">{ctx.prefs.text(Msg::PodcastChartCountryHint)}</p>
            {feedback}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    impl Picker {
        fn snapshot(&self) -> (Option<String>, String, bool, Option<UiError>, bool) {
            transaction(|c| {
                (
                    self.stored.get(c),
                    self.shown.get(c),
                    self.saving.get(c),
                    self.error.get(c),
                    self.saved.get(c),
                )
            })
        }
    }

    fn me(role: &str, kind: &str, is_main: bool) -> Rc<MeResponse> {
        Rc::new(
            serde_json::from_value(serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000001", "username": "a", "role": role,
                "onboardingComplete": true, "createdAt": "now",
                "profile": {"id": "00000000-0000-0000-0000-000000000001", "name": "a", "kind": kind,
                    "avatar": null, "isMain": is_main, "createdAt": "now"}
            }))
            .unwrap(),
        )
    }

    #[test]
    fn only_the_admins_main_profile_sees_the_picker() {
        assert!(visible(&Resource::Ready(me("admin", "main", true))));
        assert!(!visible(&Resource::Ready(me("admin", "standard", false))));
        assert!(!visible(&Resource::Ready(me("admin", "kids", false))));
        assert!(!visible(&Resource::Ready(me("user", "main", true))));
        assert!(!visible(&Resource::Loading));
        assert!(!visible(&Resource::Error("offline".into())));
    }

    fn run(fut: impl Future<Output = ()>) {
        let mut fut = pin!(fut);
        let poll = fut.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert!(matches!(poll, Poll::Ready(())));
    }

    fn shown(target: &Value<Resource<Rc<String>>>) -> Option<String> {
        match transaction(|c| target.get(c)) {
            Resource::Ready(v) => Some((*v).clone()),
            Resource::Error(e) => Some(format!("error: {e}")),
            Resource::Loading => None,
        }
    }

    fn reply(v: &str) -> std::future::Ready<Result<String, ApiError>> {
        std::future::ready(Ok(v.to_owned()))
    }

    #[test]
    fn a_late_reply_for_the_old_country_never_replaces_the_new_one() {
        let generation = Generation::default();
        let target = Value::new(Resource::Loading);
        let old = generation.begin();
        let new = generation.begin();
        run(fenced(
            generation.clone(),
            new,
            target.clone(),
            reply("pl chart"),
        ));
        assert_eq!(shown(&target).as_deref(), Some("pl chart"));
        run(fenced(
            generation.clone(),
            old,
            target.clone(),
            reply("us chart"),
        ));
        assert_eq!(shown(&target).as_deref(), Some("pl chart"));
        let failed = std::future::ready(Err::<String, _>(ApiError {
            status: Some(502),
            message: "late failure".into(),
        }));
        run(fenced(generation.clone(), old, target.clone(), failed));
        assert_eq!(shown(&target).as_deref(), Some("pl chart"));
        // The current generation's error is shown.
        let failed = std::future::ready(Err::<String, _>(ApiError {
            status: Some(502),
            message: "apple down".into(),
        }));
        run(fenced(generation, new, target.clone(), failed));
        assert_eq!(shown(&target).as_deref(), Some("error: apple down"));
    }

    #[test]
    fn nothing_is_chosen_before_the_stored_country_is_known() {
        let p = Picker::default();
        assert_eq!(p.choose("pl"), None);
        p.loaded(Err("forbidden".into()));
        assert_eq!(p.choose("pl"), None);
        assert_eq!(
            transaction(|c| p.load_error.get(c)).as_deref(),
            Some("forbidden")
        );
        p.loaded(Ok("de".into()));
        assert_eq!(
            p.snapshot(),
            (Some("de".into()), "de".into(), false, None, false)
        );
        assert_eq!(transaction(|c| p.load_error.get(c)), None);
    }

    #[test]
    fn one_save_at_a_time_and_only_for_a_different_country() {
        let p = Picker::default();
        p.loaded(Ok("de".into()));
        assert_eq!(
            p.choose("de"),
            None,
            "the stored country is not saved again"
        );
        assert_eq!(p.choose(" PL "), Some("pl".into()));
        assert_eq!(
            p.snapshot(),
            (Some("de".into()), "pl".into(), true, None, false)
        );
        assert_eq!(p.choose("fr"), None, "a second choice waits for the save");
        assert_eq!(transaction(|c| p.shown.get(c)), "pl");
    }

    #[test]
    fn a_failed_save_puts_the_select_back_on_the_stored_country() {
        let p = Picker::default();
        p.loaded(Ok("de".into()));
        let code = p.choose("pl").unwrap();
        p.finish(code, Err("Invalid settings".into()));
        assert_eq!(
            p.snapshot(),
            (
                Some("de".into()),
                "de".into(),
                false,
                Some(UiError::Server("Invalid settings".into())),
                false
            )
        );
        // The next choice clears the message.
        assert_eq!(p.choose("pl"), Some("pl".into()));
        assert_eq!(transaction(|c| p.error.get(c)), None);
    }

    #[test]
    fn a_successful_save_becomes_the_stored_country() {
        let p = Picker::default();
        p.loaded(Ok("us".into()));
        let code = p.choose("gb").unwrap();
        p.finish(code, Ok(()));
        assert_eq!(
            p.snapshot(),
            (Some("gb".into()), "gb".into(), false, None, true)
        );
        assert_eq!(p.choose("pl"), Some("pl".into()));
        assert!(!transaction(|c| p.saved.get(c)));
    }
}
