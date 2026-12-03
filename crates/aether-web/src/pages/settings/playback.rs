//! Per-profile playback quality (existing settings endpoint).

pub fn patch(value: &str) -> Option<serde_json::Value> {
    matches!(value, "original" | "high" | "medium" | "low")
        .then(|| serde_json::json!({"playbackQuality": value}))
}

use crate::api::client::load;
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag, resource_view};
use aether_api_types::settings::UserSettings;
use std::rc::Rc;
use vertigo::{DomNode, Value, bind, dom, get_driver};

pub fn render(ctx: &Ctx) -> DomNode {
    let settings = load(bind!(ctx, async move {
        ctx.client.get::<UserSettings>("/api/settings").await
    }));
    resource_view(
        &ctx.prefs,
        settings,
        bind!(ctx, |settings: Rc<UserSettings>| {
            let chosen = Value::new(settings.playback_quality.clone());
            let saved = Value::new(settings.playback_quality.clone());
            let busy = Value::new(false);
            let done = Value::new(false);
            let error = Value::new(None::<UiError>);
            let buttons: Vec<DomNode> = [
            ("original", Msg::PlaybackOriginal), ("high", Msg::PlaybackHigh),
            ("medium", Msg::PlaybackMedium), ("low", Msg::PlaybackLow),
        ].into_iter().map(|(id, label)| {
            let pressed = chosen.map(move |value| (value == id).to_string());
            let select = bind!(chosen, busy, done, error, |_| {
                if !vertigo::transaction(|c| busy.get(c)) { chosen.set(id.to_owned()); done.set(false); error.set(None); }
            });
            dom! {
                <button type="button" data-quality={id} aria-pressed={pressed} disabled={flag(busy.to_computed())} on_click={select}
                    class="px-3 py-2 rounded-lg border border-white/10 text-sm hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:text-brand disabled:opacity-50">
                    {ctx.prefs.text(label)}
                </button>
            }
        }).collect();
            let disabled = vertigo::Computed::from(bind!(busy, chosen, saved, |c| {
                busy.get(c) || chosen.get(c) == saved.get(c)
            }));
            let save = bind!(ctx, chosen, saved, busy, done, error, |_| {
                if vertigo::transaction(|c| busy.get(c)) {
                    return;
                }
                let Some(body) = patch(&vertigo::transaction(|c| chosen.get(c))) else {
                    return;
                };
                busy.set(true);
                error.set(None);
                done.set(false);
                get_driver().spawn(bind!(ctx, chosen, saved, busy, done, error, async move {
                    match ctx
                        .client
                        .post::<_, UserSettings>("/api/settings", &body)
                        .await
                    {
                        Ok(settings) => {
                            chosen.set(settings.playback_quality.clone());
                            saved.set(settings.playback_quality);
                            done.set(true);
                        }
                        Err(e) => error.set(Some(UiError::Server(e.message))),
                    }
                    busy.set(false);
                }));
            });
            let notice = done.render_value(bind!(ctx, |shown| if shown {
            dom! { <p role="status" data-testid="quality-saved" class="t-meta">{ctx.prefs.text(Msg::PlaybackSaved)}</p> }
        } else { dom! { <span class="hidden" /> } }));
            let error = super::message_view(&ctx, error);
            dom! {
                <section id="playback" data-settings="playback" class="space-y-3">
                    <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::PlaybackSettings)}</h2>
                    <p class="t-meta">{ctx.prefs.text(Msg::PlaybackQualityHint)}</p>
                    <div role="group" aria-label={ctx.prefs.text(Msg::PlaybackSettings)} class="flex flex-wrap gap-2">{..buttons}</div>
                    <button type="button" name="save-quality" disabled={flag(disabled)} on_click={save} class={super::BUTTON}>{ctx.prefs.text(Msg::PlaybackSave)}</button>
                    {notice}{error}
                </section>
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_patch_changes_only_the_selected_preference() {
        for quality in ["original", "high", "medium", "low"] {
            assert_eq!(
                patch(quality),
                Some(serde_json::json!({"playbackQuality":quality}))
            );
        }
        for invalid in ["", "ultra", "HIGH", " high "] {
            assert_eq!(patch(invalid), None);
        }
    }
}
