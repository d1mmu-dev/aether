//! The player's views: the hidden `<audio>`, the media-session bridge, the desktop bar, the
//! phone mini player and their controls. The playback engine lives in the parent module.

use super::*;

/// Stops the `<audio>` the new track replaces. Removing it from the page is not enough: WebKit
/// (an installed iPhone app) kept a removed element playing, so two songs sounded at once and only
/// the new one answered the lock screen. Without a `src` it cannot be resumed either.
fn retire(old: Option<DomElementRef>) {
    if let Some(old) = old {
        js! { #old.pause() };
        js! { #old.removeAttribute("src") };
        js! { #old.load() };
    }
}

impl Player {
    /// The hidden `<audio>` of the current track; mounted once for the signed-in shell. It also starts the
    /// sampling ticker and the restore of the saved queue.
    pub fn audio_view(&self) -> DomNode {
        self.start();
        let me = self.clone();
        self.current()
            .render_value(bind!(me, |item: Option<QueueItem>| match item {
                None => {
                    retire(me.0.audio.borrow_mut().take());
                    *me.0.audio_track.borrow_mut() = None;
                    dom! { <span /> }
                }
                Some(item) => {
                    let token = me.0.session.media_token().unwrap_or_default();
                    let session_token = me.0.session.current_token();
                    // A library track gets its `src` only once its quality is resolved, pinned to
                    // it (D316); an episode streams right away.
                    let library = quality::info_path(&item.id).is_some();
                    let element = if library {
                        dom_element! { <audio preload="auto" /> }
                    } else {
                        dom_element! { <audio src={stream_url(&item.id, &token)} preload="auto" /> }
                    };
                    let mut intent = me.0.intent.get();
                    intent.replace_audio();
                    me.0.intent.set(intent);
                    let audio = element.get_ref();
                    let generation = me.0.audio_generation.get().wrapping_add(1);
                    me.0.audio_generation.set(generation);
                    retire(me.0.audio.borrow_mut().replace(audio.clone()));
                    *me.0.audio_track.borrow_mut() = Some(item.id.clone());
                    *me.0.library_listen.borrow_mut() = LibraryListen::default();
                    me.arm_episode(Some(&item.id));
                    me.0.last_saved.set(NOT_SAVED);
                    // Render has not mounted the element yet. Initialize only after it
                    // returns, and before any playback (no native autoplay attribute).
                    // A stopped/replaced element must never be accessed by this task.
                    let mounted = me.clone();
                    let item_id = item.id.clone();
                    get_driver().spawn(async move {
                        if mounted.0.audio_generation.get() != generation {
                            return;
                        }
                        mounted
                            .0
                            .quality
                            .set(NowQuality::begin(generation, &item_id));
                        get_driver().sleep(50).await;
                        if mounted.0.audio_generation.get() != generation
                            || mounted.0.audio.borrow().as_ref() != Some(&audio)
                            || mounted.0.session.current_token() != session_token
                        {
                            return;
                        }
                        if library {
                            // Not initialized meanwhile: a Pause or skip during the lookup wins.
                            let Some(src) = mounted.resolve_source(generation, &item_id).await
                            else {
                                return;
                            };
                            if mounted.0.audio.borrow().as_ref() != Some(&audio) {
                                return;
                            }
                            audio.dom_access().set("src", JsJson::String(src)).exec();
                        }
                        let volume = Self::read(&mounted.0.volume);
                        audio
                            .dom_access()
                            .set("volume", JsJson::Number(JsJsonNumber(volume / 100.0)))
                            .exec();
                        let mut intent = mounted.0.intent.get();
                        intent.mounted();
                        mounted.0.intent.set(intent);
                        mounted.play_initialized();
                    });
                    element.into()
                }
            }))
    }

    /// The OS media controls: the hidden input their handlers write commands into, plus the metadata and
    /// playback state kept in step with the player. Mounted once in the signed-in shell.
    pub fn media_bridge(&self, locale: Computed<Locale>) -> DomNode {
        let me = self.clone();
        let input = DomElement::new("input")
            .attr_static("type", "hidden")
            .attr_static("id", media_session::BRIDGE_ID)
            .attr_static("data-testid", "media-session-bridge")
            .on_input(bind!(me, |command: String| {
                if let Some(action) = media_session::parse_command(&command) {
                    me.apply_media(action);
                }
            }));
        if !get_driver().is_browser() {
            return input.into();
        }
        media_session::install_handlers();
        let shown = {
            let (current, locale) = (self.current(), locale);
            let me = me.clone();
            Computed::from(move |ctx| {
                let item = current.get(ctx)?;
                Some(media_session::metadata(
                    &item,
                    me.cover(&item, 512),
                    locale.get(ctx),
                ))
            })
        };
        input.append_drop_resource(shown.subscribe(|meta: Option<media_session::Metadata>| {
            media_session::set_metadata(meta.as_ref());
        }));
        let state = {
            let (current, playing) = (self.current(), self.0.playing.clone());
            Computed::from(move |ctx| match current.get(ctx) {
                None => "none",
                Some(_) if playing.get(ctx) => "playing",
                Some(_) => "paused",
            })
        };
        input.append_drop_resource(state.subscribe(|state: &'static str| {
            media_session::set_state(state);
        }));
        input.into()
    }

    /// The keyboard-shortcuts help next to the volume (upstream `KeyboardShortcutsTooltip`): a hover or a
    /// press shows it.
    fn shortcuts_help(&self, locale: Computed<Locale>) -> DomNode {
        let open = Value::new(false);
        let rows = [
            (Some(Msg::KeySpace), "", Msg::ShortcutPlayPause),
            (None, "→", Msg::ShortcutSeekForward),
            (None, "←", Msg::ShortcutSeekBackward),
            (None, "↑", Msg::ShortcutVolumeUp),
            (None, "↓", Msg::ShortcutVolumeDown),
            (None, "M", Msg::ShortcutMute),
            (None, "N", Msg::NextTrack),
            (None, "P", Msg::PreviousTrack),
            (None, "S", Msg::ShortcutShuffle),
        ];
        let state = {
            let (open, locale) = (open.clone(), locale.clone());
            Computed::from(move |ctx| (open.get(ctx), locale.get(ctx)))
        };
        let popover = state.render_value(move |(shown, locale): (bool, Locale)| {
            if !shown {
                return dom! { <span /> };
            }
            let items: Vec<DomNode> = rows
                .iter()
                .map(|(named, key, action)| {
                    let key = named.map_or(*key, |m| m.text(locale)).to_owned();
                    dom! {
                        <div class="flex items-center justify-between text-xs">
                            <span class="text-[var(--text-secondary)]">{action.text(locale)}</span>
                            <kbd class="px-2 py-1 bg-white/5 border border-white/10 rounded text-white tabular-nums text-xs min-w-[40px] text-center">{key}</kbd>
                        </div>
                    }
                })
                .collect();
            dom! {
                <div role="tooltip" id="keyboard-shortcuts" data-testid="keyboard-shortcuts"
                    class="animate-panel-up absolute bottom-full right-0 mb-2 w-64 bg-[var(--bg-hover)] border border-white/10 rounded-lg p-4 z-(--z-dropdown) backdrop-blur-xl">
                    <h3 class="text-white font-bold text-sm mb-3 flex items-center gap-2">
                        {icon("info", "w-4 h-4")}
                        {Msg::KeyboardShortcuts.text(locale)}
                    </h3>
                    <div class="space-y-2">{..items}</div>
                    <div class="mt-3 pt-3 border-t border-white/10">
                        <p class="text-micro text-[var(--text-muted)] leading-relaxed">{Msg::ShortcutsNote.text(locale)}</p>
                    </div>
                </div>
            }
        });
        let label = locale.map(|l| Msg::KeyboardShortcuts.text(l).to_owned());
        let expanded = open.map(|o| o.to_string());
        let button = DomElement::new("button")
            .attr_static("type", "button")
            .attr_static("aria-describedby", "keyboard-shortcuts")
            .attr_static("data-testid", "keyboard-shortcuts-button")
            .attr_static(
                "class",
                "p-1.5 rounded transition-colors text-[var(--text-secondary)] hover:text-white",
            )
            .attr("aria-label", label.clone())
            .attr("title", label)
            .attr("aria-expanded", expanded)
            .on_click(bind!(open, |_| open.change(|o| *o = !*o)))
            .on_mouse_enter(bind!(open, || open.set(true)))
            .on_mouse_leave(bind!(open, || open.set(false)))
            .on_blur(bind!(open, || open.set(false)))
            .child(icon("info", "w-3.5 h-3.5"));
        dom! {
            <div class="relative">
                {button}
                {popover}
            </div>
        }
    }

    /// The current stream's format and bit rate (D316) for a bar; `testid` names the bar. Nothing
    /// while the lookup runs or for an episode; "unknown" when the lookup failed.
    pub(crate) fn quality_view(&self, locale: Computed<Locale>, testid: &'static str) -> DomNode {
        let (now, current) = (self.0.quality.clone(), self.current());
        let state = Computed::from(move |ctx| {
            let id = current.get(ctx).map(|i| i.id);
            (now.get(ctx).shown_for(id.as_deref()), locale.get(ctx))
        });
        state.render_value(move |(lookup, l)| {
            let class = "block text-micro tabular-nums font-medium text-[var(--text-muted)] truncate leading-tight mt-0.5";
            match lookup {
                quality::Lookup::Known(info) => {
                    let text = quality::stream_label(l, &info);
                    let hint = quality::stream_hint(l, &info);
                    let name = info.quality.clone();
                    dom! { <span class={class} data-testid={testid} data-quality={name} data-quality-state="known" title={hint}>{text}</span> }
                }
                quality::Lookup::Unknown => {
                    let text = Msg::QualityUnknown.text(l);
                    dom! { <span class={class} data-testid={testid} data-quality-state="unknown" title={text}>{text}</span> }
                }
                quality::Lookup::Hidden | quality::Lookup::Loading => dom! { <span /> },
            }
        })
    }

    pub fn cover(&self, item: &QueueItem, size: u32) -> Option<String> {
        let art = item.album.as_ref()?.cover_art.clone()?;
        let token = self.0.session.media_token();
        if art.starts_with("http") {
            // An episode's or show's image: through the external-image proxy.
            return crate::pages::podcasts::image_url(Some(&art), size, token.as_deref());
        }
        cover_url(&art, size, token.as_deref())
    }

    /// Extra transport controls share the bar's state and guards, including station shuffle policy.
    pub(crate) fn expanded_controls(&self, locale: Computed<Locale>) -> DomNode {
        const BUTTON: &str = "w-11 h-11 flex items-center justify-center rounded-lg hover:bg-white/10 aria-pressed:text-brand disabled:opacity-30";
        let shuffle_pressed = self.0.shuffle.map(|v| v.to_string());
        let shuffle_label = locale.map(|locale| Msg::Shuffle.text(locale).to_owned());
        let repeat_label = {
            let repeat = self.0.repeat.clone();
            let locale = locale.clone();
            Computed::from(move |c| {
                (match repeat.get(c) {
                    Repeat::Off => Msg::RepeatOffHint,
                    Repeat::All => Msg::RepeatAllHint,
                    Repeat::One => Msg::RepeatOneHint,
                })
                .text(locale.get(c))
                .to_owned()
            })
        };
        let repeat_pressed = self.0.repeat.map(|r| (r != Repeat::Off).to_string());
        let repeat_icon = self.0.repeat.render_value(|r| {
            icon(
                if r == Repeat::One {
                    "repeat-1"
                } else {
                    "repeat"
                },
                "w-5 h-5",
            )
        });
        let me = self.clone();
        let shuffle = bind!(me, |_| me.toggle_shuffle());
        let repeat = bind!(me, |_| me.cycle_repeat());
        dom! {
            <div class="flex items-center justify-center gap-6">
                <button type="button" data-testid="expanded-shuffle" class={BUTTON} aria-pressed={shuffle_pressed} aria-label={shuffle_label.clone()} title={shuffle_label} on_click={shuffle}>{icon("shuffle", "w-5 h-5")}</button>
                <button type="button" data-testid="expanded-repeat" class={BUTTON} aria-pressed={repeat_pressed} aria-label={repeat_label.clone()} title={repeat_label} on_click={repeat}>{repeat_icon}</button>
                <div data-testid="expanded-sleep" class="relative flex items-center justify-center w-11 h-11">{self.sleep_timer(locale)}</div>
            </div>
        }
    }

    /// The sleep-timer button with its preset popover (legacy `SleepTimer`).
    fn sleep_timer(&self, locale: Computed<Locale>) -> DomNode {
        let me = self.clone();
        let (left, open) = (self.0.sleep_left.clone(), self.0.sleep_open.clone());
        let state = Computed::from({
            let (left, open) = (left.clone(), open.clone());
            move |ctx| (left.get(ctx), open.get(ctx), locale.get(ctx))
        });
        state.render_value(bind!(me, |(left, open, locale): (Option<u64>, bool, Locale)| {
            let label = match left {
                Some(secs) => i18n::sleep_timer_left(locale, &format_countdown(secs)),
                None => Msg::SleepTimer.text(locale).to_owned(),
            };
            let class = if left.is_some() {
                "transition-all duration-200 hover:scale-110 flex items-center gap-1 text-brand hover:text-brand-hover"
            } else {
                "transition-all duration-200 hover:scale-110 flex items-center gap-1 text-[var(--text-secondary)] hover:text-white"
            };
            let countdown = match left {
                Some(secs) => dom! { <span class="text-micro tabular-nums font-medium text-brand">{format_countdown(secs)}</span> },
                None => dom! { <span /> },
            };
            let toggle = bind!(me, |_| {
                let now = Self::read(&me.0.sleep_open);
                me.0.sleep_open.set(!now);
            });
            let popover = if open {
                let presets: Vec<DomNode> = SLEEP_PRESETS
                    .iter()
                    .map(|&mins| {
                        let text = i18n::sleep_preset(locale, mins);
                        let pick = bind!(me, |_| me.set_sleep_timer(mins));
                        dom! { <button class="w-full text-left px-3 py-1.5 rounded text-sm transition-colors text-[var(--text-primary)] hover:bg-white/[0.06] hover:text-white" on_click={pick}>{text}</button> }
                    })
                    .collect();
                let cancel = if left.is_some() {
                    dom! {
                        <div class="px-3 py-2 border-t border-white/[0.06]">
                            <button class="w-full text-center text-sm text-danger-light hover:brightness-125 py-1 transition-colors"
                                on_click={bind!(me, |_| me.clear_sleep_timer())}>{Msg::CancelTimer.text(locale)}</button>
                        </div>
                    }
                } else {
                    dom! { <span /> }
                };
                let close = bind!(me, |_| me.0.sleep_open.set(false));
                dom! {
                    <div>
                        <div class="fixed inset-0 z-(--z-dropdown)" on_click={close}></div>
                        <div role="dialog" aria-label={Msg::SleepTimerOptions.text(locale)}
                            class="animate-panel-up absolute bottom-full left-1/2 -translate-x-1/2 mb-2 w-48 bg-[var(--bg-hover)] border border-white/10 rounded-lg overflow-hidden z-(--z-dropdown)">
                            <div class="px-3 py-2 border-b border-white/[0.06]">
                                <span class="text-xs text-[var(--text-secondary)] font-medium">{Msg::SleepTimer.text(locale)}</span>
                            </div>
                            <div class="p-1.5">{rows_box(presets)}</div>
                            {cancel}
                        </div>
                    </div>
                }
            } else {
                dom! { <span /> }
            };
            let expanded = open.to_string();
            dom! {
                <div class="relative">
                    <button class={class} aria-label={label.clone()} aria-expanded={expanded} aria-haspopup="dialog" title={label} on_click={toggle}>
                        {icon("timer", "w-4 h-4")}
                        {countdown}
                    </button>
                    {popover}
                </div>
            }
        }))
    }

    /// The desktop player bar (`UniversalPlayer` at its widest: cover + title, transport, seek, volume).
    /// The desktop player bar. `vibe` is the "match this vibe" control the shell builds (it needs the
    /// router and the server's features); it sits after repeat, as upstream's `VibeToggleButton`.
    /// `play_count`: the "Nth play" line under the artist ([`crate::play_count`]).
    pub fn desktop_bar(
        &self,
        vibe: DomNode,
        expand: DomNode,
        play_count: DomNode,
        heart: DomNode,
        locale: Computed<Locale>,
    ) -> DomNode {
        let me = self.clone();
        let t = |m: Msg| locale.map(move |l| m.text(l).to_owned());
        let current = self.current();
        let has_track = current.map(|i| i.is_some());
        let class_if = |on: Computed<bool>, yes: &'static str, no: &'static str| {
            on.map(move |b| if b { yes } else { no }.to_owned())
        };

        let cover = current.render_value(bind!(me, |item: Option<QueueItem>| {
            let inner = match item.as_ref().and_then(|i| me.cover(i, 100)) {
                Some(src) => dom! { <img alt="" decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> },
                None => icon("music", "w-6 h-6 text-[var(--text-muted)]"),
            };
            // An episode's "album" is its show.
            let href = item.as_ref().and_then(|i| {
                let album = i.album.as_ref()?;
                Some(match episode_ids(&i.id) {
                    Some(_) => Route::PodcastShow { id: album.id.clone() }.to_string(),
                    None => Route::Album { id: album.id.clone() }.to_string(),
                })
            });
            let tile = dom! {
                <div class="relative w-full h-full bg-gradient-to-br from-(--border-interactive) to-(--bg-hover) rounded-lg overflow-hidden flex items-center justify-center transition-transform duration-300">
                    {inner}
                </div>
            };
            match href {
                Some(href) => dom! { <a class="relative flex-shrink-0 w-14 h-14" href={href}>{tile}</a> },
                None => dom! { <div class="relative flex-shrink-0 w-14 h-14">{tile}</div> },
            }
        }));
        // Track metadata is shown as received; only the empty state is translated.
        let title = {
            let (current, locale) = (current.clone(), locale.clone());
            Computed::from(move |ctx| match current.get(ctx) {
                Some(i) => i.title,
                None => Msg::NotPlaying.text(locale.get(ctx)).to_owned(),
            })
        };
        let artist = {
            let (current, locale) = (current.clone(), locale.clone());
            Computed::from(move |ctx| match current.get(ctx) {
                Some(i) => i.artist.map(|a| a.name).unwrap_or_default(),
                None => Msg::SelectSomethingToPlay.text(locale.get(ctx)).to_owned(),
            })
        };

        // "Artist · Album", each a link; the empty state keeps its hint.
        let artist_album_line = {
            let artist = artist.clone();
            current.render_value(move |item| match item {
                Some(item) => artist_album_links(&item),
                None => dom! { <p class="text-xs text-[var(--text-secondary)] truncate">{artist.clone()}</p> },
            })
        };
        let times_class = class_if(
            has_track.clone(),
            "text-xs text-right tabular-nums font-medium text-[var(--text-secondary)] w-10",
            "text-xs text-right tabular-nums font-medium text-[var(--text-muted)] w-10",
        );
        let total_class = class_if(
            has_track.clone(),
            "text-xs tabular-nums font-medium text-[var(--text-secondary)] w-10",
            "text-xs tabular-nums font-medium text-[var(--text-muted)] w-10",
        );
        let position_text = self.0.position.map(format_time);
        let duration_text = self.0.duration.map(format_time);
        let fill_class = class_if(
            has_track.clone(),
            "h-full rounded-full relative bg-brand",
            "h-full rounded-full relative bg-gray-600",
        );
        let slider_max = self.0.duration.map(|d| format!("{}", d.max(1.0)));
        let slider_value = self.0.position.map(|p| format!("{p}"));
        let stream_quality = self.quality_view(locale.clone(), "player-quality");

        let play_label = play_label(&self.0.playing, &locale);
        let play_icon = self.0.playing.render_value(|playing| {
            if playing {
                icon("pause", "w-5 h-5 relative z-(--z-raised)")
            } else {
                icon("play", "w-5 h-5 ml-0.5 relative z-(--z-raised)")
            }
        });
        let no_track = flag(has_track.map(|h| !h));

        let volume_value = self.0.volume.map(|v| format!("{v}"));
        let volume_style = self.0.volume.map(|v| {
            format!("background: linear-gradient(to right, rgb(139, 175, 209) {v}%, rgba(223, 231, 239, 0.15) {v}%);")
        });
        let volume_now = self.0.volume.map(|v| format!("{v}"));
        let mute_icon = self.0.volume.render_value(|v| {
            if v > 0.0 {
                icon("volume-2", "w-5 h-5")
            } else {
                icon("volume-x", "w-5 h-5")
            }
        });

        let shuffle_on = self.0.shuffle.clone();
        let shuffle_class = shuffle_on.map(|on| {
            if on {
                "transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-brand hover:text-brand-light"
            } else {
                "transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-[var(--text-secondary)] hover:text-white"
            }
            .to_owned()
        });
        let shuffle_pressed = shuffle_on.map(|on| on.to_string());
        let shuffle_title = t(Msg::Shuffle);
        let shuffle_disabled = flag(has_track.map(|has| !has));
        let repeat_value = self.0.repeat.clone();
        let repeat_class = repeat_value.map(|r| {
            if r != Repeat::Off {
                "transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-brand hover:text-brand-light"
            } else {
                "transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-[var(--text-secondary)] hover:text-white"
            }
            .to_owned()
        });
        let repeat_label = {
            let (repeat, locale) = (repeat_value.clone(), locale.clone());
            Computed::from(move |ctx| {
                let msg = match repeat.get(ctx) {
                    Repeat::Off => Msg::RepeatOff,
                    Repeat::All => Msg::RepeatAll,
                    Repeat::One => Msg::RepeatOne,
                };
                msg.text(locale.get(ctx)).to_owned()
            })
        };
        let repeat_title = {
            let (repeat, locale) = (repeat_value.clone(), locale.clone());
            Computed::from(move |ctx| {
                let msg = match repeat.get(ctx) {
                    Repeat::Off => Msg::RepeatOffHint,
                    Repeat::All => Msg::RepeatAllHint,
                    Repeat::One => Msg::RepeatOneHint,
                };
                msg.text(locale.get(ctx)).to_owned()
            })
        };
        let repeat_pressed = repeat_value.map(|r| (r != Repeat::Off).to_string());
        let repeat_icon = repeat_value.render_value(|r| {
            if r == Repeat::One {
                icon("repeat-1", "w-4 h-4")
            } else {
                icon("repeat", "w-4 h-4")
            }
        });
        let sleep = self.sleep_timer(locale.clone());
        crate::ui::bridge("visualizer", Vec::new());
        let shortcuts_help = self.shortcuts_help(locale.clone());

        dom! {
            <div class="relative flex-shrink-0 tablet:hidden">
                <div class="relative bg-black border-t border-white/[0.08] min-h-24 flex">
                    <canvas data-visualizer="true" aria-hidden="true" class="absolute inset-0 w-full h-full pointer-events-none text-brand opacity-20"></canvas>
                    <div class="absolute top-0 left-0 right-0 h-px bg-gradient-to-r from-transparent via-brand/40 to-transparent"></div>
                    <div data-testid="player-bar-columns" class="relative grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center flex-1 px-6 py-2 gap-6">
                        <div class="flex items-center gap-4 min-w-0">
                            {cover}
                            <div class="flex-1 min-w-0">
                                <h4 class="text-white font-semibold line-clamp-2 break-words leading-snug text-sm" data-testid="player-title" title={title.clone()}>{title}</h4>
                                {artist_album_line}
                                {stream_quality}
                                {play_count}
                            </div>
                            {heart}
                            {sleep}
                        </div>
                        <div class="w-[28rem] min-w-[18rem] shrink flex flex-col items-center gap-2">
                            <div class="flex items-center gap-5" role="group" aria-label={t(Msg::PlaybackControls)}>
                                <button class={shuffle_class} aria-label={t(Msg::Shuffle)} title={shuffle_title} aria-pressed={shuffle_pressed}
                                    disabled={shuffle_disabled} on_click={bind!(me, |_| me.toggle_shuffle())}>
                                    {icon("shuffle", "w-4 h-4")}
                                </button>
                                <button class="transition-all duration-200 hover:scale-110 relative disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-[var(--text-secondary)] hover:text-white"
                                    aria-label={t(Msg::Rewind30)} title={t(Msg::Rewind30)} disabled={no_track.clone()}
                                    on_click={bind!(me, |_| me.skip_by(-30.0))}>
                                    {icon("rotate-ccw", "w-4 h-4")}
                                    <span class="absolute text-micro font-semibold top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2">"30"</span>
                                </button>
                                <button class="text-[var(--text-secondary)] hover:text-white transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100"
                                    aria-label={t(Msg::PreviousTrack)} title={t(Msg::PreviousTrack)} disabled={no_track.clone()}
                                    on_click={bind!(me, |_| me.prev())}>
                                    {icon("skip-back", "w-5 h-5")}
                                </button>
                                <button class="w-10 h-10 rounded-full flex items-center justify-center transition-all duration-200 relative group bg-brand text-black hover:scale-110 disabled:bg-gray-700 disabled:text-[var(--text-muted)] disabled:cursor-not-allowed disabled:hover:scale-100"
                                    aria-label={play_label.clone()} title={play_label} disabled={no_track.clone()}
                                    on_click={bind!(me, |_| me.toggle())}>
                                    <div class="absolute inset-0 rounded-full bg-brand blur-md opacity-0 group-hover:opacity-50 group-disabled:hidden transition-opacity duration-200"></div>
                                    <span>{play_icon}</span>
                                </button>
                                <button class="text-[var(--text-secondary)] hover:text-white transition-all duration-200 hover:scale-110 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100"
                                    aria-label={t(Msg::NextTrack)} title={t(Msg::NextTrack)} disabled={no_track.clone()}
                                    on_click={bind!(me, |_| me.next())}>
                                    {icon("skip-forward", "w-5 h-5")}
                                </button>
                                <button class="transition-all duration-200 hover:scale-110 relative disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:scale-100 text-[var(--text-secondary)] hover:text-white"
                                    aria-label={t(Msg::Forward30)} title={t(Msg::Forward30)} disabled={no_track.clone()}
                                    on_click={bind!(me, |_| me.skip_by(30.0))}>
                                    {icon("rotate-cw", "w-4 h-4")}
                                    <span class="absolute text-micro font-semibold top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2">"30"</span>
                                </button>
                                <button class={repeat_class} aria-label={repeat_label} title={repeat_title} aria-pressed={repeat_pressed}
                                    disabled={no_track.clone()} on_click={bind!(me, |_| me.cycle_repeat())}>
                                    {repeat_icon}
                                </button>
                            </div>
                            <div class="w-full flex items-center gap-3">
                                <span class={times_class}>{position_text}</span>
                                <div class="relative rounded-full transition-all h-1 bg-white/[0.15] cursor-pointer group flex-1" title={t(Msg::SeekHint)}>
                                    <div class={fill_class} data-progress-fill="" style="width: 0%;">
                                        <div class="absolute right-0 top-1/2 -translate-y-1/2 w-3 h-3 bg-brand rounded-full transition-opacity opacity-0 group-hover:opacity-100"></div>
                                    </div>
                                    <input type="range" aria-label={t(Msg::Seek)} min="0" max={slider_max} step="1" value={slider_value}
                                        disabled={no_track.clone()}
                                        class="absolute left-0 -top-2 w-full h-5 m-0 opacity-0 cursor-pointer disabled:cursor-not-allowed"
                                        on_input={bind!(me, |v: String| {
                                            if let Ok(secs) = v.parse::<f64>() {
                                                me.seek(secs);
                                            }
                                        })} />
                                </div>
                                <span class={total_class}>{duration_text}</span>
                            </div>
                        </div>
                        <div class="flex items-center gap-3 justify-end min-w-0">
                            {vibe}
                            {expand}
                            {shortcuts_help}
                            <button class="text-[var(--text-secondary)] hover:text-white transition-all duration-200 hover:scale-110" aria-label={t(Msg::Mute)}
                                on_click={bind!(me, |_| me.toggle_mute())}>
                                {mute_icon}
                            </button>
                            <div class="relative flex-1">
                                <input type="range" min="0" max="100" aria-label={t(Msg::Volume)} aria-valuemin="0" aria-valuemax="100"
                                    aria-valuenow={volume_now} value={volume_value} style={volume_style}
                                    class="w-full h-1 rounded-full appearance-none cursor-pointer [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:w-3 [&::-webkit-slider-thumb]:h-3 [&::-webkit-slider-thumb]:bg-brand [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:cursor-pointer [&::-webkit-slider-thumb]:transition-all [&::-webkit-slider-thumb]:hover:scale-110"
                                    on_input={bind!(me, |v: String| {
                                        if let Ok(p) = v.parse::<f64>() {
                                            me.set_volume(p);
                                        }
                                    })} />
                            </div>
                        </div>
                    </div>
                </div>
            </div>
        }
    }

    /// The phone / tablet mini player: floats above the bottom navigation, only while a track is loaded.
    /// `queue` draws the button that opens the queue sheet (the shell owns the sheet).
    pub fn mobile_mini(
        &self,
        locale: Computed<Locale>,
        queue: Rc<dyn Fn() -> DomNode>,
        expand: Rc<dyn Fn() -> DomNode>,
    ) -> DomNode {
        let controls_label = locale.map(|l| Msg::PlaybackControls.text(l).to_owned());
        let me = self.clone();
        let play_label = play_label(&self.0.playing, &locale);
        self.current().render_value(bind!(me, play_label, controls_label, locale, queue, expand, |item: Option<QueueItem>| {
            let play_icon = me.0.playing.render_value(|playing| {
                if playing {
                    icon("pause", "w-5 h-5")
                } else {
                    icon("play", "w-5 h-5 ml-0.5")
                }
            });
            let Some(item) = item else {
                return dom! { <span /> };
            };
            let cover = match me.cover(&item, 100) {
                Some(src) => dom! { <img alt="" decoding="async" class="absolute inset-0 w-full h-full object-cover" srcset={crate::ui::cover_srcset(&src)} src={src} /> },
                None => icon("music", "w-5 h-5 text-[var(--text-muted)] m-auto"),
            };
            let title = item.title.clone();
            let artist = artist_album_text(&item);
            let stream_quality = me.quality_view(locale.clone(), "mini-player-quality");
            dom! {
                <div class="fixed left-[max(0.5rem,env(safe-area-inset-left))] right-[max(0.5rem,env(safe-area-inset-right))] z-(--z-player) min-[1025px]:hidden" style="bottom: calc(var(--nav-h) + 8px);">
                    <div class="pointer-events-none absolute bottom-full inset-x-4 h-6 rounded-t-full bg-gradient-to-b from-transparent to-(--bg-primary)/85"></div>
                    <div class="rounded-2xl p-[2px]" style="background: linear-gradient(90deg, rgb(139, 175, 209) 0%, rgb(109, 143, 179) 50%, rgb(139, 175, 209) 100%);">
                        <div class="rounded-xl overflow-hidden">
                            <div class="relative bg-gradient-to-r from-(--bg-secondary) via-(--bg-primary) to-(--bg-secondary)">
                                <div class="absolute inset-0 bg-gradient-to-r from-brand/25 via-brand-dark/35 to-brand/25"></div>
                                <div class="relative h-[2px] bg-white/20 w-full">
                                    <div class="h-full bg-brand" data-progress-fill="" style="width: 0%;"></div>
                                </div>
                                <div class="relative flex items-center gap-3 px-3 py-3 landscape-short:py-1">
                                    <div class="relative w-12 h-12 flex-shrink-0 rounded-lg overflow-hidden bg-black/30 landscape-short:w-10 landscape-short:h-10 flex items-center justify-center">{cover}</div>
                                    <div class="flex-1 min-w-0">
                                        <p class="text-white text-sm font-medium truncate leading-tight" title={title.clone()}>{title}</p>
                                        <div>
                                            <p class="text-gray-300/70 text-xs truncate leading-tight mt-0.5" title={artist.clone()}>{artist}</p>
                                            {stream_quality}
                                        </div>
                                    </div>
                                    <div class="flex items-center gap-1.5 flex-shrink-0" role="group" aria-label={controls_label.clone()}>
                                        {expand()}
                                        {queue()}
                                        <button class="w-10 h-10 rounded-full flex items-center justify-center transition bg-brand text-black hover:scale-105"
                                            aria-label={play_label.clone()} title={play_label.clone()} on_click={bind!(me, |_| me.toggle())}>
                                            {play_icon}
                                        </button>
                                    </div>
                                </div>
                            </div>
                        </div>
                    </div>
                </div>
            }
        }))
    }
}

/// "Artist · Album" of a queue entry as plain text, for rows that are buttons themselves.
pub(crate) fn artist_album_text(item: &QueueItem) -> String {
    let artist = item
        .artist
        .as_ref()
        .map(|a| a.name.as_str())
        .unwrap_or_default();
    match item
        .album
        .as_ref()
        .map(|a| a.title.as_str())
        .filter(|t| !t.is_empty())
    {
        Some(album) if !artist.is_empty() => format!("{artist} · {album}"),
        Some(album) => album.to_owned(),
        None => artist.to_owned(),
    }
}

/// The player bar's second line: the artist and the album, each linking to its page; the full
/// line shows on hover.
fn artist_album_links(item: &QueueItem) -> DomNode {
    use crate::route::Route;
    let link = "block truncate hover:text-[var(--text-primary)] hover:underline underline-offset-2";
    let artist = match &item.artist {
        Some(a) => {
            let href = Route::Artist { id: a.id.clone() }.to_string();
            dom! { <a href={href} class={link} title={a.name.clone()} data-testid="player-artist">{a.name.clone()}</a> }
        }
        None => dom! { <span /> },
    };
    let album = match item.album.as_ref().filter(|a| !a.title.is_empty()) {
        Some(a) => {
            let href = Route::Album { id: a.id.clone() }.to_string();
            dom! { <a href={href} class={link} title={a.title.clone()} data-testid="player-album">{a.title.clone()}</a> }
        }
        None => dom! { <span /> },
    };
    dom! {
        <div class="text-xs leading-snug min-w-0">
            <div class="text-[var(--text-secondary)] min-w-0">{artist}</div>
            <div class="text-[var(--text-muted)] min-w-0">{album}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use aether_api_types::playback_state::{QueueAlbum, QueueArtist, QueueItem};

    #[test]
    fn the_second_line_names_the_artist_and_the_album() {
        let mut item = QueueItem {
            id: "t".into(),
            title: "Song".into(),
            duration: 1.0,
            artist: Some(QueueArtist {
                id: "a".into(),
                name: "Band".into(),
            }),
            album: Some(QueueAlbum {
                id: "b".into(),
                title: "Record".into(),
                cover_art: None,
            }),
        };
        assert_eq!(super::artist_album_text(&item), "Band · Record");
        item.album = None;
        assert_eq!(super::artist_album_text(&item), "Band");
        item.artist = None;
        assert_eq!(super::artist_album_text(&item), "");
    }
}
