/* moi's service worker: the app's own files stay on the device, so it opens at once and says that moi
   isn't answering when it can't be reached. A page or an answer of the server is never kept.
   ARCHITECTURE.md § The app (Offline). */
const NAME = "moi{scope}-{version}", SHELL = "{base}/", FILES = [SHELL, ...{files}];
self.addEventListener("install", (e) => e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES.map((f) => new Request(f, { credentials: "same-origin" })))).then(() => self.skipWaiting()).catch(() => self.skipWaiting())));
self.addEventListener("activate", (e) =>
  e.waitUntil(
    caches
      .keys()
      .then((all) => Promise.all(all.filter((k) => k.startsWith("moi{scope}-") && k !== NAME).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  ),
);
self.addEventListener("fetch", (e) => {
  const at = new URL(e.request.url);
  if (e.request.method !== "GET" || at.origin !== location.origin) return;
  if (at.pathname.startsWith("{base}/app/")) return e.respondWith(caches.match(e.request).then((kept) => kept || fetch(e.request)));
  // a page: the server's while it answers, else the app as it was kept
  if (e.request.mode === "navigate") e.respondWith(fetch(e.request).catch(() => caches.match(SHELL).then((kept) => kept || Response.error())));
});
