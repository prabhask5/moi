import SwiftUI

/// The locked app: a padlock in dots, and nothing that tells what is behind it. Face ID looks first, over the picture;
/// the keys come up only when it does not know the face.
struct LockPage: View {
  let lock: Lock
  /// The opening still plays over it: Face ID looks once it is over.
  let waits: Bool
  /// The page behind may come.
  let opens: () -> Void
  @Environment(Desk.self) private var desk
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var calm
  @State private var padlock = LockMotion()
  @State private var typing = Typing()
  @State private var isOpening = false
  @State private var away = false

  private var looks: Bool { lock.face == .looks || lock.face == .knew }

  var body: some View {
    ZStack(alignment: .top) {
      Paper().opacity(away ? 0 : 1)
      VStack(spacing: 0) {
        Padlock3D(padlock)
        ZStack(alignment: .top) {
          keys
            .offset(y: looks || away ? 430 : 0)
            .opacity(looks || away ? 0 : 1)
            .allowsHitTesting(!looks && !isOpening)
            .accessibilityHidden(looks)
          if looks, !isOpening { looking }
        }
      }
    }
    .ignoresSafeArea()
    .animation(calm ? .easeOut(duration: 0.16) : Move.spring, value: looks)
    .task {
      typing.digits = lock.digits
      typing.rests = lock.rests
      await look()
    }
    .onChange(of: waits) { Task { await look() } }
    .onChange(of: phase) {
      if phase == .active, lock.face == .no { Task { await look() } }
    }
    .onChange(of: typing.count) { padlock.digits = typing.count }
    .onChange(of: lock.face) { _, face in
      switch face {
      case .looks:
        Feel.play(.tick)
        padlock.looks = true
        desk.isle.say(Isle.News(key: "face", mark: .face, title: "Face ID"))
      case .knew:
        desk.isle.take(back: "face")
        Task { await goes() }
      case .failed:
        desk.isle.take(back: "face")
        padlock.refused()
        typing.says = "Not recognised."
        AccessibilityNotification.Announcement("Not recognised.").post()
      case .no:
        desk.isle.take(back: "face")
        padlock.looks = false
      }
    }
    .onDisappear { desk.isle.take(back: "face") }
  }

  private var keys: some View {
    VStack(spacing: 14) {
      Keypad(typing: typing) { typed in
        Task {
          switch await lock.enter(typed) {
          case .right: await goes()
          case .wrong:
            typing.fail()
            padlock.refused()
          case .rests:
            typing.fail("")
            padlock.refused()
            typing.rests = lock.rests
          }
        }
      }
      if lock.usesFace, lock.hasFace {
        Button {
          Feel.play(.tap, .paper)
          Task { await look() }
        } label: {
          HStack(spacing: 8) {
            Drawn(.face, line: 1.8).frame(width: 22, height: 22)
            Text("Face ID").font(.system(size: 15, weight: .semibold))
          }
          .frame(width: 220, height: 50)
        }
        .buttonStyle(Pops())
        .glassEffect(.regular.interactive(), in: .capsule)
      }
    }
    .foregroundStyle(Ink.text)
    .padding(.horizontal, 20)
  }

  /// Its sign stands where the keys come up. A tap brings them at once.
  private var looking: some View {
    Button {
      lock.useKeys()
    } label: {
      Looking()
    }
    .buttonStyle(.plain)
    .padding(.top, 70)
    .accessibilityLabel("Face ID looks")
    .accessibilityHint("Shows the keys")
    .transition(.opacity)
  }

  private func look() async {
    guard lock.usesFace, phase == .active, !isOpening, !waits else { return }
    typing.clear()
    await lock.look("It opens moi.")
  }

  private func goes() async {
    guard !isOpening else { return }
    isOpening = true
    await padlock.opens()
    withAnimation(calm ? .easeOut(duration: 0.16) : .timingCurve(0.6, 0, 0.4, 1, duration: 0.42)) {
      away = true
    }
    opens()
    try? await Task.sleep(for: .milliseconds(calm ? 160 : 480))
    lock.opened()
  }
}

/// The sign of Face ID, which breathes while it looks.
struct Looking: View {
  @State private var large = false
  @Environment(\.accessibilityReduceMotion) private var calm
  var body: some View {
    VStack(spacing: 10) {
      Drawn(.face).frame(width: 64, height: 64)
        .scaleEffect(large && !calm ? 1.08 : 0.96)
        .animation(.easeInOut(duration: 0.55).repeatForever(), value: large)
      Text("Face ID").face(15, .semibold)
    }
    .foregroundStyle(Ink.text)
    .padding(30)
    .contentShape(.rect)
    .onAppear { large = true }
  }
}

/// A passcode is chosen: once, and once more; first the one there is, where there is one. For the phone's own lock and
/// for the server's.
struct ChoosePage: View {
  struct Steps {
    /// The one there is. Nil: none is asked for.
    var now: (title: String, line: String)?
    var nowDigits = 6
    /// Whether it is the right one, where that can be said at once; nil: it is tried with the new one.
    var knows: ((String) async -> Lock.Answer)?
    var new: (title: String, line: String)
    /// It ends once the one there is was right.
    var isOnlyNow = false
    /// Does it: nil when it is done, else what stands under the dots, and the first step comes again.
    let done: (_ now: String?, _ new: String) async -> Wrong?
    enum Wrong {
      case now(String)
      case rests(Date)
      case new(String)
      case over
    }
  }
  let steps: Steps
  let leaves: () -> Void
  @Environment(\.accessibilityReduceMotion) private var calm
  @State private var padlock = LockMotion()
  @State private var typing = Typing()
  @State private var at = 1
  @State private var was: String?
  @State private var first: String?
  @State private var away = false

  var body: some View {
    let words =
      at == 0 ? steps.now! : at == 1 ? steps.new : ("Once more", "So that it is the one you meant.")
    ZStack(alignment: .top) {
      Paper().opacity(away ? 0 : 1)
      VStack(spacing: 0) {
        Padlock3D(padlock)
        VStack(spacing: 5) {
          Text(words.0).face(25, .semibold, .serif, most: 1.2).slipped(1.5, 1)
            .accessibilityAddTraits(.isHeader)
          Text(words.1).face(14, most: 1.2).foregroundStyle(Ink.quiet).multilineTextAlignment(
            .center)
          Keypad(
            typing: typing, spare: at == 1 && typing.digits < Lock.longest ? "Longer" : "Not now"
          ) {
            if at == 1, typing.digits < Lock.longest {
              Feel.play(.tick, .ink)
              withAnimation(Move.pop) { typing.digits += 1 }
            } else {
              Feel.play(.tap, .paper)
              leaves()
            }
          } done: { typed in
            Task { await took(typed) }
          }
        }
        .id(at)
        .transition(.opacity)
        .padding(.horizontal, 20)
        .offset(y: away ? 430 : 0)
      }
      .foregroundStyle(Ink.text)
    }
    .ignoresSafeArea()
    .overlay(alignment: .topLeading) {
      Button(action: leaves) {
        Drawn(.close).frame(width: 22, height: 22).frame(width: 44, height: 44)
          .contentShape(.circle)
      }
      .buttonStyle(.plain)
      .foregroundStyle(Ink.text)
      .glassEffect(.regular.interactive(), in: .circle)
      .padding(.leading, 14)
      .opacity(away ? 0 : 1)
      .accessibilityLabel("Close")
    }
    .onAppear {
      at = steps.now == nil ? 1 : 0
      if at == 0 { typing.digits = steps.nowDigits }
    }
    .onChange(of: typing.count) { padlock.digits = typing.count }
  }

  private func to(_ step: Int, digits: Int, says: String = "") {
    typing.clear(says)
    typing.digits = digits
    withAnimation(.easeOut(duration: 0.2)) { at = step }
  }

  private func took(_ typed: String) async {
    switch at {
    case 0:
      if let knows = steps.knows {
        switch await knows(typed) {
        case .right: break
        case .wrong:
          padlock.refused()
          return typing.fail()
        case .rests:
          padlock.refused()
          typing.fail("")
          return
        }
      }
      if steps.isOnlyNow { return await ends() }
      was = typed
      to(1, digits: 6)
    case 1:
      first = typed
      to(2, digits: typed.count)
    default:
      guard typed == first else {
        padlock.refused()
        first = nil
        return to(1, digits: typed.count, says: "That was another one. From the start.")
      }
      switch await steps.done(was, typed) {
      case nil:
        await ends()
      case .now(let words):
        padlock.refused()
        (was, first) = (nil, nil)
        to(0, digits: steps.nowDigits, says: words)
      case .rests(let until):
        padlock.refused()
        (was, first) = (nil, nil)
        to(0, digits: steps.nowDigits)
        typing.rests = until
      case .new(let words):
        padlock.refused()
        first = nil
        to(1, digits: 6, says: words)
      case .over: leaves()
      }
    }
  }
  private func ends() async {
    await padlock.opens()
    withAnimation(.easeOut(duration: calm ? 0.16 : 0.42)) { away = true }
    try? await Task.sleep(for: .milliseconds(calm ? 160 : 400))
    leaves()
  }
}
