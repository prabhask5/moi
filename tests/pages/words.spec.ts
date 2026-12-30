// Times and shares in words, on the clock of the device that shows them: over midnight, in other time zones, on the
// two days a year that have 23 and 25 hours, and over a new year. ARCHITECTURE.md § The app.
import { expect, test } from "@playwright/test";
import { dayAndClock, dayOf, share, soon, span, when } from "../../src/web/words.js";

const at = (iso: string) => Date.parse(iso) / 1000;
const here = process.env.TZ;
test.afterEach(() => {
  if (here === undefined) delete process.env.TZ;
  else process.env.TZ = here;
});
const zone = (name: string) => (process.env.TZ = name);
test.beforeEach(() => test.skip(test.info().project.name !== "computer", "nothing here is drawn"));

test("a minute before midnight is yesterday, two minutes later, in every time zone", () => {
  for (const [name, midnight] of [["America/New_York", "2027-01-01T05:00:00Z"], ["Asia/Kathmandu", "2026-12-31T18:15:00Z"], ["Pacific/Kiritimati", "2026-12-31T10:00:00Z"], ["UTC", "2027-01-01T00:00:00Z"]]) {
    zone(name);
    const m = at(midnight);
    expect(when(m - 60, m - 30), name).toBe("23:59");
    expect(when(m - 60, m + 60), name).toBe("yesterday");
    expect(dayAndClock(m + 60, m + 90), name).toBe("today, 00:01");
    expect(soon(m + 19800, m - 60), name).toBe("tomorrow, 05:30");
  }
});
test("the days with 23 and 25 hours are one day like the others", () => {
  zone("America/New_York");
  for (const [before, after] of [["2026-03-07T17:00:00Z", "2026-03-08T16:00:00Z"], ["2026-10-31T16:00:00Z", "2026-11-01T17:00:00Z"]]) {
    expect(dayOf(at(before), at(after))).toBe("yesterday");
    expect(soon(at(after), at(before))).toBe("tomorrow, 12:00");
  }
});
test("a day of another year than the last says its year", () => {
  zone("UTC");
  const now = at("2027-01-02T12:00:00Z");
  expect(dayOf(at("2026-12-20T12:00:00Z"), now)).toBe("20 Dec");
  expect(dayOf(at("2026-12-29T12:00:00Z"), now)).toBe("Tuesday");
  expect(dayOf(at("2025-12-20T12:00:00Z"), now)).toBe("20 Dec 2025");
  expect(dayOf(at("2027-02-03T12:00:00Z"), now)).toBe("3 Feb");
});
test("what was not always so is never all of it", () => {
  expect([1, 0.9999, 0.9996, 0.998, 0, null].map((f) => share(f))).toEqual(["100 %", "99.9 %", "99.9 %", "99.8 %", "0 %", "–"]);
  expect([1, 0.99999, 0.9996].map((f) => share(f, 2))).toEqual(["100 %", "99.99 %", "99.96 %"]);
  expect(span(86399)).toBe("23 h 59 min");
});
