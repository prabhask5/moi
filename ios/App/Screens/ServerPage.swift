import Core
import SwiftUI

extension Moi {
  func isBad(_ checks: [Check]) -> Bool { checks.contains { $0.state == .down } }

  /// What is wrong with the secrets: 2 refused, 1 not set.
  var amiss: String {
    let bad = (secrets ?? []).filter(\.isRefused)
    let never = bad.filter(\.isMissing).count
    return [
      bad.count > never ? "\(bad.count - never) refused" : nil,
      never > 0 ? "\(never) not set" : nil,
    ].compactMap(\.self).joined(separator: ", ")
  }
}

/// The server: a card for each part of it that there is.
struct ServerPage: View {
  @Environment(Desk.self) private var desk

  private struct Hub: Identifiable {
    let place: Place
    let name: String, line: String
    let print: Print
    let lamp: Lamp.Kind?
    /// What the page says when this alone is wrong.
    var wrong = ""
    var id: Place { place }
  }

  var body: some View {
    let all = desk.all
    let now = desk.now
    let hubs = hubs(all, now)
    let bad = hubs.filter { $0.lamp == .down }
    Page(
      bad.isEmpty
        ? "The server is well" : bad.count == 1 ? bad[0].wrong : "\(bad.count) things are wrong",
      sub: [
        all.upSince.map { "Up \(Say.roughly(now - $0))." },
        all.looked.map { "moi looked \(Say.roughly(now - $0)) ago." },
      ].compactMap(\.self).joined(separator: " ")
    ) {
      LazyVGrid(columns: [GridItem(spacing: 12), GridItem()], spacing: 12) {
        ForEach(hubs) { card($0) }
      }
    }
  }

  private func card(_ h: Hub) -> some View {
    Button {
      desk.go(h.place)
    } label: {
      VStack(alignment: .leading, spacing: 0) {
        PrintView(h.print, height: 96, touch: false, heard: false)
        VStack(alignment: .leading, spacing: 2) {
          HStack(spacing: 8) {
            Text(h.name).face(15, .semibold).lineLimit(1).minimumScaleFactor(0.8)
            Spacer(minLength: 0)
            if let lamp = h.lamp { Lamp(lamp) }
          }
          Text(h.line).face(12.5).foregroundStyle(Ink.quiet).multilineTextAlignment(.leading)
        }
        .padding(.horizontal, 13).padding(.top, 11).padding(.bottom, 13)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
      .foregroundStyle(Ink.text)
      .clipShape(.rect(cornerRadius: 22, style: .continuous))
      .acetate()
    }
    .buttonStyle(Gives())
    .accessibilityElement(children: .combine)
    .accessibilityValue(h.lamp == .down ? "wrong" : "")
  }

  private func print(_ picture: Picture, _ inks: Inks) -> Print {
    Print(picture, inks, cell: 2.5, fit: 1.08)
  }

  private func hubs(_ all: Moi, _ now: Int) -> [Hub] {
    var out: [Hub] = []
    if let m = all.metrics {
      let n = all.numbers
      out.append(
        Hub(
          place: .metrics, name: "Metrics",
          line: n.memory == nil && n.cpu == nil
            ? "nothing measured yet" : "\(Say.gb(n.memory)), \(Say.percent(n.cpu))",
          print: print(.bricks, .a), lamp: all.isBad(m.checks) ? .down : .up,
          wrong: "A check fails"))
    }
    if let b = all.backups { out.append(hub(b, all, now)) }
    if let g = all.adguard {
      let works = g.wrong == nil
      out.append(
        Hub(
          place: .adguard, name: "AdGuard",
          line: works ? "\(Say.percent(g.blockedShare.map { $0 * 100 })) blocked" : "set up wrong",
          print: print(.door, works ? .d : .ghost),
          lamp: !works || all.isBad(g.checks) ? .down : .up,
          wrong: works ? "AdGuard doesn't answer" : "AdGuard is set up wrong"))
    }
    if let s = all.secrets { out.append(hub(s, all)) }
    if let l = all.logs {
      out.append(
        Hub(
          place: .logs, name: "Logs",
          line: l.today > 0 ? "\(Say.plural(l.today, "change", "changes")) today" : "nothing today",
          print: print(.pencil, .b), lamp: nil))
    }
    if let d = all.devbox { out.append(hub(d)) }
    return out
  }

  private func hub(_ b: Backups, _ all: Moi, _ now: Int) -> Hub {
    let line =
      b.running != nil
      ? "running now"
      : b.failed != nil
        ? "last night's failed" : b.last.map { Say.dayAndClock($0, now) } ?? "none yet"
    return Hub(
      place: .backups, name: "Backups", line: line, print: print(.safe, .h),
      lamp: b.failed != nil || all.isBad(b.checks) ? .down : .up,
      wrong: b.failed != nil ? "The last backup failed" : "A check of the backups fails")
  }

  private func hub(_ s: [Secret], _ all: Moi) -> Hub {
    let bad = s.filter(\.isRefused)
    let missing = bad.contains(where: \.isMissing)
    let line: String
    if missing {
      line = all.amiss
    } else if !bad.isEmpty {
      line = "\(bad.count) \(bad.count == 1 ? "is" : "are") refused"
    } else {
      line = s.isEmpty ? "none kept" : s.count == 1 ? "it works" : "all \(s.count) work"
    }
    return Hub(
      place: .secrets, name: "Secrets", line: line, print: print(.envelope, .c),
      lamp: bad.isEmpty ? .up : .down,
      wrong: missing
        ? "A secret is missing"
        : bad.count == 1 ? "One secret is refused" : "Secrets are refused")
  }

  private func hub(_ d: Devbox) -> Hub {
    let (line, lamp): (String, Lamp.Kind) =
      switch d.state {
      case .awake: ("awake", .up)
      case .waking: ("waking", .wait)
      case .asleep: ("asleep", .off)
      case .down: ("doesn't answer", .down)
      }
    return Hub(
      place: .devbox, name: "devbox", line: line,
      print: print(.computer, d.state == .awake ? .e : .ghost), lamp: lamp,
      wrong: "devbox doesn't answer")
  }
}

/// The checks of a part of the server, as Uptime Kuma has them.
struct Checks: View {
  let checks: [Check]
  @Environment(Desk.self) private var desk
  init(_ checks: [Check]) { self.checks = checks }

  var body: some View {
    if !checks.isEmpty {
      Heading("Checks")
      ForEach(checks) { c in
        let waits = c.isSeldom && c.last == nil
        Row(c.name, line(c)) {
          Lamp(waits || c.state == .off ? .off : c.state == .down ? .down : .up)
        } end: {
          if c.isSeldom {
            // what runs once a night has no share of the day: when it last ran
            Text(c.last.map { Say.capital(Say.dayAndClock($0, desk.now)) } ?? "not yet").face(12.5)
              .foregroundStyle(Ink.quiet)
          } else {
            Text(Say.share(c.up)).face(16, .semibold, .serif)
          }
        }
      }
    }
  }
  private func line(_ c: Check) -> String {
    if c.state == .down, !(c.isSeldom && c.last == nil) { return c.why ?? "it fails" }
    if c.isSeldom, c.last == nil, let next = c.next {
      return "the first \(Say.soon(next, desk.now))"
    }
    return c.says
  }
}

/// A name, a value and a line of dots.
struct Measure: View {
  let name: String, value: String
  let share: Double
  init(_ name: String, _ value: String, _ share: Double) {
    (self.name, self.value, self.share) = (name, value, share)
  }
  var body: some View {
    VStack(alignment: .leading, spacing: 7) {
      HStack(alignment: .firstTextBaseline, spacing: 12) {
        Text(name).face(15, .semibold)
        Spacer(minLength: 0)
        Text(value).face(12.5).foregroundStyle(Ink.quiet)
      }
      DotMeter(share)
    }
    .accessibilityElement(children: .combine)
  }
}

struct MetricsPage: View {
  @Environment(Desk.self) private var desk
  @AppStorage("metrics.past") private var kept = Past.day

  var body: some View {
    if let m = desk.all.metrics { page(m) } else { NoSuchPage() }
  }

  private func page(_ m: Metrics) -> some View {
    let past = m.hasBeszel || kept == .hour ? kept : .day
    return Page("Metrics", sub: "Live while you look.") {
      Choice(
        Past.allCases.map { ($0, $0.words) }, Binding(get: { past }, set: { kept = $0 }),
        off: m.hasBeszel ? [] : [.week, .month])
      if !m.hasBeszel {
        Says(
          "7 and 30 days need Beszel", "moi itself remembers the last 24 hours of the server."
        ) { InTerminal("moi init beszel") }
      }
      ServerGraphs(past: past, warm: m.warm, disks: m.disks)
      if !m.byMemory.isEmpty {
        let top = max(0.1, m.byMemory.map(\.value).max() ?? 0) * 1.75
        Titled("Memory by app") {
          ForEach(m.byMemory.prefix(5)) { Measure($0.name, Say.gb($0.value), $0.value / top) }
        }
      }
      if !m.byCPU.isEmpty {
        let top = max(0.5, m.byCPU.map(\.value).max() ?? 0) * 2
        Titled("Processor by app") {
          ForEach(m.byCPU.prefix(4)) { Measure($0.name, Say.finely($0.value), $0.value / top) }
        }
      }
      Checks(m.checks)
    }
  }
}

/// What steps each second, apart from the rest of the page.
private struct ServerGraphs: View {
  let past: Past
  let warm: Double
  let disks: [Metrics.Disk]
  @Environment(Desk.self) private var desk

  var body: some View {
    let n = desk.all.numbers
    GraphCard(.mem, past: past, line: n.ofMemory, height: 104) { desk.opened = .mem }
    GraphCard(
      .cpu, past: past, line: n.cores.map { Say.plural($0, "core", "cores") } ?? "", height: 104
    ) { desk.opened = .cpu }
    if n.heat != nil {
      GraphCard(.heat, past: past, line: "warm from \(Int(warm))", height: 74) {
        desk.opened = .heat
      }
    }
    if !disks.isEmpty {
      Titled("Disks") {
        ForEach(disks) { Measure($0.name, Say.sizes($0.used, $0.size), $0.share) }
      }
    }
    if n.disk != nil {
      GraphCard(.disk, past: past, line: "read and written", height: 74) { desk.opened = .disk }
    }
  }
}

/// A card with a heading of its own.
private struct Titled<Content: View>: View {
  let title: String
  let content: Content
  init(_ title: String, @ViewBuilder content: () -> Content) {
    self.title = title
    self.content = content()
  }
  var body: some View {
    Card(inside: 17) {
      Text(title).face(21, .semibold, .serif).slipped(1.5, 1).padding(.bottom, 14)
        .accessibilityAddTraits(.isHeader)
      VStack(spacing: 14) { content }
    }
  }
}

/// An address that leads nowhere: an old link, or a part this server has not.
struct NoSuchPage: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    Page(
      "moi has no such page", sub: "The link may be old.",
      art: .one(Print(.plug, .ghost, cell: 4.6), height: 200)
    ) {
      Key("To Home", .main, .wide) { desk.go(.home) }
    }
  }
}

/// moi itself has stopped: the server runs, and Terminal still works.
struct StoppedPage: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    Page(
      "moi has stopped",
      sub:
        "The server runs, and so do your apps. moi itself doesn't: nothing is watched, backed up "
        + "or approved.", art: .one(Print(.computer, .ghost, cell: 4.6, fit: 1.02), height: 200),
      bare: true
    ) {
      Says("Terminal still works", "On the server, this starts it again:") {
        if desk.moi.settings.digits != nil {
          InTerminal("sudo systemctl restart moi")
        } else {
          Held("sudo systemctl restart moi") { desk.copy("sudo systemctl restart moi") }
        }
      }
    }
  }
}
