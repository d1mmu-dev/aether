//! Expanded player and lyrics, sharing the shell's single persistent audio element.
use crate::i18n::Msg;
use crate::icons::icon;
use crate::lyrics;
use crate::pages::album::Loader;
use crate::pages::library_detail::DetailState;
use crate::player::episode_ids;
use crate::ui::{Ctx, format_time};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vertigo::{Computed, DomElement, DomNode, DropResource, JsJson, Value, bind, dom, get_driver};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LyricsReply {
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
    source: Option<String>,
}

fn script(code: &str) {
    if get_driver().is_browser() {
        get_driver()
            .dom_access()
            .root("window")
            .call("eval", vec![JsJson::String(code.into())])
            .exec();
    }
}

fn stop_lyric_animation() {
    script(
        "(()=>{const p=document.querySelector('[data-testid=lyrics-panel]');if(p)p.scrollTo({top:p.scrollTop,behavior:'instant'});})()",
    );
}

pub fn entry(ctx: &Ctx, open: Value<bool>) -> DomNode {
    let shown = ctx.player.current().map(|item| item.is_some());
    let ctx = ctx.clone();
    shown.render_value(move |shown| {
        if !shown { return dom! { <span /> }; }
        let click = bind!(open, |_| open.set(true));
        dom! {
            <button type="button" data-testid="full-player-open" class="w-10 h-10 shrink-0 flex items-center justify-center rounded-lg hover:bg-white/10 text-[var(--text-secondary)]" aria-haspopup="dialog"
                aria-label={ctx.prefs.text(Msg::ExpandPlayer)} title={ctx.prefs.text(Msg::ExpandPlayer)} on_click={click}>
                {icon("maximize-2", "w-5 h-5")}
            </button>
        }
    })
}

pub fn overlay(ctx: &Ctx, open: Value<bool>, clearing: Value<bool>) -> DomNode {
    let ctx = ctx.clone();
    let visible = open.to_computed();
    visible.render_value(move |shown| {
        if !shown { return dom! { <span /> }; }
        let tab = Value::new(false);
        let close = bind!(open, |_| {
            open.set(false);
            get_driver().spawn(async {
                get_driver().next_paint().await;
                script("Array.from(document.querySelectorAll('[data-testid=full-player-open]')).find(e=>e.getClientRects().length)?.focus()");
            });
        });
        let key = bind!(open, |e: vertigo::KeyDownEvent| {
            if e.key == "Escape" {
                open.set(false);
                get_driver().spawn(async { get_driver().next_paint().await; script("Array.from(document.querySelectorAll('[data-testid=full-player-open]')).find(e=>e.getClientRects().length)?.focus()"); });
                return true;
            }
            if e.key == "Tab" {
                let backwards = if e.shift_key { "true" } else { "false" };
                script(&format!("(()=>{{const d=document.querySelector('[data-testid=full-player]');if(!d)return;const a=Array.from(d.querySelectorAll('button:not(:disabled),input,a[href],[tabindex=\"0\"]')).filter(e=>e.getClientRects().length);if(!a.length)return;let i=a.indexOf(document.activeElement);a[({backwards}?((i<=0?a.length:i)-1):((i+1)%a.length))].focus();}})()"));
                return true;
            }
            false
        });
        get_driver().spawn(async {
            get_driver().next_paint().await;
            script("document.getElementById('full-player-close')?.focus()");
        });
        let playing = ctx.player.playing();
        let play_label = {
            let locale = ctx.prefs.locale.clone();
            let playing = playing.clone();
            Computed::from(move |c| (if playing.get(c) { Msg::Pause } else { Msg::Play }).text(locale.get(c)).to_owned())
        };
        let glyph = playing.render_value(|p| icon(if p { "pause" } else { "play" }, "w-7 h-7 fill-current"));
        let prev = bind!(ctx, |_| ctx.player.prev());
        let next = bind!(ctx, |_| ctx.player.next());
        let play = bind!(ctx, |_| ctx.player.toggle());
        let seek = bind!(ctx, |v: String| { if let Ok(at) = v.parse() { ctx.player.seek(at); } });
        let volume = bind!(ctx, |v: String| { if let Ok(value) = v.parse() { ctx.player.set_volume(value); } });
        let progress = ctx.player.progress();
        let at = progress.map(|(at, _)| at.to_string());
        let max = progress.map(|(_, max)| max.max(1.0).to_string());
        let clock = progress.map(|(at, max)| format!("{} / {}", format_time(at), format_time(max)));
        let heading = ctx.player.current().render_value(bind!(ctx, |item: Option<aether_api_types::playback_state::QueueItem>| {
            let Some(item) = item else { return dom! { <span /> }; };
            let art = match ctx.player.cover(&item, 600) {
                Some(src) => dom! { <img srcset={crate::ui::cover_srcset(&src)} src={src} alt="" class="w-full h-full object-cover" /> },
                None => icon("music", "w-16 h-16 text-[var(--text-muted)]"),
            };
            let artist = item.artist.map(|a| a.name).unwrap_or_default();
            dom! {
                <div class="min-w-0 space-y-3">
                    <div class="aspect-square w-full max-w-sm mx-auto rounded-2xl bg-[var(--bg-secondary)] overflow-hidden flex items-center justify-center shadow-xl">{art}</div>
                    <h2 data-testid="full-player-title" class="text-xl font-semibold break-words">{item.title}</h2>
                    <p class="text-sm text-[var(--text-secondary)] break-words">{artist}</p>
                    {crate::play_count::play_count_line(&ctx, "full-player-play-count", "mt-1")}
                </div>
            }
        }));
        let lyrics_tab = bind!(tab, |_| tab.set(false));
        let queue_tab = bind!(tab, |_| tab.set(true));
        let lyrics_pressed = tab.map(|q| (!q).to_string());
        let queue_pressed = tab.map(|q| q.to_string());
        let panel = tab.render_value(bind!(ctx, clearing, |queue| {
            if queue { crate::queue_panel::queue_view(&ctx, "expanded", clearing.clone()) }
            else { lyrics_panel(&ctx) }
        }));
        dom! {
            <div class="fixed inset-0 z-(--z-panel) bg-[var(--bg-primary)] overflow-y-auto" data-testid="full-player" role="dialog" aria-modal="true" aria-label={ctx.prefs.text(Msg::FullPlayer)} on_key_down={key}>
                <header class="flex items-center justify-between px-4 py-3 border-b border-white/10">
                    <span class="font-semibold">{ctx.prefs.text(Msg::FullPlayer)}</span>
                    <button type="button" id="full-player-close" data-testid="full-player-close" class="w-11 h-11 flex items-center justify-center rounded-lg hover:bg-white/10" aria-label={ctx.prefs.text(Msg::ClosePlayer)} on_click={close}>{icon("x", "w-6 h-6")}</button>
                </header>
                <div class="grid md:grid-cols-2 gap-6 p-4 md:p-8 max-w-6xl mx-auto" style="padding-bottom: max(2rem, env(safe-area-inset-bottom));">
                    <section class="min-w-0 space-y-4">
                        {heading}
                        {ctx.player.quality_view(ctx.prefs.locale.to_computed(), "full-player-quality")}
                        <input type="range" data-testid="full-player-seek" class="w-full" min="0" max={max} value={at} step="0.1" aria-label={ctx.prefs.text(Msg::Seek)} on_input={seek}/>
                        <p class="text-xs tabular-nums text-[var(--text-muted)]">{clock}</p>
                        <div class="flex gap-5 justify-center items-center">
                            <button type="button" class="w-12 h-12 flex items-center justify-center" aria-label={ctx.prefs.text(Msg::PreviousTrack)} on_click={prev}>{icon("skip-back", "w-6 h-6")}</button>
                            <button type="button" data-testid="full-player-play" class="w-16 h-16 rounded-full bg-brand text-[var(--color-on-brand)] flex items-center justify-center" aria-label={play_label} on_click={play}>{glyph}</button>
                            <button type="button" class="w-12 h-12 flex items-center justify-center" aria-label={ctx.prefs.text(Msg::NextTrack)} on_click={next}>{icon("skip-forward", "w-6 h-6")}</button>
                        </div>
                        {ctx.player.expanded_controls(ctx.prefs.locale.to_computed())}
                        <label class="flex items-center gap-3 text-sm">{ctx.prefs.text(Msg::Volume)}<input type="range" class="flex-1" min="0" max="100" value={ctx.player.volume().map(|v| v.to_string())} aria-label={ctx.prefs.text(Msg::Volume)} on_input={volume}/></label>
                    </section>
                    <section class="min-w-0 flex flex-col rounded-xl border border-white/10 overflow-hidden" style="min-height: 24rem; max-height: 75vh;">
                        <div class="flex gap-2 p-3 border-b border-white/10">
                            <button type="button" data-testid="full-player-lyrics-tab" class="px-4 py-2 rounded-lg aria-pressed:bg-brand/20" aria-pressed={lyrics_pressed} on_click={lyrics_tab}>{ctx.prefs.text(Msg::Lyrics)}</button>
                            <button type="button" data-testid="full-player-queue-tab" class="px-4 py-2 rounded-lg aria-pressed:bg-brand/20" aria-pressed={queue_pressed} on_click={queue_tab}>{ctx.prefs.text(Msg::QueueEyebrow)}</button>
                        </div>
                        {panel}
                    </section>
                </div>
            </div>
        }
    })
}

pub(crate) fn lyrics_panel(ctx: &Ctx) -> DomNode {
    let id = ctx.player.current().map(|i| i.map(|i| i.id));
    id.render_value(bind!(ctx, |id: Option<String>| {
        let Some(id) = id.filter(|id| episode_ids(id).is_none()) else {
            return dom! { <p class="p-6 text-[var(--text-muted)]">{ctx.prefs.text(Msg::NoLyrics)}</p> };
        };
        let loader = Loader::<LyricsReply>::new();
        let follow = Rc::new(RefCell::new(lyrics::Follow::default()));
        let start = {
            let (ctx, loader, id) = (ctx.clone(), loader.clone(), id.clone());
            move || { let (client, id) = (ctx.client.clone(), id.clone()); loader.start(async move { client.get(&format!("/api/library/tracks/{id}/lyrics")).await }); }
        };
        start();
        let retry = move |_| start();
        let retry = Rc::new(retry);
        let body = loader.state.render_value(bind!(ctx, retry, follow, |state: DetailState<LyricsReply>| {
            match state {
                DetailState::Loading => dom! { <p role="status" class="p-6">{ctx.prefs.text(Msg::Loading)}</p> },
                DetailState::Missing => dom! { <p class="p-6">{ctx.prefs.text(Msg::NoLyrics)}</p> },
                DetailState::Failed(message) => {
                    let retry = retry.clone();
                    dom! { <div class="p-6 space-y-3"><p title={message}>{ctx.prefs.text(Msg::LyricsFailed)}</p><button type="button" data-testid="lyrics-retry" class="px-4 py-2 rounded-lg bg-white/10" on_click={move |e| retry(e)}>{ctx.prefs.text(Msg::TryAgain)}</button></div> }
                }
                DetailState::Ready(reply) => lyrics_text(&ctx, &reply, follow.clone()),
            }
        }));
        let wheel = { let follow = follow.clone(); move |_: vertigo::WheelEvent| { stop_lyric_animation(); follow.borrow_mut().manual(get_driver().utc_now()); } };
        let down = { let follow = follow.clone(); move |e: vertigo::PointerEvent| { stop_lyric_animation(); follow.borrow_mut().hold(e.pointer_id, get_driver().utc_now()); } };
        let release = { let follow = follow.clone(); move |e: vertigo::PointerEvent| follow.borrow_mut().release(e.pointer_id, get_driver().utc_now()) };
        let scroll = { let follow = follow.clone(); move |_: vertigo::ScrollEvent| follow.borrow_mut().scrolled(get_driver().utc_now()) };
        let key = { let follow = follow.clone(); move |e: vertigo::KeyDownEvent| {
            let action = match e.key.as_str() {
                "ArrowDown" => "p.scrollBy(0,40)",
                "ArrowUp" => "p.scrollBy(0,-40)",
                "PageDown" => "p.scrollBy(0,p.clientHeight*0.8)",
                "PageUp" => "p.scrollBy(0,-p.clientHeight*0.8)",
                "Home" => "p.scrollTo(0,0)",
                "End" => "p.scrollTo(0,p.scrollHeight)",
                _ => return false,
            };
            stop_lyric_animation();
            follow.borrow_mut().manual(get_driver().utc_now());
            script(&format!("(()=>{{const p=document.querySelector('[data-testid=lyrics-panel]');if(p){{{action};}}}})()"));
            true
        }};
        loader.root("lyrics-panel")
            .attr_static("class", "flex-1 overflow-y-auto p-4")
            .attr_static("style", "scroll-behavior: auto;")
            .attr_static("tabindex", "0")
            .attr("aria-label", ctx.prefs.text(Msg::Lyrics))
            .on_wheel(wheel).on_scroll(scroll).on_pointer_down(down)
            .hook_pointer_up(release.clone()).hook_pointer_cancel(release)
            .on_key_down(key).child(body).into()
    }))
}

fn lyrics_text(ctx: &Ctx, reply: &LyricsReply, follow: Rc<RefCell<lyrics::Follow>>) -> DomNode {
    let lines = Rc::new(lyrics::parse(
        reply.synced_lyrics.as_deref().unwrap_or_default(),
    ));
    if !lines.iter().any(|line| !line.text.is_empty()) {
        return match reply
            .plain_lyrics
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            Some(text) => {
                dom! { <p data-testid="lyrics-plain" class="whitespace-pre-wrap text-lg leading-relaxed">{text.to_owned()}</p> }
            }
            None => {
                dom! { <p data-testid="lyrics-empty" class="text-[var(--text-muted)]">{ctx.prefs.text(Msg::NoLyrics)}</p> }
            }
        };
    }
    let active = ctx.player.progress().map({
        let lines = lines.clone();
        move |(at, _)| lyrics::active(&lines, at)
    });
    let rows: Vec<DomNode> = lines.iter().enumerate().filter(|(_, line)| !line.text.is_empty()).map(|(i, line)| {
        let class = active.map(move |at| if at == Some(i) { "block w-full text-left py-3 text-xl font-semibold text-brand" } else { "block w-full text-left py-3 text-lg text-[var(--text-secondary)]" }.to_owned());
        let is_current = active.map(move |at| if at == Some(i) { Some("true".to_owned()) } else { None });
        let manual_focus = { let follow = follow.clone(); move || { stop_lyric_animation(); follow.borrow_mut().manual(get_driver().utc_now()); } };
        let seek = { let player = ctx.player.clone(); let at = line.at; move |_| player.seek(at as f64 / 1000.0) };
        dom! { <button type="button" data-testid="lyrics-line" aria-current={is_current} class={class} on_focus={manual_focus} on_click={seek}>{line.text.clone()}</button> }
    }).collect();
    let root = DomElement::new("div")
        .attr_static("data-testid", "lyrics-synced")
        .child(dom! { <div>{..rows}</div> });
    if get_driver().is_browser() {
        let alive = Rc::new(Cell::new(true));
        let retired = alive.clone();
        root.append_drop_resource(DropResource::new(move || retired.set(false)));
        root.append_drop_resource(get_driver().set_interval(100, move || {
            let line = vertigo::transaction(|c| active.get(c));
            if follow.borrow_mut().target(get_driver().utc_now(), line).is_some() {
                let alive = alive.clone();
                get_driver().spawn(async move {
                    get_driver().next_paint().await;
                    if alive.get() {
                        // Scroll only the lyrics pane, never the page or keyboard focus.
                        script("(()=>{const p=document.querySelector('[data-testid=lyrics-panel]');const l=p?.querySelector('[data-testid=lyrics-line][aria-current=true]');if(!p||!l)return;const a=p.getBoundingClientRect(),b=l.getBoundingClientRect();p.scrollTo({top:p.scrollTop+b.top-a.top-(p.clientHeight-b.height)/2,behavior:window.matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});})()");
                    }
                });
            }
        }));
    }
    root.into()
}
