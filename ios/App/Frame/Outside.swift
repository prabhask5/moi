import ActivityKit
import AppIntents
import Core
import SwiftUI
import UserNotifications
import WidgetKit

/// What is seen of moi while it is closed: widgets, the number on its icon, and what goes on.
@MainActor
final class Outside {
  private let desk: Desk
  private var badge = -1
  /// Nil until the server said for the first time what goes on: what was kept is no reason to begin or to end anything.
  private var shown: [String: Going]?
  private var version = 0

  init(_ desk: Desk) {
    self.desk = desk
    desk.moi.onGlance = {
      WidgetCenter.shared.reloadAllTimelines()
      ControlCenter.shared.reloadAllControls()
    }
    Ways.opens = { [weak desk] in desk?.open(path: $0) }
    Ways.does = { [weak self] in await self?.does($0) ?? nil }
  }

  /// The number on the icon, and what goes on.
  func follows() {
    let needs = desk.moi.needs.count
    if needs != badge {
      badge = needs
      UNUserNotificationCenter.current().setBadgeCount(needs)
    }
    goings()
  }

  /// The app begins what goes on and keeps it current while it runs; then the server does, in the same words.
  private func goings() {
    guard desk.choices.activities, ActivityAuthorizationInfo().areActivitiesEnabled else { return }
    guard desk.moi.canAsk, desk.moi.reach == .fine else { return }
    let now = Dictionary(desk.moi.goings.map { ($0.about, $0) }, uniquingKeysWith: { $1 })
    guard now != shown else { return }
    let before = shown ?? [:]
    shown = now
    let running = Activity<MoiActivityAttributes>.activities
    for (about, it) in now where before[about] != it {
      let state = state(it)
      // (a minute after its end nobody knows better)
      let stale = it.endsAt.map { Date(timeIntervalSince1970: Double($0) + 60) }
      let content = ActivityContent(state: state, staleDate: stale)
      let mine = running.filter { $0.attributes.about == about && Self.runs($0) }
      if let one = mine.first {
        // two can begin at once, here and by the server: the younger goes
        for other in mine.dropFirst() { Self.end(other.id, nil, .immediate) }
        if state.isOver {
          Self.end(one.id, content, .after(.now + 300))
        } else {
          Self.update(one.id, content)
        }
      } else if !state.isOver {
        let what = MoiActivityAttributes(what: it.what.rawValue, about: it.about, url: it.url)
        _ = try? Activity.request(
          attributes: what, content: content, pushType: desk.ringer.stand == .on ? .token : nil)
      }
    }
    for one in running where now[one.attributes.about] == nil && Self.runs(one) {
      Self.end(one.id, nil, .immediate)
    }
  }
  private static func runs(_ one: Activity<MoiActivityAttributes>) -> Bool {
    one.activityState == .active || one.activityState == .stale
  }
  private func state(_ it: Going) -> MoiActivityAttributes.ContentState {
    version = max(version + 1, Int(Date.now.timeIntervalSince1970 * 1000))
    return .init(
      state: it.state, title: it.title, text: it.text, done: it.done, startedAt: it.startedAt,
      endsAt: it.endsAt, version: version)
  }

  private typealias Contents = ActivityContent<MoiActivityAttributes.ContentState>
  /// (an activity is no value that may go from one thread to another: it is found again by its id)
  nonisolated private static func update(_ id: String, _ to: Contents) {
    Task { await Activity<MoiActivityAttributes>.activities.first { $0.id == id }?.update(to) }
  }
  nonisolated private static func end(
    _ id: String, _ last: Contents?, _ how: ActivityUIDismissalPolicy
  ) {
    Task {
      await Activity<MoiActivityAttributes>.activities.first { $0.id == id }?
        .end(last, dismissalPolicy: how)
    }
  }

  /// For a button outside moi. What needs the passcode is none of them.
  /// With a lock that is shut it waits until moi was opened; what only takes something back does not.
  func does(_ ask: Ways.Ask, waits: Duration = .seconds(25)) async -> String? {
    let moi = desk.moi
    await moi.start()
    switch ask {
    case .deny, .ends: break
    default:
      guard await desk.isOpened(within: waits) else { return "moi is locked. Open it first." }
    }
    for _ in 0..<50 where !moi.canAsk { try? await Task.sleep(for: .milliseconds(100)) }
    let deed: Deed =
      switch ask {
      case .deny(let id): .deny(id)
      case .ends(let grant, let kind): .end(kind == "root" ? .root : .write, of: grant)
      case .backUp: .backUp
      case .restart(let id): .restart(id)
      case .update(let id): .update(id)
      case .link: .link
      }
    let how = await moi.press(deed)
    if ask == .link, case .done(let answer) = how, let link = answer.link {
      desk.keepsForAnHour(link)
    }
    return Desk.words(how)
  }
}
