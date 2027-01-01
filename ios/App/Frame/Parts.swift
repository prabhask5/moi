import Core
import SwiftUI

// What every page is made of. Words come as they are; nothing here knows the server.

// MARK: Buttons

/// A button. `of:` is what it does on the server: then it waits by itself (three dots from 120 ms on), takes no
/// second press, and is gray while something is in its way or there is no signal.
struct Key: View {
  enum Style { case plain, main, red }
  enum Size { case row, wide }

  let words: String
  var style = Style.plain
  var size = Size.row
  var of: Deed?
  /// At work with something that is no deed (asking iOS, say).
  var waits = false
  var off = false
  var sign: Glyph?
  let action: () -> Void

  @Environment(Desk.self) private var desk

  init(
    _ words: String, _ style: Style = .plain, _ size: Size = .row, of: Deed? = nil,
    waits: Bool = false, off: Bool = false, sign: Glyph? = nil, action: @escaping () -> Void
  ) {
    self.words = words
    self.style = style
    self.size = size
    self.of = of
    self.waits = waits
    self.off = off
    self.sign = sign
    self.action = action
  }

  var body: some View {
    let works = waits || (of.map { desk.shows($0) } ?? false)
    let barred = off || (of.map { !desk.takes($0) } ?? false)
    Button {
      guard !works, !barred, desk.takesTap(words) else { return }
      Feel.play(.tap, .paper)
      action()
    } label: {
      HStack(spacing: 8) {
        if let sign { Drawn(sign).frame(width: 22, height: 22) }
        Text(words).multilineTextAlignment(.center)
      }
      .opacity(works ? 0 : 1)
      .overlay { if works { WaitingDots() } }
    }
    .buttonStyle(KeyLook(style: barred && !works && style == .main ? .plain : style, size: size))
    .opacity(barred && !works ? style == .main ? 0.62 : 0.38 : 1)
    .accessibilityLabel(words)
    .accessibilityValue(works ? "at work" : barred ? "not now" : "")
  }
}

/// How a key looks and gives way: a capsule of acetate, the one that matters filled, with its pink under it.
struct KeyLook: ButtonStyle {
  var style = Key.Style.plain
  var size = Key.Size.row

  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .face(size == .wide ? 15 : 13, .semibold)
      .foregroundStyle(style == .main ? Ink.onKey : style == .red ? .white : Ink.text)
      .padding(.horizontal, size == .wide ? 18 : 14)
      .padding(.vertical, 6)
      .frame(maxWidth: size == .wide ? .infinity : nil, minHeight: size == .wide ? 50 : 36)
      .background { back }
      .scaleEffect(configuration.isPressed ? 0.95 : 1)
      .animation(
        configuration.isPressed ? .easeOut(duration: 0.08) : Move.pop,
        value: configuration.isPressed
      )
      .contentShape(.rect.inset(by: size == .wide ? 0 : -5))
  }

  @ViewBuilder private var back: some View {
    switch style {
    case .main:
      ZStack {
        Capsule().fill(Ink.pink).offset(x: 3, y: 3)
        Capsule().fill(Ink.key)
        Capsule().fill(shine(0.55, 0.42))
      }
    case .red:
      ZStack {
        Capsule().fill(Ink.red)
        Capsule().fill(shine(0.4, 0.45))
      }
    case .plain:
      ZStack {
        Capsule().fill(Ink.film2)
        Capsule().fill(
          LinearGradient(
            stops: [.init(color: Ink.lit, location: 0), .init(color: .clear, location: 0.55)],
            startPoint: .topLeading, endPoint: .bottomTrailing))
        Capsule().strokeBorder(Ink.line.opacity(0.55), lineWidth: 0.8)
      }
    }
  }
  private func shine(_ most: Double, _ to: Double) -> LinearGradient {
    LinearGradient(
      stops: [.init(color: .white.opacity(most), location: 0), .init(color: .clear, location: to)],
      startPoint: .top, endPoint: .bottom)
  }
}

/// What gives way under the finger and looks like what it is: a card, a row.
struct Gives: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .scaleEffect(configuration.isPressed ? 0.98 : 1)
      .animation(
        configuration.isPressed ? .easeOut(duration: 0.08) : Move.pop,
        value: configuration.isPressed)
  }
}

/// Two buttons side by side; one under the other where they do not fit.
struct Two<Content: View>: View {
  @ViewBuilder let content: Content
  @Environment(\.dynamicTypeSize) private var type

  init(@ViewBuilder content: () -> Content) { self.content = content() }

  var body: some View {
    let way =
      type.isAccessibilitySize
      ? AnyLayout(VStackLayout(spacing: 10)) : AnyLayout(HStackLayout(spacing: 10))
    way { content }
  }
}

// MARK: Cards and rows

/// A sheet of acetate with something on it.
struct Card<Content: View>: View {
  let inside: Double
  let content: Content

  init(inside: Double = 15, @ViewBuilder content: () -> Content) {
    self.inside = inside
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 0) { content }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(inside)
      .foregroundStyle(Ink.text)
      .acetate().comes()
  }
}

/// What leads it, a line, a quiet line, what ends it. With `gone` its name is struck through: it is being let go.
struct Row<Lead: View, End: View>: View {
  let title: String
  let line: String?
  let gone: Bool
  let lead: Lead
  let end: End
  @Environment(\.dynamicTypeSize) private var type

  init(
    _ title: String, _ line: String? = nil, gone: Bool = false, @ViewBuilder lead: () -> Lead,
    @ViewBuilder end: () -> End
  ) {
    self.title = title
    self.line = line
    self.gone = gone
    self.lead = lead()
    self.end = end()
  }

  var body: some View {
    // (a switch and an arrow find room beside the largest letters, too)
    let under = type.isAccessibilitySize && !(End.self == Toggle2.self || End.self == Arrow.self)
    let way =
      under
      ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10))
      : AnyLayout(HStackLayout(spacing: 12))
    way {
      HStack(spacing: 12) {
        lead
        VStack(alignment: .leading, spacing: 1) {
          Text(title).face(15, .semibold).struck(gone)
          if let line, !line.isEmpty { Text(line).face(12.5).foregroundStyle(Ink.quiet) }
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      end
    }
    .padding(.horizontal, 14)
    .padding(.vertical, 11)
    .frame(maxWidth: .infinity, minHeight: 64)
    .foregroundStyle(Ink.text)
    .acetate().comes()
  }
}

extension Row where Lead == EmptyView {
  init(_ title: String, _ line: String? = nil, gone: Bool = false, @ViewBuilder end: () -> End) {
    self.init(title, line, gone: gone, lead: { EmptyView() }, end: end)
  }
}
extension Row where End == EmptyView {
  init(_ title: String, _ line: String? = nil, gone: Bool = false, @ViewBuilder lead: () -> Lead) {
    self.init(title, line, gone: gone, lead: lead, end: { EmptyView() })
  }
}
extension Row where Lead == EmptyView, End == EmptyView {
  init(_ title: String, _ line: String? = nil, gone: Bool = false) {
    self.init(title, line, gone: gone, lead: { EmptyView() }, end: { EmptyView() })
  }
}

/// A row that leads to a page, or, with `.out`, out of the app.
struct Lead: View {
  let title: String
  let line: String
  let sign: Glyph
  let action: () -> Void

  init(_ title: String, _ line: String, sign: Glyph = .next, action: @escaping () -> Void) {
    self.title = title
    self.line = line
    self.sign = sign
    self.action = action
  }

  var body: some View {
    Button(action: action) {
      Row(title, line, end: { Arrow(sign: sign) })
    }
    .buttonStyle(Gives())
  }
}

/// Where a row leads.
struct Arrow: View {
  let sign: Glyph
  var body: some View { Drawn(sign, line: 1.8).frame(width: 20, height: 20).opacity(0.7) }
}

/// A card that says one thing, and offers something.
struct Says<Content: View>: View {
  let title: String
  let words: String
  let content: Content

  init(_ title: String, _ words: String, @ViewBuilder content: () -> Content) {
    self.title = title
    self.words = words
    self.content = content()
  }

  var body: some View {
    Card {
      Text(title).face(15, .semibold)
      Text(words).face(12.5).foregroundStyle(Ink.quiet).padding(.top, 2)
      if Content.self != EmptyView.self { content.padding(.top, 12) }
    }
  }
}
extension Says where Content == EmptyView {
  init(_ title: String, _ words: String) { self.init(title, words) { EmptyView() } }
}

/// Names and values. What has none is left out.
struct Facts: View {
  let pairs: [(name: String, value: String)]

  init(_ pairs: [(String, String?)]) {
    self.pairs = pairs.compactMap { name, value in
      value.flatMap { $0.isEmpty ? nil : (name, $0) }
    }
  }

  var body: some View {
    VStack(spacing: 0) {
      ForEach(Array(pairs.enumerated()), id: \.offset) { at, pair in
        if at > 0 { Dashes() }
        HStack(alignment: .firstTextBaseline, spacing: 16) {
          Text(pair.name).face(13.5).foregroundStyle(Ink.quiet)
          Spacer(minLength: 0)
          Text(pair.value).face(14, .semibold).multilineTextAlignment(.trailing)
        }
        .padding(.vertical, 11)
        .accessibilityElement(children: .combine)
      }
    }
    .padding(.horizontal, 17)
    .padding(.vertical, 4)
    .frame(maxWidth: .infinity)
    .foregroundStyle(Ink.text)
    .acetate().comes()
  }
}

/// A dashed line between two things of one card.
struct Dashes: View {
  var body: some View {
    Across().stroke(Ink.line.opacity(0.26), style: StrokeStyle(lineWidth: 1.5, dash: [4.5, 3]))
      .frame(height: 1.5)
      .accessibilityHidden(true)
  }
  private nonisolated struct Across: Shape {
    func path(in r: CGRect) -> Path {
      Path {
        $0.move(to: CGPoint(x: 0, y: r.midY))
        $0.addLine(to: CGPoint(x: r.maxX, y: r.midY))
      }
    }
  }
}

/// A part of a page begins. With a page's 12 between things it has 26 over it and 16 under it.
struct Heading: View {
  let words: String
  init(_ words: String) { self.words = words }
  var body: some View {
    Text(words).face(21, .semibold, .serif).slipped(1.5, 1)
      .foregroundStyle(Ink.text)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.top, 14).padding(.bottom, 4)
      .accessibilityAddTraits(.isHeader)
  }
}

/// A quiet line under something.
struct Foot: View {
  let words: String
  init(_ words: String) { self.words = words }
  var body: some View {
    Text(words).face(12.5).foregroundStyle(Ink.quiet)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.top, 4)
  }
}

// MARK: Choices

/// One of a few. What is `off` is struck through and can't be chosen.
struct Choice<Value: Hashable>: View {
  let all: [(value: Value, words: String)]
  @Binding var value: Value
  let off: Set<Value>
  @Namespace private var glass

  init(_ all: [(Value, String)], _ value: Binding<Value>, off: Set<Value> = []) {
    self.all = all.map { ($0.0, $0.1) }
    _value = value
    self.off = off
  }

  var body: some View {
    HStack(spacing: 0) {
      ForEach(all, id: \.value) { one in
        let on = one.value == value
        let barred = off.contains(one.value)
        Button {
          guard !on else { return }
          Feel.play(.tick, .paper)
          withAnimation(Move.spring) { value = one.value }
        } label: {
          Text(one.words).face(13, .semibold).lineLimit(1).minimumScaleFactor(0.7)
            .strikethrough(barred)
            .foregroundStyle(on ? Ink.onKey : Ink.text)
            .frame(maxWidth: .infinity, minHeight: 38)
            .background {
              if on {
                ZStack {
                  Capsule().fill(Ink.pink).offset(x: 2, y: 2)
                  Capsule().fill(Ink.key)
                }
                .matchedGeometryEffect(id: "thumb", in: glass)
              }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(barred)
        .opacity(barred ? 0.35 : 1)
        .accessibilityAddTraits(on ? .isSelected : [])
      }
    }
    .padding(3)
    .background {
      Capsule().fill(Ink.film2)
      Capsule().strokeBorder(Ink.line.opacity(0.4), lineWidth: 0.8)
    }
  }
}

/// A switch on acetate. With a deed it moves over when the server has it, and waits until then.
struct Toggle2: View {
  let words: String
  let on: Bool
  let of: Deed?
  let turn: (Bool) -> Void
  @Environment(Desk.self) private var desk
  @State private var small = false

  init(_ words: String, on: Bool, of: Deed? = nil, turn: @escaping (Bool) -> Void) {
    self.words = words
    self.on = on
    self.of = of
    self.turn = turn
  }

  var body: some View {
    let works = of.map { desk.shows($0) } ?? false
    let free = of.map { desk.takes($0) } ?? true
    Button {
      guard !works, free else { return }
      Feel.play(.tap, .paper)
      turn(!on)
    } label: {
      ZStack(alignment: on ? .trailing : .leading) {
        Capsule().fill(on ? Ink.pink : Ink.film2)
        Capsule().strokeBorder(Ink.line.opacity(0.6), lineWidth: 0.8)
        Capsule().fill(
          LinearGradient(
            colors: [.white.opacity(on ? 1 : 0.7), .white.opacity(on ? 0.72 : 0.18)],
            startPoint: .topLeading, endPoint: .bottomTrailing)
        )
        .frame(width: 34, height: 24)
        .shadow(color: .black.opacity(0.3), radius: 3, y: 2)
        .scaleEffect(works && small ? 0.62 : 1)
        .animation(
          works ? .easeInOut(duration: 0.45).repeatForever() : .easeOut(duration: 0.2), value: small
        )
        .padding(3)
      }
      .frame(width: 58, height: 30)
      .padding(.vertical, 8)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .animation(Move.pop, value: on)
    .onChange(of: works) { small = works }
    .opacity(free || works ? 1 : 0.38)
    .accessibilityLabel(words)
    .accessibilityValue(works ? "at work" : on ? "on" : "off")
    .accessibilityAddTraits(.isToggle)
  }
}

// MARK: Marks

/// Up, down, off or on its way.
struct Lamp: View {
  enum Kind { case up, down, off, wait }
  let kind: Kind
  init(_ kind: Kind) { self.kind = kind }

  var body: some View {
    ZStack {
      switch kind {
      case .up:
        Circle().fill(Ink.up)
        Circle().strokeBorder(Ink.text, lineWidth: 1.4)
      case .down:
        Circle().fill(Ink.bad)
        Circle().strokeBorder(Ink.text, lineWidth: 1.4)
        Cross().stroke(Ink.paper, lineWidth: 1.6)
      case .off: Circle().strokeBorder(Ink.quiet, lineWidth: 1.4)
      case .wait:
        Circle().strokeBorder(Ink.text, style: StrokeStyle(lineWidth: 1.5, dash: [2.6, 2]))
      }
    }
    .frame(width: 13, height: 13)
    .accessibilityHidden(true)
  }
  private nonisolated struct Cross: Shape {
    func path(in r: CGRect) -> Path {
      let q = r.insetBy(dx: 3.8, dy: 3.8)
      return Path {
        $0.move(to: q.origin)
        $0.addLine(to: CGPoint(x: q.maxX, y: q.maxY))
        $0.move(to: CGPoint(x: q.maxX, y: q.minY))
        $0.addLine(to: CGPoint(x: q.minX, y: q.maxY))
      }
    }
  }
}

/// A lamp and its word, in its colour.
struct StateWords: View {
  let kind: Lamp.Kind
  let words: String
  init(_ kind: Lamp.Kind, _ words: String) {
    self.kind = kind
    self.words = words
  }
  var body: some View {
    HStack(spacing: 6) {
      Lamp(kind)
      Text(words).face(12.5, .semibold)
        .foregroundStyle(kind == .up ? Ink.up : kind == .down ? Ink.bad : Ink.quiet)
    }
    .fixedSize()
    .accessibilityElement(children: .combine)
  }
}

/// A step: not yet, running, done, failed.
struct Step: View {
  enum Kind { case not, runs, done, failed }
  let kind: Kind
  @State private var turned = false
  @Environment(\.accessibilityReduceMotion) private var calm
  init(_ kind: Kind) { self.kind = kind }

  var body: some View {
    let ended = kind == .done || kind == .failed
    ZStack {
      if kind == .runs {
        Circle().trim(from: 0, to: 0.3)
          .stroke(Ink.line, style: StrokeStyle(lineWidth: 2, lineCap: .round))
          .rotationEffect(.degrees(turned ? 360 : 0))
          .animation(
            calm ? nil : .linear(duration: 0.9).repeatForever(autoreverses: false), value: turned
          )
          .onAppear { turned = true }
          .onDisappear { turned = false }
      } else {
        Circle().strokeBorder(kind == .failed ? Ink.bad : Ink.line, lineWidth: 1.5)
      }
      Circle().fill(kind == .failed ? Ink.bad : Ink.up)
        .padding(2.5)
        .scaleEffect(ended ? 1 : 0.2)
        .opacity(ended ? 1 : 0)
        .animation(Move.pop, value: kind)
    }
    .frame(width: 20, height: 20)
    .accessibilityElement()
    .accessibilityLabel(
      kind == .done ? "done" : kind == .runs ? "at work" : kind == .failed ? "failed" : "not yet")
  }
}

/// Code, as the server has it.
struct Mono: View {
  let words: String
  let size: Double
  init(_ words: String, size: Double = 12) {
    self.words = words
    self.size = size
  }
  var body: some View {
    Text(words).face(size, .regular, .mono).lineSpacing(3).foregroundStyle(Ink.text)
  }
}

/// A command or a value on its own ground. With `copies`, a tap puts it on the clipboard.
struct Held: View {
  let words: String
  let copies: (() -> Void)?
  init(_ words: String, copies: (() -> Void)? = nil) {
    self.words = words
    self.copies = copies
  }
  var body: some View {
    if let copies {
      Button {
        Feel.play(.tap, .paper)
        copies()
      } label: {
        held
      }
      .buttonStyle(Gives())
      .accessibilityHint("Copies it")
    } else {
      held
    }
  }
  private var held: some View {
    HStack(spacing: 10) {
      Mono(words, size: 13).multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
      if copies != nil {
        Drawn(.copy, line: 1.7).frame(width: 22, height: 22).foregroundStyle(Ink.text)
      }
    }
    .padding(.horizontal, 15).padding(.vertical, 13)
    .ground()
  }
}

/// Something to type into. `secret` shows dots; `says` is what is wrong, under it.
struct Field: View {
  let hint: String
  @Binding var text: String
  let secret: Bool
  let mono: Bool
  let lines: Int
  let says: String?
  let name: String?
  let done: () -> Void

  init(
    _ hint: String, text: Binding<String>, secret: Bool = false, mono: Bool = false, lines: Int = 1,
    says: String? = nil, name: String? = nil, done: @escaping () -> Void = {}
  ) {
    self.hint = hint
    _text = text
    self.secret = secret
    self.mono = mono
    self.lines = lines
    self.says = says
    self.name = name
    self.done = done
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Group {
        if secret {
          SecureField("", text: $text, prompt: prompt)
        } else if lines > 1 {
          TextField("", text: $text, prompt: prompt, axis: .vertical).lineLimit(lines...lines + 4)
        } else {
          TextField("", text: $text, prompt: prompt)
        }
      }
      .face(16, .regular, mono ? .mono : .sans)
      .foregroundStyle(Ink.text)
      .tint(Ink.pink)
      .autocorrectionDisabled(secret || mono)
      .textInputAutocapitalization(secret || mono ? .never : .sentences)
      .submitLabel(.done)
      .onSubmit(done)
      .padding(.horizontal, 15)
      .padding(.vertical, lines > 1 ? 13 : 0)
      .frame(minHeight: 48)
      .ground()
      .accessibilityLabel(name ?? hint)
      if let says, !says.isEmpty {
        Text(says).face(13, .semibold).foregroundStyle(Ink.bad).transition(.opacity)
      }
    }
  }
  private var prompt: Text { Text(hint).foregroundStyle(Ink.quiet) }
}

extension View {
  /// The sunk ground of a field.
  func ground(_ radius: Double = 16) -> some View {
    background {
      RoundedRectangle(cornerRadius: radius, style: .continuous).fill(Ink.field)
      RoundedRectangle(cornerRadius: radius, style: .continuous)
        .strokeBorder(Ink.line.opacity(0.5), lineWidth: 0.8)
    }
  }

  /// A pink line is drawn through it, from left to right: it is being let go.
  func struck(_ gone: Bool) -> some View {
    overlay {
      Rectangle().fill(Ink.pink).frame(height: 2)
        .scaleEffect(x: gone ? 1 : 0, anchor: .leading)
        .animation(.easeInOut(duration: 0.3), value: gone)
        .accessibilityHidden(true)
    }
  }
}

/// What a page that is read looks like until it is there: nothing for 120 ms, then blocks of dots.
struct Shape2: View {
  let heights: [Double]
  @State private var seen = false
  init(_ heights: [Double] = [64, 64, 64, 64]) { self.heights = heights }
  var body: some View {
    VStack(spacing: 12) {
      ForEach(Array(heights.enumerated()), id: \.offset) { _, h in
        DotField().frame(height: h).clipShape(.rect(cornerRadius: 22, style: .continuous))
      }
    }
    .opacity(seen ? 1 : 0)
    .task {
      try? await Task.sleep(for: .milliseconds(120))
      withAnimation(.easeOut(duration: 0.15)) { seen = true }
    }
    .accessibilityElement()
    .accessibilityLabel("It is being read")
  }
}
