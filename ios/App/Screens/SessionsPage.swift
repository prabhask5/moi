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
  @State private var half = isStep("mcp-what-they-did") || isStep("mcp-no-call-yet") ? 1 : 0
  @State private var hours = 4
  @Environment(\.leaf) private var leaf
  @State private var swells = 0
  private var cue: PrintCue? { swells > 0 ? PrintCue(.swells, id: swells) : nil }

  var body: some View {
    let s = desk.all.sessions
    Page(title(s), sub: sub(s), art: art(s)) {
      Choice([(0, "Sessions"), (1, "Activity")], $half)
      Halves(half: half) {
        if half == 0 { sessions(s) } else { activity(s) }
      }
    }
    .task { await desk.rests(leaf) { swells += 1 } }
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
        }, cue: cue)
    }
    if s.grants.isEmpty {
      return .row([Print(.loupe, .ghost), Print(.pencil, .ghost), Print(.match, .ghost)])
    }
    return .row(s.grants.prefix(8).map(\.level.print), cue: cue)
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
          gone: desk.shows(deed),
          end: {
            Key("End", of: deed) { desk.end(session: g) }
          }
        )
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
      Row(
        c.command, [Say.when(c.at, desk.now), c.who, c.note].dotted(),
        lead: {
          SmallPrint(Print(c.sign.picture, c.sign.inks))
        })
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
    let root = window.kind == .root
    let left = Say.span(window.until - desk.now)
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
    let s = w.until - desk.now
    let whole = max(1, w.until - (w.from ?? w.until - 3600))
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
        OnItsWay("Reading what ran", seconds: 2, since: opened)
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
          Row(r.command, [r.isRunning ? "now" : Say.clock(r.at), r.note].dotted()) {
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
        OnItsWay("Reading what it did", seconds: 2, since: opened)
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

/// Something is on its way, for about so many seconds.
struct OnItsWay: View {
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

/// A chat asks to be let in. What it may do is chosen where it began: no server takes that from an app yet.
struct LetInPage: View {
  @Environment(Desk.self) private var desk
  @Environment(\.openURL) private var openURL

  var body: some View {
    if let adding = desk.all.sessions.adding {
      Page(
        "\(adding.app) asks to be let in",
        sub: [adding.name, adding.device].dotted(),
        art: .row(
          [Print(.loupe, .h), Print(.bulb, .b), Print(.pencil, .g), Print(.match, .a)], height: 98)
      ) {
        Says(
          "What it may do is chosen in the browser",
          "There you say whether it may look, plan or change things, until when, and how it is called."
        ) {
          if let address = desk.moi.address {
            Key("Open moi in Safari", .main, .wide) { openURL(address.origin) }
          }
        }
      }
    } else {
      GonePage(
        .key, "Nobody asks to be let in", "It may have been answered already, or it ran out.",
        to: "To MCP", at: .sessions)
    }
  }
}
