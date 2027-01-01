import Core
import SwiftUI

/// Home: what needs the user, how the server is, and what was last.
struct HomePage: View {
  @Environment(Desk.self) private var desk
  @Environment(\.leaf) private var leaf
  @State private var cue: PrintCue?
  @State private var count = 0

  var body: some View {
    let all = desk.all
    if let boot = all.boot {
      StartingPage(boot: boot)
    } else if all.settings.noneRings {
      NoPhonePage()
    } else {
      let n = all.needs.count
      Page(
        Say.needs(n),
        sub: Say.well(all.apps),
        art: .row(Self.telephones(n), height: 130, cue: cue)
      ) {
        ForEach(all.needs) { NeedRow(need: $0) }
        ServerNow(first: n == 0)
        if !all.lately.isEmpty {
          Heading("Lately")
          ForEach(all.lately.prefix(3)) { l in
            Row(
              l.what, [Say.when(l.at, desk.now), l.note].dotted(),
              lead: {
                SmallPrint(Print(l.sign.picture, l.sign.inks))
              })
          }
        }
      }
      .task(id: desk.arrivals) {
        // they ring when one comes here, once the last of them lies
        let lie = desk.prints(leaf)?.lie(Self.telephones(desk.all.needs.count).count) ?? 0
        try? await Task.sleep(for: .seconds(lie + 0.12))
        if !Task.isCancelled, !desk.all.needs.isEmpty { does(.rings) }
      }
      .onChange(of: Set(all.needs.map(\.id))) { was, now in
        if !now.subtracting(was).isEmpty {
          does(.rings)
          Feel.play(.warning, .bell)
        }
      }
    }
  }

  private func does(_ move: PrintCue.Move) {
    count += 1
    cue = PrintCue(move, id: count)
  }

  static func telephones(_ n: Int) -> [Print] {
    let inks: [Inks] = [.a, .d, .c, .b, .e, .a, .h, .f]
    return (0..<max(4, min(n, 8))).map {
      Print(.phone, $0 < n ? inks[$0] : .ghost, cell: 2.8, fit: 1)
    }
  }
}

/// Memory and processor, live. A title opens its week.
private struct ServerNow: View {
  let first: Bool
  @Environment(Desk.self) private var desk

  var body: some View {
    let n = desk.all.numbers
    if first { Heading("The server").padding(.top, -14) } else { Heading("The server") }
    GraphCard(.mem, line: n.ofMemory) { desk.opened = .mem }
    GraphCard(.cpu, line: n.ofCores) { desk.opened = .cpu }
  }
}

extension Numbers {
  var ofMemory: String { memoryMax.map { "of \(Int($0.rounded())) GB" } ?? "" }
  var ofCores: String {
    [cores.map { Say.plural($0, "core", "cores") }, heat.map { "\(Int($0.rounded())) °C" }]
      .compactMap(\.self).joined(separator: ", ")
  }
}

/// One thing that needs the user.
struct NeedRow: View {
  let need: Need
  @Environment(Desk.self) private var desk

  var body: some View {
    switch need.kind {
    case .approval(let who, let until):
      Row(
        need.title, [who, until.map { "\(Say.span($0 - desk.now)) left" }].dotted()
      ) {
        SmallPrint(Print(.sign, .b))
      } end: {
        Key("See", .main) { desk.go(.approval(need.id)) }
      }
    case .down(let id, let since, let why):
      let app = desk.all.apps.first { $0.id == id }
      Row(
        "\(need.title) is down",
        app?.mutedWords(desk.now)
          ?? [since.map { "since \(Say.when($0, desk.now))" }, why.map(Say.inside)].dotted()
      ) {
        SmallPrint(Print(.bell, .b))
      } end: {
        Key("See", .main) { desk.go(.app(id)) }
      }
    case .wrong(let note, let command, let page):
      Row(need.title, note) {
        SmallPrint(Print(need.icon ?? "loupe", "a"))
      } end: {
        if let command {
          Key("Fix it", .main) { desk.terminal(command) }
        } else if let page {
          Key("See", .main) { desk.go(Place(path: page)) }
        }
      }
    case .asks(let note, let yes, let no):
      Card {
        HStack(spacing: 12) {
          SmallPrint(Print(need.icon ?? "scissors", "a"))
          VStack(alignment: .leading, spacing: 1) {
            Text(need.title).face(15, .semibold)
            Text(note).face(12.5).foregroundStyle(Ink.quiet)
          }
        }
        Two {
          Key(yes, of: .answer(need.id, yes: true)) { desk.answer(need, yes: true) }
          Key(no, of: .answer(need.id, yes: false)) { desk.answer(need, yes: false) }
        }
        .padding(.top, 12)
      }
    }
  }
}

/// After a reboot, until every app answers.
private struct StartingPage: View {
  let boot: Boot
  @Environment(Desk.self) private var desk

  var body: some View {
    let apps = desk.all.apps
    let back = apps.allSatisfy { $0.state == .up || $0.state == .stopped }
    Page(
      back ? "Everything is up" : "The server is starting",
      sub: back
        ? "The server took \(Say.span((boot.done ?? desk.now) - boot.at))."
        : "It came back \(Say.roughly(desk.now - boot.at)) ago. "
          + (desk.now < boot.quietUntil
            ? "Nothing rings before \(Say.clock(boot.quietUntil))." : "It should be back by now."),
      art: .crowd(apps.map { Print("box", $0.state == .up ? $0.inks : "ghost") })
    ) {
      ForEach(apps) { a in
        Row(a.name, Self.line(a)) {
          SmallPrint(Print("box", a.state == .up ? a.inks : "ghost"))
        } end: {
          Lamp(
            a.state == .up
              ? .up : a.state == .starting ? .wait : a.state == .stopped ? .off : .down)
        }
      }
    }
  }
  private static func line(_ a: ServerApp) -> String {
    switch a.state {
    case .up: "answers"
    case .stopped: "you stopped it"
    case .down: Say.inside(a.why ?? "it does not answer")
    default: "still starting"
    }
  }
}

/// Every device that once rang is gone: a question of a session would reach nobody.
private struct NoPhonePage: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    Page(
      "No phone can ring",
      sub: "No device gets moi's pushes any more, so a session's question would reach nobody.",
      art: .one(Print(.phone, .ghost, cell: 4, fit: 1.05), height: 150)
    ) {
      Says("This iPhone", "It can ring when something is down, and when a session asks you.") {
        Key("Turn them on", .main, .wide, waits: desk.turnsOnRinging) { desk.letItRing() }
      }
    }
  }
}
