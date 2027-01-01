import SwiftUI

/// The opening: 2.6 seconds from the icon to the page. The television falls, lands on its legs and is switched on; then
/// it is in through the glass, past the planet, and every star opens onto the page. A tap ends it.
///
/// `home` is called when the page may arrive under it, `end` when it can be taken away. Each is called once.
struct Opening: View {
  let home: () -> Void
  let end: () -> Void
  @State private var film = Film()
  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var still

  init(home: @escaping () -> Void, end: @escaping () -> Void) {
    (self.home, self.end) = (home, end)
  }

  var body: some View {
    let night = scheme == .dark
    ZStack {
      // the paper, until the first picture is there
      if !film.began { Ink.paper }
      PressView { seconds in film.picture(seconds, night: night) }
    }
    .ignoresSafeArea()
    .contentShape(Rectangle())
    .onTapGesture { film.stops() }
    .onAppear {
      (film.home, film.end) = (home, end)
      Feel.ready()
      if still || Press.shared == nil { film.stops() }
    }
    .task {
      // whatever happens to the picture, the app comes
      try? await Task.sleep(for: .seconds(4))
      film.stops()
    }
    .accessibilityElement()
    .accessibilityLabel("moi opens")
    .accessibilityAddTraits(.isButton)
    .accessibilityAction { film.stops() }
  }
}

/// The film is a function of the time; what is felt and heard goes with the picture that is drawn.
@Observable
private final class Film {
  private(set) var began = false
  @ObservationIgnored var home: (() -> Void)?
  @ObservationIgnored var end: (() -> Void)?
  @ObservationIgnored private let model = TelevisionModel()
  @ObservationIgnored private var cues: [(Double, () -> Void)] = [
    (335, { Feel.play(.thud, .stamp) }), (500, { Feel.play(.tap, .tube) }),
    (1250, { Feel.play(.rise, .dive) }),
  ]
  static let length = 2600.0

  func picture(_ seconds: Double, night: Bool) -> Pressing? {
    let ms = seconds * 1000
    if !began { Task { began = true } }
    while let cue = cues.first, ms >= cue.0 {
      cues.removeFirst()
      cue.1()
    }
    if ms >= 2060, let home {
      self.home = nil
      Task { home() }
    }
    if ms >= Self.length { Task { stops() } }
    return model.film(min(ms, Self.length), night: night)
  }
  func stops() {
    let (home, end) = (self.home, self.end)
    (self.home, self.end, cues) = (nil, nil, [])
    home?()
    end?()
  }
}
