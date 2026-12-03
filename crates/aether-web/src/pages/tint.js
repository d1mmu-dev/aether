// Upstream `useImageColor` + `HeroBackdrop` tints: the cover's palette, worked out once per image in the
// browser and kept in localStorage (`color_cache_<url>`, at most 500, the oldest fifth dropped when full).
// Any element with `data-tint-src` gets the palette as CSS variables; the page's markup only reads them:
//   --hero-tint  the hero backdrop gradient (over the blurred cover, or bare without one)
//   --page-tint  the faint wash under an album's hero
// `data-tint-kind` is `music` or `spoken`; `data-tint-bare` marks a hero without an image.
// The element's `data-tint` becomes `ready` (palette from the cover) or `placeholder` (the cover could not
// be read). The token query parameter is not part of the cache key: it changes with each sign-in.
(function () {
    if (window.aetherTint) return;
    var PLACEHOLDER = {
        vibrant: "#1db954", darkVibrant: "#121212", lightVibrant: "#181818",
        muted: "#535353", darkMuted: "#121212", lightMuted: "#b3b3b3",
    };
    var MAX_CACHE = 500;

    function saturation(r, g, b) {
        var max = Math.max(r, g, b), min = Math.min(r, g, b);
        return max === 0 ? 0 : (max - min) / max;
    }
    function hex(r, g, b) {
        return "#" + [r, g, b].map(function (x) { var h = x.toString(16); return h.length === 1 ? "0" + h : h; }).join("");
    }

    // A straight port of upstream `extractColorsFromImage`'s pixel pass.
    function palette(pixels) {
        var map = new Map();
        for (var i = 0; i < pixels.length; i += 4) {
            var r = pixels[i], g = pixels[i + 1], b = pixels[i + 2], a = pixels[i + 3];
            if (a < 125) continue;
            var brightness = (r + g + b) / 3;
            if (brightness < 15 || brightness > 240) continue;
            var s = saturation(r, g, b);
            var key = (Math.floor(r / 15) * 15) + "," + (Math.floor(g / 15) * 15) + "," + (Math.floor(b / 15) * 15);
            var e = map.get(key);
            if (e) { e.count += 1; e.saturation = Math.max(e.saturation, s); }
            else map.set(key, { count: 1, saturation: s });
        }
        var sorted = Array.from(map.entries())
            .sort(function (x, y) {
                return y[1].count * (1 + y[1].saturation * 2) - x[1].count * (1 + x[1].saturation * 2);
            })
            .map(function (e) { var c = e[0].split(",").map(Number); return { r: c[0], g: c[1], b: c[2] }; });
        if (sorted.length === 0) return PLACEHOLDER;
        var vib = sorted.reduce(function (p, c) { return saturation(c.r, c.g, c.b) > saturation(p.r, p.g, p.b) ? c : p; });
        var vb = (vib.r + vib.g + vib.b) / 3;
        var boost = vb < 30 ? 10 : vb < 60 ? 5 : vb < 100 ? 3 : vb < 140 ? 2 : 1.3;
        var bv = { r: Math.min(255, Math.floor(vib.r * boost)), g: Math.min(255, Math.floor(vib.g * boost)), b: Math.min(255, Math.floor(vib.b * boost)) };
        var bb = (bv.r + bv.g + bv.b) / 3;
        if (bb < 80) {
            var add = 80 - bb;
            bv = { r: Math.min(255, bv.r + add), g: Math.min(255, bv.g + add), b: Math.min(255, bv.b + add) };
        }
        var muted = sorted.reduce(function (p, c) { return saturation(c.r, c.g, c.b) < saturation(p.r, p.g, p.b) ? c : p; });
        var f = Math.floor;
        return {
            vibrant: hex(f(bv.r), f(bv.g), f(bv.b)),
            darkVibrant: hex(f(vib.r * 0.6), f(vib.g * 0.6), f(vib.b * 0.6)),
            lightVibrant: hex(Math.min(255, f(bv.r * 1.2)), Math.min(255, f(bv.g * 1.2)), Math.min(255, f(bv.b * 1.2))),
            muted: hex(muted.r, muted.g, muted.b),
            darkMuted: hex(f(muted.r * 0.4), f(muted.g * 0.4), f(muted.b * 0.4)),
            lightMuted: hex(Math.min(255, f(muted.r * 1.5)), Math.min(255, f(muted.g * 1.5)), Math.min(255, f(muted.b * 1.5))),
        };
    }

    function cacheKey(src) {
        var u = new URL(src, location.href);
        u.searchParams.delete("token");
        return "color_cache_" + u.pathname + u.search;
    }
    function cached(key) {
        try { var v = localStorage.getItem(key); return v ? JSON.parse(v) : null; } catch (e) { return null; }
    }
    function store(key, p) {
        try {
            var keys = Object.keys(localStorage).filter(function (k) { return k.indexOf("color_cache_") === 0; });
            if (keys.length >= MAX_CACHE) keys.slice(0, Math.ceil(MAX_CACHE * 0.2)).forEach(function (k) { localStorage.removeItem(k); });
            localStorage.setItem(key, JSON.stringify(p));
        } catch (e) { /* storage unavailable */ }
    }

    var pending = new Map();
    function extract(src) {
        var key = cacheKey(src);
        var hit = cached(key);
        if (hit) return Promise.resolve({ palette: hit, from: "ready" });
        if (pending.has(key)) return pending.get(key);
        var job = new Promise(function (resolve) {
            var img = new Image();
            img.crossOrigin = "anonymous";
            img.onload = function () {
                try {
                    var canvas = document.createElement("canvas");
                    var ctx = canvas.getContext("2d");
                    canvas.width = Math.max(1, Math.floor(img.width * 0.1));
                    canvas.height = Math.max(1, Math.floor(img.height * 0.1));
                    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
                    var p = palette(ctx.getImageData(0, 0, canvas.width, canvas.height).data);
                    store(key, p);
                    resolve({ palette: p, from: "ready" });
                } catch (e) { resolve({ palette: PLACEHOLDER, from: "placeholder" }); }
            };
            img.onerror = function () { resolve({ palette: PLACEHOLDER, from: "placeholder" }); };
            img.src = src;
        });
        pending.set(key, job);
        job.then(function () { pending.delete(key); });
        return job;
    }

    var TINTS = {
        music: {
            over: function (c) { return "linear-gradient(to bottom, " + c.vibrant + "30 0%, " + c.darkVibrant + "60 50%, " + c.darkMuted + "90 85%, var(--bg-primary, #0a0a0a) 100%)"; },
            bare: function (c) { return "linear-gradient(to bottom, " + c.vibrant + "40 0%, " + c.darkVibrant + "80 50%, var(--bg-primary, #0a0a0a) 100%)"; },
        },
        spoken: {
            over: function (c) { return "linear-gradient(to bottom, " + c.vibrant + "28 0%, " + c.darkVibrant + "55 50%, " + c.darkMuted + "90 85%, var(--bg-primary, #0a0a0a) 100%)"; },
            bare: function (c) { return "linear-gradient(to bottom, " + c.vibrant + "30 0%, " + c.darkVibrant + "60 50%, var(--bg-primary, #0a0a0a) 100%)"; },
        },
    };

    function apply(el) {
        var src = el.getAttribute("data-tint-src");
        if (!src || el.getAttribute("data-tint-for") === src) return;
        el.setAttribute("data-tint-for", src);
        el.setAttribute("data-tint", "loading");
        extract(src).then(function (r) {
            if (el.getAttribute("data-tint-for") !== src) return;
            var t = TINTS[el.getAttribute("data-tint-kind")] || TINTS.music;
            var c = r.palette;
            el.style.setProperty("--hero-tint", el.hasAttribute("data-tint-bare") ? t.bare(c) : t.over(c));
            el.style.setProperty("--page-tint", "linear-gradient(180deg, " + c.vibrant + "15 0%, " + c.darkVibrant + "08 50%, transparent 100%)");
            el.setAttribute("data-tint-vibrant", c.vibrant);
            el.setAttribute("data-tint", r.from);
        });
    }
    function scan(root) {
        if (root.nodeType !== 1) return;
        if (root.hasAttribute("data-tint-src")) apply(root);
        root.querySelectorAll("[data-tint-src]").forEach(apply);
    }

    window.aetherTint = { palette: palette, cacheKey: cacheKey };
    scan(document.documentElement);
    new MutationObserver(function (records) {
        records.forEach(function (rec) {
            if (rec.type === "attributes") scan(rec.target);
            else rec.addedNodes.forEach(scan);
        });
    }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-tint-src"] });
})();
