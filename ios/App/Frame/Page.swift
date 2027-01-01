import SwiftUI

/// What stands at the top of a page, edge to edge and up behind the clock.
enum Art: Equatable {
  case none
  case one(Print, Double = 170)
  case series([Print], height: Double = 130)
  /// As many as there are things, in as many lines as they need.
  case crowd([Print])

  var isNone: Bool { self == .none }
}

/// A page. It scrolls, puts its prints behind the clock, and leaves room for what floats over it. `end` stands at the
/// right of the title, `dock` on glass at the bottom; then the bar goes.
struct Page<Content: View, End: View, Dock: View>: View {
  let title: String?
  let sub: String?
  let art: Art
  let cue: PrintCue?
  /// Nothing floats over it: no tools, no way back, no bar.
  let bare: Bool
  /// Goes back by itself, in place of the way one came.
  let back: (() -> Void)?
  let content: Content
  let end: End
  let dock: Dock

  @Environment(Desk.self) private var desk
  @Environment(\.leaf) private var leaf
  @Environment(\.screen) private var screen
  @State private var docked = 0.0
  @State private var at = ScrollPosition(edge: .top)

  init(
    _ title: String?, sub: String? = nil, art: Art = .none, cue: PrintCue? = nil, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder content: () -> Content, @ViewBuilder end: () -> End,
    @ViewBuilder dock: () -> Dock
  ) {
    self.title = title
    self.sub = sub
    self.art = art
    self.cue = cue
    self.bare = bare
    self.back = back
    self.content = content()
    self.end = end()
    self.dock = dock()
  }

  private var hasDock: Bool { Dock.self != EmptyView.self }

  var body: some View {
    ScrollView {
      VStack(spacing: 0) {
        if !art.isNone {
          prints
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
        .foregroundStyle(Ink.text)
        .padding(.top, art.isNone ? screen.top + 63 : 18)
        .padding(.horizontal, 20)
        .padding(.bottom, hasDock ? docked + 34 : bare ? 60 : 132)
        .frame(maxWidth: .infinity, minHeight: max(screen.height - 150, 0), alignment: .top)
        .background { Paper() }
        .zIndex(1)
      }
    }
    .scrollPosition($at)
    .scrollIndicators(.hidden)
    .scrollDismissesKeyboard(.interactively)
    .ignoresSafeArea(.container)
    .onScrollGeometryChange(for: Double.self) {
      $0.contentOffset.y + $0.contentInsets.top
    } action: {
      desk.scrolled(leaf, from: $0, to: $1)
    }
    .onChange(of: desk.toTop) {
      if desk.top.id == leaf { withAnimation(.easeOut(duration: 0.35)) { at.scrollTo(edge: .top) } }
    }
    .overlay(alignment: .bottom) { if hasDock { glass } }
    .background { Paper() }
    .onAppear { desk.looks(leaf, Look(bare: bare, docked: hasDock), back: back) }
    .onChange(of: Look(bare: bare, docked: hasDock, goesBack: back != nil)) {
      desk.looks(leaf, $1, back: back)
    }
  }

  @ViewBuilder private var prints: some View {
    let cue = cue ?? PrintCue(.lays(side: desk.side), id: 0, delay: desk.firstDelay)
    let rises = screen.top + 39
    switch art {
    case .none: EmptyView()
    case .one(let print, let height): PrintView(print, height: height, rises: rises, cue: cue)
    case .series(let all, let height): PrintRow(all, height: height, rises: rises, cue: cue)
    case .crowd(let all): PrintCrowd(all, rises: rises, cue: cue)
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
        Text(Broken.at(title)).face(31, .semibold, .serif, most: 1.3).tracking(-0.2).slipped()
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

  private var glass: some View {
    VStack(spacing: 10) { dock }
      .padding(.horizontal, 16).padding(.top, 16).padding(.bottom, 18)
      .foregroundStyle(Ink.text)
      .glassEffect(.regular, in: .rect(cornerRadius: 40, style: .continuous))
      .padding(.horizontal, 10).padding(.bottom, 14)
      .onGeometryChange(for: Double.self) {
        $0.size.height
      } action: {
        docked = $0
      }
      .ignoresSafeArea(.container)
      .modifier(Rises(delay: 0.1))
  }
}

extension Page where End == EmptyView, Dock == EmptyView {
  init(
    _ title: String?, sub: String? = nil, art: Art = .none, cue: PrintCue? = nil, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder content: () -> Content
  ) {
    self.init(
      title, sub: sub, art: art, cue: cue, bare: bare, back: back, content: content,
      end: { EmptyView() }, dock: { EmptyView() })
  }
}
extension Page where Dock == EmptyView {
  init(
    _ title: String?, sub: String? = nil, art: Art = .none, cue: PrintCue? = nil, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder content: () -> Content, @ViewBuilder end: () -> End
  ) {
    self.init(
      title, sub: sub, art: art, cue: cue, bare: bare, back: back, content: content, end: end,
      dock: { EmptyView() })
  }
}
extension Page where End == EmptyView {
  init(
    _ title: String?, sub: String? = nil, art: Art = .none, cue: PrintCue? = nil, bare: Bool = false,
    back: (() -> Void)? = nil, @ViewBuilder content: () -> Content, @ViewBuilder dock: () -> Dock
  ) {
    self.init(
      title, sub: sub, art: art, cue: cue, bare: bare, back: back, content: content,
      end: { EmptyView() }, dock: dock)
  }
}

/// What a page asks of the frame.
struct Look: Equatable {
  var bare = false
  var docked = false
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
