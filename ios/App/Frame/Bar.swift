import Core
import SwiftUI

/// The five places, on glass. It becomes small while one reads on, and goes where a page has keys of its own.
struct Bar: View {
  @Environment(Desk.self) private var desk
  @Environment(\.accessibilityReduceMotion) private var calm
  @Namespace private var glass

  var body: some View {
    let tab = desk.top.place.tab
    let small = desk.isSmall
    HStack(spacing: 0) {
      ForEach(Place.tabs, id: \.self) { place in
        let on = place == tab
        Button {
          desk.turn(to: place)
        } label: {
          VStack(spacing: 2) {
            Drawn(glyph(place), on: on).frame(width: 24, height: 24)
              .overlay(alignment: .topTrailing) { if place == .home { count.offset(x: 9, y: -4) } }
            Text(place.name).font(.system(size: 10.5, weight: .semibold)).lineLimit(1)
              .opacity(small ? 0 : 1).frame(height: small ? 0 : nil)
          }
          .foregroundStyle(on ? Ink.text : Ink.quiet)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .background {
            if on {
              Capsule().fill(Ink.film2)
                .overlay {
                  Capsule().fill(
                    LinearGradient(
                      stops: [
                        .init(color: Ink.lit, location: 0), .init(color: .clear, location: 0.6),
                      ], startPoint: .topLeading, endPoint: .bottomTrailing))
                }
                .overlay { Capsule().strokeBorder(Ink.rim.opacity(0.4), lineWidth: 0.7) }
                .matchedGeometryEffect(id: "lens", in: glass)
            }
          }
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(place.name)
        .accessibilityValue(place == .home && needs > 0 ? "\(needs) need you" : "")
        .accessibilityAddTraits(on ? [.isSelected, .isButton] : .isButton)
      }
    }
    .padding(4)
    .frame(height: 62)
    .animation(
      calm ? .easeOut(duration: 0.16) : .spring(response: 0.42, dampingFraction: 0.78), value: tab
    )
    .glassEffect(.regular.tint(Ink.paper.opacity(0.45)).interactive(), in: .capsule)
    .scaleEffect(x: small ? 0.84 : 1, y: small ? 0.78 : 1)
    .offset(y: small ? 12 : 0)
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("places")
  }

  private var needs: Int { desk.all.needs.count }
  @ViewBuilder private var count: some View {
    if needs > 0 {
      Text("\(needs)").font(.system(size: 10, weight: .bold)).monospacedDigit()
        .contentTransition(.numericText())
        .foregroundStyle(Ink.badge)
        .frame(minWidth: 16, minHeight: 16)
        .background(Ink.pink, in: .capsule)
        .transition(.scale)
        .animation(Move.pop, value: needs)
        .accessibilityHidden(true)
    }
  }
  private func glyph(_ place: Place) -> Glyph {
    switch place {
    case .apps: .apps
    case .terminal: .terminal
    case .sessions: .mcp
    case .server: .server
    default: .home
    }
  }
}

/// What floats at the top: the name or the way back at the left; at the right what is open, the context link, Settings.
struct Top: View {
  @Environment(Desk.self) private var desk
  @State private var copied = false
  @State private var takes = false

  var body: some View {
    let place = desk.top.place
    let look = desk.styles[desk.top.id] ?? Look()
    HStack(spacing: 8) {
      if !look.bare {
        if Place.tabs.contains(place), !look.goesBack {
          Text("moi").font(.system(size: 26, weight: .semibold, design: .serif).italic())
            .slipped(1.5, 1).foregroundStyle(Ink.text)
            .padding(.leading, 4)
            .opacity(desk.isUnder || place == .terminal ? 0 : 1)
            .animation(.easeOut(duration: 0.2), value: desk.isUnder)
            .accessibilityHidden(true)
            .transition(.opacity)
        } else {
          Button {
            desk.back()
          } label: {
            Drawn(.back).frame(width: 22, height: 22).offset(x: -1)
              .frame(width: 44, height: 44).contentShape(.circle)
          }
          .buttonStyle(.plain)
          .glassEffect(.regular.interactive(), in: .circle)
          .accessibilityLabel("Back")
          .accessibilityIdentifier("back")
          .transition(.scale(scale: 0.4).combined(with: .opacity))
        }
      }
      Spacer(minLength: 0)
      if !look.bare {
        GlassEffectContainer(spacing: 8) {
          HStack(spacing: 8) {
            chip
            if hasTools(place) { tools }
          }
        }
      }
    }
    .foregroundStyle(Ink.text)
    .animation(Move.pop, value: place)
    .frame(height: 44)
    .padding(.horizontal, 14)
  }

  private func hasTools(_ place: Place) -> Bool {
    guard !desk.all.isForSessionsOnly else { return place.tab != nil }
    switch place {
    case .approval, .writes, .root, .settings: return false
    default: return place.tab != nil
    }
  }

  @ViewBuilder private var chip: some View {
    let windows = desk.all.sessions.windows
    let place = desk.top.place
    if let words = desk.awayWords {
      Text(words).chip().foregroundStyle(Ink.quiet)
        .glassEffect(.regular, in: .capsule)
        .accessibilityIdentifier("away")
    } else if let root = windows.first(where: { $0.kind == .root }) {
      Button {
        desk.go(.root(root.grant))
      } label: {
        HStack(spacing: 7) {
          Circle().fill(.white).frame(width: 8, height: 8)
          Text("root is on")
        }
        .chip().foregroundStyle(.white)
      }
      .buttonStyle(.plain)
      .glassEffect(.regular.tint(Ink.stamp).interactive(), in: .capsule)
      .disabled(place == .root(root.grant))
    } else if let write = windows.first(where: { $0.kind == .write }), place != .writes(write.grant)
    {
      Button {
        desk.go(.writes(write.grant))
      } label: {
        Text("writes · \(Core.Say.roughly(write.until - desk.now))").chip().foregroundStyle(
          Ink.stamp)
      }
      .buttonStyle(.plain)
      .glassEffect(.regular.interactive(), in: .capsule)
    }
  }

  private var tools: some View {
    HStack(spacing: 0) {
      Button {
        link()
      } label: {
        Drawn(copied ? .tick : .link).frame(width: 23, height: 23)
          .scaleEffect(desk.shows(.link) && takes ? 0.62 : 1)
          .animation(
            desk.shows(.link) ? .easeInOut(duration: 0.45).repeatForever() : Move.pop, value: takes
          )
          .frame(width: 46, height: 44).contentShape(.rect)
      }
      .disabled(!desk.takes(.link))
      .opacity(desk.takes(.link) || desk.moi.isAtWork(.link) ? 1 : 0.38)
      .accessibilityLabel("Copy a context link")
      .accessibilityValue(desk.shows(.link) ? "at work" : "")
      Button {
        desk.go(.settings)
      } label: {
        Drawn(.settings).frame(width: 23, height: 23).frame(width: 46, height: 44)
          .contentShape(.rect)
      }
      .accessibilityLabel("Settings")
    }
    .buttonStyle(.plain)
    .glassEffect(.regular.interactive(), in: .capsule)
    .onChange(of: desk.shows(.link)) { takes = desk.shows(.link) }
  }

  private func link() {
    guard !desk.moi.isAtWork(.link) else { return }
    Feel.play(.tap, .peel)
    desk.lifts += 1
    Task {
      guard await desk.link() else { return }
      withAnimation(Move.pop) { copied = true }
      try? await Task.sleep(for: .seconds(2.6))
      withAnimation(Move.pop) { copied = false }
    }
  }
}

extension View {
  fileprivate func chip() -> some View {
    font(.system(size: 13, weight: .semibold)).lineLimit(1).monospacedDigit()
      .padding(.horizontal, 13).frame(height: 36).contentShape(.capsule)
  }
}
