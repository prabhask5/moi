import Foundation
import Testing
import Wire

@testable import Core

@Suite struct SayTests {
  /// Thursday 24 December 2026, 09:41.
  let now = 1_798_105_260
  let zone = TimeZone(identifier: "UTC") ?? .current

  @Test func times() {
    #expect(Say.clock(now, zone: zone) == "09:41")
    #expect(Say.dayOf(now - 60, now, zone: zone) == "")
    #expect(Say.dayOf(now - 86_400, now, zone: zone) == "yesterday")
    #expect(Say.dayOf(now + 86_400, now, zone: zone) == "tomorrow")
    #expect(Say.dayOf(now - 2 * 86_400, now, zone: zone) == "Tuesday")
    #expect(Say.dayOf(now - 21 * 86_400, now, zone: zone) == "3 Dec")
    #expect(Say.dayOf(now - 386 * 86_400, now, zone: zone) == "3 Dec 2025")
    #expect(Say.when(now - 3600, now, zone: zone) == "08:41")
    #expect(Say.dayAndClock(now - 3600, now, zone: zone) == "today, 08:41")
    #expect(Say.soon(now + 3 * 86_400, now, zone: zone) == "on Sunday, 09:41")
    #expect(Say.soon(now + 86_400, now, zone: zone) == "tomorrow, 09:41")
    #expect(Say.soon(now + 10 * 86_400, now, zone: zone) == "on 3 Jan, 09:41")
    #expect(Say.stamped(now, zone: zone) == "24 DEC · 09:41")
    #expect(Say.ago(now - 89, now, zone: zone) == "just now")
    #expect(Say.ago(now - 240, now, zone: zone) == "4 minutes ago")
  }

  /// A day of 23 hours is a day.
  @Test func theDayTheClocksChange() throws {
    let berlin = try #require(TimeZone(identifier: "Europe/Berlin"))
    let monday = 1_774_850_400  // 30 March 2026, 08:00, the day after
    #expect(Say.dayOf(monday - 31 * 3600, monday, zone: berlin) == "yesterday")
    #expect(Say.dayOf(monday - 32 * 3600, monday, zone: berlin) == "Saturday")
  }

  @Test func howLong() {
    #expect(Say.span(-5) == "0 s")
    #expect(Say.span(59) == "59 s")
    #expect(Say.span(3510) == "58 min")
    #expect(Say.span(3600) == "1 h")
    #expect(Say.span(11_520) == "3 h 12 min")
    #expect(Say.span(86_400) == "1 day")
    #expect(Say.roughly(11_520) == "3 h")
    #expect(Say.roughly(6 * 86_400) == "6 days")
  }

  @Test func sizesAndShares() {
    #expect(Say.size(nil) == "–")
    #expect(Say.size(210e6) == "210 MB")
    #expect(Say.size(1.2e9) == "1.2 GB")
    #expect(Say.size(4e12) == "4 TB")
    #expect(Say.size(999_600) == "1 MB")
    #expect(Say.sizes(31e6, 84e6) == "31 of 84 MB")
    #expect(Say.sizes(5e8, 4e12) == "500 MB of 4 TB")
    #expect(Say.sizes(0, 84e6) == "0 of 84 MB")
    #expect(Say.share(0.998) == "99.8 %")
    #expect(Say.share(1) == "100 %")
    #expect(Say.share(0.99999) == "99.9 %")
    #expect(Say.share(0.99999, 2) == "99.99 %")
    #expect(Say.share(0.5) == "50 %")
    #expect(Say.share(nil) == "–")
    #expect(Say.share(0.176, 0) == "18 %")
    #expect(Say.count(1210) == "1,210")
    #expect(Say.count(1_234_567) == "1,234,567")
    #expect(Say.count(12) == "12")
    #expect(Say.plural(1, "change", "changes") == "1 change")
    #expect(Say.plural(0, "change", "changes") == "0 changes")
  }

  @Test func howLongToWait() {
    #expect(Say.tooMany(28) == "Too many tries. Again in 28 seconds.")
    #expect(Say.tooMany(1) == "Too many tries. Again in 1 second.")
    #expect(Say.tooMany(61) == "Too many tries. Again in 2 minutes.")
    #expect(Say.tooMany(3600) == "Too many tries. Again in 1 hour.")
  }

  private func scene(_ name: String?) async throws -> Everything {
    try #require(Everything(await World(name, still: true).all.data))
  }

  @Test func titles() async throws {
    let first = try await scene(nil)
    #expect(Say.needs(first.needs.count) == "3 things need you")
    #expect(Say.well(first.apps) == "One app is down. The rest is well.")
    #expect(Say.appsTitle(first.apps) == "1 of 6 is down")
    #expect(Say.appsNote(first.apps) == "2 updates are ready")
    #expect(Say.chip(first.sessions.windows, now) != nil)
    let up = try await scene("apps/all-are-up")
    #expect(Say.appsTitle(up.apps) == "All 6 are up")
    #expect(Say.appsNote(up.apps) == "Everything is up to date")
    #expect(Say.serverTitle(up) == "The server is well")
    // one that comes back from being down is not up yet
    let busy = try await scene("apps/at-work")
    #expect(Say.appsTitle(busy.apps) != "All 6 are up")
    let one = try await scene("apps/one-app-only")
    #expect(Say.appsTitle(one.apps) == "It is up")
    #expect(Say.appsTitle([]) == "No app has a name yet")
    #expect(Say.appsNote([]) == "Give one a name, and it is here.")
    let wrong = try await scene("server/several-things-are-wrong")
    #expect(Say.wrongs(wrong).contains("The last backup failed"))
    #expect(Say.serverTitle(wrong).hasSuffix("things are wrong"))
    let down = try await scene("server/it-doesnt-answer")
    #expect(Say.serverTitle(down) == "devbox doesn't answer")
    let root = try await scene("mcp/it-has-root")
    #expect(
      Say.chip(root.sessions.windows, Int(root.sessions.windows[0].until) - 60) == "root is on")
  }

  @Test func mutedAndDown() async throws {
    var app = try #require(try await scene(nil).apps.first)
    #expect(Say.muted(app, now) == nil)
    app.mutedUntil = 0
    #expect(Say.muted(app, now) == "Muted until it is up.")
    app.mutedUntil = now + 3600
    #expect(Say.muted(app, now) == "Muted for 1 hour.")
    app.mutedUntil = now + 80_340
    #expect(Say.muted(app, now) == "Muted for 22 h.")
    app.since = now - 180
    #expect(Say.line(app, zone: zone) == "Connection refused since 09:38.")
    app.state = .stopped
    #expect(Say.line(app) == "You stopped it. Nobody can open it.")
  }

  @Test func whatGoesOn() async throws {
    let all = Going.all(
      try await scene(nil), now: try #require(try await scene(nil).upSince) + 41 * 86_400)
    #expect(all.map(\.what) == [.approval, .window])
    #expect(all.map(\.url) == ["/approve/photos", "/mcp-sessions/laptop/writes"])
    let backup = Going.all(try await scene("server/backing-up"), now: now).first {
      $0.what == .backup
    }
    #expect(backup?.title == "Backing up" && backup?.done != nil)
    let update = Going.all(try await scene("apps/being-updated"), now: now).first
    #expect(update?.title == "Photos 2.3 → 2.4" && update?.about == "update:photos")
    let boot = Going.all(try await scene("home/the-server-is-starting"), now: now).first
    #expect(
      boot?.title == "The server is starting" && boot?.text == "Recipes and Code are still away")
    #expect(boot?.done == 0.6)
  }
}
