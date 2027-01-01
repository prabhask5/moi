import SwiftUI

/// What stands at the top of a page, edge to edge and up behind the clock. The page lays it when it comes; a cue is for
/// what happens later.
enum Art: Equatable {
  case none
  /// `done`: how far what it waits for is, where that is known.
  case one(Print, height: Double = 170, cue: PrintCue? = nil, done: Double? = nil)
  case row([Print], height: Double = 130, cue: PrintCue? = nil)
  /// As many as there are things, in as many lines as they need.
  case crowd([Print], cue: PrintCue? = nil)

  var isNone: Bool { self == .none }
}

/// A page. It scrolls, puts its prints behind the clock, and leaves room for what floats over it. `end` stands at the
/// right of the title. With `.dock { … }` keys stand on glass at the bottom, and the bar goes.
struct Page<Content: View, End: View>: View {
  let title: String?
  let sub: String?
  let art: Art
  /// Nothing floats over it: no tools, no way back, no bar.
  let bare: Bool
  /// Goes back by itself, in place of the way one came.
  let back: (() -> Void)?
  let content: Content
  let end: End

  @Environment(Desk.self) private var desk
  @Environment(\.leaf) private var leaf
  @Environment(\.screen) private var screen
  @State private var at = ScrollPosition(edge: .top)
  @State private var low = false
  /// Its rows are still on their way.
  @State private var coming = Coming(side: 1)
  @State private var scrolls = false
  @Environment(\.accessibilityReduceMotion) private var calm
  @Environment(\.seen) private var seen
  @Environment(\.keyboard) private var keyboard
  @State private var place = Place2()
  /// The signal was back so many times: what is printed is pressed.
  @State private var pressed = 0

  init(
    _ title: String?, sub: String? = nil, art: Art = .none, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder end: () -> End, @ViewBuilder content: () -> Content
  ) {
    self.title = title
    self.sub = sub
    self.art = art
    self.bare = bare
    self.back = back
    self.content = content()
    self.end = end()
  }

  var body: some View {
    let dock = desk.dock(leaf)
    ScrollView {
      VStack(spacing: 0) {
        if !art.isNone {
          prints
            // (on its way out of a card it is drawn over the page)
            .opacity(desk.grows?.leaf == leaf ? 0 : 1)
            .frame(maxWidth: .infinity)
            .visualEffect { view, g in
              let y = -g.frame(in: .scrollView).minY
              return view.offset(y: y > 0 ? y * 0.42 : 0)
            }
            .zIndex(0)
        }
        VStack(alignment: .leading, spacing: 12) {
          head
          content
        }
        .environment(\.coming, coming)
        .foregroundStyle(Ink.text)
        .offset(y: low ? 26 : 0)
        .opacity(low ? 0 : 1)
        .padding(.top, art.isNone ? screen.top + 63 : 18)
        .padding(.horizontal, 20)
        .padding(
          .bottom,
          max(dock > 0 ? dock + 34 : bare ? 60 : 132, seen && keyboard > 0 ? keyboard + 34 : 0)
        )
        .frame(maxWidth: .infinity, minHeight: max(screen.height - 150, 0), alignment: .topLeading)
        .background { Paper() }
        .zIndex(1)
      }
    }
    .scrollPosition($at)
    .onScrollPhaseChange { _, now in
      if scrolls != now.isScrolling { scrolls = now.isScrolling }
    }
    .environment(\.scrolls, scrolls)
    .scrollIndicators(.hidden)
    .scrollEdgeEffectHidden(true, for: .all)
    .scrollDismissesKeyboard(.interactively)
    .ignoresSafeArea(.container)
    .onScrollGeometryChange(for: Double.self) {
      $0.contentOffset.y + $0.contentInsets.top
    } action: {
      place.y = $1
      desk.scrolled(leaf, from: $0, to: $1)
    }
    .onChange(of: keyboard) { if keyboard > 0 { showsField() } }
    .onReceive(
      NotificationCenter.default.publisher(for: UITextField.textDidBeginEditingNotification)
    ) {
      _ in showsField()
    }
    .onReceive(
      NotificationCenter.default.publisher(for: UITextView.textDidBeginEditingNotification)
    ) {
      _ in showsField()
    }
    .onChange(of: desk.toTop) {
      if desk.top.id == leaf { withAnimation(.easeOut(duration: 0.35)) { at.scrollTo(edge: .top) } }
    }
    .background { Paper() }
    .onChange(of: desk.presses) { pressed = desk.presses }
    .onChange(of: desk.arrivals) {
      guard desk.top.id == leaf else { return }
      pressed = 0
      guard !calm else { return }
      low = true
      coming = Coming(below: 1)
      withAnimation(Move.spring.delay(0.06)) {
        low = false
        coming = Coming()
      }
    }
    .onAppear {
      if calm {
        coming = Coming()
      } else if coming.side > 0 {
        withAnimation(Move.spring.delay(desk.firstDelay / 2)) { coming = Coming() }
      }
      desk.looks(leaf, Look(bare: bare, goesBack: back != nil), back: back)
    }
    .onChange(of: Look(bare: bare, goesBack: back != nil)) { desk.looks(leaf, $1, back: back) }
  }

  /// What is typed into is never under the keyboard, nor under the keys that stand on it.
  private func showsField() {
    guard seen else { return }
    Task {
      // the room under the page has grown by then
      try? await Task.sleep(for: .milliseconds(60))
      guard keyboard > 0, let field = Screen.field else { return }
      let under = Self.under(
        field: field, top: screen.top + 60,
        bottom: screen.height - max(keyboard, desk.dock(leaf)) - 16)
      if under != 0 {
        withAnimation(.smooth(duration: 0.25)) { at.scrollTo(y: max(0, place.y + under)) }
      }
    }
  }
  /// How far a page has to go up so that a field is seen between `top` and `bottom`; down where it is less than 0.
  static func under(field: CGRect, top: Double, bottom: Double) -> Double {
    if field.maxY > bottom { return min(field.maxY - bottom, field.minY - top) }
    return field.minY < top ? field.minY - top : 0
  }

  @ViewBuilder private var prints: some View {
    let own = desk.prints(leaf)
    let lays =
      pressed > 0 && desk.leaves.contains { $0.id == leaf }
      ? PrintCue(.pressed, id: pressed) : own
    let rises = screen.top + 39
    switch art {
    case .none: EmptyView()
    case .one(let print, let height, let cue, let done):
      PrintView(print, height: height, rises: rises, lays: lays, cue: cue, done: done)
    case .row(let all, let height, let cue):
      PrintRow(all, height: height, rises: rises, lays: lays, cue: cue)
    case .crowd(let all, let cue): PrintCrowd(all, rises: rises, lays: lays, cue: cue)
    }
  }

  @ViewBuilder private var head: some View {
    if title != nil || sub != nil || End.self != EmptyView.self {
      ViewThatFits(in: .horizontal) {
        HStack(alignment: .top, spacing: 14) {
          words.frame(minWidth: 180, maxWidth: .infinity, alignment: .leading)
          end.fixedSize().padding(.top, 2)
        }
        VStack(alignment: .leading, spacing: 10) {
          words
          end
        }
      }
      .padding(.bottom, 4)
    }
  }

  private var words: some View {
    VStack(alignment: .leading, spacing: 8) {
      if let title {
        Text(Broken.at(title)).face(31, .semibold, .serif, most: 1.3).tracking(-0.2)
          // its pink slides under it
          .slipped(2 + 14 * (coming.side + coming.below))
          .contentTransition(.numericText())
          .accessibilityLabel(title)
          .accessibilityAddTraits(.isHeader)
      }
      if let sub, !sub.isEmpty {
        Text(Broken.at(sub)).face(13.5).foregroundStyle(Ink.quiet).accessibilityLabel(sub)
      }
    }
    .fixedSize(horizontal: false, vertical: true)
  }
}

extension Page where End == EmptyView {
  init(
    _ title: String?, sub: String? = nil, art: Art = .none, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder content: () -> Content
  ) {
    self.init(
      title, sub: sub, art: art, bare: bare, back: back, end: { EmptyView() }, content: content)
  }
}

extension View {
  /// Keys on glass at the bottom of a page. The bar goes while they are there.
  func dock<Keys: View>(_ there: Bool = true, @ViewBuilder _ keys: () -> Keys) -> some View {
    modifier(Docked(there: there, keys: keys()))
  }
}

/// How far a page is scrolled. Nothing is drawn again for it.
private final class Place2 { var y = 0.0 }

private struct Docked<Keys: View>: ViewModifier {
  let there: Bool
  let keys: Keys
  @Environment(Desk.self) private var desk
  @Environment(\.leaf) private var leaf
  @Environment(\.seen) private var seen
  @Environment(\.keyboard) private var keyboard

  func body(content: Content) -> some View {
    content
      .overlay(alignment: .bottom) {
        ZStack(alignment: .bottom) {
          if there {
            Dissolves().frame(height: desk.dock(leaf) + 30)
            VStack(spacing: 10) { keys }
              .frame(maxWidth: .infinity)
              .padding(.horizontal, 16).padding(.top, 16).padding(.bottom, 18)
              .foregroundStyle(Ink.text)
              .glassEffect(.regular, in: .rect(cornerRadius: 40, style: .continuous))
              .padding(.horizontal, 10).padding(.bottom, seen && keyboard > 0 ? keyboard + 8 : 14)
              .onGeometryChange(for: Double.self) {
                $0.size.height
              } action: {
                desk.docks[leaf] = $0
              }
              .modifier(Rises(delay: 0.1))
              .transition(.move(edge: .bottom).combined(with: .opacity))
          }
        }
        .ignoresSafeArea(.container)
      }
      .onChange(of: there) { if !there { desk.docks[leaf] = nil } }
      .onDisappear { desk.docks[leaf] = nil }
  }
}

/// The page goes into its paper before what floats over its end, so that no words are read through the glass.
struct Dissolves: View {
  var body: some View {
    // (a colour alone: the paper under a mask would be put together anew for each frame of a scroll)
    LinearGradient(
      stops: [
        .init(color: Ink.paper.opacity(0), location: 0),
        .init(color: Ink.paper.opacity(0.85), location: 0.38),
        .init(color: Ink.paper, location: 0.8),
      ], startPoint: .top, endPoint: .bottom
    )
    .allowsHitTesting(false)
    .accessibilityHidden(true)
  }
}

/// What a page asks of the frame.
struct Look: Equatable {
  var bare = false
  var goesBack = false
}

/// How large the screen is, and how much of it the clock takes.
struct ScreenSize: Equatable {
  var width = 402.0
  var height = 874.0
  var top = 59.0
  var bottom = 34.0
}
extension EnvironmentValues {
  @Entry var screen = ScreenSize()
  /// The page is moved by a finger, or still runs after it.
  @Entry var scrolls = false
  /// How much of the screen the keyboard takes, from below.
  @Entry var keyboard = 0.0
  /// Which page of the stack this is.
  @Entry var leaf = 0
  /// Whether the page is the one that is looked at. What moves on and on rests otherwise.
  @Entry var seen = true
}

/// It comes up from under the edge.
struct Rises: ViewModifier {
  var delay = 0.0
  @State private var up = false
  @Environment(\.accessibilityReduceMotion) private var calm
  func body(content: Content) -> some View {
    content
      .offset(y: up || calm ? 0 : 260)
      .opacity(up || !calm ? 1 : 0)
      .onAppear {
        withAnimation(calm ? .easeOut(duration: 0.16) : Move.spring.delay(delay)) { up = true }
      }
  }
}

/// The paper, with its grain.
struct Paper: View {
  var body: some View {
    ZStack {
      Ink.paper
      Image(uiImage: Self.grain).resizable(resizingMode: .tile)
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }

  /// Noise of a tenth, the same every time.
  private static let grain: UIImage = {
    let side = 140
    var seed: UInt64 = 0x9E37_79B9_7F4A_7C15
    var bytes = [UInt8](repeating: 0, count: side * side * 4)
    for i in 0..<side * side {
      seed ^= seed << 13
      seed ^= seed >> 7
      seed ^= seed << 17
      let a = Double(seed % 1000) / 1000 * 0.10
      bytes[i * 4] = UInt8(46 * a)
      bytes[i * 4 + 1] = UInt8(51 * a)
      bytes[i * 4 + 2] = UInt8(102 * a)
      bytes[i * 4 + 3] = UInt8(255 * a)
    }
    let made = bytes.withUnsafeMutableBytes { raw -> CGImage? in
      CGContext(
        data: raw.baseAddress, width: side, height: side, bitsPerComponent: 8,
        bytesPerRow: side * 4, space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?.makeImage()
    }
    return made.map { UIImage(cgImage: $0, scale: 2, orientation: .up) } ?? UIImage()
  }()
}

/// Long addresses break after a dot, and nowhere else.
enum Broken {
  static func at(_ text: String) -> String {
    text.split(separator: " ", omittingEmptySubsequences: false).map { word in
      guard word.count > 12, word.dropLast().contains(".") else { return String(word) }
      var out = ""
      let all = Array(word)
      for (i, c) in all.enumerated() {
        out.append(c)
        guard i + 1 < all.count else { break }
        if c == ".", all[i + 1].isLetter || all[i + 1].isNumber {
          out.append("\u{200B}")
        } else if c == "-" {
          out.append("\u{2060}")
        }
      }
      return out
    }.joined(separator: " ")
  }
}
