// Aether service worker (upstream kima-hub `public/sw.js`): cover art cache-first, an offline page for
// navigations without a network. Nothing else is cached: pages, the app bundle, the API and streams always
// come from the server.
const CACHE_NAME = 'aether-v1';
const IMAGE_CACHE_NAME = 'aether-images-v1';
const MAX_IMAGE_CACHE_ENTRIES = 2000;
const MAX_CONCURRENT_IMAGE_REQUESTS = 8;
const REQUEST_DELAY_MS = 10;

const PRECACHE_ASSETS = ['/manifest.webmanifest', '/offline.html'];

const IMAGE_PATTERNS = [/^\/api\/library\/cover-art/, /^\/api\/podcasts\/.*\/cover/];

let activeImageRequests = 0;
const imageRequestQueue = [];

function isImageRoute(pathname) {
  return IMAGE_PATTERNS.some((pattern) => pattern.test(pathname));
}

// The session token changes with every sign-in; an image is the same image whoever asked for it.
function createImageCacheKey(requestUrl) {
  try {
    const url = new URL(requestUrl);
    url.searchParams.delete('token');
    return new Request(url.toString());
  } catch {
    return new Request(requestUrl);
  }
}

// Oldest entries go first once the cache is full.
async function trimCache(cacheName, maxEntries) {
  const cache = await caches.open(cacheName);
  const keys = await cache.keys();
  for (let i = 0; i < keys.length - maxEntries; i++) {
    await cache.delete(keys[i]);
  }
}

function processImageQueue() {
  while (activeImageRequests < MAX_CONCURRENT_IMAGE_REQUESTS && imageRequestQueue.length > 0) {
    const { request, cacheKey, resolve, reject } = imageRequestQueue.shift();
    activeImageRequests++;
    fetchAndCacheImage(request, cacheKey)
      .then(resolve)
      .catch(reject)
      .finally(() => {
        activeImageRequests--;
        setTimeout(processImageQueue, REQUEST_DELAY_MS);
      });
  }
}

async function fetchAndCacheImage(request, cacheKey) {
  const cache = await caches.open(IMAGE_CACHE_NAME);
  try {
    const networkResponse = await fetch(request);
    if (networkResponse.status === 200) {
      cache.put(cacheKey, networkResponse.clone());
      trimCache(IMAGE_CACHE_NAME, MAX_IMAGE_CACHE_ENTRIES);
    }
    return networkResponse;
  } catch {
    return new Response('Image unavailable', { status: 503 });
  }
}

function queueImageRequest(request, cacheKey) {
  return new Promise((resolve, reject) => {
    imageRequestQueue.push({ request, cacheKey, resolve, reject });
    processImageQueue();
  });
}

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.addAll(PRECACHE_ASSETS)));
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys().then((names) =>
      Promise.all(
        names.filter((name) => name !== CACHE_NAME && name !== IMAGE_CACHE_NAME).map((name) => caches.delete(name)),
      ),
    ),
  );
  self.clients.claim();
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== 'GET') return;
  if (!url.protocol.startsWith('http')) return;
  if (url.origin !== self.location.origin) return;

  if (request.mode === 'navigate') {
    event.respondWith(
      fetch(request).catch(async () => {
        const cache = await caches.open(CACHE_NAME);
        return (await cache.match('/offline.html')) ?? new Response('Offline', { status: 503 });
      }),
    );
    return;
  }

  if (url.pathname.includes('/stream')) return;

  if (isImageRoute(url.pathname)) {
    event.respondWith(
      (async () => {
        const cache = await caches.open(IMAGE_CACHE_NAME);
        const cacheKey = createImageCacheKey(request.url);
        const cached = await cache.match(cacheKey);
        if (cached) return cached;
        return queueImageRequest(request, cacheKey);
      })(),
    );
  }
});
