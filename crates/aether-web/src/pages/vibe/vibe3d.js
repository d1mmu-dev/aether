// The vibe map's 3-D star field (upstream features/vibe/map, three.js), drawn with plain WebGL 2.
// Constant bridge code, evaluated once. Rust mounts a scene on a host element, pushes its state
// (lit, selected, playing) as JSON and hears pointer picks through the host's hidden input.
if (!window.aetherVibe3d) {
    const scenes = new Map();

    // ---- small vector/matrix helpers (column-major, as WebGL wants) ----
    const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    const scale = (a, k) => [a[0] * k, a[1] * k, a[2] * k];
    const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    const len = a => Math.hypot(a[0], a[1], a[2]);
    const norm = a => { const l = len(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
    const lerp3 = (a, b, k) => [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k];
    const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
    function perspective(fovy, aspect, near, far) {
        const f = 1 / Math.tan(fovy / 2), nf = 1 / (near - far);
        return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * nf, -1, 0, 0, 2 * far * near * nf, 0]);
    }
    function lookAt(eye, target, up) {
        const z = norm(sub(eye, target)), x = norm(cross(up, z)), y = cross(z, x);
        return new Float32Array([x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0,
            -dot(x, eye), -dot(y, eye), -dot(z, eye), 1]);
    }
    function mul(a, b) {
        const o = new Float32Array(16);
        for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
            let s = 0;
            for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
            o[c * 4 + r] = s;
        }
        return o;
    }

    // ---- constants (upstream values) ----
    const FIELD_RADIUS = 60;
    const STAR_SIZE_SCALE = 118, STAR_MIN_PX = 2.2, TRACK_MIN_PX = 4.5, STAR_MAX_PX = 96, DISC_EDGE = 0.36;
    const FOV = 40 * Math.PI / 180;
    const HOME_DIRECTION = norm([0, 0.42, 1]);
    const HOME_SHARE = 0.95;
    const DRAG_TOLERANCE_PX = 5, PICK_RADIUS_PX = 12, HOVER_DWELL_MS = 400, DOUBLE_CLICK_MS = 300;
    const PLAYING_EMPHASIS = 1.5, SELECTED_EMPHASIS = 1.7;
    const GAP = { hover: 4, selectedInner: 3, selectedOuter: 6.5, playing: 6.5 };
    const AMBER = [0xfc / 255, 0xa2 / 255, 0];
    const CAMERA_KEY = 'aether-web.vibe-camera';
    const SKY_STARS = 8000;
    const STAR_WHITE = [0xf3 / 255, 0xec / 255, 0xdd / 255];

    const toWorld = t => { const s = FIELD_RADIUS * 2; return [(t[1] - 0.5) * s, (t[3] - 0.5) * s, (t[2] - 0.5) * s]; };
    function hash01(i, salt) {
        let h = (i * 2654435761) ^ (salt * 40503);
        h = Math.imul(h ^ (h >>> 15), 2246822519);
        h = Math.imul(h ^ (h >>> 13), 3266489917);
        return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
    }
    function rng(seed) {
        let a = seed >>> 0;
        return () => {
            a = (a + 0x6d2b79f5) | 0;
            let t = Math.imul(a ^ (a >>> 15), 1 | a);
            t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
            return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
        };
    }
    const hex = h => [parseInt(h.slice(1, 3), 16) / 255, parseInt(h.slice(3, 5), 16) / 255, parseInt(h.slice(5, 7), 16) / 255];

    // ---- shaders: the upstream star shader, ported to GLSL ES 3.00 ----
    const STAR_VERT = `#version 300 es
uniform mat4 uView; uniform mat4 uProj;
uniform float uSizeScale, uPixelRatio, uTime, uMinPx, uReveal, uRevealFade, uFocusMood, uFocusMix, uZoom;
uniform vec3 uFocusColor;
in vec3 aPos; in vec3 aColor; in float aSize, aPhase, aTwAmp, aSpark, aEmph, aMood, aReveal;
out vec3 vColor; out float vTw, vEmph, vShow, vPx;
void main() {
  float focus = uFocusMix * step(abs(aMood - uFocusMood), 0.5) * step(-0.5, aMood);
  float lum = max(max(aColor.r, aColor.g), aColor.b);
  vec3 color = mix(aColor, uFocusColor * (0.55 + lum * 0.6), focus * 0.85);
  float settle = clamp((uReveal - aReveal) / (uRevealFade * 2.0), 0.0, 1.0);
  vColor = mix(vec3(1.0, 0.98, 0.94) * 1.4, color, settle);
  vShow = clamp((uReveal - aReveal) / uRevealFade, 0.0, 1.0);
  vEmph = aEmph;
  float sp = 0.35 + fract(aPhase * 0.1591) * 1.1;
  vTw = 1.0 - aTwAmp * (0.5 + 0.5 * sin(uTime * sp + aPhase));
  float spark = pow(max(0.0, sin(uTime * (0.25 + sp * 0.3) + aPhase * 4.0)), 60.0);
  vTw += spark * aSpark * 2.2;
  vec4 mv = uView * vec4(aPos, 1.0);
  gl_Position = uProj * mv;
  float depth = max(-mv.z, 0.001);
  float ps = aSize * uSizeScale * uPixelRatio * uZoom / depth;
  ps *= mix(0.8, 1.0, clamp(aEmph, 0.0, 1.0)) * max(1.0, aEmph) * (1.0 + focus * 0.25);
  gl_PointSize = clamp(ps, uMinPx, ${STAR_MAX_PX.toFixed(1)});
  vPx = gl_PointSize;
}`;
    const STAR_FRAG = `#version 300 es
precision highp float;
uniform float uOpacity;
in vec3 vColor; in float vTw, vEmph, vShow, vPx;
out vec4 outColor;
void main() {
  if (vShow <= 0.0) discard;
  vec2 d = gl_PointCoord - 0.5;
  float r = length(d) * 2.0;
  if (r > 1.0) discard;
  float edge = 2.0 / vPx;
  float core = 1.0 - smoothstep(${DISC_EDGE} - edge, ${DISC_EDGE} + edge, r);
  // A wider halo than upstream's: it stands in for the bloom pass.
  float halo = pow(max(0.0, 1.0 - r), 2.2) * 0.45;
  float a = min(1.0, core * 0.95 + halo);
  // three.js writes linear colour out as sRGB; so do we.
  vec3 c = pow(clamp(vColor * max(1.0, vEmph), 0.0, 1.0), vec3(1.0 / 2.2));
  outColor = vec4(c, a * uOpacity * clamp(vTw, 0.0, 3.0) * min(1.0, vEmph) * vShow);
}`;
    // A screen-facing ring around one star, `uRadius` CSS px from its centre.
    const RING_VERT = `#version 300 es
uniform mat4 uView; uniform mat4 uProj; uniform vec3 uAt; uniform float uSpan;
void main() { gl_Position = uProj * uView * vec4(uAt, 1.0); gl_PointSize = uSpan; }`;
    const RING_FRAG = `#version 300 es
precision highp float;
uniform float uSpan, uRadius, uWidth, uAlpha; uniform vec3 uColor;
out vec4 outColor;
void main() {
  float d = length(gl_PointCoord - 0.5) * uSpan;
  float a = 1.0 - smoothstep(uWidth * 0.5 - 0.5, uWidth * 0.5 + 0.75, abs(d - uRadius));
  if (a <= 0.0) discard;
  outColor = vec4(uColor, a * uAlpha);
}`;
    const LINE_VERT = `#version 300 es
uniform mat4 uView; uniform mat4 uProj; in vec3 aPos;
void main() { gl_Position = uProj * uView * vec4(aPos, 1.0); }`;
    const LINE_FRAG = `#version 300 es
precision highp float; uniform vec3 uColor; uniform float uAlpha; out vec4 outColor;
void main() { outColor = vec4(uColor, uAlpha); }`;

    function program(gl, vs, fs) {
        const make = (type, src) => {
            const s = gl.createShader(type);
            gl.shaderSource(s, src);
            gl.compileShader(s);
            if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
            return s;
        };
        const p = gl.createProgram();
        gl.attachShader(p, make(gl.VERTEX_SHADER, vs));
        gl.attachShader(p, make(gl.FRAGMENT_SHADER, fs));
        gl.linkProgram(p);
        if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
        const u = {};
        const n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS);
        for (let i = 0; i < n; i++) { const name = gl.getActiveUniform(p, i).name; u[name] = gl.getUniformLocation(p, name); }
        return { p, u };
    }

    // One point cloud: a VAO with the star attributes; `emph` stays writable.
    function cloud(gl, prog, attrs) {
        const vao = gl.createVertexArray();
        gl.bindVertexArray(vao);
        const buffers = {};
        for (const [name, [data, size, dynamic]] of Object.entries(attrs)) {
            const loc = gl.getAttribLocation(prog.p, name);
            const b = gl.createBuffer();
            gl.bindBuffer(gl.ARRAY_BUFFER, b);
            gl.bufferData(gl.ARRAY_BUFFER, data, dynamic ? gl.DYNAMIC_DRAW : gl.STATIC_DRAW);
            if (loc >= 0) { gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0); }
            buffers[name] = b;
        }
        gl.bindVertexArray(null);
        return { vao, buffers, count: attrs.aPos[0].length / 3 };
    }

    function buildField(tracks) {
        const n = tracks.length;
        const pos = new Float32Array(n * 3), col = new Float32Array(n * 3), size = new Float32Array(n);
        const phase = new Float32Array(n), amp = new Float32Array(n), spark = new Float32Array(n);
        const mood = new Float32Array(n), reveal = new Float32Array(n), emph = new Float32Array(n).fill(1);
        const index = new Map();
        const baseSize = clamp(5 / Math.pow(Math.max(n, 1), 0.12), 0.7, 2.4);
        let center = [0, 0, 0];
        for (let i = 0; i < n; i++) {
            const t = tracks[i];
            index.set(t[0], i);
            const w = toWorld(t);
            pos.set(w, i * 3);
            center = add(center, w);
            const notable = hash01(i, 7) < 0.11;
            const b = notable ? 0.7 + hash01(i, 4) * 0.3 : 0.16 + hash01(i, 4) * 0.24;
            col.set(scale(STAR_WHITE, b), i * 3);
            size[i] = notable ? 1.5 + hash01(i, 6) * 0.8 : 0.7 + hash01(i, 6) * 0.4;
            phase[i] = hash01(i, 1) * Math.PI * 2;
            amp[i] = 0.14 + hash01(i, 2) * 0.2;
            spark[i] = hash01(i, 3) < 0.02 ? 1 : 0;
            mood[i] = t[6];
        }
        if (n) center = scale(center, 1 / n);
        const dists = new Float32Array(n);
        for (let i = 0; i < n; i++) dists[i] = len(sub([pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]], center));
        const sorted = Float32Array.from(dists).sort();
        const radius = Math.max(8, n ? sorted[Math.floor((n - 1) * 0.9)] : FIELD_RADIUS);
        const maxDist = n ? sorted[n - 1] || 1 : 1;
        let revealDuration = 0;
        for (let i = 0; i < n; i++) {
            const angle = Math.atan2(pos[i * 3 + 2] - center[2], pos[i * 3] - center[0]);
            const sector = Math.min(7, Math.floor(((angle + Math.PI) / (Math.PI * 2)) * 8));
            reveal[i] = Math.max(0, sector * 0.15 + (dists[i] / maxDist) * 0.22 + (hash01(i, 5) - 0.5) * 0.16);
            revealDuration = Math.max(revealDuration, reveal[i] + 0.3);
        }
        return { n, pos, col, size, phase, amp, spark, mood, reveal, emph, index, center, radius, baseSize, revealDuration };
    }

    function buildSky() {
        const PALETTE = ['#f3ecdd', '#f3ecdd', '#efe6d2', '#f0c07a', '#e6b892', '#e79db0', '#b06fc8'].map(hex);
        const CLUMPS = [[-270, 66, -170], [300, -92, 150], [120, 150, -320]];
        const rand = rng(0x9e3d);
        const n = SKY_STARS;
        const pos = new Float32Array(n * 3), col = new Float32Array(n * 3), size = new Float32Array(n);
        const phase = new Float32Array(n), amp = new Float32Array(n), spark = new Float32Array(n);
        for (let i = 0; i < n; i++) {
            if (i % 11 === 0) {
                const k = CLUMPS[i % 3];
                pos.set([k[0] + (rand() - 0.5) * 74, k[1] + (rand() - 0.5) * 26, k[2] + (rand() - 0.5) * 74], i * 3);
            } else {
                const u = rand() * 2 - 1, th = rand() * Math.PI * 2, s = Math.sqrt(1 - u * u), r = 140 + rand() * 270;
                pos.set([Math.cos(th) * s * r, u * r * 0.6, Math.sin(th) * s * r], i * 3);
            }
            const c = PALETTE[Math.floor(rand() * PALETTE.length)];
            const bright = rand() < 0.06;
            col.set(scale(c, bright ? 0.9 + rand() * 0.5 : 0.12 + Math.pow(rand(), 2.4) * 0.5), i * 3);
            size[i] = bright ? 1.4 + rand() * 1.0 : 0.7 + rand() * 0.6;
            phase[i] = rand() * Math.PI * 2;
            amp[i] = 0.4 + rand() * 0.45;
            spark[i] = rand() < 0.04 ? 1 : 0;
        }
        return { n, pos, col, size, phase, amp, spark, emph: new Float32Array(n).fill(1), mood: new Float32Array(n).fill(-1), reveal: new Float32Array(n) };
    }

    function homeDistance(f, aspect) {
        const forward = scale(HOME_DIRECTION, -1);
        const right = norm(cross(forward, [0, 1, 0])), up = cross(right, forward);
        const across = new Float32Array(f.n), upward = new Float32Array(f.n), toward = new Float32Array(f.n);
        for (let i = 0; i < f.n; i++) {
            const o = sub([f.pos[i * 3], f.pos[i * 3 + 1], f.pos[i * 3 + 2]], f.center);
            across[i] = Math.abs(dot(o, right)); upward[i] = Math.abs(dot(o, up)); toward[i] = dot(o, HOME_DIRECTION);
        }
        const share = v => v.sort()[Math.floor((f.n - 1) * HOME_SHARE)] ?? 0;
        const halfUp = FOV / 2, halfAcross = Math.atan(Math.tan(halfUp) * aspect);
        return Math.max(0, share(toward)) + Math.max(share(across) / Math.tan(halfAcross), share(upward) / Math.tan(halfUp), f.radius);
    }

    const easeOutExpo = t => (t >= 1 ? 1 : 1 - Math.pow(2, -10 * t));
    const reducedMotion = () => window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

    function mount(hostId, inputId, data) {
        const host = document.getElementById(hostId);
        if (!host || scenes.has(hostId)) return false;
        const canvas = host.querySelector('canvas');
        const gl = canvas && canvas.getContext('webgl2', { antialias: true, alpha: true, premultipliedAlpha: false, powerPreference: 'high-performance' });
        if (!gl) return false;
        const { tracks, moods } = JSON.parse(data);
        const input = document.getElementById(inputId);
        const send = v => { if (input && input.isConnected) { input.value = v; input.dispatchEvent(new Event('input')); } };

        const stars = program(gl, STAR_VERT, STAR_FRAG);
        const ringProg = program(gl, RING_VERT, RING_FRAG);
        const lineProg = program(gl, LINE_VERT, LINE_FRAG);
        const f = buildField(tracks);
        const attrs = x => ({
            aPos: [x.pos, 3], aColor: [x.col, 3], aSize: [x.size, 1], aPhase: [x.phase, 1], aTwAmp: [x.amp, 1],
            aSpark: [x.spark, 1], aMood: [x.mood, 1], aReveal: [x.reveal, 1], aEmph: [x.emph, 1, x === f],
        });
        const field = cloud(gl, stars, attrs(f));
        const sky = cloud(gl, stars, attrs(buildSky()));
        const lineVao = gl.createVertexArray();
        const lineBuf = gl.createBuffer();
        gl.bindVertexArray(lineVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, lineBuf);
        const lineLoc = gl.getAttribLocation(lineProg.p, 'aPos');
        gl.enableVertexAttribArray(lineLoc);
        gl.vertexAttribPointer(lineLoc, 3, gl.FLOAT, false, 0, 0);
        gl.bindVertexArray(null);
        const ringVao = gl.createVertexArray();

        const chips = document.createElement('div');
        chips.setAttribute('aria-hidden', 'true');
        chips.style.cssText = 'position:absolute;inset:0;pointer-events:none;overflow:hidden';
        host.appendChild(chips);
        const chip = () => {
            const el = document.createElement('div');
            el.style.cssText = 'position:absolute;left:0;top:0;transform:translate(-50%,-140%);padding:3px 8px;border-radius:8px;'
                + 'background:rgba(8,5,14,0.78);border:1px solid rgba(255,255,255,0.14);color:#fff;font-size:11px;line-height:1.3;'
                + 'white-space:nowrap;max-width:16rem;overflow:hidden;text-overflow:ellipsis;display:none;backdrop-filter:blur(6px)';
            chips.appendChild(el);
            return el;
        };
        const selectedChip = chip(), hoverChip = chip();
        hoverChip.dataset.vibeHoverChip = 'true';
        selectedChip.dataset.vibeSelectedChip = 'true';

        const s = {
            gl, host, canvas, f, tracks, moods, send, chips, alive: true,
            state: { lit: [], ordered: false, selected: null, playing: null, focusMood: -1 },
            goal: new Float32Array(f.n).fill(1), settled: true, focusMix: 0,
            target: [...f.center], dist: 100, theta: 0, phi: 1.17, vel: { t: 0, p: 0 }, flight: null,
            width: 1, height: 1, ratio: 1, view: null, proj: null, start: null, hover: null, movingUntil: 0,
            lens: { now: [0, 0], goal: [0, 0] }, pointers: new Map(), down: null, multi: false, lastClick: { id: null, at: 0 }, pinch: null, frame: 0,
        };
        scenes.set(hostId, s);

        // ---- camera: an orbit around `target` at `dist`, angles theta (around y) and phi (from y) ----
        const eye = () => add(s.target, scale([Math.sin(s.phi) * Math.sin(s.theta), Math.cos(s.phi), Math.sin(s.phi) * Math.cos(s.theta)], s.dist));
        const setEye = (position, target) => {
            const o = sub(position, target);
            s.target = [...target];
            s.dist = len(o) || 1;
            s.phi = Math.acos(clamp(o[1] / s.dist, -1, 1));
            s.theta = Math.atan2(o[0], o[2]);
        };
        const minDist = f.baseSize * 3;
        const maxDist = () => Math.max(f.radius * 3.2, s.home.distance * 1.5);
        const fly = (position, target, duration) => {
            s.vel = { t: 0, p: 0 };
            s.flight = { fromPos: eye(), toPos: position, fromTarget: [...s.target], toTarget: target, t: 0, duration: reducedMotion() ? 0.001 : duration };
        };

        const resize = () => {
            const r = host.getBoundingClientRect();
            s.width = Math.max(1, r.width); s.height = Math.max(1, r.height);
            s.ratio = Math.min(window.devicePixelRatio || 1, 2);
            canvas.width = Math.round(s.width * s.ratio); canvas.height = Math.round(s.height * s.ratio);
            const aspect = s.width / s.height;
            const distance = homeDistance(f, aspect);
            s.home = { target: [...f.center], distance, position: add(f.center, scale(HOME_DIRECTION, distance)) };
        };
        resize();
        const observer = new ResizeObserver(() => { resize(); if (s.state && s.state.selected) keepClear(); });
        observer.observe(host);
        let saved = null;
        try {
            const raw = JSON.parse(sessionStorage.getItem(CAMERA_KEY) || 'null');
            if (raw && raw.p?.length === 3 && raw.t?.length === 3 && [...raw.p, ...raw.t].every(Number.isFinite)) saved = raw;
        } catch { /* storage unavailable */ }
        setEye(saved ? saved.p : s.home.position, saved ? saved.t : s.home.target);

        const matrices = () => {
            s.view = lookAt(eye(), s.target, [0, 1, 0]);
            s.proj = perspective(FOV, s.width / s.height, 0.1, 1200);
            // Lens shift in NDC: the orbit centre is drawn at (lens.x, lens.y) instead of the middle.
            s.proj[8] = -s.lens.now[0];
            s.proj[9] = -s.lens.now[1];
            s.vp = mul(s.proj, s.view);
        };
        // Canvas CSS px of world point p, or null behind the camera.
        const screenOfPoint = p => {
            const m = s.vp;
            const x = m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12];
            const y = m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13];
            const z = m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14];
            const w = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
            if (w <= 0) return null;
            const nz = z / w;
            if (nz < -1 || nz > 1) return null;
            return [((x / w + 1) / 2) * s.width, ((1 - y / w) / 2) * s.height, nz];
        };
        const starAt = i => [f.pos[i * 3], f.pos[i * 3 + 1], f.pos[i * 3 + 2]];
        // Close up, the music's stars grow faster than distance alone would make them (upstream keeps
        // world size, which leaves specks too small to aim at): in step with the zoom, up to 6x.
        const zoomBoost = () => clamp((s.home ? s.home.distance : s.dist) / s.dist, 1, 6);
        // CSS-px radius of star i's crisp disc as drawn now.
        const discPx = i => {
            const v = s.view, at = starAt(i);
            const depth = Math.max(-(v[2] * at[0] + v[6] * at[1] + v[10] * at[2] + v[14]), 0.001);
            const e = f.emph[i];
            const ps = clamp((f.size[i] * STAR_SIZE_SCALE * s.ratio * zoomBoost() * (0.8 + 0.2 * clamp(e, 0, 1)) * Math.max(1, e)) / depth, TRACK_MIN_PX * s.ratio, STAR_MAX_PX);
            return (ps / 2) * DISC_EDGE / s.ratio;
        };
        const pick = (x, y) => {
            matrices();
            let best = null, bestScore = Infinity;
            for (let i = 0; i < f.n; i++) {
                const p = screenOfPoint(starAt(i));
                if (!p) continue;
                const d = Math.hypot(p[0] - x, p[1] - y);
                if (d > PICK_RADIUS_PX && d > discPx(i) + 6) continue;
                const score = d + p[2] * 2;
                if (score < bestScore) { bestScore = score; best = i; }
            }
            return best === null ? null : tracks[best][0];
        };
        s.pick = pick;
        s.screenOf = id => {
            const i = f.index.get(id);
            if (i === undefined) return null;
            matrices();
            const p = screenOfPoint(starAt(i));
            if (!p) return null;
            const r = host.getBoundingClientRect();
            return [r.left + p[0], r.top + p[1]];
        };
        s.reset = () => fly(s.home.position, s.home.target, 1.2);
        s.debug = () => {
            matrices();
            // Median disc radius of the stars on screen, for tests.
            const discs = [];
            for (let i = 0; i < f.n; i++) {
                const p = screenOfPoint(starAt(i));
                if (p && p[0] > 0 && p[0] < s.width && p[1] > 0 && p[1] < s.height) discs.push(discPx(i));
            }
            discs.sort((a, b) => a - b);
            return { target: s.target, dist: s.dist, theta: s.theta, phi: s.phi, flying: !!s.flight, home: s.home, discPx: discs[discs.length >> 1] ?? 0 };
        };
        s.discOf = id => {
            const i = f.index.get(id);
            if (i === undefined) return null;
            matrices();
            return discPx(i);
        };
        s.flyTo = id => {
            const i = f.index.get(id);
            if (i === undefined) return;
            const star = starAt(i);
            const dir = norm(sub(eye(), s.target));
            const dist = Math.min(s.dist, f.radius * 0.55);
            fly(add(star, scale(dir, dist)), star, 1.1);
        };

        // A selected star becomes the orbit centre (owner request: turning moves around the selection, not the
        // cloud's middle). The camera turns to it where it stands; a lens shift (an off-centre projection) then
        // draws the centre in the middle of the part of the map no panel covers, so the star stays clear of the
        // side panel or the phone sheet without moving the camera off it. Waits out a double click first.
        let clearTimer = null;
        const lensGoal = () => {
            const side = document.getElementById('vibe-track-panel');
            const panel = side && side.getClientRects().length ? side : document.querySelector('[data-testid=vibe-sheet]');
            if (!s.state.selected || !panel) return [0, 0];
            const hr = host.getBoundingClientRect(), pr = panel.getBoundingClientRect();
            if (pr.width >= hr.width * 0.8) {
                const free = clamp(pr.top - hr.top, s.height * 0.25, s.height);
                return [0, 1 - free / s.height];
            }
            if (pr.left - hr.left < hr.width / 2) return [0, 0];
            const free = clamp(pr.left - hr.left, s.width * 0.3, s.width);
            return [free / s.width - 1, 0];
        };
        const keepClear = () => {
            clearTimeout(clearTimer);
            clearTimer = setTimeout(function check() {
                if (!s.alive) return;
                if (s.flight) { clearTimer = setTimeout(check, 120); return; }
                s.lens.goal = lensGoal();
                const i = s.state.selected === null ? undefined : f.index.get(s.state.selected);
                if (i === undefined) return;
                const star = starAt(i);
                if (len(sub(star, s.target)) < 1e-3) return;
                const e = eye();
                // Behind or right on top of the camera: step back along the current view instead.
                const toStar = sub(star, e);
                const ahead = dot(toStar, norm(sub(s.target, e))) > 0.5 && len(toStar) > minDist;
                fly(ahead ? e : add(star, scale(norm(sub(e, s.target)), s.dist)), star, 0.7);
            }, DOUBLE_CLICK_MS + 20);
        };

        s.update = json => {
            const next = JSON.parse(json);
            const selectedChanged = next.selected !== s.state.selected;
            s.state = next;
            const goal = s.goal;
            const lit = next.lit.map(id => f.index.get(id)).filter(i => i !== undefined);
            goal.fill(lit.length ? 0.12 : next.selected ? 0.6 : 1);
            for (const i of lit) goal[i] = 1.35;
            const playing = next.playing ? f.index.get(next.playing) : undefined;
            if (playing !== undefined) goal[playing] = Math.max(goal[playing], PLAYING_EMPHASIS);
            const selected = next.selected ? f.index.get(next.selected) : undefined;
            if (selected !== undefined) goal[selected] = SELECTED_EMPHASIS;
            s.settled = false;
            const line = next.ordered ? lit.flatMap(i => [...starAt(i)]) : [];
            s.lineCount = line.length / 3;
            gl.bindBuffer(gl.ARRAY_BUFFER, lineBuf);
            gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(line), gl.DYNAMIC_DRAW);
            s.focus = next.focusMood >= 0 ? moods[next.focusMood] : null;
            if (!s.pointers.size) host.style.cursor = next.picking ? 'crosshair' : s.hover ? 'pointer' : 'grab';
            host.dataset.litCount = String(lit.length);
            host.dataset.pathSteps = String(s.lineCount);
            host.dataset.selectedId = next.selected || '';
            host.dataset.playingId = next.playing || '';
            if (selectedChanged) { if (!next.selected) s.lens.goal = [0, 0]; keepClear(); }
        };

        // ---- pointer: orbit (left), pan (right or shift), wheel/pinch zoom, tap picks ----
        const local = e => { const r = host.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
        const pan = (dx, dy) => {
            matrices();
            const perPixel = (2 * s.dist * Math.tan(FOV / 2)) / s.height;
            const right = [s.view[0], s.view[4], s.view[8]], up = [s.view[1], s.view[5], s.view[9]];
            s.target = add(s.target, add(scale(right, -dx * perPixel), scale(up, dy * perPixel)));
        };
        const zoom = (factor, at) => {
            const before = s.dist;
            s.dist = clamp(s.dist * factor, minDist, maxDist());
            // Zoom toward the cursor: the point under it keeps its place.
            if (at) {
                const k = 1 - s.dist / before;
                const cx = (s.lens.now[0] + 1) / 2 * s.width, cy = (1 - s.lens.now[1]) / 2 * s.height;
                pan(-(at[0] - cx) * k * (before / s.dist), -(at[1] - cy) * k * (before / s.dist));
            }
        };
        let hoverTimer = null, lastMove = [0, 0];
        const clearHover = () => { clearTimeout(hoverTimer); hoverTimer = null; s.hover = null; };
        const onDown = e => {
            host.setPointerCapture?.(e.pointerId);
            s.pointers.set(e.pointerId, local(e));
            s.multi = s.pointers.size > 1;
            if (s.pointers.size === 1) s.down = { at: local(e), last: local(e), button: e.button, id: e.pointerId, pan: e.button === 2 || e.shiftKey };
            if (s.pointers.size === 2) {
                const [a, b] = [...s.pointers.values()];
                s.pinch = { d: Math.hypot(a[0] - b[0], a[1] - b[1]), mid: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2] };
            }
            s.flight = null;
            host.style.cursor = 'grabbing';
            clearHover();
        };
        const onMove = e => {
            const p = local(e);
            if (s.pointers.has(e.pointerId)) {
                s.pointers.set(e.pointerId, p);
                if (s.pointers.size === 2 && s.pinch) {
                    const [a, b] = [...s.pointers.values()];
                    const d = Math.hypot(a[0] - b[0], a[1] - b[1]), mid = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
                    if (d > 0) zoom(s.pinch.d / d, mid);
                    pan(mid[0] - s.pinch.mid[0], mid[1] - s.pinch.mid[1]);
                    s.pinch = { d, mid };
                } else if (s.down && s.down.id === e.pointerId && !s.multi) {
                    const dx = p[0] - s.down.last[0], dy = p[1] - s.down.last[1];
                    s.down.last = p;
                    if (s.down.pan) pan(dx, dy);
                    else {
                        const k = (2 * Math.PI * 0.55) / s.height;
                        s.vel = { t: -dx * k, p: -dy * k };
                    }
                }
                return;
            }
            if (e.pointerType !== 'mouse') return;
            const moved = Math.hypot(p[0] - lastMove[0], p[1] - lastMove[1]);
            lastMove = p;
            if (s.hover && pick(p[0], p[1]) !== s.hover) s.hover = null;
            if (moved < 1.5 && hoverTimer) return;
            clearTimeout(hoverTimer);
            hoverTimer = setTimeout(function settle() {
                if (!s.alive) return;
                if (s.flight || performance.now() < s.movingUntil) { hoverTimer = setTimeout(settle, 120); return; }
                hoverTimer = null;
                s.hover = pick(lastMove[0], lastMove[1]);
                host.style.cursor = s.state.picking ? 'crosshair' : s.hover ? 'pointer' : 'grab';
            }, HOVER_DWELL_MS);
        };
        const onUp = e => {
            s.pointers.delete(e.pointerId);
            if (s.pointers.size < 2) s.pinch = null;
            if (s.pointers.size === 0) host.style.cursor = s.state.picking ? 'crosshair' : 'grab';
            const down = s.down;
            if (!down || down.id !== e.pointerId) return;
            s.down = null;
            if (s.multi || e.type === 'pointercancel') return;
            const p = local(e);
            if (Math.hypot(p[0] - down.at[0], p[1] - down.at[1]) > DRAG_TOLERANCE_PX) return;
            if (down.button !== 0) return;
            s.vel = { t: 0, p: 0 };
            const id = pick(p[0], p[1]);
            if (!id) { send('background'); return; }
            const now = performance.now();
            const double = s.lastClick.id === id && now - s.lastClick.at < DOUBLE_CLICK_MS;
            s.lastClick = { id: double ? null : id, at: now };
            send((double ? 'play:' : 'click:') + id);
        };
        const onWheel = e => {
            e.preventDefault();
            s.flight = null;
            zoom(Math.pow(0.95, -e.deltaY / 40 * 0.9), local(e));
        };
        const onLeave = () => { clearHover(); };
        const prevent = e => e.preventDefault();
        host.addEventListener('pointerdown', onDown);
        host.addEventListener('pointermove', onMove);
        host.addEventListener('pointerup', onUp);
        host.addEventListener('pointercancel', onUp);
        host.addEventListener('pointerleave', onLeave);
        host.addEventListener('wheel', onWheel, { passive: false });
        host.addEventListener('contextmenu', prevent);
        s.detach = () => {
            observer.disconnect();
            clearTimeout(hoverTimer); clearTimeout(clearTimer);
            for (const [t, h] of [['pointerdown', onDown], ['pointermove', onMove], ['pointerup', onUp], ['pointercancel', onUp], ['pointerleave', onLeave], ['wheel', onWheel], ['contextmenu', prevent]]) host.removeEventListener(t, h);
            chips.remove();
            gl.getExtension('WEBGL_lose_context')?.loseContext();
        };

        // ---- frame ----
        let lastT = performance.now(), lastPose = '', lastSave = '';
        const placeChip = (el, id, html) => {
            const i = id === null ? undefined : f.index.get(id);
            const p = i === undefined ? null : screenOfPoint(starAt(i));
            if (!p) { el.style.display = 'none'; return; }
            if (el.dataset.id !== id) { el.dataset.id = id; el.replaceChildren(...html(tracks[i])); }
            el.style.display = 'block';
            el.style.left = p[0] + 'px';
            el.style.top = p[1] + 'px';
        };
        const text = (t, style) => { const el = document.createElement('div'); el.textContent = t; if (style) el.style.cssText = style; return el; };
        const ring = (id, gap, color, alpha, width, swell) => {
            const i = id === null || id === undefined ? undefined : f.index.get(id);
            if (i === undefined) return;
            const at = starAt(i);
            const radius = (discPx(i) + gap) * s.ratio * swell;
            const span = Math.ceil((radius + width * s.ratio + 2) * 2);
            gl.uniform3fv(ringProg.u.uAt, at);
            gl.uniform1f(ringProg.u.uSpan, span);
            gl.uniform1f(ringProg.u.uRadius, radius);
            gl.uniform1f(ringProg.u.uWidth, width * s.ratio);
            gl.uniform1f(ringProg.u.uAlpha, alpha);
            gl.uniform3fv(ringProg.u.uColor, color);
            gl.drawArrays(gl.POINTS, 0, 1);
        };
        const frame = now => {
            if (!s.alive) return;
            requestAnimationFrame(frame);
            const dt = Math.min(0.1, (now - lastT) / 1000);
            lastT = now;
            const still = reducedMotion();
            if (s.start === null) s.start = now;
            const time = (now - s.start) / 1000;

            if (s.flight) {
                const fl = s.flight;
                fl.t = Math.min(1, fl.t + dt / fl.duration);
                const k = easeOutExpo(fl.t);
                setEye(lerp3(fl.fromPos, fl.toPos, k), lerp3(fl.fromTarget, fl.toTarget, k));
                if (fl.t >= 1) s.flight = null;
            } else if (Math.abs(s.vel.t) + Math.abs(s.vel.p) > 1e-5) {
                s.theta += s.vel.t; s.phi = clamp(s.phi + s.vel.p, 0.05, Math.PI - 0.05);
                // Damping as OrbitControls (0.08 per frame at 60 fps); a held drag keeps feeding it.
                const keep = s.down ? 0 : Math.pow(1 - 0.08, dt * 60);
                s.vel = { t: s.vel.t * keep, p: s.vel.p * keep };
            }
            // Keep the orbit centre inside the cloud (a selected star may sit outside it: it is the centre then).
            const off = sub(s.target, f.center);
            if (!s.state.selected && len(off) > f.radius * 1.3) s.target = add(f.center, scale(norm(off), f.radius * 1.3));
            const lk = still ? 1 : Math.min(1, dt * 6);
            s.lens.now = [s.lens.now[0] + (s.lens.goal[0] - s.lens.now[0]) * lk, s.lens.now[1] + (s.lens.goal[1] - s.lens.now[1]) * lk];
            s.dist = clamp(s.dist, minDist, maxDist());

            matrices();
            const pose = s.view.join(',');
            if (pose !== lastPose) { s.movingUntil = now + 150; lastPose = pose; }
            if (!s.settled) {
                let settled = true;
                const step = still ? 1 : Math.min(1, dt * 7);
                for (let i = 0; i < f.n; i++) {
                    const d = s.goal[i] - f.emph[i];
                    if (Math.abs(d) > 0.003) { f.emph[i] += d * step; settled = false; } else f.emph[i] = s.goal[i];
                }
                s.settled = settled;
                gl.bindBuffer(gl.ARRAY_BUFFER, field.buffers.aEmph);
                gl.bufferSubData(gl.ARRAY_BUFFER, 0, f.emph);
            }
            s.focusMix += ((s.focus ? 1 : 0) - s.focusMix) * Math.min(1, dt * 8);

            gl.viewport(0, 0, canvas.width, canvas.height);
            gl.clearColor(0, 0, 0, 0);
            gl.clear(gl.COLOR_BUFFER_BIT);
            gl.disable(gl.DEPTH_TEST);
            gl.enable(gl.BLEND);
            gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);

            gl.useProgram(stars.p);
            const u = stars.u;
            gl.uniformMatrix4fv(u.uView, false, s.view);
            gl.uniformMatrix4fv(u.uProj, false, s.proj);
            gl.uniform1f(u.uSizeScale, STAR_SIZE_SCALE);
            gl.uniform1f(u.uPixelRatio, s.ratio);
            gl.uniform1f(u.uTime, still ? 0 : time);
            gl.uniform1f(u.uMinPx, STAR_MIN_PX);
            gl.uniform1f(u.uOpacity, 0.9);
            gl.uniform1f(u.uFocusMood, s.focus ? s.state.focusMood : -1);
            gl.uniform1f(u.uFocusMix, s.focusMix);
            gl.uniform3fv(u.uFocusColor, s.focus ? s.focus.map(c => c / 255) : [1, 1, 1]);
            gl.uniform1f(u.uReveal, still ? 1e6 : time);
            gl.uniform1f(u.uRevealFade, 0.9);
            gl.uniform1f(u.uZoom, 1);
            gl.bindVertexArray(sky.vao);
            gl.drawArrays(gl.POINTS, 0, sky.count);
            if (s.lineCount > 1) {
                gl.useProgram(lineProg.p);
                gl.uniformMatrix4fv(lineProg.u.uView, false, s.view);
                gl.uniformMatrix4fv(lineProg.u.uProj, false, s.proj);
                gl.uniform3fv(lineProg.u.uColor, AMBER);
                gl.uniform1f(lineProg.u.uAlpha, 0.55);
                gl.bindVertexArray(lineVao);
                gl.drawArrays(gl.LINE_STRIP, 0, s.lineCount);
                gl.useProgram(stars.p);
            }
            gl.uniform1f(u.uRevealFade, 0.3);
            // Without upstream's bloom pass the music's stars need a larger floor to read as a cloud.
            gl.uniform1f(u.uMinPx, TRACK_MIN_PX * s.ratio);
            gl.uniform1f(u.uZoom, zoomBoost());
            gl.bindVertexArray(field.vao);
            gl.drawArrays(gl.POINTS, 0, field.count);

            gl.useProgram(ringProg.p);
            gl.uniformMatrix4fv(ringProg.u.uView, false, s.view);
            gl.uniformMatrix4fv(ringProg.u.uProj, false, s.proj);
            gl.bindVertexArray(ringVao);
            const sel = s.state.selected, playing = s.state.playing;
            if (playing && playing !== sel) ring(playing, GAP.playing, AMBER, 0.75, 1.25, still ? 1 : 1 + Math.sin(time * 2.4) * 0.08);
            if (sel) { ring(sel, GAP.selectedInner, [1, 1, 1], 0.8, 1, 1); ring(sel, GAP.selectedOuter, AMBER, 0.7, 1.25, 1); }
            if (s.hover && s.hover !== sel) ring(s.hover, GAP.hover, hex('#e8d6ad'), 0.55, 1, 1);
            gl.bindVertexArray(null);

            placeChip(selectedChip, sel && sel !== s.hover ? sel : null, t => [text(t[4])]);
            placeChip(hoverChip, s.hover, t => [text(t[4]), text(t[5], 'color:rgba(255,255,255,0.6)')]);

            // The free part of the map follows the panel (the phone sheet moves between stops).
            if (s.frame % 15 === 0 && s.state.selected) s.lens.goal = lensGoal();
            if (++s.frame % 15 === 0 && !s.flight) {
                const save = JSON.stringify({ p: eye(), t: s.target });
                if (save !== lastSave) { lastSave = save; try { sessionStorage.setItem(CAMERA_KEY, save); } catch { /* storage unavailable */ } }
            }
            host.dataset.frames = String(s.frame);
        };
        const pending = window.aetherVibe3d.pending.get(hostId);
        window.aetherVibe3d.pending.delete(hostId);
        if (pending) s.update(pending);
        requestAnimationFrame(frame);
        host.dataset.ready = 'true';
        return true;
    }

    // The phone sheet's handle (upstream VibePanelSheet): a drag moves the sheet directly, once per frame;
    // on release a flick goes on in its direction, a slow release falls to the nearest stop, and the
    // stop's name goes back to Rust through the hidden input.
    function sheet(handleId, sheetId, inputId, tries = 0) {
        const handle = document.getElementById(handleId), el = document.getElementById(sheetId);
        if (!handle || !el) {
            if (tries < 60) requestAnimationFrame(() => sheet(handleId, sheetId, inputId, tries + 1));
            return;
        }
        if (handle.dataset.bound) return;
        handle.dataset.bound = 'true';
        const SETTLE = 'height 340ms cubic-bezier(0.32, 0.72, 0, 1)';
        let drag = null, frame = 0;
        const stops = () => {
            const full = el.parentElement.getBoundingClientRect().height;
            const peek = parseFloat(getComputedStyle(el.parentElement).getPropertyValue('--vibe-sheet-peek')) || 88;
            return { peek, half: Math.max(peek, Math.round(full * 0.56)), full };
        };
        handle.addEventListener('pointerdown', e => {
            handle.setPointerCapture(e.pointerId);
            const start = el.getBoundingClientRect().height;
            drag = { y: e.clientY, start, h: start, moved: false, samples: [{ t: e.timeStamp, h: start }] };
            el.style.transition = 'none';
            el.style.height = start + 'px';
        });
        handle.addEventListener('pointermove', e => {
            if (!drag) return;
            const st = stops();
            const raw = drag.start - (e.clientY - drag.y);
            let next = raw;
            if (raw > st.full) next = st.full + (raw - st.full) * 0.25;
            else if (raw < st.peek) next = st.peek - (st.peek - raw) * 0.25;
            if (Math.abs(e.clientY - drag.y) > 5) drag.moved = true;
            drag.h = next;
            drag.samples.push({ t: e.timeStamp, h: next });
            if (drag.samples.length > 10) drag.samples.shift();
            if (!frame) frame = requestAnimationFrame(() => { frame = 0; if (drag) el.style.height = drag.h + 'px'; });
        });
        const up = e => {
            const d = drag;
            drag = null;
            if (!d) return;
            cancelAnimationFrame(frame); frame = 0;
            el.style.transition = SETTLE;
            // A tap toggles: peek opens to half, otherwise one stop down (Rust sets the height).
            if (!d.moved) {
                const now = el.dataset.snap;
                const target = now === 'peek' ? 'half' : now === 'full' ? 'half' : 'peek';
                el.style.height = { peek: 'var(--vibe-sheet-peek)', half: '56%', full: '100%' }[target];
                const input = document.getElementById(inputId);
                if (input) { input.value = target; input.dispatchEvent(new Event('input')); }
                return;
            }
            const st = stops();
            const last = d.samples[d.samples.length - 1];
            const first = d.samples.find(s => last.t - s.t <= 110) ?? d.samples[0];
            const velocity = (last.h - first.h) / Math.max(1, last.t - first.t);
            const order = ['peek', 'half', 'full'];
            let target;
            if (Math.abs(velocity) > 0.45) {
                const opening = velocity > 0;
                const c = order.filter(p => (opening ? st[p] > d.h + 1 : st[p] < d.h - 1));
                target = opening ? c[0] ?? 'full' : c[c.length - 1] ?? 'peek';
            } else {
                target = order.slice().sort((a, b) => Math.abs(st[a] - d.h) - Math.abs(st[b] - d.h))[0];
            }
            el.style.height = { peek: 'var(--vibe-sheet-peek)', half: '56%', full: '100%' }[target];
            const input = document.getElementById(inputId);
            if (input) { input.value = target; input.dispatchEvent(new Event('input')); }
        };
        handle.addEventListener('pointerup', up);
        handle.addEventListener('pointercancel', up);
    }

    window.aetherVibe3d = {
        sheet,
        // The host may not be in the document yet when Rust asks: retry for a few frames.
        mount(hostId, inputId, data, tries = 0) {
            if (!document.getElementById(hostId)) {
                if (tries < 60) requestAnimationFrame(() => window.aetherVibe3d.mount(hostId, inputId, data, tries + 1));
                return true;
            }
            let ok = false;
            try { ok = mount(hostId, inputId, data); } catch (e) { console.error('vibe map', e); ok = false; }
            if (!ok) { const input = document.getElementById(inputId); if (input) { input.value = 'unsupported'; input.dispatchEvent(new Event('input')); } }
            return ok;
        },
        update(hostId, json) {
            const s = scenes.get(hostId);
            if (s) s.update(json); else window.aetherVibe3d.pending.set(hostId, json);
        },
        pending: new Map(),
        flyTo(hostId, id) { scenes.get(hostId)?.flyTo(id); },
        reset(hostId) { scenes.get(hostId)?.reset(); },
        dispose(hostId) {
            const s = scenes.get(hostId);
            if (!s) return;
            s.alive = false;
            s.detach();
            scenes.delete(hostId);
        },
        // For tests and tools: a track's position on screen (client px), or null when off camera.
        screenOf(hostId, id) { return scenes.get(hostId)?.screenOf(id) ?? null; },
        debug(hostId) { return scenes.get(hostId)?.debug() ?? null; },
        discOf(hostId, id) { return scenes.get(hostId)?.discOf(id) ?? null; },
    };
}
