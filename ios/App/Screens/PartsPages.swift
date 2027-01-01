import Core
import SwiftUI

// The pages of the server's single parts: backups, AdGuard, devbox.

struct BackupsPage: View {
  @Environment(Desk.self) private var desk

  var body: some View {
    if let b = desk.all.backups {
      if let run = b.running {
        running(b, run)
      } else if let f = b.failed {
        failed(b, f)
      } else if b.last == nil {
        Page("No backup yet", sub: "The first one is made tonight.", art: art(b)) {
          key("Back up now")
        } content: {
          Checks(b.checks)
        }
      } else {
        made(b)
      }
    } else {
      NoSuchPage()
    }
  }

  /// A safe for each step: open dots until it is done.
  private func art(_ b: Backups) -> Art {
    let inks: [Inks] = [.h, .a, .e, .c]
    let done = b.running?.done ?? b.failed?.done ?? (b.last == nil ? 0 : 4)
    return .row((0..<4).map { Print(.safe, $0 < done ? inks[$0] : .ghost) }, height: 118)
  }

  private func key(_ words: String) -> some View {
    Key(words, .main, of: .backUp) { desk.backUp() }
  }

  private func running(_ b: Backups, _ run: Backups.Running) -> some View {
    Page(
      "Backing up", sub: "\(run.done) of \(run.steps.count) done. You can close this.", art: art(b)
    ) {
      ForEach(Array(run.steps.enumerated()), id: \.offset) { i, s in
        Row(s.name, s.note, lead: { Step(i < run.done ? .done : i == run.done ? .runs : .not) })
      }
      TimeLeftLine(
        share: run.share ?? 0,
        run.left.map { "about \(Say.roughly($0)) left" } ?? run.steps[safe: run.done]?.name ?? "",
        run.bytes == nil ? "" : Say.sizes(run.bytes, run.bytesAll)
      )
      .padding(.top, 8)
    }
  }

  private func failed(_ b: Backups, _ f: Backups.Failed) -> some View {
    Page(f.title, sub: f.says, art: art(b)) {
      key("Try again")
    } content: {
      ForEach(Array(f.steps.enumerated()), id: \.offset) { i, s in
        Row(s.name, s.note, lead: { Step(i < f.done ? .done : i == f.done ? .failed : .not) })
      }
      runs(b)
      Checks(b.checks)
    }
  }

  private func made(_ b: Backups) -> some View {
    let now = desk.now
    let last = b.last ?? now
    let day = Say.dayOf(last, now)
    let when =
      now - last < 300
      ? "Just now"
      : day.isEmpty ? "Today at \(Say.clock(last))" : "\(Say.capital(day)) at \(Say.clock(last))"
    let copied = [
      b.size.map { Say.size($0) }, b.databases.map { Say.plural($0, "database", "databases") },
    ]
    return Page(
      "Backed up", sub: "\(when), \(b.isAway ? "here and away" : "on this server only").",
      art: art(b)
    ) {
      key("Back up now")
    } content: {
      Facts([
        ("Copied", copied.compactMap(\.self).joined(separator: ", ")), ("Kept", b.kept),
        ("Next", b.next.map { Say.dayAndClock($0, now) }),
      ])
      runs(b)
      Checks(b.checks)
    }
  }

  @ViewBuilder private func runs(_ b: Backups) -> some View {
    if !b.runs.isEmpty {
      Heading("The last ones")
      ForEach(b.runs) { r in
        Row(
          Say.capital(Say.dayAndClock(r.at, desk.now)),
          [r.size.map { Say.size($0) }, r.took.map { Say.span($0) }].dotted()
        ) {
          SmallPrint(Print(.safe, r.isGood ? .h : .ghost))
        } end: {
          Lamp(r.isGood ? .up : .down)
        }
        .accessibilityValue(r.isGood ? "made" : "failed")
      }
    }
  }
}

struct AdGuardPage: View {
  @Environment(Desk.self) private var desk

  var body: some View {
    if let g = desk.all.adguard {
      if let wrong = g.wrong {
        Page("AdGuard is set up wrong", sub: wrong.says, art: doors(ghost: true)) {
          Says(wrong.title, wrong.note) { InTerminal(wrong.command) }
        }
      } else {
        works(g)
      }
    } else {
      NoSuchPage()
    }
  }

  private func doors(ghost: Bool = false) -> Art {
    .row([Inks.d, .a, .c].map { Print(.door, ghost ? .ghost : $0) }, height: 118)
  }

  private func works(_ g: AdGuard) -> some View {
    let answers = g.answers.map { $0 < 10 ? Say.short($0) : String(Int($0.rounded())) }
    return Page("AdGuard", sub: "Every address your house asks for.", art: doors()) {
      StateWords(.up, "works").padding(.top, 8)
    } content: {
      GraphCard(
        .dns, line: "\(Say.count(g.blocked)) of \(Say.count(g.questions)) questions today",
        height: 84)
      Facts([
        ("Answers in", answers.map { "\($0) ms" }), ("Devices", g.devices.map { "\($0) today" }),
      ])
      if !g.most.isEmpty {
        Heading("Blocked most")
        Card(inside: 17) { most(g.most) }
      }
      Checks(g.checks)
    }
  }

  private func most(_ all: [AdGuard.Most]) -> some View {
    let top = Double(max(1, all.first?.count ?? 1)) / 0.95
    return VStack(spacing: 20) {
      ForEach(all.prefix(6)) { m in
        VStack(spacing: 8) {
          HStack(alignment: .firstTextBaseline, spacing: 14) {
            Site(m.name).frame(maxWidth: .infinity, alignment: .leading)
            Text(Say.count(m.count)).face(17, .semibold, .serif)
          }
          DotMeter(Double(m.count) / top)
        }
        .accessibilityElement(children: .combine)
      }
    }
  }
}

/// An address: its site darker than what stands before it. A label no person reads is cut in its middle.
private struct Site: View {
  let address: String
  init(_ address: String) { self.address = address }
  var body: some View {
    let all = address.split(separator: ".").map { w in
      w.count > 24 ? "\(w.prefix(8))…\(w.suffix(6))" : String(w)
    }
    let own =
      all.count > 2 && all[all.count - 1].count == 2 && all[all.count - 2].count <= 3 ? 3 : 2
    let before = Text(all.dropLast(own).map { $0 + ".\u{200B}" }.joined()).foregroundStyle(
      Ink.quiet)
    let site = Text(all.suffix(own).joined(separator: ".\u{200B}")).fontWeight(.semibold)
    Text("\(before)\(site)").face(16).accessibilityLabel(address)
  }
}

struct DevboxPage: View {
  @Environment(Desk.self) private var desk
  @State private var began = Date.now

  var body: some View {
    if let d = desk.all.devbox { page(d) } else { NoSuchPage() }
  }

  private func title(_ d: Devbox) -> String {
    if d.state == .down { return "devbox doesn't answer" }
    if d.state == .waking { return "devbox is waking up" }
    if d.isUpdating { return "devbox is being updated" }
    return "devbox is \(d.state == .awake ? "awake" : "asleep")"
  }

  private func page(_ d: Devbox) -> some View {
    let busy = d.state == .waking || d.isUpdating
    let lamp: Lamp.Kind =
      busy ? .wait : d.state == .awake ? .up : d.state == .down ? .down : .off
    let print = Print(
      .computer, d.state == .awake && !busy ? .e : .ghost, cell: 4.6, fit: 1.04, waits: busy)
    return Page(title(d), sub: sub(d), art: .one(print, height: 190)) {
      StateWords(
        lamp, d.state == .waking ? "waking" : d.isUpdating ? "updating" : d.state.rawValue
      )
      .padding(.top, 8)
    } content: {
      if d.state == .waking {
        Card { OnItsWay("Waking it", seconds: 10, since: began) }
      } else if d.isUpdating {
        Card { OnItsWay("Updating it to \(d.next ?? "the newest")", seconds: 60, since: began) }
      }
      if d.state == .awake {
        Key("Put it to sleep", .main, .wide, of: .sleep, off: busy) { desk.sleep() }
      } else {
        Key("Wake it", .main, .wide, of: .wake, off: busy) { desk.wake() }
      }
      if !d.isUpdating, d.next != nil || d.wasUpdated { update(d) }
      facts(d)
      Checks(d.checks)
    }
    .onChange(of: busy) { began = .now }
  }

  private func sub(_ d: Devbox) -> String {
    let now = desk.now
    if d.state == .down {
      return d.checks.first { $0.state == .down }?.why ?? "moi asked it, and nothing came back."
    }
    if d.state == .waking { return "Its memory comes back as it was." }
    if d.isUpdating { return "What runs in it comes back afterwards." }
    if d.state == .awake { return "Since \(d.since.map { Say.when($0, now) } ?? "a moment ago")." }
    let since = d.since.map { now - $0 < 86_400 ? Say.clock($0) : Say.when($0, now) }
    return (since.map { "Since \($0). " } ?? "") + "It wakes when you use it."
  }

  private func update(_ d: Devbox) -> some View {
    let title = [d.version, d.next].compactMap(\.self).joined(separator: " → ")
    let day = d.nextSince.map { Say.dayOf($0, desk.now) }
    let line =
      d.next == nil
      ? "updated just now" : day.map { "ready since \($0.isEmpty ? "today" : $0)" } ?? "ready"
    return Row(title, line) {
      SmallPrint(Print(.ticket, d.next == nil ? .a : .d))
    } end: {
      if d.next != nil {
        Key("Update", of: .updateDevbox, off: d.state == .waking) { desk.updateDevbox() }
      }
    }
  }

  private func facts(_ d: Devbox) -> some View {
    let g = { (b: Double) in Say.short(b / 1_073_741_824) }
    let amount = { (a: Devbox.Amount?) -> String? in
      guard let a, a.all > 0 else { return nil }
      return "\(g(a.used)) of \(g(a.all)) GB"
    }
    let sleeps = d.state == .asleep || d.state == .waking
    return Facts([
      ("Memory", sleeps ? "none while it sleeps" : amount(d.memory)), ("Disk", amount(d.disk)),
      ("Opens at", d.names.map(Broken.at).joined(separator: ", ")),
      ("At home", d.home.map(Broken.at).joined(separator: ", ")),
    ])
  }
}
