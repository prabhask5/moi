import Core
import SwiftUI

extension Level {
  var print: Print {
    switch self {
    case .read: Print(.loupe, .c)
    case .plan: Print(.bulb, .b)
    case .write: Print(.pencil, .d)
    case .exec: Print(.match, .g)
    }
  }
}

/// MCP: who may use moi, what is open now, and what they did.
struct SessionsPage: View {
  @Environment(Desk.self) private var desk
  @State private var half = 0
  @State private var hours = 4

  var body: some View {
    let s = desk.all.sessions
    Page(title(s), sub: sub(s), art: art(s)) {
      Choice([(0, "Sessions"), (1, "Activity")], $half)
      Halves(half: half) {
        if half == 0 { sessions(s) } else { activity(s) }
      }
    }
  }

  private func title(_ s: Sessions) -> String {
    if half == 1 { return "What they did" }
    return s.grants.isEmpty
      ? "Nobody can use moi"
      : Say.plural(s.grants.count, "session can use moi", "sessions can use moi")
  }
  private func sub(_ s: Sessions) -> String {
    if half == 1 { return "Every call, newest first. Changes are in Logs too." }
    guard !s.grants.isEmpty else { return "Claude or ChatGPT, once you let one in." }
    return "\(Self.names(s.grants)), \(s.grants.count > 1 ? "each " : "")with what you let it do."
  }
  /// Claude and ChatGPT: the names without the devices they are on.
  static func names(_ grants: [Grant]) -> String {
    var all: [String] = []
    for g in grants where !all.contains(Say.whom(g.name)) { all.append(Say.whom(g.name)) }
    return all.count < 2
      ? all.first ?? "" : all.dropLast().joined(separator: ", ") + " and " + (all.last ?? "")
  }

  private static let kinds: [Picture] = [
    .tag, .loupe, .box, .match, .bell, .safe, .computer, .door, .pencil, .ticket,
  ]
  private func art(_ s: Sessions) -> Art {
    if half == 1 {
      return .crowd(
        Self.kinds.enumerated().map { i, k in
          i < s.calls.count
            ? Print(s.calls[i].sign.picture, s.calls[i].sign.inks) : Print(k, .ghost)
        })
    }
    if s.grants.isEmpty {
      return .row([Print(.loupe, .ghost), Print(.pencil, .ghost), Print(.match, .ghost)])
    }
    return .row(s.grants.prefix(8).map(\.level.print))
  }

  @ViewBuilder private func sessions(_ s: Sessions) -> some View {
    if desk.all.isForSessionsOnly, !desk.all.needs.isEmpty {
      ForEach(desk.all.needs) { NeedRow(need: $0) }
      Heading("Sessions")
    }
    VStack(spacing: 12) {
      ForEach(s.grants) { g in
        let deed = Deed.endSession(g.id)
        Row(
          g.name, "\(g.level.rawValue) · \(Say.roughly(g.until - desk.now)) left",
          gone: desk.shows(deed)
        ) {
          Key("End", of: deed) { desk.end(session: g) }
        }
        .transition(.move(edge: .trailing).combined(with: .opacity))
      }
    }
    .animation(Move.spring, value: s.grants.map(\.id))
    if !s.windows.isEmpty {
      Heading("Open now")
      ForEach(s.windows) { OpenWindow(window: $0) }
    }
    root(s)
    if let address = s.address {
      Heading("Add a chat")
      Card {
        Text("In Claude or ChatGPT, add a connector with this address.").face(13.5)
          .foregroundStyle(Ink.quiet).padding(.bottom, 12)
        Held(address) {
          desk.copy(address, says: "Copied.", "Add it as a connector in Claude or ChatGPT.")
        }
      }
    }
  }

  @ViewBuilder private func root(_ s: Sessions) -> some View {
    let may = s.grants.filter { g in
      g.level == .exec && !s.windows.contains { $0.kind == .root && $0.grant == g.id }
    }
    if !may.isEmpty {
      Heading("Root on this server")
      Card {
        Text("Off. While it is on, that session's commands run as root without asking.").face(13.5)
          .foregroundStyle(Ink.quiet).padding(.bottom, 12)
        Choice([(1, "1 hour"), (4, "4 hours"), (12, "12 hours")], $hours)
        ForEach(may) { g in
          Key("Turn it on for \(g.name)", .main, .wide, of: .root(g.id, hours: hours)) {
            desk.root(g, hours: hours)
          }
          .padding(.top, 12)
        }
      }
    }
  }

  @ViewBuilder private func activity(_ s: Sessions) -> some View {
    if s.calls.isEmpty { Nothing() }
    ForEach(s.calls) { c in
      Row(c.command, [Say.when(c.at, desk.now), c.who, c.note].joined()) {
        SmallPrint(Print(c.sign.picture, c.sign.inks))
      }
    }
  }
}

/// The half of a page that a choice above it changes: it comes as one block, from the side it was chosen on.
struct Halves<Content: View>: View {
  let half: Int
  let content: Content
  @State private var x = 0.0
  @Environment(\.accessibilityReduceMotion) private var still

  init(half: Int, @ViewBuilder content: () -> Content) {
    self.half = half
    self.content = content()
  }
  var body: some View {
    VStack(alignment: .leading, spacing: 12) { content }
      .offset(x: still ? 0 : x)
      .opacity(1 - abs(x) / 46)
      .onChange(of: half) { was, now in
        x = now > was ? 46 : -46
        withAnimation(Move.spring) { x = 0 }
      }
  }
}

/// There is nothing in this list yet.
struct Nothing: View {
  var words = "Nothing yet."
  var body: some View {
    Card { Text(words).face(13.5).foregroundStyle(Ink.quiet) }
  }
}

/// A window on MCP: who, how long still, and what was done.
private struct OpenWindow: View {
  let window: SessionWindow
  @Environment(Desk.self) private var desk

  private func opens() {
    Feel.play(.tap, .paper)
    desk.go(window.kind == .root ? .root(window.grant) : .writes(window.grant))
  }

  var body: some View {
    let root = window.kind == .root, left = Say.span(window.until - desk.now)
    Row(
      "\(window.name) \(root ? "has root" : "writes without asking")",
      root ? "\(left) left" : "\(left) left · \(Say.plural(window.changes, "change", "changes"))"
    ) {
      SmallPrint(root ? Print(.match, .g) : Print(.pencil, .d))
    } end: {
      Key("End", of: .end(window.kind, of: window.grant)) {
        Task { _ = await desk.end(window: window) }
      }
    }
    .onTapGesture(perform: opens)
    .accessibilityAction(named: "Open", opens)
  }
}

/// One window: while it is open the session asks nobody, and here is what it does.
struct WindowPage: View {
  let grant: String
  let kind: SessionWindow.Kind
  @Environment(Desk.self) private var desk
  @State private var leaves = 0
  @State private var opened = Date.now

  var body: some View {
    let found = desk.all.sessions.windows.first { $0.grant == grant && $0.kind == kind }
    Group {
      if let found {
        if kind == .root { root(found) } else { writes(found) }
      } else if leaves == 0 {
        GonePage(
          kind == .root ? .match : .pencil,
          "This \(kind == .root ? "root" : "write") window has ended",
          "What was done in it is in Activity and in Logs.", to: "To MCP", at: .sessions)
      }
    }
    .task(id: found?.id) {
      if found != nil { await desk.moi.follow(window: kind, of: grant) }
    }
  }

  private func left(_ w: SessionWindow) -> some View {
    let s = w.until - desk.now, whole = max(1, w.until - (w.from ?? w.until - 3600))
    return TimeLeftLine(
      share: Double(s) / Double(whole), "\(s >= 3600 ? Say.span(s) : Say.roughly(s)) left",
      "until \(Say.clock(w.until))")
  }

  private var cue: PrintCue? { leaves > 0 ? PrintCue(.leaves(), id: leaves) : nil }

  private func root(_ w: SessionWindow) -> some View {
    Page(
      "\(w.name) has root", sub: "Every command shows here as it runs, and is kept in Logs.",
      art: .one(Print(.match, .g, cell: 4.2), height: 200, cue: cue)
    ) {
      left(w)
      if let ran = desk.moi.ran[w.page] {
        if ran.isEmpty {
          Foot("Nothing has run yet.")
        } else {
          VStack(spacing: 0) {
            ForEach(Array(ran.enumerated()), id: \.element.id) { i, r in
              if i > 0 { Dashes() }
              Command(ran: r)
            }
          }
          .padding(.horizontal, 15).padding(.vertical, 4)
          .foregroundStyle(Ink.text)
          .acetate()
          .animation(Move.spring, value: ran.map(\.id))
        }
      } else {
        Coming("Reading what ran", seconds: 2, since: opened)
      }
    }
    .dock { end(w) }
  }

  private func writes(_ w: SessionWindow) -> some View {
    Page(
      "\(w.name) writes without asking",
      sub: w.from.map { "You opened this at \(Say.clock($0))\(w.why.map { ", \($0)" } ?? "")." },
      art: .one(Print(.pencil, .d, cell: 4.2, fit: 1.02), height: 180, cue: cue)
    ) {
      left(w)
      Heading("Done in this window")
      if let ran = desk.moi.ran[w.page] {
        if ran.isEmpty { Text("Nothing yet.").face(13.5).foregroundStyle(Ink.quiet) }
        ForEach(ran) { r in
          Row(r.command, [r.isRunning ? "now" : Say.clock(r.at), r.note].joined()) {
            SmallPrint(Print(r.sign.picture, r.sign.inks))
          } end: {
            if r.isRunning {
              Step(.runs)
            } else if let code = r.undo {
              Mono(code).foregroundStyle(Ink.quiet)
            }
          }
        }
      } else {
        Coming("Reading what it did", seconds: 2, since: opened)
      }
      Foot("Root, secrets, an undo, an answer that is yours and data gone for good still ask you.")
    }
    .dock {
      HStack(spacing: 10) {
        Key("1 hour more", .plain, .wide, of: .hourMore(grant)) { desk.more(w) }
        end(w)
      }
    }
  }

  private func end(_ w: SessionWindow) -> some View {
    Key("End it now", .main, .wide, of: .end(kind, of: grant)) {
      Task {
        guard await desk.end(window: w) else { return }
        leaves += 1
        Feel.play(.thud, .peel)
        try? await Task.sleep(for: .milliseconds(320))
        desk.back()
      }
    }
  }

  /// A command of root's: one that is new types itself out. A tap shows it whole.
  private struct Command: View {
    let ran: Ran
    @State private var shown = 0
    @State private var open = false
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
      HStack(alignment: .firstTextBaseline, spacing: 10) {
        Text(ran.isRunning ? "now" : Say.clock(ran.at)).foregroundStyle(Ink.quiet)
        Text(ran.isRunning && !still ? String(ran.command.prefix(shown)) : ran.command)
          .lineLimit(open ? nil : 1)
          .frame(maxWidth: .infinity, alignment: .leading)
          .accessibilityLabel(ran.command)
        if ran.isRunning {
          Step(.runs)
        } else {
          Text("\(ran.exit)").bold().foregroundStyle(ran.exit == 0 ? Ink.up : Ink.bad)
            .accessibilityLabel(ran.exit == 0 ? "went well" : "failed with \(ran.exit)")
        }
      }
      .face(12, .regular, .mono)
      .padding(.vertical, 9)
      .contentShape(.rect)
      .onTapGesture { withAnimation(Move.spring) { open.toggle() } }
      .task {
        guard ran.isRunning, !still else { return }
        while shown < ran.command.count, !Task.isCancelled {
          shown += 1
          try? await Task.sleep(for: .milliseconds(18))
        }
      }
    }
  }
}

struct RootPage: View {
  let grant: String
  var body: some View { WindowPage(grant: grant, kind: .root) }
}
struct WritesPage: View {
  let grant: String
  var body: some View { WindowPage(grant: grant, kind: .write) }
}

/// Something is on its way, for about so many seconds.
struct Coming: View {
  let words: String
  let seconds: Double
  let since: Date
  init(_ words: String, seconds: Double, since: Date) {
    (self.words, self.seconds, self.since) = (words, seconds, since)
  }
  var body: some View {
    VStack(spacing: 7) {
      Ends(
        words,
        seconds < 60
          ? "about \(Int(seconds)) seconds"
          : seconds < 120 ? "about a minute" : "about \(Int((seconds / 60).rounded())) minutes")
      ComingDots(seconds: seconds, since: since)
    }
    .accessibilityElement(children: .combine)
  }
}

/// A chat asks to be let in: what it may do, until when, and how it is called.
struct LetInPage: View {
  @Environment(Desk.self) private var desk
  @State private var level = Level.write
  @State private var days = 7
  @State private var name = ""

  private struct Kind {
    let level: Level
    let says: String, line: String
    let picture: Picture
    let inks: Inks
  }
  private static let kinds = [
    Kind(
      level: .read, says: "look",
      line: "It sees everything moi shows, secrets masked. It changes nothing.", picture: .loupe,
      inks: .h),
    Kind(
      level: .plan, says: "look and plan",
      line: "It can also plan any change, without making it.", picture: .bulb, inks: .b),
    Kind(
      level: .write, says: "change things", line: "Sensitive writes still wait for you.",
      picture: .pencil, inks: .g),
    Kind(
      level: .exec, says: "root",
      line: "It can run anything as root. On this server each command waits for you.",
      picture: .match, inks: .a),
  ]

  var body: some View {
    if let adding = desk.all.sessions.adding {
      page(adding)
    } else {
      GonePage(
        .key, "Nobody asks to be let in", "It may have been answered already, or it ran out.",
        to: "To MCP", at: .sessions)
    }
  }

  private func page(_ it: Adding) -> some View {
    Page(
      "What may \(it.app) do?", sub: "You can change or end this any time, on MCP.",
      art: .row(
        Self.kinds.map { Print($0.picture, $0.level == level ? $0.inks : .pb) }, height: 98),
      bare: true
    ) {
      LazyVGrid(columns: [GridItem(spacing: 12), GridItem()], spacing: 12) {
        ForEach(Self.kinds, id: \.level) { tile($0) }
      }
      Foot(Self.kinds.first { $0.level == level }?.line ?? "")
      Heading("Until")
      Choice([(1, "1 d"), (7, "7 d"), (30, "30 d")], $days)
      Heading("Its name")
      Field(it.name, text: $name, name: "Its name")
    }
    .dock {
      HStack(spacing: 10) {
        Key("Cancel", .plain, .wide) { desk.back() }.frame(maxWidth: 124)
        Key("Allow it", .main, .wide) {
          let called = name.trimmingCharacters(in: .whitespaces)
          desk.letIn(it, level: level, days: days, name: called.isEmpty ? it.name : called)
        }
      }
    }
    .onChange(of: level) { days = level < .write ? 30 : 7 }
  }

  private func tile(_ one: Kind) -> some View {
    let on = one.level == level
    return Button {
      guard !on else { return }
      Feel.play(.tick, .paper)
      withAnimation(Move.spring) { level = one.level }
    } label: {
      VStack(spacing: 2) {
        PrintView(
          Print(one.picture, on ? .d : .pa, cell: 3, fit: 1.05), height: 84, touch: false,
          heard: false)
        Text(one.level.rawValue).face(15, .semibold).padding(.top, 6)
        Text(one.says).face(12.5).foregroundStyle(Ink.quiet)
      }
      .padding(.bottom, 11)
      .frame(maxWidth: .infinity)
      .foregroundStyle(Ink.text)
      .background(Ink.film)
      .clipShape(.rect(cornerRadius: 22, style: .continuous))
      .overlay {
        RoundedRectangle(cornerRadius: 22, style: .continuous)
          .strokeBorder(on ? Ink.pink : Ink.line.opacity(0.5), lineWidth: on ? 2 : 0.8)
      }
    }
    .buttonStyle(Gives())
    .accessibilityAddTraits(on ? .isSelected : [])
  }
}
