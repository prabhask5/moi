/* moi's service worker: the stylesheet, the script and the icon kept on the device, and a page that
   says moi isn't answering when the server can't be reached. Pages themselves are never kept: they
   hold who may do what. ARCHITECTURE.md § The connector (moi's own pages). */
var V = "moi-__VERSION__";
var KEEP = ["/assets/moi.css?v=__VERSION__", "/assets/moi.js?v=__VERSION__", "/assets/icon.svg", "/assets/icon-180.png"];
var DOWN = '<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><title>moi</title><link rel="stylesheet" href="/assets/moi.css?v=__VERSION__"><script src="/assets/moi.js?v=__VERSION__" defer></script></head><body data-page="down"><main id="main"><div class="c"><div class="ht circle" aria-hidden="true"></div><h1>moi isn\'t answering</h1><p class="q lead">Your device has signal, but the server doesn\'t reply. Nothing waits on you meanwhile: an approval only runs when you press it.</p><a class="btn rule" href="">Try now</a></div></main></body></html>';
self.addEventListener("install", function (e) {
  e.waitUntil(caches.open(V).then(function (c) { return c.addAll(KEEP); }).then(function () { return self.skipWaiting(); }));
});
self.addEventListener("activate", function (e) {
  e.waitUntil(caches.keys().then(function (ks) { return Promise.all(ks.filter(function (k) { return k !== V; }).map(function (k) { return caches.delete(k); })); }).then(function () { return self.clients.claim(); }));
});
self.addEventListener("fetch", function (e) {
  var r = e.request, u = new URL(r.url);
  if (r.method !== "GET" || u.origin !== location.origin) return;
  if (u.pathname.indexOf("/assets/") === 0) {
    e.respondWith(caches.match(r).then(function (hit) { return hit || fetch(r); }));
    return;
  }
  if (r.mode === "navigate") {
    e.respondWith(fetch(r).catch(function () { return new Response(DOWN, { headers: { "Content-Type": "text/html; charset=utf-8" } }); }));
  }
});
