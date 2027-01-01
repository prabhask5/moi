import XCTest

/// A finger goes through moi on its invented server.
final class FingerTests: XCTestCase {
  override func setUp() { continueAfterFailure = false }

  @MainActor private func opens(_ step: String) -> XCUIApplication {
    let app = XCUIApplication()
    app.launchArguments = ["-demo", step]
    app.launch()
    return app
  }
  @MainActor private func sees(_ app: XCUIApplication, _ words: String, _ seconds: Double = 10) {
    let found = app.descendants(matching: .any).matching(
      NSPredicate(format: "label CONTAINS %@", words)
    ).firstMatch
    XCTAssertTrue(found.waitForExistence(timeout: seconds), "\(words) is not there")
  }
  @MainActor private func types(_ app: XCUIApplication, _ code: String) {
    for digit in code { app.buttons["key \(digit)"].firstMatch.tap() }
  }

  @MainActor func testThePlacesAndTheWayBack() {
    let app = opens("home")
    sees(app, "3 things need you")
    app.buttons["Apps"].tap()
    sees(app, "1 of 6 is down")
    app.buttons["Server"].tap()
    sees(app, "devbox")
    app.buttons["Settings"].tap()
    sees(app, "Connection")
    // VoiceOver reads nothing of the page under it
    let under = app.descendants(matching: .any).matching(
      NSPredicate(format: "label CONTAINS %@", "AdGuard"))
    XCTAssertEqual(under.count, 0)
    app.buttons["back"].tap()
    sees(app, "devbox")
  }

  @MainActor func testAnAppIsRestartedAfterAQuestion() {
    let app = opens("home")
    app.buttons["Apps"].tap()
    app.buttons["Restart"].firstMatch.tap()
    sees(app, "Restart Media?")
    app.buttons["Stay"].tap()
    XCTAssertTrue(app.staticTexts["Restart Media?"].waitForNonExistence(timeout: 5))
    app.buttons["Restart"].firstMatch.tap()
    app.buttons["Restart it"].tap()
    sees(app, "All 6 are up", 30)
  }

  @MainActor func testAQuestionIsApprovedWithThePasscode() {
    let app = opens("questions-the-question")
    sees(app, "Remove the name photos.example.com?")
    app.buttons["Approve"].tap()
    sees(app, "Approve it?")
    types(app, "111111")
    sees(app, "Not that one.")
    types(app, "123456")
    sees(app, "Done", 30)
  }

  @MainActor func testTheLockOpensWithItsPasscode() {
    let app = opens("lock-keys")
    types(app, "111111")
    sees(app, "Not that one.")
    types(app, "123456")
    sees(app, "3 things need you")
  }

  @MainActor func testASheetIsPulledDown() {
    let app = opens("mute")
    sees(app, "Mute Media for how long?")
    let title = app.staticTexts["Mute Media for how long?"]
    let from = title.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    from.press(
      forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: 320)), withVelocity: .fast,
      thenHoldForDuration: 0)
    XCTAssertTrue(title.waitForNonExistence(timeout: 5))
  }

  @MainActor func testTerminalAsksAndOpens() {
    let app = opens("home")
    app.buttons["Terminal"].tap()
    sees(app, "Open Terminal?")
    types(app, "123456")
    XCTAssertTrue(app.buttons["Escape"].waitForExistence(timeout: 10))
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)).tap()
    app.typeText("ls\n")
    let answers = app.descendants(matching: .any).matching(
      NSPredicate(format: "value CONTAINS %@", "notes.txt")
    ).firstMatch
    XCTAssertTrue(answers.waitForExistence(timeout: 10), "the shell did not answer")
    app.swipeDown()
  }
}
