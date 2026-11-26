//! The podcast chart country select (D-319). [`Scope::Profile`]: every profile's own choice
//! (`/api/settings` `podcastChartCountry`), shown on the podcasts page and in Settings to everyone;
//! its first option returns the profile to the server-wide default. [`Scope::Server`]: that default
//! (`/api/system-settings`, upstream Settings > Podcasts), in Settings to an administrator on the
//! main profile only; nothing is asked of `/api/system-settings` for anyone else.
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
use crate::api::podcasts::{self as profile_api, ChartChoice};
use crate::api::system_settings as server_api;
use crate::country::{self as countries, Country};
use crate::i18n::{Msg, UiError};
use crate::ui::Ctx;

const SELECT: &str = "max-w-full bg-white/5 text-white text-sm px-3 py-2 rounded-lg border border-white/10 outline-none focus:ring-2 focus:ring-brand/30 disabled:opacity-50 disabled:cursor-not-allowed";

/// Whose chart country a picker edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The signed-in profile's own choice; blank follows the server-wide default.
    Profile,
    /// The server-wide default for profiles without their own choice (admin on the main profile).
    Server,
}

impl Scope {
    /// Whether this account gets the picker, never while the account is unknown.
    pub fn shown_to(self, me: &Resource<Rc<MeResponse>>) -> bool {
        match (self, me) {
            (Scope::Profile, Resource::Ready(_)) => true,
            (Scope::Server, Resource::Ready(me)) => crate::auth::is_admin(me),
            _ => false,
        }
    }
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

/// The picker's state. `shown` is what the select displays: the stored code, or the one being saved
/// (empty: the profile follows the server-wide default).
#[derive(Clone)]
pub struct Picker {
    pub scope: Scope,
    /// The stored code once read; `None` before (or after a failed read).
    pub stored: Value<Option<String>>,
    /// The server-wide default the profile's first option names.
    pub default: Value<String>,
    pub load_error: Value<Option<String>>,
    pub shown: Value<String>,
    pub saving: Value<bool>,
    pub error: Value<Option<UiError>>,
    /// The last save succeeded (cleared by the next choice).
    pub saved: Value<bool>,
}

impl Picker {
    pub fn new(scope: Scope) -> Self {
        Picker {
            scope,
            stored: Value::new(None),
            default: Value::new(countries::DEFAULT.to_owned()),
            load_error: Value::new(None),
            shown: Value::new(String::new()),
            saving: Value::new(false),
            error: Value::new(None),
            saved: Value::new(false),
        }
    }

    /// The stored choice was read (or the read failed with the server's message).
    pub fn loaded(&self, result: Result<ChartChoice, String>) {
        match result {
            Ok(choice) => {
                self.shown.set(choice.code.clone());
                self.default.set(choice.default);
                self.stored.set(Some(choice.code));
                self.load_error.set(None);
            }
            Err(message) => {
                self.stored.set(None);
                self.load_error.set(Some(message));
            }
        }
    }

    /// A choice in the select: `Some(code)` to save (lowercase; empty returns a profile to the
    /// server-wide default) when the stored code is known, no save is running and the choice
    /// differs; the select then shows it while saving.
    pub fn choose(&self, code: &str) -> Option<String> {
        let code = code.trim().to_lowercase();
        let (stored, saving) = transaction(|c| (self.stored.get(c), self.saving.get(c)));
        let stored = stored?;
        if saving || (code.is_empty() && self.scope == Scope::Server) || code == stored {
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

impl Picker {
    /// After `server` (the server-wide picker) saved, a profile picker names the new default.
    pub fn follow_server(&self, server: &Picker) {
        if let Some(code) = transaction(|c| server.stored.get(c)) {
            self.default.set(code);
        }
    }
}

/// The select's entries: `options` (plus `shown` when it is missing); for a profile, first the
/// server-wide default (value empty), named `follow` with the default country's name.
pub fn choices(
    scope: Scope,
    options: &[Country],
    shown: &str,
    default: &str,
    follow: &str,
) -> Vec<Country> {
    let mut list = countries::with_current(options, shown);
    if scope == Scope::Profile {
        let name = options
            .iter()
            .find(|c| c.code == default)
            .map_or_else(|| default.to_uppercase(), |c| c.label.clone());
        list.insert(
            0,
            Country {
                code: String::new(),
                label: format!("{follow} ({name})"),
            },
        );
    }
    list
}

/// The `<select>` over `entries`, `shown` selected (re-rendered on every change, so the `selected`
/// attribute always names the current choice).
fn select(
    test_id: &'static str,
    label: Computed<String>,
    entries: Vec<Country>,
    shown: &str,
    disabled: bool,
    on_change: impl Fn(String) + 'static,
) -> DomNode {
    let mut select = DomElement::new("select")
        .attr("class", SELECT)
        .attr("name", test_id)
        .attr("data-testid", test_id)
        .attr("aria-label", label)
        .on_change(on_change);
    if disabled {
        select = select.attr("disabled", "true");
    }
    for country in entries {
        let mut option = DomElement::new("option").attr("value", country.code.clone());
        if country.code == shown {
            option = option.attr("selected", "true");
        }
        select.add_child(option.child(DomText::new(country.label)));
    }
    select.into()
}

async fn load(ctx: &Ctx, scope: Scope) -> Result<ChartChoice, ApiError> {
    match scope {
        Scope::Profile => profile_api::chart_country(&ctx.client).await,
        Scope::Server => {
            let code = server_api::load_chart_country(&ctx.client).await?;
            Ok(ChartChoice {
                default: code.clone(),
                code,
            })
        }
    }
}

async fn save(ctx: &Ctx, scope: Scope, code: &str) -> Result<(), ApiError> {
    match scope {
        Scope::Profile => profile_api::save_chart_country(&ctx.client, code)
            .await
            .map(|_| ()),
        Scope::Server => server_api::save_chart_country(&ctx.client, code).await,
    }
}

/// The labelled select of `p`, its hint and the save feedback. Reads the stored choice once (browser
/// only); `on_saved` runs after each successful save.
pub fn picker(ctx: &Ctx, p: Picker, test_id: &'static str, on_saved: Rc<dyn Fn()>) -> DomNode {
    let scope = p.scope;
    let (label, hint) = match scope {
        Scope::Profile => (Msg::PodcastChartCountry, Msg::PodcastChartCountryHint),
        Scope::Server => (
            Msg::PodcastChartCountryServer,
            Msg::PodcastChartCountryServerHint,
        ),
    };
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, p, async move {
            let read = load(&ctx, scope).await;
            p.loaded(read.map_err(|err| err.message));
        }));
    }
    let change = bind!(ctx, p, on_saved, |value: String| {
        let Some(code) = p.choose(&value) else {
            return;
        };
        get_driver().spawn(bind!(ctx, p, on_saved, async move {
            let result = save(&ctx, scope, &code).await;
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
                p.default.get(c),
                p.saving.get(c),
                locale.get(c),
            )
        })
    };
    let control = state.render_value(bind!(
        ctx,
        p,
        change,
        |(known, shown, default, saving, locale)| {
            if !known {
                return p.load_error.render_value(bind!(ctx, |failed: Option<String>| match failed {
                    Some(message) => dom! { <p role="alert" class="text-sm text-danger-light">{message}</p> },
                    None => dom! { <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
                }));
            }
            let entries = choices(
                scope,
                &countries::options(locale),
                &shown,
                &default,
                Msg::PodcastChartCountryFollowDefault.text(locale),
            );
            select(
                test_id,
                ctx.prefs.text(label),
                entries,
                &shown,
                saving,
                change.clone(),
            )
        }
    ));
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
                <span class="text-sm font-medium text-white">{ctx.prefs.text(label)}</span>
                {control}
            </div>
            <p class="text-xs text-[var(--text-muted)] max-w-2xl">{ctx.prefs.text(hint)}</p>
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
    fn only_the_admins_main_profile_sees_the_server_default_picker() {
        let server = |me| Scope::Server.shown_to(&me);
        assert!(server(Resource::Ready(me("admin", "main", true))));
        assert!(!server(Resource::Ready(me("admin", "standard", false))));
        assert!(!server(Resource::Ready(me("admin", "kids", false))));
        assert!(!server(Resource::Ready(me("user", "main", true))));
        assert!(!server(Resource::Loading));
        assert!(!server(Resource::Error("offline".into())));
    }

    #[test]
    fn every_profile_sees_its_own_picker() {
        let profile = |me| Scope::Profile.shown_to(&me);
        assert!(profile(Resource::Ready(me("admin", "main", true))));
        assert!(profile(Resource::Ready(me("admin", "kids", false))));
        assert!(profile(Resource::Ready(me("user", "main", true))));
        assert!(profile(Resource::Ready(me("user", "standard", false))));
        assert!(!profile(Resource::Loading));
        assert!(!profile(Resource::Error("offline".into())));
    }

    fn choice(code: &str, default: &str) -> ChartChoice {
        ChartChoice {
            code: code.into(),
            default: default.into(),
        }
    }

    #[test]
    fn a_profile_can_return_to_the_server_default() {
        let p = Picker::new(Scope::Profile);
        p.loaded(Ok(choice("pl", "de")));
        assert_eq!(transaction(|c| p.default.get(c)), "de");
        assert_eq!(p.choose(" "), Some(String::new()));
        assert_eq!(
            p.snapshot(),
            (Some("pl".into()), String::new(), true, None, false)
        );
        p.finish(String::new(), Ok(()));
        assert_eq!(
            p.snapshot(),
            (Some(String::new()), String::new(), false, None, true)
        );
        assert_eq!(p.choose(""), None, "already following the default");
        assert_eq!(p.choose("FR"), Some("fr".into()));
    }

    #[test]
    fn the_server_default_is_never_blank() {
        let p = Picker::new(Scope::Server);
        p.loaded(Ok(choice("de", "de")));
        assert_eq!(p.choose(""), None);
        assert_eq!(p.choose("  "), None);
        assert_eq!(transaction(|c| p.shown.get(c)), "de");
    }

    #[test]
    fn a_profiles_choices_start_with_the_named_server_default() {
        let options = vec![
            Country {
                code: "de".into(),
                label: "Germany".into(),
            },
            Country {
                code: "pl".into(),
                label: "Poland".into(),
            },
        ];
        let codes = |list: Vec<Country>| -> Vec<(String, String)> {
            list.into_iter().map(|c| (c.code, c.label)).collect()
        };
        assert_eq!(
            codes(choices(
                Scope::Profile,
                &options,
                "",
                "de",
                "Server default"
            )),
            [
                (String::new(), "Server default (Germany)".to_string()),
                ("de".into(), "Germany".into()),
                ("pl".into(), "Poland".into()),
            ]
        );
        // A default or a stored code missing from the list is still named by its code.
        assert_eq!(
            codes(choices(
                Scope::Profile,
                &options,
                "xk",
                "zz",
                "Domyślny serwera"
            )),
            [
                (String::new(), "Domyślny serwera (ZZ)".to_string()),
                ("de".into(), "Germany".into()),
                ("pl".into(), "Poland".into()),
                ("xk".into(), "XK".into()),
            ]
        );
        assert_eq!(
            codes(choices(
                Scope::Server,
                &options,
                "de",
                "de",
                "Server default"
            )),
            [
                ("de".to_string(), "Germany".to_string()),
                ("pl".into(), "Poland".into()),
            ]
        );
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
        let p = Picker::new(Scope::Server);
        assert_eq!(p.choose("pl"), None);
        p.loaded(Err("forbidden".into()));
        assert_eq!(p.choose("pl"), None);
        assert_eq!(
            transaction(|c| p.load_error.get(c)).as_deref(),
            Some("forbidden")
        );
        p.loaded(Ok(choice("de", "de")));
        assert_eq!(
            p.snapshot(),
            (Some("de".into()), "de".into(), false, None, false)
        );
        assert_eq!(transaction(|c| p.load_error.get(c)), None);
    }

    #[test]
    fn one_save_at_a_time_and_only_for_a_different_country() {
        let p = Picker::new(Scope::Server);
        p.loaded(Ok(choice("de", "de")));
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
        let p = Picker::new(Scope::Server);
        p.loaded(Ok(choice("de", "de")));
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
    fn the_profile_picker_names_a_newly_saved_server_default() {
        let own = Picker::new(Scope::Profile);
        own.loaded(Ok(choice("", "us")));
        let server = Picker::new(Scope::Server);
        server.loaded(Ok(choice("us", "us")));
        let code = server.choose("pl").unwrap();
        server.finish(code, Ok(()));
        own.follow_server(&server);
        assert_eq!(transaction(|c| own.default.get(c)), "pl");
        // The profile's own choice is left alone.
        assert_eq!(transaction(|c| own.stored.get(c)), Some(String::new()));
        // A failed save names nothing new.
        let code = server.choose("fr").unwrap();
        server.finish(code, Err("nope".into()));
        own.follow_server(&server);
        assert_eq!(transaction(|c| own.default.get(c)), "pl");
    }

    #[test]
    fn a_successful_save_becomes_the_stored_country() {
        let p = Picker::new(Scope::Server);
        p.loaded(Ok(choice("us", "us")));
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
