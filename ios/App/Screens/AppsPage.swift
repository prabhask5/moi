import Core
import SwiftUI

extension ServerApp {
  /// Down, or on its way back from it.
  var wasDown: Bool { state == .down || (work != nil && since != nil) }
  /// What runs in containers of the server can be stopped and started; the rest has its own page, or none.
  var runs: Bool { containers != 0 }

  func mutedWords(_ now: Int) -> String? {
    switch muted(now: now) {
    case .no: return nil
    case .untilItIsUp: return "muted until it is up"
    case .until(let at):
      let words = Say.roughly(max(60, at - now + 59))
      return "muted for \(words == "60 min" || words == "1 h" ? "1 hour" : words)"
    }
  }

  var whoWords: String {
    switch who {
    case .you: "only you"
    case .anyone: "anyone"
    case .home: "at home"
    }
  }

  var lamp: (Lamp.Kind, String) {
    switch state {
    case .up: (.up, "up")
    case .down: (.down, "down")
    case .starting: (.wait, "starting")
    case .updating: (.wait, "updating")
    case .stopped: (.off, "stopped")
    case .unwatched: (.off, "not watched")
    }
  }

  func box(cell: Double? = nil, fit: Double = 1) -> Print {
    Print(
      "box", state == .up || state == .unwatched ? inks : "ghost", cell: cell, fit: fit,
      fell: state == .down, waits: state == .starting || state == .updating)
  }

  /// On its own page.
  var portrait: Print { box(cell: 4.2, fit: 1.06) }

  /// The one thing to say of it, or nothing.
  func line(_ now: Int) -> String? {
    if state == .stopped { return "You stopped it. Nobody can open it." }
    if wasDown {
      var reason = why ?? "It does not answer"
      if reason.hasSuffix(".") { reason.removeLast() }
      let muted = mutedWords(now).map { " \(Say.capital($0))." } ?? ""
      return reason + (since.map { " since \(Say.when($0, now))" } ?? "") + "." + muted
    }
    if let next { return "\(next) is ready\(version.map { ", you have \($0)" } ?? "")." }
    return nil
  }

  func isInDevbox(_ all: Moi) -> Bool { all.devbox?.names.contains(address) ?? false }
  func place(_ all: Moi) -> String {
    isInDevbox(all) ? "Runs in devbox." : "Runs on the server itself."
  }

  /// 24 hours for the dots: 1 up, 0 down, nil not looked.
  var hours: [Int?] { day.map { $0.map { $0 ? 1 : 0 } } }
}

/// All apps, the one that is down first.
struct AppsPage: View {
  @Environment(Desk.self) private var desk

  var body: some View {
    let apps = desk.all.apps
    let sorted = apps.filter(\.wasDown) + apps.filter { !$0.wasDown }
    Page(
      Say.appsTitle(apps), sub: Say.appsNote(apps),
      art: apps.isEmpty ? .none : .crowd(sorted.map { $0.box() })
    ) {
      let ready = apps.contains(where: \.hasUpdate) && !apps.contains { $0.state == .updating }
      if ready {
        Key("Update all", apps.contains(where: \.wasDown) ? .plain : .main, of: .updateAll) {
          desk.updateAll()
        }
      }
    } content: {
      if apps.isEmpty {
        Says(
          "A name for an app",
          "This gives a running app an address, for you, for others or at home."
        ) { InTerminal("moi route add") }
      }
      ForEach(sorted) { AppCard(app: $0) }
    }
    .animation(Move.spring, value: sorted.map(\.id))
  }
}

/// A command, and the way to Terminal, where it is typed and not sent.
struct InTerminal: View {
  let command: String
  var main = true
  @Environment(Desk.self) private var desk
  init(_ command: String, main: Bool = true) {
    self.command = command
    self.main = main
  }
  var body: some View {
    VStack(spacing: 12) {
      Held(command)
      Key("Open in Terminal", main ? .main : .plain, .wide) { desk.terminal(command) }
    }
  }
}

/// Dots for the last 24 hours, and their share.
private struct LastDay: View {
  let app: ServerApp
  var body: some View {
    VStack(spacing: 7) {
      DayDots(app.hours)
      Ends("last 24 hours", Say.share(app.up24))
    }
  }
}

/// Two quiet words at the ends of a line.
struct Ends: View {
  let a: String, b: String
  init(_ a: String, _ b: String) { (self.a, self.b) = (a, b) }
  var body: some View {
    HStack {
      Text(a)
      Spacer(minLength: 8)
      Text(b)
    }
    .face(12.5).foregroundStyle(Ink.quiet)
  }
}

/// What an app is going through: the step it is at, and how far.
private struct AtWork: View {
  let app: ServerApp
  var body: some View {
    VStack(alignment: .leading, spacing: 13) {
      Text(app.work?.step ?? "Starting it").face(12.5).foregroundStyle(Ink.quiet)
        .contentTransition(.opacity)
      DotMeter(app.work?.done ?? 0)
    }
    .animation(.easeOut(duration: 0.3), value: app.work)
  }
}

/// An app on its card. The card opens its page; held, it offers what that page has.
struct AppCard: View {
  let app: ServerApp
  @Environment(Desk.self) private var desk
  /// Where its picture stands on the screen.
  @State private var picture = CGRect.zero

  var body: some View {
    let now = desk.now
    let line = app.line(now)
    Card {
      HStack(alignment: .top, spacing: 12) {
        SmallPrint(app.box(cell: 1.9), size: 52, done: app.work?.done)
          .onGeometryChange(for: CGRect.self) {
            $0.frame(in: .global)
          } action: {
            picture = $0
          }
        ViewThatFits(in: .horizontal) {
          HStack(alignment: .top, spacing: 8) {
            name
            Spacer(minLength: 0)
            StateWords(app.lamp.0, app.lamp.1).padding(.top, 3)
          }
          VStack(alignment: .leading, spacing: 6) {
            name
            StateWords(app.lamp.0, app.lamp.1)
          }
        }
        .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
      }
      LastDay(app: app).padding(.top, 14)
      HStack {
        if let line {
          Text(line)
        } else if app.memory == nil, !app.runs {
          Text(app.place(desk.all))
        } else {
          Text("\(Say.gb(app.memory)) memory")
          Spacer(minLength: 8)
          Text("\(Say.percent(app.cpu)) processor")
        }
      }
      .face(14).padding(.top, 11)
      if app.isAtWork {
        AtWork(app: app).padding(.top, 7)
      } else {
        AppKeys(app: app).padding(.top, 12)
      }
    }
    .contentShape(.contextMenuPreview, .rect(cornerRadius: 22, style: .continuous))
    .onTapGesture {
      desk.go(.app(app.id), out: picture, app.portrait, height: AppPage.height)
    }
    .contextMenu { AppMenu(app: app).environment(desk) }
    .accessibilityElement(children: .contain)
    .accessibilityAction(named: "Open \(app.name)") { desk.go(.app(app.id)) }
  }

  private var name: some View {
    VStack(alignment: .leading, spacing: 1) {
      Text(app.name).face(16, .semibold)
      Text([Broken.at(app.address), app.whoWords].dotted()).face(12.5)
        .foregroundStyle(Ink.quiet)
    }
  }
}

/// The buttons of a card: the one that matters first.
private struct AppKeys: View {
  let app: ServerApp
  @Environment(Desk.self) private var desk
  var body: some View {
    HStack(spacing: 10) {
      if !app.runs {
        if app.isInDevbox(desk.all) { Key("Open devbox") { desk.go(.devbox) } }
        if app.state == .down { MuteKey(app: app) }
      } else {
        switch app.state {
        case .stopped: Key("Start", .main, of: .start(app.id)) { desk.start(app) }
        case .down:
          Key("Restart", .main, of: .restart(app.id)) { desk.restart(app) }
          MuteKey(app: app)
        default:
          if app.hasUpdate { Key("Update", .main, of: .update(app.id)) { desk.update(app) } }
          Key("Restart", of: .restart(app.id)) { desk.restart(app) }
        }
      }
    }
  }
}

private struct MuteKey: View {
  let app: ServerApp
  @Environment(Desk.self) private var desk
  var body: some View {
    if app.mutedWords(desk.now) != nil {
      Key("Ring again", of: .mute(app.id, .off)) { desk.ring(app) }
    } else {
      Key("Mute", of: .mute(app.id, .hour)) { desk.mute(app) }
    }
  }
}

private struct WatchKey: View {
  let app: ServerApp
  @Environment(Desk.self) private var desk
  var body: some View {
    if app.hasMonitor {
      if app.state == .unwatched {
        Key("Watch again", of: .watch(app.id)) { desk.watch(app) }
      } else {
        Key("Stop watching", of: .unwatch(app.id)) { desk.unwatch(app) }
      }
    }
  }
}

/// What the card of an app offers when it is held.
private struct AppMenu: View {
  let app: ServerApp
  @Environment(Desk.self) private var desk
  var body: some View {
    Group {
      if app.isAtWork {
        EmptyView()
      } else if !app.runs {
        if app.isInDevbox(desk.all) { Button("Open devbox") { desk.go(.devbox) } }
      } else if app.state == .stopped {
        Button("Start") { desk.start(app) }
      } else {
        Button("Restart") { desk.restart(app) }
        if app.hasUpdate { Button("Update") { desk.update(app) } }
        Button("Stop", role: .destructive) { desk.stop(app) }
      }
      if app.hasMonitor {
        if app.state == .unwatched {
          Button("Watch again") { desk.watch(app) }
        } else {
          Button("Stop watching") { desk.unwatch(app) }
        }
      }
    }
    .disabled(desk.away)
  }
}

/// One app, whole.
struct AppPage: View {
  static let height = 170.0
  let id: String
  @Environment(Desk.self) private var desk

  var body: some View {
    if let app = desk.all.apps.first(where: { $0.id == id }) {
      page(app)
    } else {
      GonePage(
        .box, "No app has this name", "It may have been removed.", to: "To Apps", at: .apps)
    }
  }

  private func page(_ app: ServerApp) -> some View {
    Page(
      app.name, sub: sub(app),
      art: .one(app.portrait, height: Self.height, done: app.work?.done)
    ) {
      StateWords(app.lamp.0, app.lamp.1).padding(.top, 10)
    } content: {
      top(app)
      Card {
        LastDay(app: app)
        Ends("last 30 days", Say.share(app.up30, 2)).padding(.top, 2)
      }
      ForEach([Metric.ping, .amem, .acpu].filter { !app.without.contains($0) }, id: \.self) { m in
        GraphCard(
          m, of: app.id,
          line: m == .ping ? (app.state == .unwatched ? "not asked now" : "asked every minute") : ""
        )
      }
      Heading("About it")
      about(app)
      if !app.isAtWork {
        Flow {
          if app.runs {
            if app.state == .stopped {
              Key("Start", of: .start(app.id)) { desk.start(app) }
            } else {
              Key("Restart", of: .restart(app.id)) { desk.restart(app) }
              Key("Stop", of: .stop(app.id)) { desk.stop(app) }
            }
          } else if app.isInDevbox(desk.all) {
            Key("Open devbox") { desk.go(.devbox) }
          }
          WatchKey(app: app)
        }
        .padding(.top, 4)
      }
    }
  }

  private func sub(_ app: ServerApp) -> String? {
    if app.isAtWork {
      return "Away for about \(app.state == .updating ? "a minute" : "20 seconds")."
    }
    return app.line(desk.now)
      ?? app.upSince.map { "Up for \(Say.roughly(desk.now - $0))." }
  }

  @ViewBuilder private func top(_ app: ServerApp) -> some View {
    if app.isAtWork {
      Card { AtWork(app: app) }
    } else if app.state == .down {
      Says(
        app.runs ? "Restart it" : "It does not answer",
        app.downNote ?? "It may come back by itself."
      ) {
        HStack(spacing: 10) {
          if app.runs {
            Key("Restart", .main, of: .restart(app.id)) { desk.restart(app) }
          } else if app.isInDevbox(desk.all) {
            Key("Open devbox") { desk.go(.devbox) }
          }
          MuteKey(app: app)
        }
      }
    } else if let next = app.next, app.canUpdate, app.state != .stopped {
      Says(
        app.version.map { "\($0) → \(next)" } ?? "\(next) is ready",
        "Its data is copied first. About a minute."
      ) { Key("Update", .main, .wide, of: .update(app.id)) { desk.update(app) } }
    }
  }

  private func about(_ app: ServerApp) -> some View {
    Facts([
      ("Address", Broken.at(app.address)),
      ("At home", app.home == app.address ? nil : app.home.map(Broken.at)),
      ("Who may open it", app.whoWords), ("Version", app.version),
      (
        "Runs",
        app.runs
          ? Say.plural(app.containers, "container", "containers")
          : String(app.place(desk.all).dropFirst(5).dropLast())
      ),
      ("Backed up", app.backedUp.map { Say.dayAndClock($0, desk.now) }),
      ("Named by", app.by == "moi" ? nil : app.by),
    ])
  }
}

/// What an address led to is not there: its picture without the colours, and the way on.
struct GonePage: View {
  let picture: Picture
  let title: String, sub: String, to: String
  let at: Place
  @Environment(Desk.self) private var desk
  init(_ picture: Picture, _ title: String, _ sub: String, to: String, at: Place) {
    (self.picture, self.title, self.sub, self.to, self.at) = (picture, title, sub, to, at)
  }
  var body: some View {
    Page(
      title, sub: sub, art: .one(Print(picture, .ghost, cell: 4.2, fit: 1.04, thin: 0.35))
    ) {
      Key(to, .main, .wide) { desk.go(at) }.padding(.top, 6)
    }
  }
}

/// Buttons one after another, in as many lines as they need.
nonisolated struct Flow: Layout {
  var space = 10.0
  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    let wide = proposal.width ?? .infinity
    let all = lines(wide, subviews)
    return CGSize(
      width: proposal.width ?? all.map(\.width).max() ?? 0,
      height: all.reduce(0) { $0 + $1.height } + space * Double(max(0, all.count - 1)))
  }
  func placeSubviews(
    in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
  ) {
    var y = bounds.minY
    for line in lines(bounds.width, subviews) {
      var x = bounds.minX
      for i in line.all {
        let size = subviews[i].sizeThatFits(ProposedViewSize(width: bounds.width, height: nil))
        subviews[i].place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
        x += size.width + space
      }
      y += line.height + space
    }
  }
  private func lines(_ wide: Double, _ views: Subviews) -> [(
    all: [Int], width: Double, height: Double
  )] {
    var out: [(all: [Int], width: Double, height: Double)] = []
    for i in views.indices {
      let size = views[i].sizeThatFits(ProposedViewSize(width: wide, height: nil))
      if var last = out.last, last.width + space + size.width <= wide {
        last.all.append(i)
        last.width += space + size.width
        last.height = max(last.height, size.height)
        out[out.count - 1] = last
      } else {
        out.append(([i], size.width, size.height))
      }
    }
    return out
  }
}
