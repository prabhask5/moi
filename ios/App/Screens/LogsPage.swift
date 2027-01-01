import Core
import SwiftUI

/// What changed on the server, why and who asked; and what moi ran by itself.
struct LogsPage: View {
  @Environment(Desk.self) private var desk
  @State private var half = isStep("server-jobs") ? 1 : 0
  @State private var open: String?

  var body: some View {
    if let logs = desk.all.logs { page(logs) } else { NoSuchPage() }
  }

  private func page(_ logs: Logs) -> some View {
    let today = logs.today > 0 ? "\(Say.plural(logs.today, "change", "changes")) today" : nil
    return Page(
      half == 1 ? "Jobs" : today ?? "No change today",
      sub: half == 1
        ? "What moi ran by itself, and how it ended." : "What changed, why, and who asked.",
      art: .row([Inks.d, .a, .c].map { Print(.pencil, $0) }, height: 104)
    ) {
      Choice([(0, "Changes"), (1, "Jobs")], $half)
      Halves(half: half) {
        if half == 1 { jobs(logs) } else { changes(logs) }
      }
    }
    .onAppear { if isStep("server-a-change-opened-one-undone") { open = logs.changes.first?.id } }
  }

  @ViewBuilder private func jobs(_ logs: Logs) -> some View {
    if logs.jobs.isEmpty { Nothing() }
    ForEach(logs.jobs) { j in
      Row(
        j.name, "\(Say.capital(Say.when(j.at, desk.now))) · \(j.note)",
        lead: {
          Lamp(j.isGood ? .up : .down)
        }
      )
      .accessibilityValue(j.isGood ? "" : "failed")
    }
  }

  @ViewBuilder private func changes(_ logs: Logs) -> some View {
    if logs.changes.isEmpty { Nothing() }
    LazyVStack(spacing: 12) {
      ForEach(logs.changes) { c in
        ChangeCard(change: c, isOpen: open == c.id) {
          withAnimation(Move.spring) { open = open == c.id ? nil : c.id }
        }
      }
    }
    if logs.hasMore {
      Key("Earlier ones", .plain, .wide, of: .earlier) { desk.earlier() }.padding(.top, 4)
    }
  }
}

/// A change. A tap opens where it stands: what was before, what is now, and why.
private struct ChangeCard: View {
  let change: Change
  let isOpen: Bool
  let turn: () -> Void
  @Environment(Desk.self) private var desk

  private var hasMore: Bool { change.before != nil || change.after != nil }

  var body: some View {
    let c = change
    let over = c.undone != nil || c.isUndoing
    Card(inside: 13) {
      HStack(spacing: 12) {
        SmallPrint(Print(c.sign.picture, over ? "ghost" : c.sign.inks))
        VStack(alignment: .leading, spacing: 1) {
          Text(c.what).face(15, .semibold).strikethrough(c.undone != nil)
            .struck(c.isUndoing && c.undone == nil)
          if let why = c.why, !isOpen {
            Text(why).face(12.5).foregroundStyle(Ink.quiet).lineLimit(2)
          }
          Text(line(c)).face(12.5).foregroundStyle(Ink.quiet)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        if let code = c.undo, c.undone == nil {
          Key("Undo", of: .undo(code), waits: c.isUndoing) { desk.undo(c) }
        }
      }
      if isOpen {
        VStack(alignment: .leading, spacing: 10) {
          Dashes()
          part("Before", c.before)
          part("Now", c.after ?? (c.before == nil ? nil : "Gone"))
          part("Why", c.why)
        }
        .padding(.top, 12)
        .transition(.opacity)
      }
    }
    .onTapGesture {
      guard hasMore else { return }
      Feel.play(.tap, .paper)
      turn()
    }
    .accessibilityAction(named: isOpen ? "Close" : "Open") { if hasMore { turn() } }
  }

  private func line(_ c: Change) -> String {
    guard let undone = c.undone else { return "\(Say.when(c.at, desk.now)) · \(c.who)" }
    let when = desk.now - undone < 120 ? "just now" : Say.when(undone, desk.now)
    return "undone \(when), by you"
  }

  @ViewBuilder private func part(_ name: String, _ words: String?) -> some View {
    if let words, !words.isEmpty {
      VStack(alignment: .leading, spacing: 1) {
        Text(name).face(12.5).foregroundStyle(Ink.quiet)
        Text(words).face(14)
      }
    }
  }
}
