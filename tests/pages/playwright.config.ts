import { defineConfig } from "@playwright/test";

// Chrome only: a virtual passkey is a Chrome DevTools feature. The phone is an iPhone's size and
// name, so the pages say Face ID; the computer a Mac's, so they say Touch ID.
// A sandboxed frame (the widget's, as a chat shows it) gets a process of its own in Chrome, which a
// container that limits processes may not start: here it shares the page's, which changes nothing
// the widget can see (it talks to the chat by messages either way).
// The rest make a picture the same on any machine: no hinting or subpixel text from the machine's font
// settings, and none of Skia's paths for one processor or another.
const steady = ["--font-render-hinting=none", "--disable-font-subpixel-positioning", "--disable-lcd-text", "--disable-skia-runtime-opts", "--force-color-profile=srgb"];
const chrome = { args: ["--disable-features=IsolateSandboxedIframes", ...steady], ...(process.env.CHROME ? { executablePath: process.env.CHROME } : {}) };
export default defineConfig({
  testDir: ".",
  testMatch: /.*\.spec\.ts/,
  timeout: 60_000,
  fullyParallel: true,
  reporter: [["list"]],
  expect: { toHaveScreenshot: { maxDiffPixelRatio: 0.02, animations: "disabled" } },
  // the service worker is a target of its own, which has no emulated device: it is tested on its own
  use: { trace: "retain-on-failure", launchOptions: chrome, serviceWorkers: "block", timezoneId: "UTC" },
  projects: [
    // the demo is the whole app with nothing behind it, so Safari's engine plays it too
    { name: "safari", testMatch: /(demo|upright)\.spec\.ts/, use: { browserName: "webkit", viewport: { width: 393, height: 760 }, deviceScaleFactor: 1, hasTouch: true, isMobile: true, launchOptions: {}, serviceWorkers: "allow" } },
    {
      name: "phone",
      testIgnore: /approved\.spec\.ts/,
      use: {
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 2,
        isMobile: true,
        hasTouch: true,
        userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
      },
    },
    {
      name: "computer",
      use: {
        viewport: { width: 1280, height: 800 },
        deviceScaleFactor: 1,
        userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
      },
    },
  ],
});
