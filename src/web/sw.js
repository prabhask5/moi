/* moi's service worker: the app's own files stay on the device, so it opens at once and says that moi
   isn't answering when it can't be reached. A page or an answer of the server is never kept.
   ARCHITECTURE.md § The app (With no signal). */
const NAME = "moi{scope}-{version}", SHELL = "{base}/", FILES = [SHELL, ...{files}];
self.addEventListener("install", (e) => e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES.map((f) => new Request(f, { credentials: "same-origin" })))).then(() => self.skipWaiting()).catch(() => self.skipWaiting())));
self.addEventListener("activate", (e) =>
  e.waitUntil(
    caches
      .keys()
      // a page that is open goes on with the version it has until it is loaded again: its files stay
      .then((all) => Promise.all(all.filter((k) => k.startsWith("moi{scope}-")).slice(0, -2).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  ),
);
// a push says what happened and which page tells more; the pages that are open are told that it came
self.addEventListener("push", (e) => {
  const p = e.data?.json() || { title: "moi", words: "", go: "/" };
  e.waitUntil(
    Promise.all([
      self.registration.showNotification(p.title, { body: p.words, tag: p.about, renotify: true, icon: "{base}/app/{version}/icon-180.png", data: { go: p.go } }),
      p.needs ? self.navigator.setAppBadge?.(p.needs) : null,
      p.about === "test" ? self.clients.matchAll({ includeUncontrolled: true }).then((all) => all.forEach((c) => c.postMessage("rang"))) : null,
    ]),
  );
});
self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  const go = `{base}${e.notification.data?.go || "/"}`;
  e.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((all) => {
      const open = all.find((c) => new URL(c.url).pathname.startsWith("{base}/"));
      if (!open) return self.clients.openWindow(go);
      open.postMessage({ go });
      return open.focus();
    }),
  );
});
self.addEventListener("fetch", (e) => {
  const at = new URL(e.request.url);
  if (e.request.method !== "GET" || at.origin !== location.origin) return;
  if (at.pathname.startsWith("{base}/app/")) return e.respondWith(caches.match(e.request).then((kept) => kept || fetch(e.request)));
  // a page: the server's while it answers, else the app as it was kept
  if (e.request.mode === "navigate") e.respondWith(fetch(e.request).catch(() => caches.match(SHELL).then((kept) => kept || Response.error())));
});
