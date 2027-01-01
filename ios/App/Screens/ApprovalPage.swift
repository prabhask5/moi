import Core
import SwiftUI

/// What a session asks. Every state of it is one page: the same prints stay, and change.
struct ApprovalPage: View {
  let id: String
  @Environment(Desk.self) private var desk
  @State private var hours = 0
  @State private var denies = isStep("questions-say-why-if-you-like")
  @State private var reason = ""
  @State private var typed: [String: String] = [:]
  @State private var misses = false
  /// What was answered here: the page shows it from the moment the server took it, and the stamp falls on it.
  @State private var given: Approval.State?
  /// The mark is not there before the stamp is on its way to it.
  @State private var bare = false

  var body: some View {
    Group {
      if let it {
        page(it)
      } else {
        reading
      }
    }
    .givesWay(to: desk.stamp)
    .onDisappear { desk.stamp.gone() }
    .task(id: id) { await desk.moi.follow(approval: id) }
  }

  private var it: Approval? {
    var it = desk.moi.approvals[id]
    if let given, it?.state == .waits {
      it?.state = given
      if given == .denied { it?.reason = reason.isEmpty ? nil : reason }
    }
    return it
  }

  @ViewBuilder private func page(_ it: Approval) -> some View {
    switch it.state {
    case .waits:
      if denies {
        denying(it)
      } else if !it.secrets.isEmpty {
        wanting(it)
      } else {
        asking(it)
      }
    case .applying, .done: applied(it)
    case .denied: denied(it)
    case .failed: failed(it)
    case .expired: expired(it)
    case .ended:
      Page(
        "This session has ended",
        sub: "\(it.who) can no longer use moi, so there is nothing to answer.",
        art: art(it, ghost: 0.5)
      ) { EmptyView() }
    case .missing:
      Page(
        "moi has no such question", sub: "It may be older than what moi keeps.",
        art: .row((0..<3).map { _ in Print(.sign, .ghost, thin: 0.5) })
      ) { EmptyView() }
    }
  }

  private var reading: some View {
    Page("", art: .row((0..<3).map { _ in Print(.sign, .ghost, waits: true) })) {
      Shape2([32, 16, 62, 62, 62])
    }
  }

  // MARK: it waits

  private func asking(_ it: Approval) -> some View {
    Page(
      it.moved == nil ? it.asks : "The server changed, so here is the new plan",
      sub: it.moved ?? about(it), art: art(it)
    ) {
      left(it)
      wants(it)
      answered(it)
      if it.moved == nil { Foot(waits(it)) }
    }
    .dock {
      if canWrite(it) {
        VStack(alignment: .leading, spacing: 9) {
          Text("And then let it write without asking?").face(13.5, .semibold).padding(.leading, 6)
          Choice([(0, "No"), (1, "1 h"), (4, "4 h"), (12, "12 h")], $hours)
        }
      }
      HStack(spacing: 10) {
        Key("Deny", .plain, .wide, of: .deny(id)) { turns(denies: true) }.frame(maxWidth: 124)
        Key(
          it.moved == nil ? "Approve" : "Approve the new plan", .main, .wide, of: .approve(it)
        ) { Task { await approve(it) } }
      }
    }
  }

  private func waits(_ it: Approval) -> String {
    (it.isRoot ? it.limit.map { "It is stopped after \($0). " } ?? "" : "")
      + (it.why.map { "It waits because \(Say.inside($0)). " } ?? "")
      + (it.canUndo ? "Each change can be undone." : "It can't be undone.")
  }

  private func turns(denies now: Bool) { withAnimation(Move.spring) { denies = now } }

  private func denying(_ it: Approval) -> some View {
    Page(it.asks, sub: about(it), art: art(it), back: { turns(denies: false) }) {
      Heading("Say why, if you like")
      Field("", text: $reason, lines: 3, name: "Your reason")
      Foot("\(Say.whom(it.who)) is told, word for word.")
    }
    .dock {
      HStack(spacing: 10) {
        Key("Back", .plain, .wide) { turns(denies: false) }.frame(maxWidth: 124)
        Key("Deny it", .main, .wide, of: .deny(id)) { Task { await deny(it) } }
      }
    }
  }

  private func wanting(_ it: Approval) -> some View {
    Page(
      it.secrets[0].title,
      sub: "\(it.who) is running moi \(it.command), which needs one. "
        + "\(Say.whom(it.who)) never sees it.",
      art: .one(Print(.envelope, .h, cell: 4.8, fit: 1.05), height: 190)
    ) {
      ForEach(it.secrets) { s in
        Typed(
          label: s.label, permissions: s.permissions, link: s.link,
          text: Binding(get: { typed[s.name] ?? "" }, set: { typed[s.name] = $0 }),
          says: misses && isBare(s.name) ? "Type or paste it first." : nil)
      }
      Foot(
        "It goes straight into moi's secrets. moi tries it, then carries on: "
          + Say.plural(planned(it), "change", "changes") + (it.place.map { ", \($0)" } ?? "") + ".")
    }
    .dock {
      HStack(spacing: 10) {
        Key("Not now", .plain, .wide) { turns(denies: true) }.frame(maxWidth: 124)
        Key("Save and approve", .main, .wide, of: .approve(it)) { Task { await approve(it) } }
      }
    }
  }

  private func isBare(_ name: String) -> Bool {
    (typed[name] ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
  }
  private func planned(_ it: Approval) -> Int { it.changes.filter { !$0.isDropped }.count }

  // MARK: it is answered

  private func applied(_ it: Approval) -> some View {
    let n = it.changes.count
    let made = it.changes.filter(\.isMade).count
    let done = it.state == .done
    return Page(nil, art: art(it)) {
      theMark(.approved, "\(Say.stamped(it.answeredAt ?? desk.now)) · MOI")
      Headline(
        done ? "Done" : made < n ? "Applying \(made + 1) of \(n)" : "Applied",
        done
          ? (it.did ?? "It is made") + (n > 0 ? ": \(Say.plural(n, "change", "changes"))" : "")
            + (it.took.map { ", in \($0) s" } ?? "") + ". \(it.who) was told."
          : "You can close this. The chat is told when it ends.")
      ForEach(Array(it.changes.enumerated()), id: \.element.id) { i, c in
        Row(c.what, c.note) {
          Step(c.isMade || done ? .done : i == made ? .runs : .not)
        } end: {
          if done, let code = c.undo { Mono(code).foregroundStyle(Ink.quiet) }
        }
      }
      if done, it.changes.contains(where: { $0.undo != nil }) {
        Foot("Undo any of them in Logs.")
      }
    }
    .onChange(of: it.state) {
      if it.state == .done { Feel.play(.success, .up) }
    }
  }

  private func denied(_ it: Approval) -> some View {
    Page(nil, art: art(it, ghost: 0.35)) {
      theMark(.denied, Say.stamped(it.answeredAt ?? desk.now))
      Headline(
        "Nothing changed",
        "\(it.who) was told\(it.reason == nil ? "." : ", with your reason:")")
      if let reason = it.reason {
        Card(inside: 17) { Text(reason).face(19, .medium, .serif).italic() }
      }
    }
  }

  private func failed(_ it: Approval) -> some View {
    Page("It stopped half way", sub: it.whyFailed, art: art(it)) {
      ForEach(it.changes) { c in
        Row(c.what, c.note) {
          Step(c.isMade ? .done : c.hasFailed ? .failed : .not)
        } end: {
          if c.isMade, let code = c.undo { Mono(code).foregroundStyle(Ink.quiet) }
        }
      }
      Foot("\(it.who) was told. What was made can be undone in Logs.")
    }
  }

  private func expired(_ it: Approval) -> some View {
    let lasts = it.lasts.map { $0 == 3600 ? "an hour" : Say.span($0) } ?? "its time"
    return Page(
      "This one ran out",
      sub: "Nobody answered within \(lasts), so nothing changed. "
        + "\(it.who) was told, and can ask again.",
      art: art(it, ghost: 0.5)
    ) {
      TimeLeftLine(share: 0, "0 min left", it.until.map { "ended at \(Say.clock($0))" } ?? "")
      Heading("What it wanted")
      VStack(spacing: 12) {
        ForEach(it.changes) { c in Row(c.what, c.note, lead: { Step(.not) }) }
      }
      .opacity(0.6)
    }
  }

  // MARK: parts

  /// White while it is planned, in its inks when it is made, dots when it won't be.
  private func art(_ it: Approval, ghost: Double? = nil) -> Art {
    let all: [Approval.Change?] = it.changes.isEmpty ? [nil] : it.changes
    let proof: [Inks] = [.pa, .pb, .pc]
    let full: [Inks] = [.a, .e, .c]
    let many = all.count > 4
    let prints = all.enumerated().map { i, c -> Print in
      var print = Print(c?.icon ?? "match", cell: many ? 2.3 : nil)
      if let ghost {
        (print.inks, print.thin) = (.ghost, ghost)
      } else if c?.isDropped == true {
        (print.inks, print.thin) = (.ghost, 0.5)
      } else if it.state == .done || c?.isMade == true {
        print.inks = full[i % 3]
      } else {
        print.inks = it.state == .failed ? .ghost : proof[i % 3]
      }
      return print
    }
    let landed = desk.stamp.landed
    let cue = given != nil && landed > 0 ? PrintCue(.pressed, id: landed) : nil
    let tall = [.applying, .done, .failed, .denied].contains(it.state)
    return many ? .crowd(prints, cue: cue) : .row(prints, height: tall ? 170 : 130, cue: cue)
  }

  private func about(_ it: Approval) -> String {
    "Asked by \(it.who)" + (it.at.map { " at \(Say.clock($0))" } ?? "")
  }

  @ViewBuilder private func left(_ it: Approval) -> some View {
    if let until = it.until {
      let s = until - desk.now
      TimeLeftLine(
        share: Double(s) / Double(max(it.lasts ?? 3600, 1)),
        "\(s >= 3600 ? Say.span(s) : Say.roughly(s)) left to answer", "then nothing happens")
    }
  }

  @ViewBuilder private func wants(_ it: Approval) -> some View {
    if it.isRoot {
      Heading("The command, whole")
      Card { Mono(it.command, size: 13).textSelection(.enabled) }
    } else {
      Heading(it.moved == nil ? "What changes" : "What changes now")
      ForEach(it.changes.filter { !$0.isDropped }) { c in Row(c.what, c.note, lead: { Step(.not) })
      }
      let dropped = it.changes.filter(\.isDropped)
      if !dropped.isEmpty {
        VStack(spacing: 12) {
          ForEach(dropped) { c in Row(c.what, c.note, gone: true, lead: { Step(.done) }) }
        }
        .opacity(0.6)
      }
    }
  }

  @ViewBuilder private func answered(_ it: Approval) -> some View {
    let given = it.answers.filter(\.wasGiven)
    if !given.isEmpty {
      Heading("What \(Say.whom(it.who)) answered")
      ForEach(given, id: \.self) { Row($0.question, "“\($0.answer)”") }
    }
  }

  private func canWrite(_ it: Approval) -> Bool {
    // it writes without asking already: there is nothing to give
    it.canWrite && it.moved == nil
      && !desk.all.sessions.windows.contains { $0.kind == .write && $0.name == it.who }
  }

  private func theMark(_ kind: StampMark.Kind, _ line: String) -> some View {
    StampMark(kind, line: line, stamp: given == nil ? nil : desk.stamp)
      .opacity(bare ? 0 : 1)
      .frame(maxWidth: .infinity)
      .padding(.top, 8).padding(.bottom, 14)
  }

  // MARK: what is answered

  private func approve(_ it: Approval) async {
    misses = true
    guard it.secrets.allSatisfy({ !isBare($0.name) }) else { return Feel.play(.error, .no) }
    let n = planned(it)
    let line =
      "\(it.who) asked: \(n > 0 ? Say.plural(n, "change", "changes") : "one command, as root")"
      + (hours > 0
        ? ", then to write without asking for \(Say.plural(hours, "hour", "hours"))" : "")
      + "."
    let stamp = desk.stamp
    stamp.hangs()
    guard
      let how = await desk.prove(
        "Approve it?", line, stay: "Not yet", digits: { stamp.digits = $0 },
        wrong: { stamp.wrong() },
        accepted: {
          given = .applying
          bare = true
          typed = [:]
          Task {
            await falls(dry: false)
            try? await Task.sleep(for: .milliseconds(800))
            if desk.top.place == .approval(id), desk.moi.approvals[id]?.state != .done {
              desk.isle.say(
                Isle.News(
                  key: "applying", mark: .print(Print(.pencil, .d)), title: "Applying",
                  words: "You can close this.", stays: 2.6))
            }
          }
        }, .approve(it, hours: hours, secrets: typed))
    else { return stamp.goes() }
    if case .done = how { return }
    // the server refuses after all: the plan stands there again, and the sentence says why
    given = nil
    bare = false
    stamp.goes()
    desk.says(how)
  }

  private func deny(_ it: Approval) async {
    bare = true
    guard await desk.deny(it, reason: reason) else {
      bare = false
      return
    }
    given = .denied
    denies = false
    await falls(dry: true)
  }

  private func falls(dry: Bool) async {
    let stamp = desk.stamp
    let way = Task { await stamp.falls(dry: dry) }
    await Task.yield()
    bare = false
    await way.value
  }
}

/// A page's title and its line, where something stands above them.
private struct Headline: View {
  let title: String, line: String
  init(_ title: String, _ line: String) { (self.title, self.line) = (title, line) }
  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Text(Broken.at(title)).face(31, .semibold, .serif, most: 1.3).tracking(-0.2).slipped()
        .contentTransition(.numericText())
        .accessibilityAddTraits(.isHeader)
      Text(Broken.at(line)).face(13.5).foregroundStyle(Ink.quiet)
    }
    .fixedSize(horizontal: false, vertical: true)
    .padding(.bottom, 4)
  }
}

/// Time left: two words over a line of dots, of which the one that goes is pink.
struct TimeLeftLine: View {
  let share: Double
  let a: String, b: String
  init(share: Double, _ a: String, _ b: String = "") {
    (self.share, self.a, self.b) = (share, a, b)
  }
  var body: some View {
    VStack(spacing: 7) {
      HStack {
        Text(a).fontWeight(.semibold).monospacedDigit()
        Spacer(minLength: 8)
        Text(b).foregroundStyle(Ink.quiet)
      }
      .face(12.5)
      TimeLeftDots(min(1, max(0, share)))
    }
    .padding(.bottom, 4)
    .accessibilityElement(children: .combine)
  }
}

/// A secret that is typed: on its own page, and in a question that needs one.
struct Typed: View {
  let label: String
  let permissions: String
  let link: String?
  @Binding var text: String
  var says: String?
  var done: () -> Void = {}
  @Environment(\.openURL) private var openURL

  var body: some View {
    Card {
      Text(label).face(15, .semibold)
      if !permissions.isEmpty {
        Text(permissions).face(12.5).foregroundStyle(Ink.quiet).padding(.top, 2)
      }
      Field("", text: $text, secret: true, mono: true, says: says, name: label, done: done)
        .padding(.top, 12)
      if let link, let url = URL(string: link), url.scheme == "https" {
        Key("Make one with these filled in", .plain, .wide) { openURL(url) }.padding(.top, 12)
      }
    }
  }
}
