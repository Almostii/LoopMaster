// LoopMaster Remote Service Worker。
// 缓存同源静态资源，实现 PWA「添加到主屏幕」离线壳（凭证与状态快照绝不缓存）。
// 网络请求仍走网络（WS 不受 SW 影响），缓存仅兜底静态资源。

const CACHE_NAME = "loopmaster-remote-v7";
const CACHE_ASSETS = [
  "/",
  "/index.html",
  "/manifest.webmanifest",
  "/loopmaster-logo.svg",
];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) => cache.addAll(CACHE_ASSETS))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
  // 只缓存 GET 静态资源；API / WS 不缓存。
  if (event.request.method !== "GET") return;
  if (url.pathname.startsWith("/api/")) return;

  // 导航请求与 HTML 页面采用 Network-First，避免宿主升级后客户端永久卡旧版；
  // 离线时回退缓存。带哈希的静态资源走 Cache-First。
  const isNavigation =
    event.request.mode === "navigate" ||
    url.pathname === "/" ||
    url.pathname.endsWith(".html");

  if (isNavigation) {
    event.respondWith(
      fetch(event.request)
        .then((response) => {
          if (response.ok) {
            const clone = response.clone();
            caches.open(CACHE_NAME).then((cache) => cache.put(event.request, clone));
          }
          return response;
        })
        .catch(() => caches.match(event.request).then((cached) => cached ?? caches.match("/index.html"))),
    );
    return;
  }

  event.respondWith(
    caches.match(event.request).then((cached) => {
      if (cached) return cached;
      return fetch(event.request).then((response) => {
        if (response.ok) {
          const clone = response.clone();
          caches.open(CACHE_NAME).then((cache) => cache.put(event.request, clone));
        }
        return response;
      });
    }),
  );
});
