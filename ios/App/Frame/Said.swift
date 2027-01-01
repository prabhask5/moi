import SwiftUI
import Wire

/// What you did, and what came of it: one capsule of glass over the bar, one at a time.
struct SaidView: View {
  let said: Messages
  /// How far over the lower edge.
  let over: Double
  @State private var pulled = 0.0
  @Environment(\.accessibilityReduceMotion) private var calm

  var body: some View {
    ZStack(alignment: .bottom) {
      if let it = said.shown {
        one(it)
          .id(it.key)
          .offset(y: pulled)
          .gesture(
            DragGesture(minimumDistance: 4)
              .onChanged {
                if pulled == 0 { said.hold() }
                pulled = max(-4, $0.translation.height)
                if pulled == 0 { pulled = 0.01 }
              }
              .onEnded { _ in
                let goes = pulled > 24
                said.letGo()
                if goes { said.putAway() }
                withAnimation(Move.spring) { pulled = 0 }
              }
          )
          .transition(
            calm ? .opacity : .modifier(active: Under(on: true), identity: Under(on: false)))
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
    .padding(.horizontal, 16)
    .padding(.bottom, over)
    .animation(.spring(response: 0.4, dampingFraction: 0.7), value: said.shown?.key)
    .ignoresSafeArea()
    .onChange(of: said.shown?.key) {
      pulled = 0
      guard let it = said.shown else { return }
      AccessibilityNotification.Announcement(
        [it.text, it.about].compactMap { $0 }.joined(separator: " ")
      ).post()
    }
  }

  private func one(_ it: Messages.Message) -> some View {
    HStack(spacing: 10) {
      if it.key.hasPrefix("bad ") { Circle().fill(Ink.bad).frame(width: 9, height: 9) }
      VStack(alignment: .leading, spacing: 1) {
        Text(it.text).face(15, .semibold, most: 1.4)
        if let about = it.about {
          Text(about).face(13, most: 1.4).foregroundStyle(Ink.quiet)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      if let button = it.button {
        Button {
          Feel.play(.tap, .paper)
          said.pressButton()
        } label: {
          Text(button.label).face(15, .bold, most: 1.3).foregroundStyle(Ink.stamp)
            .opacity(said.isWorking ? 0 : 1)
            .overlay { if said.isWorking { WaitingDots().foregroundStyle(Ink.stamp) } }
            .padding(.horizontal, 17).frame(minHeight: 40)
            .background {
              Capsule().fill(Ink.film2)
              Capsule().strokeBorder(Ink.stamp.opacity(0.55), lineWidth: 0.8)
            }
            .contentShape(.rect.inset(by: -4))
        }
        .buttonStyle(Pops())
        .disabled(said.isWorking)
      }
    }
    .foregroundStyle(Ink.text)
    .padding(.leading, 20).padding(.trailing, it.button == nil ? 20 : 8).padding(.vertical, 7)
    .frame(minHeight: 54)
    .overlay(alignment: .bottomLeading) { Left(said: said, whole: it.button == nil ? 4 : 6) }
    .clipShape(.rect(cornerRadius: 27, style: .continuous))
    .glassEffect(
      .regular.tint(Ink.paper.opacity(0.82)).interactive(),
      in: .rect(cornerRadius: 27, style: .continuous))
  }

  /// The line of its time runs out. It is one movement handed over whole, and stands still while it is held.
  private struct Left: View {
    let said: Messages
    let whole: Double
    @State private var part = 1.0
    var body: some View {
      Rectangle().fill(Ink.pink).frame(height: 3)
        .scaleEffect(x: part, anchor: .leading)
        .opacity(said.goesAt == nil ? 0 : 1)
        .onChange(of: said.goesAt, initial: true) {
          guard let end = said.goesAt else { return }
          let left = max(
            0,
            Double((end - .now).components.attoseconds) / 1e18
              + Double((end - .now).components.seconds))
          part = min(1, left / whole)
          withAnimation(.linear(duration: left)) { part = 0 }
        }
        .accessibilityHidden(true)
    }
  }

  private struct Under: ViewModifier {
    let on: Bool
    func body(content: Content) -> some View {
      content.scaleEffect(x: on ? 0.82 : 1, y: on ? 0.7 : 1).offset(y: on ? 70 : 0).opacity(
        on ? 0 : 1)
    }
  }
}
