import Core
import SwiftUI

/// What is asked over a page: a sheet of glass that is pulled down to say no.
struct Sheets: View {
  @Environment(Desk.self) private var desk
  @Environment(\.accessibilityReduceMotion) private var calm
  @Environment(\.accessibilityReduceTransparency) private var solid
  @State private var pulled = 0.0

  var body: some View {
    ZStack(alignment: .bottom) {
      if let over = desk.over {
        Color(uiColor: .of(0x090914)).opacity(0.42 * (1 - max(0, pulled) / 700))
          .ignoresSafeArea()
          .onTapGesture { desk.closes() }
          .accessibilityHidden(true)
          .transition(.opacity)
        VStack(spacing: 0) {
          Capsule().fill(Ink.quiet.opacity(0.55)).frame(width: 38, height: 5)
            .padding(.top, 9).zIndex(1)
          inside(over)
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 30)
        }
        .frame(maxWidth: .infinity)
        .foregroundStyle(Ink.text)
        .clipShape(.rect(cornerRadius: 48, style: .continuous))
        .contentShape(.rect)
        .background(
          Ink.paper.opacity(solid ? 0.98 : 0.7), in: .rect(cornerRadius: 48, style: .continuous)
        )
        .glassEffect(.regular, in: .rect(cornerRadius: 48, style: .continuous))
        .padding(8)
        .offset(y: pulled > 0 ? pulled : pulled * 0.12)
        .gesture(pull)
        .ignoresSafeArea(.container)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape) { desk.closes() }
        .id(over.id)
        .transition(calm ? .opacity : .move(edge: .bottom).combined(with: .offset(y: 30)))
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
    .onChange(of: desk.over?.id) { pulled = 0 }
  }

  private var pull: some Gesture {
    DragGesture(minimumDistance: 6)
      .onChanged { pulled = $0.translation.height }
      .onEnded {
        if $0.translation.height > 90 || $0.velocity.height > 700 {
          desk.closes()
        } else {
          withAnimation(Move.spring) { pulled = 0 }
        }
      }
  }

  @ViewBuilder private func inside(_ over: Desk.Over) -> some View {
    switch over {
    case .sure(let it): Sure(it: it)
    case .keypad(let ask): Asking(ask: ask)
    case .mute(let app): Muting(app: app)
    }
  }

  private struct Words2: View {
    let title: String
    let line: String
    var middle = false
    var body: some View {
      VStack(alignment: middle ? .center : .leading, spacing: 6) {
        Text(title).face(24, .semibold, .serif, most: 1.3).slipped(1.5, 1)
          .accessibilityAddTraits(.isHeader)
        Text(line).face(13.5).foregroundStyle(Ink.quiet)
      }
      .multilineTextAlignment(middle ? .center : .leading)
      .frame(maxWidth: .infinity, alignment: middle ? .center : .leading)
      .fixedSize(horizontal: false, vertical: true)
    }
  }

  private struct Sure: View {
    let it: Desk.Question
    @Environment(Desk.self) private var desk
    var body: some View {
      VStack(spacing: 20) {
        Words2(title: it.title, line: it.line)
        Two {
          Key(it.verb, .red, .wide) {
            desk.closes()
            it.yes()
          }
          Key("Stay", .plain, .wide) { desk.closes() }
        }
      }
    }
  }

  private struct Asking: View {
    let ask: Desk.Ask
    @Environment(Desk.self) private var desk
    var body: some View {
      VStack(spacing: 0) {
        Words2(title: ask.title, line: ask.line, middle: true)
        Keypad(typing: ask.typing, small: true, spare: ask.stay) {
          desk.closes()
        } done: { typed in
          Task { await ask.look(typed) }
        }
      }
      .onChange(of: ask.typing.count) { ask.digits(ask.typing.count) }
    }
  }

  private struct Muting: View {
    let app: ServerApp
    @Environment(Desk.self) private var desk
    @State private var bell = Print(.bell, .b, cell: 4, fit: 1.02)
    @State private var cue = PrintCue(.lays(side: 1), delay: 0.16)
    @State private var chosen = false

    var body: some View {
      VStack(spacing: 12) {
        PrintView(bell, height: 150, cue: cue)
          .padding(.horizontal, -22).padding(.top, -32).padding(.bottom, 6)
        Words2(
          title: "Mute \(app.name) for how long?",
          line: "It still shows as down. It only stops ringing.")
        VStack(spacing: 12) {
          key("1 hour", .hour)
          key("Until tomorrow, 08:00", .morning)
          key("Until it is up again", .untilUp)
        }
        .padding(.top, 4)
      }
      .task {
        try? await Task.sleep(for: .seconds(1))
        if !chosen { cue = PrintCue(.rings, id: 1) }
      }
    }
    private func key(_ words: String, _ how: Deed.Mute) -> some View {
      Key(words, .plain, .wide, of: .mute(app.id, how)) {
        guard !chosen else { return }
        chosen = true
        // the colour lifts off the bell, and then the sheet goes
        bell.inks = .ghost
        Feel.play(.thud, .peel)
        Task {
          try? await Task.sleep(for: .milliseconds(620))
          desk.closes()
          desk.muted(app, how)
        }
      }
    }
  }
}
