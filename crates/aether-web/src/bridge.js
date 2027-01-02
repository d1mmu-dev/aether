// Constant bridge code for aether-web, served with the other page scripts as `/aether.js`, so the
// page needs no `eval` and the CSP no 'unsafe-eval'. Rust passes values as arguments only, never
// as code (`crate::ui::bridge`).
if (!window.aether) {
    const visible = (e) => e.getClientRects().length > 0;
    const lyricsPanel = () => document.querySelector('[data-testid=lyrics-panel]');
    const mediaSession = () => 'mediaSession' in navigator && typeof MediaMetadata !== 'undefined';

    // One Web Audio graph for the spectrum and the equalizer (D-418): <audio> -> pre-amp -> ten
    // peaking filters (`aether_api_types::equalizer`) -> analyser -> output. An element is routed
    // into it only while the context runs, after a click or key: an element wired to a context the
    // browser keeps suspended would play silently (a reload that plays on by itself stays unwired
    // until the next click). Wiring cannot be undone, so a turned-off equalizer is set flat. iOS
    // suspends the context in the background, so music through it can stop there (the Settings
    // hint says so); it is resumed on play and when the page is shown again.
    const sound = (() => {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        const FREQ = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        const s = { supported: !!Ctx, ctx: null, pre: null, an: null, bands: [], wired: new WeakSet(), eq: null };
        s.spectrum = () => false;
        s.kick = () => {};
        const on = () => !!(s.eq && s.eq.enabled && Array.isArray(s.eq.bands) && s.eq.bands.length === FREQ.length);
        s.apply = () => {
            if (!s.ctx) return;
            const gains = FREQ.map((_, i) => (on() ? Number(s.eq.bands[i].gain) || 0 : 0));
            // Headroom: boosts are paid for by lowering the level as much as the highest band.
            const pre = on() ? (Number(s.eq.preamp) || 0) - Math.max(0, ...gains) : 0;
            const t = s.ctx.currentTime;
            s.pre.gain.setTargetAtTime(Math.pow(10, pre / 20), t, 0.02);
            s.bands.forEach((b, i) => b.gain.setTargetAtTime(gains[i], t, 0.02));
        };
        const build = () => {
            s.ctx = new Ctx();
            s.pre = s.ctx.createGain();
            let last = s.pre;
            s.bands = FREQ.map((f) => {
                const b = s.ctx.createBiquadFilter();
                b.type = 'peaking'; b.frequency.value = f; b.Q.value = 1.41; b.gain.value = 0;
                last.connect(b); last = b;
                return b;
            });
            s.an = s.ctx.createAnalyser();
            s.an.fftSize = 512;
            s.an.smoothingTimeConstant = 0.78;
            last.connect(s.an);
            s.an.connect(s.ctx.destination);
            s.apply();
        };
        s.wire = () => {
            const a = document.querySelector('audio');
            // Only while something needs it: a later track of a turned-off equalizer plays directly.
            if (!(s.spectrum() || on())) return;
            if (!s.ctx || s.ctx.state !== 'running' || !a || s.wired.has(a)) return;
            try { s.ctx.createMediaElementSource(a).connect(s.pre); s.wired.add(a); } catch (e) { /* already wired */ }
        };
        s.start = () => {
            if (!s.supported || !(s.spectrum() || on() || s.ctx)) return;
            if (!s.ctx) build();
            const go = () => { s.wire(); s.kick(); };
            if (s.ctx.state !== 'running') s.ctx.resume().then(go, () => {}); else go();
        };
        let installed = false;
        s.install = () => {
            if (installed || !s.supported) return;
            installed = true;
            document.addEventListener('pointerdown', s.start, true);
            document.addEventListener('keydown', s.start, true);
            document.addEventListener('play', () => {
                if (s.ctx && s.ctx.state !== 'running') s.ctx.resume().then(s.wire, () => {});
                s.wire(); s.kick();
            }, true);
            document.addEventListener('visibilitychange', () => {
                if (!document.hidden && s.ctx && s.ctx.state !== 'running') s.ctx.resume().catch(() => {});
            });
        };
        return s;
    })();

    // Modal dialogs (`aria-modal`), in one place: an opened one takes the focus (`data-autofocus`,
    // else its first control), Tab stays inside, and closing gives the focus back to what opened it.
    // The focus is also what lets a dialog's own Escape handler hear the key.
    const modals = [];
    // What was pressed last: Safari does not focus a clicked button.
    let pressed = null;
    window.addEventListener('click', (e) => { pressed = e.target.closest?.('button,a') ?? null; }, true);
    const controls = (d) => Array.from(d.querySelectorAll('button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],[tabindex="0"]')).filter(visible);
    new MutationObserver(() => {
        const open = Array.from(document.querySelectorAll('[aria-modal=true]'));
        for (let i = modals.length - 1; i >= 0; i--) {
            const { dialog, opener } = modals[i];
            if (open.includes(dialog)) continue;
            modals.splice(i, 1);
            const a = document.activeElement;
            if ((!a || a === document.body) && opener && opener.isConnected) opener.focus({ preventScroll: true });
        }
        for (const dialog of open) {
            if (modals.some((m) => m.dialog === dialog)) continue;
            const a = document.activeElement;
            modals.push({ dialog, opener: a && a !== document.body ? a : pressed });
            // A click on its text must not drop the focus out of it.
            if (!dialog.hasAttribute('tabindex')) dialog.tabIndex = -1;
            if (!dialog.contains(document.activeElement)) {
                (dialog.querySelector('[data-autofocus]') || controls(dialog)[0] || dialog).focus({ preventScroll: true });
            }
        }
    }).observe(document, { childList: true, subtree: true });
    window.addEventListener('keydown', (e) => {
        const top = modals[modals.length - 1];
        if (e.key !== 'Tab' || e.defaultPrevented || !top) return;
        const a = controls(top.dialog), i = a.indexOf(document.activeElement);
        if (!a.length || (i > 0 && i < a.length - 1) || (i === 0 && !e.shiftKey && a.length > 1) || (i > 0 && e.shiftKey)) return;
        e.preventDefault();
        a[e.shiftKey ? a.length - 1 : 0].focus();
    });

    window.aether = {
        // Focus: the first existing element among `ids`.
        focusFirst(ids, preventScroll) {
            for (const id of ids) {
                const e = document.getElementById(id);
                if (e) { e.focus({ preventScroll: preventScroll === true }); return; }
            }
        },
        // A phone or tablet: a finger is the main pointer.
        touch() { return matchMedia('(hover: none) and (pointer: coarse)').matches; },
        focusSelector(selector) { document.querySelector(selector)?.focus(); },
        focusFirstVisible(selector) {
            Array.from(document.querySelectorAll(selector)).find(visible)?.focus();
        },
        // Tab and Shift+Tab stay inside `selector` (a modal dialog).
        trapTab(selector, backwards) {
            const d = document.querySelector(selector);
            if (!d) return;
            const a = Array.from(d.querySelectorAll('button:not(:disabled),input,a[href],[tabindex="0"]')).filter(visible);
            if (!a.length) return;
            const i = a.indexOf(document.activeElement);
            a[backwards ? ((i <= 0 ? a.length : i) - 1) : ((i + 1) % a.length)].focus();
        },
        // Puts an opened row menu beside its button, inside the window; below 1025px it is a sheet.
        placeMenu() {
            const menu = document.querySelector('[data-testid=row-menu]'), anchor = pressed;
            if (!menu || !anchor) return;
            const place = () => {
                if (innerWidth <= 1024) { menu.style.top = menu.style.left = ''; return; }
                const r = anchor.getBoundingClientRect(), h = menu.offsetHeight, w = menu.offsetWidth;
                const below = r.bottom + 4;
                menu.style.top = (below + h <= innerHeight - 8 ? below : Math.max(8, r.top - h - 4)) + 'px';
                menu.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + 'px';
                menu.style.opacity = '1';
            };
            place();
            // The list of playlists is taller than the menu it replaces.
            new ResizeObserver(place).observe(menu);
        },
        // Whether the page may set the volume: iOS leaves it to the phone's own buttons.
        setsVolume() {
            const a = new Audio();
            a.volume = 0.5;
            return a.volume === 0.5;
        },
        // Scrolls the row around the element `id` sideways until it is in the middle.
        centerInRow(id) {
            const e = document.getElementById(id), row = e?.parentElement;
            if (!row) return;
            const a = e.getBoundingClientRect(), b = row.getBoundingClientRect();
            row.scrollBy({ left: a.left + a.width / 2 - (b.left + b.width / 2), behavior: 'smooth' });
        },
        // The focused element's tag, `isContentEditable` and role (the body when nothing has focus).
        activeElement() {
            const e = document.activeElement;
            return e ? [e.tagName, e.isContentEditable === true, e.getAttribute('role') || ''] : ['BODY', false, ''];
        },

        // The full player's lyrics pane: `stop` ends a smooth scroll, `follow` centres the current line.
        lyrics(action) {
            const p = lyricsPanel();
            if (!p) return;
            switch (action) {
                case 'stop': p.scrollTo({ top: p.scrollTop, behavior: 'instant' }); break;
                case 'pageDown': p.scrollBy(0, p.clientHeight * 0.8); break;
                case 'pageUp': p.scrollBy(0, -p.clientHeight * 0.8); break;
                case 'home': p.scrollTo(0, 0); break;
                case 'end': p.scrollTo(0, p.scrollHeight); break;
                case 'follow': {
                    const l = p.querySelector('[data-testid=lyrics-line][aria-current=true]');
                    if (!l) return;
                    const a = p.getBoundingClientRect(), b = l.getBoundingClientRect();
                    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
                    p.scrollTo({ top: p.scrollTop + b.top - a.top - (p.clientHeight - b.height) / 2, behavior: reduce ? 'instant' : 'smooth' });
                    break;
                }
            }
        },

        // Region names of `codes` (lower case) in `locale`, or null without `Intl.DisplayNames`.
        countryNames(locale, codes) {
            try {
                const names = new Intl.DisplayNames([locale], { type: 'region' });
                return codes.map((c) => names.of(c.toUpperCase()) || '');
            } catch (e) { return null; }
        },

        // The OS media controls (Media Session API); each is a no-op without it.
        // `json`: the metadata as JSON text (`null` clears it).
        mediaMetadata(json) {
            if (!mediaSession()) return;
            const m = JSON.parse(json);
            if (!m) {
                navigator.mediaSession.metadata = null;
                navigator.mediaSession.playbackState = 'none';
                return;
            }
            m.artwork = m.artwork.map((a) => ({ ...a, src: new URL(a.src, location.origin).href }));
            navigator.mediaSession.metadata = new MediaMetadata(m);
        },
        mediaState(state) {
            if (mediaSession()) navigator.mediaSession.playbackState = state;
        },
        mediaPosition(json) {
            if (!mediaSession() || !('setPositionState' in navigator.mediaSession)) return;
            try { navigator.mediaSession.setPositionState(JSON.parse(json)); } catch (e) {}
        },
        // Each action writes a command into the hidden input `bridgeId`.
        mediaHandlers(bridgeId) {
            if (!mediaSession()) return;
            const send = (command) => {
                const bridge = document.getElementById(bridgeId);
                if (!bridge) return;
                bridge.value = command;
                bridge.dispatchEvent(new Event('input', { bubbles: true }));
            };
            const set = (action, handler) => { try { navigator.mediaSession.setActionHandler(action, handler); } catch (e) {} };
            set('play', () => send('play'));
            set('pause', () => send('pause'));
            set('previoustrack', () => send('previous'));
            set('nexttrack', () => send('next'));
            set('seekbackward', (d) => send('seekby:' + -(d.seekOffset || 10)));
            set('seekforward', (d) => send('seekby:' + (d.seekOffset || 10)));
            set('seekto', (d) => { if (d.seekTime !== undefined) send('seekto:' + d.seekTime); });
        },

        // Drives every progress bar on each animation frame while playing (twice a second when paused or
        // idle, so a phone does not draw frames for nothing; `play` wakes it at once), so the fill moves smoothly (60 fps) like
        // other web players. Firefox reports `currentTime` only every ~40 ms (Chrome every frame), so the
        // shown position is interpolated: the last reported position plus the time played since, by the
        // page clock (`performance.now()`). A new report nudges the clock back into line (a seek or a
        // drift over 0.3 s jumps), and the bar never steps backwards while playing. Bars carry
        // `data-progress-fill` (their width is set here, never by the reactive tree); the full player's
        // seek slider carries `data-progress-range` and is left alone while dragged. Installed once.
        progressBars() {
            if(window.__aetherBars)return;window.__aetherBars=1;var drag=null;
            document.addEventListener('pointerdown',function(e){if(e.target&&e.target.matches&&e.target.matches('[data-progress-range]'))drag=e.target;},true);
            document.addEventListener('pointerup',function(){drag=null;},true);
            var el=null,last=-1,base=0,t0=0,shown=0;
            function pos(a,now){var ct=a.currentTime;var run=!a.paused&&!a.ended&&!a.seeking&&a.readyState>2;
            if(a!==el||!run){el=a;last=ct;base=ct;t0=now;shown=ct;return ct;}
            var rate=a.playbackRate||1;var est=base+(now-t0)/1000*rate;
            if(ct!==last){last=ct;var off=ct-est;if(Math.abs(off)>0.3){base=ct;t0=now;shown=ct;return ct;}base=est+off*0.2;t0=now;est=base;}
            if(est<shown&&shown-est<0.3)est=shown;shown=est;return est;}
            function f(){var now=performance.now();var a=document.querySelector('audio');var t=0,d=0;
            if(a&&isFinite(a.duration)&&a.duration>0){d=a.duration;t=Math.min(d,Math.max(0,pos(a,now)));}
            var p=d>0?t/d*100:0;var w=p.toFixed(4)+'%';
            var fs=document.querySelectorAll('[data-progress-fill]');for(var i=0;i<fs.length;i++){if(fs[i].style.width!==w)fs[i].style.width=w;}
            var rs=document.querySelectorAll('[data-progress-range]');for(var j=0;j<rs.length;j++){var r=rs[j];if(r===drag)continue;var m=String(Math.max(1,d));if(r.max!==m)r.max=m;r.value=String(t);}
            if(a&&!a.paused&&!a.ended)go();else tm=setTimeout(go,500);}
            var sched=0,tm=0;function go(){clearTimeout(tm);if(sched)return;sched=1;requestAnimationFrame(function(){sched=0;f();});}
            document.addEventListener('play',go,true);go();
        },

        // The player bar's spectrum (desktop only, not with reduced motion), drawn from the shared
        // graph's analyser. Installed once.
        visualizer() {
            if (window.__aetherViz || !sound.supported) return;
            window.__aetherViz = 1;
            const desktop = matchMedia('(min-width: 1025px) and (pointer: fine)');
            const still = matchMedia('(prefers-reduced-motion: reduce)');
            const playing = () => { const a = document.querySelector('audio'); return a && !a.paused && !a.ended ? a : null; };
            let data = null, frame = 0;
            const draw = () => {
                frame = 0;
                const c = document.querySelector('canvas[data-visualizer]');
                if (!c || !sound.an) return;
                if (!data) data = new Uint8Array(sound.an.frequencyBinCount);
                const w = c.clientWidth, h = c.clientHeight, dpr = window.devicePixelRatio || 1;
                if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
                    c.width = Math.round(w * dpr); c.height = Math.round(h * dpr);
                }
                const g = c.getContext('2d');
                g.setTransform(dpr, 0, 0, dpr, 0, 0);
                g.clearRect(0, 0, w, h);
                const a = playing();
                if (!a || !sound.wired.has(a)) return;
                sound.an.getByteFrequencyData(data);
                const bars = Math.max(24, Math.min(96, Math.floor(w / 14)));
                const gap = 3, bw = w / bars - gap;
                const grad = g.createLinearGradient(0, h, 0, 0);
                const color = getComputedStyle(c).color;
                grad.addColorStop(0, color); grad.addColorStop(1, 'transparent');
                g.fillStyle = grad;
                // Low bins are wide apart on a log scale: bars follow it up to ~16 kHz.
                const top = Math.floor(data.length * 0.75);
                for (let i = 0; i < bars; i++) {
                    const lo = Math.floor(Math.pow(top, i / bars)), hi = Math.max(lo + 1, Math.floor(Math.pow(top, (i + 1) / bars)));
                    let v = 0; for (let k = lo; k < hi; k++) v = Math.max(v, data[k]);
                    const bh = Math.max(2, (v / 255) * h);
                    g.fillRect(i * (bw + gap) + gap / 2, h - bh, bw, bh);
                }
                frame = requestAnimationFrame(draw);
            };
            sound.spectrum = () => desktop.matches && !still.matches;
            sound.kick = () => { if (!frame && sound.spectrum()) frame = requestAnimationFrame(draw); };
            sound.install();
        },

        // The profile's equalizer (D-418) as JSON (`aether_api_types::equalizer::Equalizer`), or
        // an empty string when signed out (flat). Applies at once; when it turns the equalizer on,
        // the current track is routed through it within the calling click.
        equalizer(json) {
            if (!sound.supported) return;
            try { sound.eq = json ? JSON.parse(json) : null; } catch (e) { sound.eq = null; }
            sound.install();
            sound.apply();
            if (sound.eq && sound.eq.enabled) sound.start();
        },

        registerWorker() {
            if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => {});
        },
        // Empties the cover cache `name` (keys without the token, audit F-7), then opens `url`.
        forgetCoversThenOpen(name, url) {
            (window.caches ? caches.delete(name) : Promise.resolve())
                .catch(() => {})
                .then(() => { window.location.replace(url); });
        },
    };
}
