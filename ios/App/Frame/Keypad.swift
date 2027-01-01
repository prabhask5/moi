import SwiftUI

/// The keys and dots of a passcode, for the phone's own lock and for the server's. What is typed stays in here, and is
/// gone as soon as it was looked at.
@MainActor @Observable
final class Typing {
  var digits = 6
  fileprivate(set) var typed = ""
  /// Under the dots.
  var says = ""
  fileprivate(set) var checking = false
  /// The keys rest until then.
  var rests: Date?
  /// Counts the wrong ones: each shakes the dots.
  fileprivate(set) var wrong = 0

  init(digits: Int = 6) { self.digits = digits }

  var count: Int { typed.count }

  func fail(_ words: String = "Not that one.") {
    Feel.play(.error, .no)
    wrong += 1
    typed = ""
    checking = false
    says = words
  }
  func clear(_ words: String = "") {
    typed = ""
    checking = false
    says = words
  }
}

struct Keypad: View {
  let typing: Typing
  /// In a sheet the keys are a little smaller.
  var small = false
  /// At the left of the 0.
  var spare: String?
  var onSpare: () -> Void = {}
  /// All digits are there. It looks at them, and calls `fail` or goes away.
  let done: (String) -> Void

  @State private var shake = 0.0
  @Environment(\.accessibilityReduceMotion) private var calm

  var body: some View {
    VStack(spacing: 0) {
      dots.padding(.top, small ? 20 : 16)
      says.frame(height: 24).padding(.top, 5)
      Grid(horizontalSpacing: small ? 32 : 26, verticalSpacing: small ? 10 : 12) {
        ForEach(0..<3, id: \.self) { line in
          GridRow { ForEach(1..<4, id: \.self) { key("\(line * 3 + $0)") } }
        }
        GridRow {
          if let spare {
            word(spare, action: onSpare)
          } else {
            Color.clear.frame(width: 1, height: 1)
          }
          key("0")
          word("Delete") {
            guard !typing.typed.isEmpty, !typing.checking else { return }
            Feel.play(.tick, .paper)
            typing.typed.removeLast()
          }
        }
      }
      .padding(.top, 14)
    }
    .foregroundStyle(Ink.text)
    .task(id: typing.rests) { await rest() }
    .onChange(of: typing.wrong) {
      guard !calm else { return }
      shake = 1
      withAnimation(.linear(duration: 0.42)) { shake = 0 }
    }
  }

  private var dots: some View {
    HStack(spacing: typing.digits > 8 ? 8 : 14) {
      ForEach(0..<typing.digits, id: \.self) { i in
        Dot(on: i < typing.count, hops: typing.checking, order: i)
      }
    }
    .frame(height: 18)
    .modifier(Shaken(t: shake))
    .accessibilityElement()
    .accessibilityLabel("\(typing.count) of \(typing.digits) typed")
  }

  private var says: some View {
    Text(typing.says).face(14, .semibold, most: 1.2).foregroundStyle(Ink.quiet)
      .lineLimit(1).minimumScaleFactor(0.6)
      .monospacedDigit()
      .accessibilityIdentifier("tells")
  }

  private func key(_ digit: String) -> some View {
    Button {
      press(digit)
    } label: {
      Text(digit).font(.system(size: 28, weight: .medium, design: .serif))
        .frame(width: small ? 66 : 72, height: small ? 66 : 72)
        .contentShape(.circle)
    }
    .buttonStyle(Pops())
    .glassEffect(.regular.interactive(), in: .circle)
    .disabled(typing.rests != nil)
    .opacity(typing.rests != nil ? 0.36 : 1)
    .accessibilityIdentifier("key \(digit)")
  }

  private func press(_ digit: String) {
    guard !typing.checking, typing.typed.count < typing.digits else { return }
    typing.says = ""
    Feel.play(.tap, .ink)
    typing.typed += digit
    guard typing.typed.count == typing.digits else { return }
    typing.checking = true
    let all = typing.typed
    Task {
      // the last dot is seen to land before anything else happens
      try? await Task.sleep(for: .milliseconds(240))
      done(all)
    }
  }

  private func word(_ words: String, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Text(words).font(.system(size: 15, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.7)
        .frame(width: small ? 66 : 72, height: small ? 66 : 72)
        .contentShape(.rect)
    }
    .buttonStyle(Pops())
  }

  /// *Too many tries. Again in 28 seconds.*, counting down.
  private func rest() async {
    guard let until = typing.rests else { return }
    while !Task.isCancelled {
      let left = Int(until.timeIntervalSinceNow.rounded(.up))
      guard left > 0 else {
        typing.rests = nil
        typing.says = ""
        return
      }
      typing.says = "Too many tries. Again in \(Self.long(left))."
      try? await Task.sleep(for: .seconds(1))
    }
  }
  static func long(_ s: Int) -> String {
    if s < 60 { return s == 1 ? "1 second" : "\(s) seconds" }
    let m = Int((Double(s) / 60).rounded(.up))
    return m == 1 ? "1 minute" : m < 60 ? "\(m) minutes" : "1 hour"
  }

  private struct Dot: View {
    let on: Bool
    let hops: Bool
    let order: Int
    @State private var up = false
    @Environment(\.accessibilityReduceMotion) private var calm

    var body: some View {
      ZStack {
        Circle().strokeBorder(Ink.line, lineWidth: 1.5)
        if on {
          ZStack {
            Circle().fill(Ink.line).offset(x: 2, y: 2)
            Circle().fill(Ink.pink)
          }
          .transition(
            .asymmetric(
              insertion: calm ? .opacity : .offset(y: 26).combined(with: .scale(scale: 0.4)),
              removal: .opacity))
        }
      }
      .frame(width: 16, height: 16)
      .offset(y: up ? -7 : 0)
      .animation(.spring(response: 0.3, dampingFraction: 0.55), value: on)
      .task(id: hops) {
        // it is looked at: the dots hop one after another until there is an answer
        guard hops, !calm else { return }
        try? await Task.sleep(for: .milliseconds(Int64(order * 70)))
        while !Task.isCancelled {
          withAnimation(.easeOut(duration: 0.2)) { up = true }
          try? await Task.sleep(for: .milliseconds(200))
          withAnimation(.easeIn(duration: 0.2)) { up = false }
          try? await Task.sleep(for: .milliseconds(500))
        }
        up = false
      }
    }
  }

  private nonisolated struct Shaken: ViewModifier, Animatable {
    var t: Double
    var animatableData: Double {
      get { t }
      set { t = newValue }
    }
    @MainActor func body(content: Content) -> some View {
      content.offset(x: t <= 0 ? 0 : -14 * sin((1 - t) * 5 * .pi) * t)
    }
  }
}

/// A key pops under the finger.
struct Pops: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .scaleEffect(configuration.isPressed ? 1.14 : 1)
      .animation(
        configuration.isPressed ? .easeOut(duration: 0.06) : Move.pop,
        value: configuration.isPressed)
  }
}
