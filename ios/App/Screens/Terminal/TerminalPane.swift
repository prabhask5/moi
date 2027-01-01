import Core
import SwiftUI

/// A shell with its row of keys: all that a page shows of it. It knows no server; what it is given is the line.
struct TerminalPane: View {
  let line: Line
  let look: TerminalLook
  /// Free room under the keys while there is no keyboard: an app's own bar stands there.
  var under = 0.0
  /// Asks about a link in what a program wrote, with its whole address, and opens it after a yes.
  let links: (URL) -> Void
  /// Asks whether what a program wants there goes on the clipboard.
  let puts: (String) -> Void
  var copied: () -> Void = {}
  var ticks: () -> Void = {}
  /// The keyboard is up, or gone.
  var typing: (Bool) -> Void = { _ in }

  @State private var box = Box()
  @State private var missed: Int?
  @State private var ctrl = false
  /// How much of the screen the keyboard takes.
  @State private var keyboard = 0.0
  @State private var shut = true
  @State private var bright = true
  @AppStorage("terminal.size") private var size = 14.0
  @Environment(\.openURL) private var openURL
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var still

  var body: some View {
    VStack(spacing: 0) {
      Holder(box: box, line: line, look: look, size: size, tells: tells)
        .scaleEffect(x: 1, y: shut && !still ? 0.006 : 1)
        .brightness(bright && !still ? 0.6 : 0)
        .opacity(shut && still ? 0 : 1)
        .overlay(alignment: .bottomTrailing) { newest }
        .padding(.horizontal, 12)
      TerminalKeys(ctrl: ctrl) { key in
        box.screen?.presses(key)
        if key == .ctrl { ctrl = box.screen?.controlModifier ?? false }
        ticks()
      }
      .padding(.horizontal, 10)
      .padding(.top, 8)
      .padding(.bottom, keyboard > 0 ? keyboard + 8 : under)
      .disabled(line.state != .open)
    }
    .onAppear {
      line.ended = { leaves() }
      comes(after: 0.12)
    }
    .onChange(of: phase) { _, now in line.seen(now == .active) }
    .onReceive(
      NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)
    ) { note in
      let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
      let screen = (note.object as? UIScreen)?.bounds.height ?? 0
      rises(to: max(0, screen - (frame?.minY ?? screen)))
    }
  }

  private func rises(to height: Double) {
    guard height != keyboard else { return }
    withAnimation(.timingCurve(0.16, 1, 0.3, 1, duration: 0.38)) { keyboard = height }
    typing(height > 0)
  }

  private var newest: some View {
    Group {
      if let missed {
        Button {
          box.screen?.toNewest()
          ticks()
        } label: {
          HStack(spacing: 6) {
            if missed > 0 { Text("+\(missed.formatted())").monospacedDigit() }
            Image(systemName: "arrow.down")
          }
          .font(.system(size: 14, weight: .semibold))
          .foregroundStyle(.white)
          .padding(.horizontal, 12)
          .frame(minWidth: 44, minHeight: 44)
          .contentShape(.capsule)
        }
        .glassEffect(.regular.interactive(), in: .capsule)
        .accessibilityLabel(
          missed > 0 ? "To the newest line, \(missed) came" : "To the newest line"
        )
        .transition(.scale(scale: 0.5).combined(with: .opacity))
      }
    }
    .animation(.spring(response: 0.32, dampingFraction: 0.72), value: missed == nil)
    .padding(.bottom, 10)
  }

  /// The picture comes on as a television's does: from a line to itself.
  private func comes(after wait: Double) {
    withAnimation(.timingCurve(0.16, 1, 0.3, 1, duration: 0.36).delay(wait)) {
      shut = false
      bright = false
    }
  }

  /// `exit`: the picture closes to a line, and opens on a new session.
  private func leaves() {
    ticks()
    withAnimation(.easeIn(duration: 0.34)) {
      shut = true
      bright = true
    } completion: {
      line.another()
      comes(after: 0.06)
    }
  }

  private var tells: Tells {
    Tells(
      missed: { missed = $0 }, copied: copied, ticks: ticks, size: { size = $0 },
      released: { ctrl = false }, opens: { openURL($0) },
      links: links, puts: puts)
  }

  struct Tells {
    var missed: (Int?) -> Void
    var copied: () -> Void
    var ticks: () -> Void
    var size: (Double) -> Void
    var released: () -> Void
    var opens: (URL) -> Void
    var links: (URL) -> Void
    var puts: (String) -> Void
  }

  /// Who holds the screen for the row of keys.
  final class Box { weak var screen: TerminalScreen? }

  private struct Holder: UIViewRepresentable {
    let box: Box
    let line: Line
    let look: TerminalLook
    let size: Double
    let tells: Tells

    func makeUIView(context: Context) -> TerminalScreen {
      let screen = TerminalScreen(size: size, look: look)
      box.screen = screen
      screen.told = tells.missed
      screen.copied = tells.copied
      screen.ticks = tells.ticks
      screen.zoomed = tells.size
      screen.released = tells.released
      screen.opens = tells.opens
      screen.links = tells.links
      screen.puts = tells.puts
      screen.types = { [line] in line.type($0) }
      screen.sized = { [line] in line.resize($0) }
      line.prints = { [weak screen] bytes, anew in screen?.takes(bytes, whole: anew) }
      return screen
    }

    func updateUIView(_ screen: TerminalScreen, context: Context) {
      screen.wears(look)
      screen.isShut = !context.environment.isEnabled
    }

    static func dismantleUIView(_ screen: TerminalScreen, coordinator: ()) { screen.closes() }
  }
}

/// The keys a phone's keyboard has not: they never take it away. An arrow that is held goes on.
struct TerminalKeys: View {
  let ctrl: Bool
  let press: (TerminalScreen.Key) -> Void
  @Environment(\.isEnabled) private var on

  var body: some View {
    HStack(spacing: 0) {
      ForEach(TerminalScreen.Key.allCases, id: \.self) { key in
        Button {
          press(key)
        } label: {
          Text(key.rawValue)
            .font(.system(size: 13.5, weight: .semibold))
            .lineLimit(1)
            .foregroundStyle(key == .ctrl && ctrl ? Self.dark : .white)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
              if key == .ctrl, ctrl { Capsule().fill(Self.pink).padding(.vertical, 4) }
            }
            .contentShape(.rect)
        }
        .buttonStyle(Pressed())
        .buttonRepeatBehavior(
          [.up, .down, .left, .right].contains(key) ? .enabled : .disabled
        )
        .frame(minWidth: key == .paste ? 58 : 0)
        .accessibilityLabel(name(key))
        .accessibilityIdentifier(key.rawValue)
        .accessibilityAddTraits(key == .ctrl && ctrl ? .isSelected : [])
      }
    }
    .padding(.horizontal, 4)
    .frame(height: 48)
    .glassEffect(.regular.interactive(), in: .capsule)
    .opacity(on ? 1 : 0.45)
  }

  private static let pink = Color(red: 1, green: 0.494, blue: 0.714)
  private static let dark = Color(red: 0.106, green: 0.11, blue: 0.149)

  private func name(_ key: TerminalScreen.Key) -> String {
    switch key {
    case .esc: "Escape"
    case .tab: "Tab"
    case .ctrl: "Control, for the next key"
    case .up: "Up"
    case .down: "Down"
    case .left: "Left"
    case .right: "Right"
    case .slash: "Slash"
    case .paste: "Paste"
    }
  }

  private struct Pressed: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
      configuration.label
        .scaleEffect(configuration.isPressed ? 0.88 : 1)
        .animation(.spring(response: 0.2, dampingFraction: 0.6), value: configuration.isPressed)
    }
  }
}
