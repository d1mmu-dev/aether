// Strict smoke over every aether-web page (M10 S18, M-PROF Task 16 Step 2 on aether-web): a real headless Chromium
// opens each page at desktop and phone size, signed in as the admin's main profile and then as a Kids profile the
// run creates (and deletes), and fails on any page exception, console error, failed request, 4xx/5xx response,
// horizontal scroll or "not found" page. Read-only apart from that profile.
//   CHROME=/path/to/chrome ADMIN_USER=admin ADMIN_PASS=... BASE=http://127.0.0.1:3030 [OUT=dir] node tools/smoke-aether-web.mjs
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const CHROME = process.env.CHROME || 'chromium';
const BASE = process.env.BASE || 'http://127.0.0.1:3030';
const PORT = process.env.DEBUG_PORT || '9345';
const OUT = process.env.OUT;
const chrome = spawn(CHROME, ['--headless=new', '--no-sandbox', '--disable-extensions', '--mute-audio',
  '--remote-debugging-port=' + PORT, '--window-size=1400,1000',
  '--user-data-dir=' + fs.mkdtempSync(path.join(os.tmpdir(), 'aether-smoke-')), 'about:blank'], { stdio: 'ignore' });
process.on('exit', () => chrome.kill('SIGKILL'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const api = async (token, p, init = {}) => {
  const r = await fetch(BASE + p, { ...init, headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: 'Bearer ' + token } : {}) } });
  if (!r.ok) throw new Error(`${init.method || 'GET'} ${p}: ${r.status}`);
  return r.status === 204 ? null : r.json();
};
const list = (v, key) => (Array.isArray(v) ? v : v?.[key] || []);

let url;
for (let i = 0; i < 50 && !url; i++) {
  try { url = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find((t) => t.type === 'page')?.webSocketDebuggerUrl; } catch {}
  if (!url) await sleep(200);
}
const ws = new WebSocket(url);
await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
let id = 0; const pending = new Map(); const issues = []; let current = '';
const send = (method, params = {}) => new Promise((res, rej) => {
  const i = ++id; const t = setTimeout(() => { pending.delete(i); rej(new Error('CDP ' + method)); }, 15000);
  pending.set(i, { res, t }); ws.send(JSON.stringify({ id: i, method, params }));
});
ws.onmessage = (e) => {
  const d = JSON.parse(e.data);
  if (d.id && pending.has(d.id)) { const p = pending.get(d.id); pending.delete(d.id); clearTimeout(p.t); p.res(d); return; }
  const p = d.params;
  if (d.method === 'Runtime.exceptionThrown') issues.push({ page: current, kind: 'exception', text: p.exceptionDetails.exception?.description || p.exceptionDetails.text });
  else if (d.method === 'Runtime.consoleAPICalled' && p.type === 'error') issues.push({ page: current, kind: 'console.error', text: p.args.map((a) => a.value ?? a.description ?? '').join(' ') });
  else if (d.method === 'Log.entryAdded' && p.entry.level === 'error') issues.push({ page: current, kind: 'log', text: `${p.entry.text} ${p.entry.url || ''}` });
  else if (d.method === 'Network.responseReceived' && p.response.status >= 400) issues.push({ page: current, kind: 'http', text: `${p.response.status} ${p.response.url}` });
  else if (d.method === 'Network.loadingFailed' && !p.canceled && p.errorText !== 'net::ERR_ABORTED') issues.push({ page: current, kind: 'request', text: p.errorText });
};
const ev = async (e) => (await send('Runtime.evaluate', { expression: e, returnByValue: true, awaitPromise: true })).result?.result?.value;
const wait = async (e, n = 100) => { for (let i = 0; i < n; i++) { if (await ev(e)) return true; await sleep(100); } return false; };
await send('Page.enable'); await send('Runtime.enable'); await send('Network.enable'); await send('Log.enable');

const visit = async (who, pages) => {
  for (const [vp, metrics] of [['desktop', { width: 1400, height: 1000, deviceScaleFactor: 1, mobile: false }], ['phone', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }]]) {
    await send('Emulation.setDeviceMetricsOverride', metrics);
    for (const p of pages) {
      current = `${who} ${vp} ${p}`;
      await send('Page.navigate', { url: BASE + p });
      await sleep(300);
      await wait("document.readyState==='complete'");
      await sleep(1500);
      if (await ev('document.documentElement.scrollWidth>innerWidth+1')) issues.push({ page: current, kind: 'layout', text: 'horizontal scroll' });
      // D-389: a media URL carries a stream token, never the session's access token.
      const leaked = await ev(`(()=>{const s=JSON.parse(localStorage.getItem('aether-web.session')||'null')?.token;const urls=[...document.querySelectorAll('img[src],audio[src],source[src]')].map(e=>e.src);return s?urls.filter(u=>u.includes(encodeURIComponent(s))||u.includes(s)).length:0})()`);
      if (leaked) issues.push({ page: current, kind: 'token', text: `${leaked} media URL(s) carry the access token` });
      if (await ev("/\\b404\\b|not found|nie znaleziono/i.test((document.querySelector('main')?.innerText||'').slice(0,300))")) issues.push({ page: current, kind: 'notfound', text: 'page says not found' });
      visited.push(current);
    }
  }
};
const signIn = async (session) => {
  await send('Page.navigate', { url: BASE + '/login' }); await sleep(800);
  await ev(`localStorage.setItem('aether-web.session',${JSON.stringify(JSON.stringify({ token: session.token, refresh: session.refreshToken, generation: 'smoke-' + Date.now() }))});true`);
};

const visited = [];
let kids;
let admin;
try {
  admin = await api(null, '/api/auth/login', { method: 'POST', body: JSON.stringify({ username: process.env.ADMIN_USER, password: process.env.ADMIN_PASS }) });
  const t = admin.token;
  const first = async (token, p, key) => list(await api(token, p), key)[0];
  const album = await first(t, '/api/library/albums?limit=1', 'albums');
  const artist = await first(t, '/api/library/artists?limit=1', 'artists');
  // Playlists, followed podcasts and mixes belong to a profile: each signed-in profile opens its own.
  const own = async (token) => {
    const playlist = await first(token, '/api/playlists', 'playlists');
    const podcast = await first(token, '/api/podcasts', 'podcasts');
    const mix = await first(token, '/api/mixes', 'mixes');
    return [...(playlist ? ['/playlists/' + playlist.id] : []), ...(podcast ? ['/podcasts/show?id=' + podcast.id] : []),
      ...(mix ? ['/mix?id=' + mix.id] : [])];
  };
  const shared = ['/', '/collection', '/collection/albums', '/collection/tracks', '/search', '/playlists', '/podcasts', '/radio', '/vibe',
    '/stats', '/stats#rhythm', '/stats#false-starts', '/changelog', '/profiles', '/settings',
    ...(album ? ['/album?id=' + album.id, '/collection/tracks?album=' + album.id] : []),
    ...(artist ? ['/artist?id=' + artist.id, '/collection/albums?artist=' + artist.id] : [])];
  await signIn(admin);
  await visit('admin', [...shared, ...(await own(t)), '/soulseek', '/identification', '/settings#library', '/settings#sources', '/settings#server',
    '/settings#people', '/settings#apps', '/settings#playback', '/settings#appearance']);

  kids = await api(t, '/api/profiles', { method: 'POST', body: JSON.stringify({ name: 'Smoke Kids', kind: 'kids' }) });
  // A switch moves its sign-in session to the new profile (D-396): switch a separate sign-in, so
  // the admin token above stays valid for the cleanup.
  const second = await api(null, '/api/auth/login', { method: 'POST', body: JSON.stringify({ username: process.env.ADMIN_USER, password: process.env.ADMIN_PASS }) });
  const kidsSession = await api(second.token, `/api/profiles/${kids.id ?? kids.profile?.id}/switch`, { method: 'POST' });
  await signIn(kidsSession);
  await visit('kids', [...shared, ...(await own(kidsSession.token)), '/settings#apps', '/settings#playback']);
  current = 'signed out /login';
  await ev('localStorage.clear();true');
  await send('Page.navigate', { url: BASE + '/login' }); await sleep(2500);
  visited.push(current);
} finally {
  if (kids && admin) {
    const kidsId = kids.id ?? kids.profile?.id;
    await fetch(BASE + '/api/profiles/' + kidsId, { method: 'DELETE', headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + admin.token }, body: JSON.stringify({ confirmName: 'Smoke Kids' }) }).catch(() => {});
  }
  ws.close();
}
if (OUT) { fs.mkdirSync(OUT, { recursive: true }); fs.writeFileSync(path.join(OUT, 'smoke.json'), JSON.stringify({ visited, issues }, null, 1)); }
const grouped = {};
for (const i of issues) { const k = `${i.kind} | ${i.text.replace(/[0-9a-f]{8}-[0-9a-f-]{27}/g, '<id>').slice(0, 160)}`; (grouped[k] ||= []).push(i.page); }
for (const [k, pages] of Object.entries(grouped)) console.log(`${pages.length}x ${k} :: ${pages.slice(0, 4).join(', ')}`);
console.log(`${visited.length} page loads, ${issues.length} issues`);
process.exit(issues.length ? 1 : 0);
