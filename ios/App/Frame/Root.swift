import Core
import Standards
import SwiftUI

/// The whole window: the pages, and over them what floats, what is asked and what is said; over all of that the lock,
/// Connect and the opening.
struct Root: View {
  let desk: Desk
  /// The film of a cold start, over the page that loads under it.
  @State var films: Bool
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var calm
  @State private var hasConnect = false
  @State private var keyboard = 0.0

  init(desk: Desk, opens: Bool = false) {
    self.desk = desk
    _films = State(initialValue: opens)
  }

  var body: some View {
    GeometryReader { room in
      // (all of the glass is the app's: what the clock and the edge take is told to the pages)
      let edges = room.safeAreaInsets
      let size = ScreenSize(
        width: room.size.width, height: room.size.height + edges.top + edges.bottom,
        top: edges.top, bottom: edges.bottom)
      ZStack {
        Color.black.ignoresSafeArea()
        if let owner = Updates.shared.closed {
          Shut(by: owner)
        } else {
          inside(size)
        }
        if !isShut { IsleView(isle: desk.isle) }
      }
      .frame(width: size.width, height: size.height)
      .offset(y: -edges.top)
      .environment(\.screen, size)
      .environment(\.keyboard, keyboard)
    }
    .ignoresSafeArea(.keyboard)
    .environment(desk)
    .preferredColorScheme(
      desk.top.place == .terminal && !desk.lock.isLocked ? .dark : desk.choices.scheme
    )
    .statusBarHidden(!isShut && desk.isle.shown.map { $0.mark != .face } ?? false)
    .onChange(of: desk.lock.isLocked, initial: true) { if desk.lock.isLocked { desk.locks() } }
    .onReceive(
      NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)
    ) { note in
      guard let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
        let window = Screen.window
      else { return }
      withAnimation(.smooth(duration: 0.25)) { keyboard = max(0, window.bounds.maxY - frame.minY) }
    }
    .onChange(of: desk.moi.stage, initial: true) {
      if desk.moi.stage == .connect { hasConnect = true }
    }
    .onChange(of: desk.film) { films = true }
    .task(id: phase) { if phase == .active { await desk.ticks() } }
  }

  @ViewBuilder private func inside(_ size: ScreenSize) -> some View {
    let recedes = desk.over != nil
    let locked = desk.lock.isLocked
    Group {
      stage(size)
        .clipShape(.rect(cornerRadius: recedes ? 46 : 0, style: .continuous))
        .scaleEffect(recedes && !calm ? 0.94 : 1)
        .offset(y: recedes && !calm ? 30 : 0)
        .animation(.timingCurve(0.25, 1, 0.3, 1, duration: 0.42), value: recedes)
        .accessibilityHidden(recedes || locked || desk.opened != nil)
      SaidView(said: desk.said, over: saidOver)
      Sheets()
      StampStage2()
      ZStack {
        if let metric = desk.opened {
          MetricOpened(metric: metric).transition(
            calm
              ? .opacity
              : .scale(scale: 0.8).combined(with: .offset(y: 40)).combined(with: .opacity))
        }
      }
      .animation(Move.spring, value: desk.opened)
      if let what = desk.choosing {
        ChoosePage(steps: desk.steps(what)) { desk.choosing = nil }
          .id(what)
      }
    }
    // (keys of a keyboard go to what has them, whatever lies over it)
    .disabled(locked)
    Group {
      if hasConnect {
        ConnectPage { ends in
          let asks = !desk.choices.wasAsked && !desk.moi.isForSessionsOnly
          desk.replaces(asks ? .ring : .home)
          desk.arrives()
          Task {
            try? await Task.sleep(for: .milliseconds(700))
            hasConnect = false
            ends()
          }
        }
      }
      if locked {
        LockPage(lock: desk.lock, waits: films) { desk.arrives() }
      }
      if films {
        Opening {
          desk.arrives()
        } end: {
          films = false
        }
      }
      if isCovered { Cover() }
    }
  }

  private var saidOver: Double {
    // (a page's keys stand on the keyboard: their height has it in it)
    let dock = desk.dock(desk.top.id)
    if dock > 0 { return dock + 10 }
    return keyboard > 60 ? keyboard + 16 : desk.hasBar ? 96 : 34
  }

  /// The pages with what floats over them. They recede together when something is asked.
  private func stage(_ size: ScreenSize) -> some View {
    ZStack(alignment: .top) {
      Paper()
      switch desk.moi.stage {
      case .reading: Slow()
      case .nothing: NothingAnswers()
      case .stopped where desk.top.place != .terminal: StoppedPage()
      default:
        Pages()
          .saturation(desk.moi.isOld ? 0 : 1)
          .opacity(desk.moi.isOld ? 0.8 : 1)
          .animation(
            desk.moi.isOld ? .easeInOut(duration: 0.7) : .easeOut(duration: 0.15),
            value: desk.moi.isOld)
        LinearGradient(
          stops: [.init(color: Ink.paper, location: 0.2), .init(color: .clear, location: 1)],
          startPoint: .top, endPoint: .bottom
        )
        .frame(height: size.top + 53)
        .opacity(desk.isUnder && desk.top.place != .terminal ? 0.96 : 0)
        .animation(.easeOut(duration: 0.25), value: desk.isUnder)
        .allowsHitTesting(false)
        // and before the bar or a page's own keys it dissolves, higher where a message stands over them
        Paper()
          .mask {
            LinearGradient(
              stops: [
                .init(color: .clear, location: 0),
                .init(color: .black.opacity(0.8), location: 0.38),
                .init(color: .black.opacity(0.94), location: 1),
              ], startPoint: .top, endPoint: .bottom)
          }
          .frame(height: saidOver + (desk.said.shown == nil ? 30 : 96))
          .frame(maxHeight: .infinity, alignment: .bottom)
          .opacity(desk.top.place == .terminal ? 0 : 1)
          .animation(.easeOut(duration: 0.25), value: desk.said.shown == nil)
          .allowsHitTesting(false)
          .accessibilityHidden(true)
        Top().padding(.top, size.top - 1)
        Bar()
          .padding(.horizontal, 16)
          .padding(.bottom, 22)
          .frame(maxHeight: .infinity, alignment: .bottom)
          .offset(y: desk.hasBar ? 0 : 130)
          .animation(Move.bar, value: desk.hasBar)
          .accessibilityHidden(!desk.hasBar)
      }
      Lift()
      Dusk()
    }
    .ignoresSafeArea()
  }

  /// With a lock nothing of moi is seen in the switcher. While iOS asks for a face the lock's own page is there.
  private var isCovered: Bool {
    phase != .active && !desk.lock.isLocked
      && (desk.lock.isOn && desk.lock.face == .no || desk.isSecret)
  }
  /// What arrives tells what is behind the lock and the cover.
  private var isShut: Bool { desk.lock.isLocked || isCovered }
}

/// The pages of the place one is at, one over the other.
private struct Pages: View {
  @Environment(Desk.self) private var desk
  @Environment(\.screen) private var screen
  @Environment(\.accessibilityReduceMotion) private var calm
  /// How far a finger has pulled the page from the left edge.
  @State private var pulled = 0.0

  var body: some View {
    let leaves = desk.leaves
    ZStack {
      ForEach(leaves) { leaf in
        let depth = leaves.count - 1 - (leaves.firstIndex(of: leaf) ?? 0)
        PageOf(place: leaf.place)
          .environment(\.leaf, leaf.id)
          .environment(\.seen, depth == 0)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .background { if leaf.id != leaves.first?.id { edge } }
          .offset(x: depth == 0 ? pulled : calm ? 0 : -110 * (1 - pulled / screen.width))
          .opacity(depth == 0 ? 1 : 0.5 + 0.5 * pulled / screen.width)
          .opacity(depth > 1 ? 0 : 1)
          .allowsHitTesting(depth == 0)
          .accessibilityHidden(depth > 0)
          .zIndex(desk.isTurn || desk.side > 0 ? Double(leaf.id) : -Double(leaf.id))
          .transition(
            calm
              ? .opacity.animation(.easeOut(duration: 0.16))
              : .modifier(
                active: Away(leaf: leaf.id, on: true), identity: Away(leaf: leaf.id, on: false)))
      }
    }
    .overlay {
      if let it = desk.grows, it.leaf == desk.top.id { GrowingPrint(it: it).id(it.leaf) }
    }
    .overlay(alignment: .leading) {
      if leaves.count > 1 || !Place.tabs.contains(desk.top.place) {
        Color.clear.frame(width: 24).contentShape(.rect).gesture(pull)
          .accessibilityHidden(true)
      }
    }
  }

  /// The shadow of a page on the one under it.
  private var edge: some View {
    LinearGradient(
      colors: [.clear, .black.opacity(0.3)], startPoint: .leading, endPoint: .trailing
    )
    .frame(width: 34).offset(x: -34)
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private var pull: some Gesture {
    DragGesture(minimumDistance: 4, coordinateSpace: .global)
      .onChanged { pulled = max(0, $0.translation.width) }
      .onEnded {
        if $0.translation.width > 110 || $0.velocity.width > 600 {
          withAnimation(Move.back) { pulled = 0 }
          desk.back()
        } else {
          withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { pulled = 0 }
        }
      }
  }

  /// Where a page is before it came and after it went.
  private struct Away: ViewModifier {
    let leaf: Int
    let on: Bool
    @Environment(Desk.self) private var desk
    @Environment(\.screen) private var screen
    func body(content: Content) -> some View { content.offset(x: on ? x : 0) }
    private var x: Double {
      let comes = desk.leaves.contains { $0.id == leaf }
      if desk.isTurn { return screen.width * desk.side * (comes ? 1 : -1) }
      return comes && desk.side < 0 ? -110 : screen.width
    }
  }
}

private struct PageOf: View {
  let place: Place
  var body: some View {
    switch place {
    case .home: HomePage()
    case .apps: AppsPage()
    case .terminal: TerminalPage()
    case .sessions: SessionsPage()
    case .server: ServerPage()
    case .app(let id): AppPage(id: id)
    case .approval(let id): ApprovalPage(id: id)
    case .writes(let grant): WindowPage(grant: grant, kind: .write)
    case .root(let grant): WindowPage(grant: grant, kind: .root)
    case .letIn: LetInPage()
    case .metrics: MetricsPage()
    case .backups: BackupsPage()
    case .adguard: AdGuardPage()
    case .secrets: SecretsPage()
    case .logs: LogsPage()
    case .devbox: DevboxPage()
    case .secret(let id): SecretPage(id: id)
    case .settings: SettingsPage()
    case .connection: ConnectionSettings()
    case .lock: LockSettings()
    case .notifications: NotificationsSettings()
    case .passcode: PasscodeSettings()
    case .devices: DevicesSettings()
    case .tokens: TokensSettings()
    case .links: LinkSettings()
    case .about: AboutSettings()
    case .ring: RingPage()
    case .offer: OfferPage()
    case .missing: NoSuchPage()
    }
  }
}

// MARK: When there is nothing to show

/// The first answer is on its way: nothing for 320 ms, then a drum of prints.
private struct Slow: View {
  @State private var seen = false
  var body: some View {
    ZStack { if seen { PrintDrum() } }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .task {
        try? await Task.sleep(for: .milliseconds(320))
        seen = true
      }
      .accessibilityElement()
      .accessibilityLabel("moi is being read")
  }
}

private struct NothingAnswers: View {
  @Environment(Desk.self) private var desk
  @State private var tries = false
  var body: some View {
    let off = desk.moi.reach == .noSignal
    Page(
      off ? "No signal" : "moi isn't answering",
      sub: off
        ? "moi opens as soon as there is one."
        : "Your iPhone has signal, but the server doesn't reply. If it stays off, an e-mail tells you.",
      art: .one(Print(.plug, .a, cell: 6), height: 300, cue: PrintCue(.seeks, id: 1)), bare: true
    ) {
      Row("It keeps trying", lead: { Step(.runs) })
      Key("Try now", .main, .wide, waits: tries) {
        tries = true
        desk.moi.tryNow()
        Task {
          try? await Task.sleep(for: .seconds(2))
          tries = false
        }
      }
      Key("Connect to another server", .plain, .wide) { desk.disconnects() }
    }
  }
}

/// What stands in front of moi answers, and moi does not.
private struct StoppedPage: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    let command = "sudo systemctl restart moi"
    Page(
      "moi has stopped",
      sub:
        "The server runs, and so do your apps. moi itself doesn't: nothing is watched, backed up or approved.",
      art: .one(Print(.computer, .ghost, cell: 4.6, fit: 1.02), height: 200), bare: true
    ) {
      Says("Start it again", "On the server, this does it:") {
        Held(command) { desk.copy(command) }
      }
    }
  }
}

/// All there is once whoever owns the app shares it with somebody no longer.
private struct Shut: View {
  let by: String
  var body: some View {
    ZStack {
      Paper()
      VStack(spacing: 12) {
        SmallPrint(Print(.door, .ghost), size: 120)
        Text("This app is closed.").face(31, .semibold, .serif, most: 1.3).slipped()
        Text(
          by.isEmpty ? "It is not shared with you any more." : "\(by) no longer shares this app."
        )
        .face(15).foregroundStyle(Ink.quiet)
      }
      .multilineTextAlignment(.center)
      .foregroundStyle(Ink.text)
      .padding(20)
    }
    .accessibilityIdentifier("closed")
  }
}

/// All that is seen of moi in the app switcher when it has a lock.
private struct Cover: View {
  var body: some View {
    ZStack {
      Paper()
      Text("moi").font(.system(size: 64, weight: .semibold, design: .serif).italic())
        .slipped(3, 2).foregroundStyle(Ink.text)
    }
    .ignoresSafeArea()
    .accessibilityIdentifier("cover")
  }
}

// MARK: What moves over everything

private struct StampStage2: View {
  @Environment(Desk.self) private var desk
  var body: some View {
    Color.clear.stampOver(desk.stamp).ignoresSafeArea().allowsHitTesting(false)
  }
}

/// The context link: a sheet of acetate lifts off the page and goes into the button.
private struct Lift: View {
  @Environment(Desk.self) private var desk
  @Environment(\.screen) private var screen
  @Environment(\.accessibilityReduceMotion) private var calm
  private struct At {
    var x = 0.0
    var y = 0.0
    var w = 1.0
    var h = 1.0
    var tilt = 0.0
    var seen = 0.0
  }
  var body: some View {
    let to = CGPoint(x: screen.width / 2 - 84, y: screen.top + 21 - screen.height / 2)
    RoundedRectangle(cornerRadius: 46, style: .continuous).fill(Ink.film)
      .overlay {
        RoundedRectangle(cornerRadius: 46, style: .continuous).strokeBorder(Ink.rim, lineWidth: 1.5)
      }
      .keyframeAnimator(initialValue: At(), trigger: desk.lifts) { view, at in
        view
          .rotation3DEffect(.degrees(at.tilt), axis: (1, 0, 0))
          .scaleEffect(x: at.w, y: at.h)
          .offset(x: at.x, y: at.y)
          .opacity(at.seen)
      } keyframes: { _ in
        KeyframeTrack(\.seen) {
          CubicKeyframe(1, duration: 0.17)
          LinearKeyframe(0.9, duration: 0.42)
          LinearKeyframe(0, duration: 0.03)
        }
        KeyframeTrack(\.tilt) {
          CubicKeyframe(12, duration: 0.17)
          CubicKeyframe(0, duration: 0.45)
        }
        KeyframeTrack(\.w) {
          CubicKeyframe(0.9, duration: 0.17)
          CubicKeyframe(0.05, duration: 0.45)
        }
        KeyframeTrack(\.h) {
          CubicKeyframe(0.9, duration: 0.17)
          CubicKeyframe(0.024, duration: 0.45)
        }
        KeyframeTrack(\.x) {
          LinearKeyframe(0, duration: 0.17)
          CubicKeyframe(to.x, duration: 0.45)
        }
        KeyframeTrack(\.y) {
          LinearKeyframe(0, duration: 0.17)
          CubicKeyframe(to.y, duration: 0.45)
        }
      }
      .opacity(calm ? 0 : 1)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }
}

/// Night and day: a squeegee is pulled down the screen, and the other inks are under it.
private struct Dusk: View {
  @Environment(Desk.self) private var desk
  @State private var t = 0.0
  var body: some View {
    if let old = desk.oldPage {
      Image(uiImage: old).resizable()
        .ignoresSafeArea()
        .mask { Below(t: t).ignoresSafeArea() }
        .overlay { Blade(t: t).fill(Ink.pink).ignoresSafeArea() }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onAppear {
          t = 0
          withAnimation(.timingCurve(0.65, 0, 0.35, 1, duration: 0.62)) {
            t = 1
          } completion: {
            desk.oldPage = nil
          }
        }
    }
  }
  private nonisolated struct Below: Shape {
    var t: Double
    var animatableData: Double {
      get { t }
      set { t = newValue }
    }
    func path(in r: CGRect) -> Path {
      let y = r.height * 1.08 * t
      return Path {
        $0.move(to: CGPoint(x: 0, y: y))
        $0.addLine(to: CGPoint(x: r.width, y: y - r.height * 0.06))
        $0.addLine(to: CGPoint(x: r.width, y: r.height))
        $0.addLine(to: CGPoint(x: 0, y: r.height))
        $0.closeSubpath()
      }
    }
  }
  private nonisolated struct Blade: Shape {
    var t: Double
    var animatableData: Double {
      get { t }
      set { t = newValue }
    }
    func path(in r: CGRect) -> Path {
      let y = r.height * 1.08 * t
      return Path {
        $0.move(to: CGPoint(x: 0, y: y - 3))
        $0.addLine(to: CGPoint(x: r.width, y: y - 3 - r.height * 0.06))
        $0.addLine(to: CGPoint(x: r.width, y: y - r.height * 0.06))
        $0.addLine(to: CGPoint(x: 0, y: y))
        $0.closeSubpath()
      }
    }
  }
}
