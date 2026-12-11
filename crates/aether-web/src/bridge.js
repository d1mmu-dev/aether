// Constant bridge code for aether-web, served with the other page scripts as `/aether.js`, so the
// page needs no `eval` and the CSP no 'unsafe-eval'. Rust passes values as arguments only, never
// as code (`crate::ui::bridge`).
if (!window.aether) {
    const visible = (e) => e.getClientRects().length > 0;
    const lyricsPanel = () => document.querySelector('[data-testid=lyrics-panel]');
    const mediaSession = () => 'mediaSession' in navigator && typeof MediaMetadata !== 'undefined';

    window.aether = {
        // Focus: the first existing element among `ids`.
        focusFirst(ids, preventScroll) {
            for (const id of ids) {
                const e = document.getElementById(id);
                if (e) { e.focus({ preventScroll: preventScroll === true }); return; }
            }
        },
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

        // The player bar's spectrum (desktop only, not with reduced motion). The `<audio>` is
        // routed through Web Audio only after a click or key: an element wired to a context the
        // browser keeps suspended would play silently (a reload that plays on by itself stays
        // unwired until the next click). Installed once.
        visualizer() {
            if (window.__aetherViz) return;
            window.__aetherViz = 1;
            const desktop = matchMedia('(min-width: 1025px) and (pointer: fine)');
            const still = matchMedia('(prefers-reduced-motion: reduce)');
            const Ctx = window.AudioContext || window.webkitAudioContext;
            if (!Ctx) return;
            let ctx = null, an = null, data = null, frame = 0;
            const wired = new WeakSet();
            const playing = () => { const a = document.querySelector('audio'); return a && !a.paused && !a.ended ? a : null; };
            const wire = () => {
                const a = document.querySelector('audio');
                if (!ctx || ctx.state !== 'running' || !a || wired.has(a)) return;
                try { ctx.createMediaElementSource(a).connect(an); wired.add(a); } catch (e) { /* already wired */ }
            };
            const draw = () => {
                frame = 0;
                const c = document.querySelector('canvas[data-visualizer]');
                if (!c || !an) return;
                const w = c.clientWidth, h = c.clientHeight, dpr = window.devicePixelRatio || 1;
                if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
                    c.width = Math.round(w * dpr); c.height = Math.round(h * dpr);
                }
                const g = c.getContext('2d');
                g.setTransform(dpr, 0, 0, dpr, 0, 0);
                g.clearRect(0, 0, w, h);
                const a = playing();
                if (!a || !wired.has(a)) return;
                an.getByteFrequencyData(data);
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
            const kick = () => { if (!frame) frame = requestAnimationFrame(draw); };
            const start = () => {
                if (!desktop.matches || still.matches) return;
                if (!ctx) {
                    ctx = new Ctx();
                    an = ctx.createAnalyser();
                    an.fftSize = 512;
                    an.smoothingTimeConstant = 0.78;
                    an.connect(ctx.destination);
                    data = new Uint8Array(an.frequencyBinCount);
                }
                const go = () => { wire(); kick(); };
                if (ctx.state === 'suspended') ctx.resume().then(go, () => {}); else go();
            };
            document.addEventListener('pointerdown', start, true);
            document.addEventListener('keydown', start, true);
            document.addEventListener('play', () => { wire(); kick(); }, true);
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
