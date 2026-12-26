// Time that a test turns: the page's clock, its timers, its frames and its animations go on only when it
// says so, so that two pages can be compared at the same millisecond. ARCHITECTURE.md § Testing.
import type { Page } from "@playwright/test";

/** Put in a page before its own scripts run. */
export function clock() {
  type Timer = { at: number; every?: number; then: (...a: unknown[]) => void; with: unknown[] };
  let now = 0, id = 1, frames: [number, FrameRequestCallback][] = [];
  const timers = new Map<number, Timer>(), born = new Map<Animation, number>();
  const real = requestAnimationFrame.bind(window), animate = Element.prototype.animate, day = Date.now();
  performance.now = () => now;
  Date.now = () => day + now;
  const w = window as unknown as Record<string, unknown>;
  w.setTimeout = (then: Timer["then"], ms = 0, ...a: unknown[]) => (timers.set(++id, { at: now + Math.max(0, ms), then, with: a }), id);
  w.setInterval = (then: Timer["then"], ms = 0, ...a: unknown[]) => (timers.set(++id, { at: now + ms, every: Math.max(1, ms), then, with: a }), id);
  w.clearTimeout = w.clearInterval = (n: number) => void timers.delete(n);
  w.requestAnimationFrame = (f: FrameRequestCallback) => (frames.push([++id, f]), id);
  w.cancelAnimationFrame = (n: number) => void (frames = frames.filter(([i]) => i !== n));
  Element.prototype.animate = function (...a) {
    const it = animate.apply(this, a);
    it.pause();
    born.set(it, now);
    return it;
  };
  const beat = async (to: number) => {
    for (;;) {
      const [n, t] = [...timers].filter(([, x]) => x.at <= to).sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0] ?? [];
      if (!t) break;
      now = Math.max(now, t.at);
      if (t.every) t.at += t.every;
      else timers.delete(n!);
      t.then(...t.with);
      await Promise.resolve();
    }
    now = to;
    for (const a of document.getAnimations()) if (!born.has(a)) (a.pause(), born.set(a, now));
    for (const [a, at] of born) {
      if (a.playState === "finished" || a.playState === "idle") {
        if (a.playState === "idle") born.delete(a);
        continue;
      }
      const t = (now - at) * a.playbackRate, end = Number(a.effect?.getComputedTiming().endTime ?? 0);
      if (t >= end) a.finish();
      else a.currentTime = t;
    }
    const run = frames;
    frames = [];
    for (const [, f] of run) f(now);
    await new Promise((ok) => real(ok));
  };
  (window as unknown as { goOn: (ms: number) => Promise<void> }).goOn = async (ms) => {
    const end = now + ms;
    while (now < end - 0.01) await beat(Math.min(end, now + 1000 / 60));
  };
}
/** Let the page's time go on by `ms`. */
export const goOn = (page: Page, ms: number) => page.evaluate((t) => (window as unknown as { goOn: (ms: number) => Promise<void> }).goOn(t), ms);
