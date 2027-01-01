import Core
import Standards
import SwiftUI
import UserNotifications
import WidgetKit

@main
struct Main: App {
  @UIApplicationDelegateAdaptor(Delegate.self) private var delegate
  var body: some Scene {
    WindowGroup { Start() }
  }
}

/// What the app is made of, once.
@MainActor
enum Made {
  static let desk: Desk = {
    let choices = Choices()
    let ringer = Ringer(choices)
    let folder = URL.applicationSupportDirectory.appending(path: "moi")
    let moi = Moi(vault: Standards.shared, folder: folder)
    let desk = Desk(moi, lock: Lock(in: Standards.shared), choices: choices, ringer: ringer)
    ringer.begins(with: moi)
    moi.onNews = { [weak desk] in desk?.tells($0) }
    moi.onTrouble = { [weak desk] _, words in desk?.refused(words) }
    moi.onForget = { [weak desk] in desk?.forgets() }
    return desk
  }()
  static let signal = Signal { desk.moi.signal($0) }
  static let outside = Outside(desk)
}

/// The app itself, or in a test and a preview the step it was opened with.
struct Start: View {
  #if STEPS
    @State private var step = Standards.demo
  #endif
  @Environment(\.scenePhase) private var phase

  var body: some View {
    #if STEPS
      if let step { Demo(step: step) { self.step = $0 } } else { app }
    #else
      app
    #endif
  }

  private var app: some View {
    Root(desk: Made.desk, opens: true)
      .task {
        _ = (Made.signal, Made.outside)
        await Made.desk.moi.start()
        await Made.desk.ringer.renews()
      }
      .onChange(of: phase, initial: true) { _, now in
        let desk = Made.desk
        desk.moi.sight(now == .active)
        desk.moi.shell.line?.seen(now == .active)
        switch now {
        case .active:
          desk.lock.comesBack()
          Task { await Updates.shared.check() }
        case .background: desk.lock.goesAway()
        default: break
        }
      }
      .onChange(of: Made.desk.moi.goings) { Made.outside.follows() }
      .onChange(of: Made.desk.moi.reach) { Made.outside.follows() }
      .onChange(of: Made.desk.moi.needs, initial: true) { Made.outside.follows() }
      .onOpenURL { url in
        // moi://open/apps/photos, from a widget or an activity
        Made.desk.open(path: url.path())
      }
  }
}

/// Something of the icon's menu was chosen.
final class Window: NSObject, UIWindowSceneDelegate {
  func windowScene(
    _ scene: UIWindowScene, performActionFor item: UIApplicationShortcutItem
  ) async -> Bool {
    Self.does(item.type)
    return true
  }
  static func does(_ type: String) {
    let desk = Made.desk
    guard type == "backup" else { return desk.open(path: type) }
    desk.open(path: "/server/backups")
    Task {
      guard let wrong = await Made.outside.does(.backUp, waits: .seconds(120)) else { return }
      desk.refused(wrong)
    }
  }
}

/// What iOS tells an app and not a view.
final class Delegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
  func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
  ) -> Bool {
    let center = UNUserNotificationCenter.current()
    center.delegate = self
    // (a button outside moi may have started it, without a window)
    _ = Made.outside
    application.shortcutItems = [
      Self.item("/", "Needs you", "phone.fill"), Self.item("/apps", "Apps", "shippingbox.fill"),
      Self.item("/terminal", "Terminal", "apple.terminal.fill"),
      Self.item("backup", "Back up", "externaldrive.fill"),
    ]
    let see = UNNotificationAction(identifier: "see", title: "See it", options: .foreground)
    let deny = UNNotificationAction(
      identifier: "deny", title: "Deny", options: [.authenticationRequired, .destructive])
    center.setNotificationCategories([
      UNNotificationCategory(identifier: "asks", actions: [see, deny], intentIdentifiers: []),
      UNNotificationCategory(identifier: "down", actions: [see], intentIdentifiers: []),
      UNNotificationCategory(identifier: "who", actions: [see], intentIdentifiers: []),
      UNNotificationCategory(identifier: "window", actions: [see], intentIdentifiers: []),
    ])
    return true
  }

  func application(
    _ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data
  ) { Made.desk.ringer.gets(token) }
  func application(
    _ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: any Error
  ) { Made.desk.ringer.gets(nil) }

  /// Held on the icon.
  private static func item(_ type: String, _ title: String, _ image: String)
    -> UIApplicationShortcutItem
  {
    UIApplicationShortcutItem(
      type: type, localizedTitle: title, localizedSubtitle: nil,
      icon: UIApplicationShortcutIcon(systemImageName: image))
  }
  func application(
    _ application: UIApplication, configurationForConnecting session: UISceneSession,
    options: UIScene.ConnectionOptions
  ) -> UISceneConfiguration {
    let how = UISceneConfiguration(name: nil, sessionRole: session.role)
    how.delegateClass = Window.self
    if let item = options.shortcutItem { Window.does(item.type) }
    return how
  }

  /// Upright, and nothing else.
  func application(
    _ application: UIApplication, supportedInterfaceOrientationsFor window: UIWindow?
  ) -> UIInterfaceOrientationMask { .portrait }

  /// While moi is open the island has it already. The test alone is shown there by it.
  nonisolated func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification
  ) async -> UNNotificationPresentationOptions {
    let content = notification.request.content
    let (kind, title, words) = (content.categoryIdentifier, content.title, content.body)
    let path = content.userInfo["url"] as? String
    return await MainActor.run { Self.comes(kind, title, words, path) }
  }
  /// What the app finds out by itself it says itself: a question, an app that is down. The rest is known only from here,
  /// and stays in Notification Center, too.
  static func comes(
    _ kind: String, _ title: String, _ words: String, _ path: String?, at desk: Desk? = nil
  ) -> UNNotificationPresentationOptions {
    guard !["asks", "down"].contains(kind) else { return [] }
    let desk = desk ?? Made.desk
    Feel.play(.warning, .bell)
    let print = kind == "test" ? Print(.phone, .a) : Print(.bell, .b)
    let isTest = kind == "test"
    desk.isle.say(
      Isle.News(
        key: kind + title, mark: .print(print), title: title, words: words,
        button: isTest || path == nil ? nil : "See", stays: isTest ? 4 : 8, asks: !isTest
      ) { if !isTest, let path { desk.open(path: path) } })
    return isTest ? [] : [.list]
  }

  nonisolated func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
  ) async {
    let said = response.notification.request.content.userInfo
    guard let path = said["url"] as? String else { return }
    let action = response.actionIdentifier
    await Self.opens(path, action)
  }
  @MainActor private static func opens(_ path: String, _ action: String) async {
    let desk = Made.desk
    await desk.moi.start()
    if action == "deny", case .approval(let id) = Place(path: path) {
      let how = await desk.moi.press(.deny(id))
      let said = UNMutableNotificationContent()
      said.title =
        how.isDone
        ? "Denied." : how == .unsure ? "Nobody knows whether that was done." : "That was not done."
      said.body = Desk.words(how) ?? ""
      said.userInfo = ["url": path]
      try? await UNUserNotificationCenter.current().add(
        UNNotificationRequest(identifier: "denied \(id)", content: said, trigger: nil))
      return
    }
    guard action != UNNotificationDismissActionIdentifier else { return }
    desk.open(path: path)
  }
}
