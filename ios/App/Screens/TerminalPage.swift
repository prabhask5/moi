import Core
import SwiftUI

/// The server's own shell, from edge to edge.
struct TerminalPage: View {
  /// When a program last asked for the clipboard.
  @State private var asked: ContinuousClock.Instant?
  @Environment(Desk.self) private var desk
  @Environment(\.screen) private var screen
  @Environment(\.openURL) private var openURL

  /// By day its ground is blue. The frame is dark over it all the same, for the clock: what iOS itself has counts.
  private var isNight: Bool {
    let scene = UIApplication.shared.connectedScenes.first
    return desk.choices.night
      ?? ((scene as? UIWindowScene)?.screen.traitCollection.userInterfaceStyle != .light)
  }

  var body: some View {
    let line = desk.shell.line
    let look = Self.look(night: isNight)
    ZStack {
      Color(uiColor: .of(look.ground)).ignoresSafeArea()
      if let line {
        switch line.state {
        case .failed(let why): Closed(why: why) { line.again() }
        case .locked, .closed: asks
        default:
          TerminalPane(
            line: line, look: look, under: desk.hasBar ? 92 : 24,
            links: { opens($0) }, puts: { copies($0) },
            copied: { desk.done("Copied.") }, ticks: { Feel.play(.tick) },
            typing: { desk.types = $0 }
          )
          .id(ObjectIdentifier(line))
          // the clock, the tools and what floats beside them stand over it
          .padding(.top, screen.top + 47)
          .ignoresSafeArea(.container)
          if line.state == .opening { Opens().allowsHitTesting(false) }
        }
      } else {
        asks
      }
    }
    .foregroundStyle(Color(uiColor: .of(look.words)))
    .onAppear { Feel.play(.tube) }
    .onChange(of: line?.state) { was, now in
      if now == .lost {
        desk.isle.say(
          Isle.News(
            key: "line", mark: .lamp(false), title: "The connection was lost",
            words: "What runs goes on. It comes back by itself."))
      } else {
        desk.isle.take(back: "line")
      }
    }
    .onDisappear {
      desk.isle.take(back: "line")
      desk.types = false
    }
  }

  private func opens(_ url: URL) {
    asksFor("Open this address?", url.absoluteString, "Open it") { openURL(url) }
  }
  private func copies(_ words: String) {
    // a program that asks again and again is heard once in a minute
    let now = ContinuousClock.now
    guard desk.over == nil, asked.map({ now - $0 > .seconds(60) }) ?? true else { return }
    asked = now
    let all = words.trimmingCharacters(in: .whitespacesAndNewlines)
    let some = all.count > 160 ? "\(all.prefix(160))…" : all
    asksFor("Let a program copy this?", "It goes on your clipboard: \(some)", "Copy it") {
      desk.copy(words)
    }
  }
  /// One question at a time: what a program asks for never takes the place of another.
  private func asksFor(_ title: String, _ line: String, _ verb: String, yes: @escaping () -> Void) {
    guard desk.over == nil, desk.top.place == .terminal else { return }
    Feel.play(.tap, .paper)
    desk.asks(.sure(Desk.Question(title: title, line: line, verb: verb, yes: yes)))
  }

  private var asks: some View {
    Closed(title: "Terminal is closed", why: "Your passcode opens it.", verb: "Open it") {
      desk.terminal()
    }
  }

  private static func look(night: Bool) -> TerminalLook {
    TerminalLook(
      ground: night ? 0x0F1016 : 0x2B3A8F, words: night ? 0xE6E3F4 : 0xF5F0E6, cursor: 0xFF7EB6,
      colours: [
        night ? 0x2C3052 : 0x1D2869, 0xFF9C8F, 0x9CE0BA, 0xFFD98A, 0xB9C4F6, 0xFF9DC8, 0xA5DFF0,
        0xF5F0E6, 0x8F9BD8, 0xFFB8AE, 0xB9ECD0, 0xFFE6B0, 0xD5D8EC, 0xFF7EB6, 0xC6ECF7, 0xFFFFFF,
      ])
  }
}

/// Where the shell would be, and isn't.
private struct Closed: View {
  var title = "Terminal did not open"
  let why: String?
  var verb = "Try again"
  let again: () -> Void
  var body: some View {
    VStack(spacing: 10) {
      Text(title).face(15, .semibold)
      Text(why ?? "Your server didn't answer. It is tried again by itself.").face(13.5)
        .multilineTextAlignment(.center).opacity(0.8)
      Key(verb, action: again).padding(.top, 6)
    }
    .frame(maxWidth: 320)
    // its ground is dark by day, too
    .environment(\.colorScheme, .dark)
  }
}

/// Nothing for 320 ms, then what it waits for.
private struct Opens: View {
  @State private var seen = false
  var body: some View {
    HStack(spacing: 10) {
      WaitingDots()
      Text("Opening the shell").face(13.5)
    }
    .opacity(seen ? 0.8 : 0)
    .environment(\.colorScheme, .dark)
    .task {
      try? await Task.sleep(for: .milliseconds(320))
      withAnimation(.easeOut(duration: 0.2)) { seen = true }
    }
  }
}
