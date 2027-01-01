import SwiftUI

/// How far a page's rows still are from where they stand, 1 to 0: from the side as the page comes, from below as it
/// arrives for the first time.
nonisolated struct Coming: Hashable, Sendable {
  var side = 0.0
  var below = 0.0

  /// Of a row that stands so far down the screen. Each is a little further away than the one over it, so they come one
  /// after another; from the eighth on they come together.
  func offset(at y: Double) -> CGSize {
    let i = min(7, max(0, (y - 180) / 76))
    return CGSize(width: side * (24 + 10 * i), height: below * 12 * i)
  }
}

extension EnvironmentValues {
  @Entry var coming = Coming()
}

extension View {
  /// A row, a card or a graph: it comes with its page, one after another.
  func comes() -> some View { modifier(Comes()) }
}

private struct Comes: ViewModifier {
  @Environment(\.coming) private var coming
  func body(content: Content) -> some View {
    content
      .visualEffect { [coming] view, g in
        view.offset(coming.offset(at: g.frame(in: .scrollView).minY))
      }
      // (a card within a card has come already)
      .environment(\.coming, Coming())
  }
}

/// The picture of a card on its way to its page: it grows out of the card into the print that stands there.
struct Growing: Equatable {
  /// The page it goes to.
  var leaf: Int
  /// Where it stood on the screen.
  var from: CGRect
  var print: Print
  /// How high it is on its page.
  var height: Double
}

struct GrowingPrint: View {
  let it: Growing
  @Environment(\.screen) private var screen
  @State private var part = 0.0

  var body: some View {
    let rises = screen.top + 39
    PrintView(it.print, height: it.height, rises: rises, touch: false, heard: false)
      .frame(width: screen.width, height: it.height + rises)
      .modifier(
        Grown(
          part: part, from: it.from, width: screen.width, height: it.height, rises: rises)
      )
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
      .onAppear { withAnimation(Move.page) { part = 1 } }
  }
}

/// As large as on the card and cut as it is there at 0, as it stands on the page at 1.
struct Grown: ViewModifier, Animatable {
  var part: Double
  let from: CGRect
  let width: Double, height: Double, rises: Double
  var animatableData: Double {
    get { part }
    set { part = newValue }
  }

  /// How large it is drawn, how much of it is seen, and where its middle is.
  nonisolated static func at(
    _ part: Double, from: CGRect, width: Double, height: Double, rises: Double
  ) -> (scale: Double, seen: CGSize, middle: CGPoint) {
    let scale = Curve.mix(from.width / max(1, height), 1, part)
    return (
      scale,
      CGSize(
        width: Curve.mix(height, width, part), height: Curve.mix(height, height + rises, part)),
      CGPoint(
        x: Curve.mix(from.midX, width / 2, part),
        y: Curve.mix(from.midY, rises + height / 2, part))
    )
  }

  func body(content: Content) -> some View {
    let it = Self.at(part, from: from, width: width, height: height, rises: rises)
    let middle = UnitPoint(x: 0.5, y: (rises + height / 2) / (rises + height))
    content
      .mask(alignment: .bottom) {
        RoundedRectangle(
          cornerRadius: 13 / max(0.01, it.scale) * (1 - part), style: .continuous
        )
        .frame(width: it.seen.width, height: it.seen.height)
      }
      .scaleEffect(it.scale, anchor: middle)
      .offset(x: it.middle.x - width / 2, y: it.middle.y - rises - height / 2)
  }
}
