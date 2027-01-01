import Core
import SwiftUI

/// The secrets moi keeps: who uses each, and its value for half a minute.
struct SecretsPage: View {
  @Environment(Desk.self) private var desk
  @State private var shown: Shown?

  struct Shown: Equatable {
    let id: String
    let value: String
    let until: Date
  }

  var body: some View {
    if let all = desk.all.secrets { page(all) } else { NoSuchPage() }
  }

  private func title(_ all: [Secret]) -> String {
    if all.contains(where: \.isRefused) {
      return "\(Say.plural(all.count, "secret", "secrets")), \(desk.all.amiss)"
    }
    if all.isEmpty { return "No secret is kept" }
    return all.count == 1 ? "The one secret works" : "All \(all.count) secrets work"
  }

  private func page(_ all: [Secret]) -> some View {
    Page(
      title(all),
      sub:
        "Showing one asks for your passcode every time. The keys to your backups are never here.",
      art: .row([Inks.a, .h, .c].map { Print(.envelope, $0) }, height: 118)
    ) {
      ForEach(all) { s in
        if let shown, shown.id == s.id {
          ShownSecret(secret: s, shown: shown, hide: hides).transition(.opacity)
        } else {
          row(s)
        }
      }
    }
    .onDisappear { shown = nil }
    .onAppear {
      #if STEPS
        if isStep("server-shown-for-half-a-minute"), let first = all.first {
          let until = Date.now.addingTimeInterval(30)
          shown = Shown(id: first.id, value: "FAKE7Yw3bLx9Kq2TnVb4", until: until)
        }
      #endif
    }
    .task(id: shown) {
      guard let until = shown?.until else { return }
      try? await Task.sleep(for: .seconds(max(0, until.timeIntervalSinceNow)))
      if !Task.isCancelled { hides() }
    }
  }

  private func hides() {
    guard shown != nil else { return }
    Feel.play(.tap, .peel)
    withAnimation(Move.spring) { shown = nil }
  }

  private func row(_ s: Secret) -> some View {
    let refused =
      s.isMissing
      ? "not set yet" : s.since.map { "refused since \(Say.when($0, desk.now))" } ?? "refused"
    return Row(s.name, s.isRefused ? [s.usedBy, refused].dotted() : s.usedBy) {
      SmallPrint(Print(.envelope, s.isRefused ? .b : .h))
    } end: {
      if s.isRefused {
        Key(s.isMissing ? "Set" : "Replace", .main) { desk.go(.secret(s.id)) }
      } else {
        HStack(spacing: 10) {
          Lamp(.up)
          Key("Show", of: .show(secret: s.id)) { Task { await shows(s) } }
        }
      }
    }
  }

  private func shows(_ s: Secret) async {
    guard let value = await desk.show(s) else { return }
    Feel.play(.tap, .peel)
    withAnimation(Move.spring) {
      shown = Shown(id: s.id, value: value, until: .now.addingTimeInterval(30))
    }
  }
}

/// A secret on the screen: letters come out of dots, and time runs out in dots.
private struct ShownSecret: View {
  let secret: Secret
  let shown: SecretsPage.Shown
  let hide: () -> Void
  @Environment(Desk.self) private var desk
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var still
  @State private var letters = 0

  var body: some View {
    Card {
      HStack(spacing: 12) {
        SmallPrint(Print(.envelope, .a))
        VStack(alignment: .leading, spacing: 1) {
          Text(secret.name).face(15, .semibold)
          Text(secret.usedBy).face(12.5).foregroundStyle(Ink.quiet)
        }
      }
      Mono(words, size: 13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 15).padding(.vertical, 13)
        .ground()
        .padding(.vertical, 12)
        .privacySensitive()
      TimelineView(.periodic(from: .now, by: 1)) { time in
        let left = max(0, Int(shown.until.timeIntervalSince(time.date).rounded()))
        TimeLeftLine(share: Double(left) / 30, "hides in \(left) s")
      }
      Flow {
        Key("Copy", action: copies)
        Key("Replace") { desk.go(.secret(secret.id)) }
        Key("Hide", action: hide)
      }
      .padding(.top, 12)
    }
    .task {
      guard !still else {
        letters = shown.value.count
        return
      }
      try? await Task.sleep(for: .milliseconds(180))
      // 30 ms a letter; a long key comes faster, in two seconds at most
      let step = max(1, shown.value.count / 66)
      while letters < shown.value.count, !Task.isCancelled {
        letters = min(shown.value.count, letters + step)
        try? await Task.sleep(for: .milliseconds(30))
      }
    }
    // the picture iOS keeps of an app that is put away shall not have it
    .onChange(of: phase) { if phase != .active { hide() } }
  }

  private func copies() {
    UIPasteboard.general.setItems(
      [["public.utf8-plain-text": shown.value]],
      options: [.localOnly: true, .expirationDate: Date.now.addingTimeInterval(60)])
    desk.done("Copied.", "It is gone from the clipboard in a minute.")
  }

  private var words: String {
    shown.value.prefix(letters) + String(repeating: "•", count: shown.value.count - letters)
  }
}

/// A new one: typed or pasted, tried by moi, and kept only if it works.
struct SecretPage: View {
  let id: String
  @Environment(Desk.self) private var desk
  @State private var value = ""
  @State private var says: String?
  @State private var works = false
  @State private var cue: PrintCue?
  @State private var flies: Int?
  @State private var field = CGRect.zero

  var body: some View {
    if let s = desk.all.secrets?.first(where: { $0.id == id }), let r = s.replace {
      page(s, r)
    } else {
      GonePage(
        .envelope, "moi has no such secret", "What it needs is asked for when it is needed.",
        to: "To Secrets", at: .secrets)
    }
  }

  private func page(_ s: Secret, _ r: Secret.Replace) -> some View {
    Page(
      works ? "It works" : r.title, sub: r.why,
      art: .one(Print(.envelope, .h, cell: 4.8, fit: 1.05), height: 190, cue: cue)
    ) {
      Typed(
        label: r.label, permissions: r.permissions, link: r.link, text: $value, says: says,
        done: { save(s) }
      )
      .onGeometryChange(for: CGRect.self) {
        $0.frame(in: .global)
      } action: {
        field = $0
      }
      Foot("moi tries it first. The old one stays until the new one works.")
    }
    .dock {
      Key("Try it and save", .main, .wide, of: .set(secret: id, to: ""), off: works) { save(s) }
    }
    .overlay {
      if let flies { Flying(count: flies, from: field).ignoresSafeArea().allowsHitTesting(false) }
    }
    .onDisappear { value = "" }
  }

  private func save(_ s: Secret) {
    let new = value.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !new.isEmpty else {
      Feel.play(.error, .no)
      says = "Type or paste the new one first."
      return
    }
    says = nil
    Task { await tries(s, new) }
  }

  private func tries(_ s: Secret, _ new: String) async {
    let next = (cue?.id ?? 0) + 1
    switch await desk.set(s, to: new) {
    case .calledOff: break
    case .not(let sentence):
      says = sentence
      cue = PrintCue(.rings, id: next)
    case .works:
      flies = min(new.count, 22)
      value = ""
      try? await Task.sleep(for: .milliseconds(760))
      cue = PrintCue(.pressed, id: next)
      Feel.play(.thud, .stamp)
      works = true
      try? await Task.sleep(for: .milliseconds(500))
      flies = nil
      try? await Task.sleep(for: .milliseconds(800))
      if desk.top.place == .secret(id) { desk.back() }
    }
  }
}

/// The typed dots fly in an arc from their field into the envelope: 620 ms each, 24 apart.
private struct Flying: View {
  let count: Int
  let from: CGRect
  @State private var began = Date.now
  @Environment(\.screen) private var screen
  @Environment(\.accessibilityReduceMotion) private var still

  var body: some View {
    let to = CGPoint(x: screen.width / 2, y: screen.top + 39 + 190 * 0.62)
    let (count, began, from, pink) = (still ? 0 : count, began, from, Ink.pink)
    TimelineView(.animation(paused: still)) { time in
      let ms = time.date.timeIntervalSince(began) * 1000
      // (SwiftUI may draw it on a thread of its own)
      Canvas { @Sendable c, _ in
        for i in 0..<count {
          let t = (ms - Double(i) * 24) / 620
          guard t > 0, t < 1 else { continue }
          c.fill(Self.dot(i, t, from, to), with: .color(pink))
        }
      }
    }
    .accessibilityHidden(true)
  }

  private nonisolated static func dot(_ i: Int, _ t: Double, _ from: CGRect, _ to: CGPoint) -> Path
  {
    let n = Double(i)
    let a = CGPoint(x: from.minX + 31 + n * 9, y: from.midY + 8)
    let over = CGPoint(x: (a.x + to.x) / 2 - 40 + n * 4, y: min(a.y, to.y) - 50 - n * 3)
    let e = t * t * (3 - 2 * t)
    let o = 1 - e
    let x = o * o * a.x + 2 * o * e * over.x + e * e * to.x
    let y = o * o * a.y + 2 * o * e * over.y + e * e * to.y
    let r = 4 * (t < 0.55 ? 1 + 0.5 * t / 0.55 : 1.5 - (t - 0.55) / 0.45)
    return Path(ellipseIn: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r))
  }
}
