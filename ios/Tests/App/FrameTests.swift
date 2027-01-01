import Core
import Foundation
import Standards
import SwiftUI
import Testing
import Wire

@testable import App

@MainActor @Suite struct FrameTests {
  @Test(arguments: [
    ("/", Place.home), ("/apps/photos", .app("photos")), ("/approve/FAKEid", .approval("FAKEid")),
    ("/mcp-sessions/laptop/writes", .writes("laptop")),
    ("/mcp-sessions/checks/root", .root("checks")),
    ("/server/secrets/github", .secret("github")), ("/server/logs", .logs),
    ("/settings/devices", .devices), ("/let-in", .letIn),
    ("/nowhere/at/all", .missing("/nowhere/at/all")),
  ])
  func aPathOpensItsPage(path: String, place: Place) { #expect(Place(path: path) == place) }

  @Test func aLinkOfAWidgetOpensTheSamePath() throws {
    let url = try #require(Ways.url("/apps/photos"))
    #expect(url.scheme == "moi")
    #expect(Place(path: url.path()) == .app("photos"))
  }

  @Test func everySignIsDrawn() {
    for glyph in Glyph.allCases {
      let box = SVG.path(glyph.rawValue).boundingRect
      #expect(box.width > 4 && box.height > 4, "\(glyph)")
      #expect(CGRect(x: 0, y: 0, width: 24, height: 24).contains(box), "\(glyph) \(box)")
    }
  }

  @Test func anAddressBreaksAfterADotAlone() {
    #expect(
      Broken.at("Remove photos.example.com") == "Remove photos.\u{200B}example.\u{200B}com")
    #expect(Broken.at("It is well.") == "It is well.")
  }

  @Test func aPageGoesOverTheOneBeforeAndBack() {
    let desk = Steps2.desk()
    desk.go(.app("photos"))
    #expect(desk.leaves.map(\.place) == [.home, .app("photos")])
    #expect(desk.top.place.tab == .apps)
    desk.back()
    #expect(desk.leaves.map(\.place) == [.home])
  }

  @Test func anotherPlaceBeginsAnew() {
    let desk = Steps2.desk()
    desk.go(.settings)
    desk.turn(to: .server)
    #expect(desk.leaves.map(\.place) == [.server])
    #expect(desk.side == 1)
    desk.turn(to: .apps)
    #expect(desk.side == -1)
  }

  @Test func whatIsOpenedFromOutsideLeadsBackToWhereItBelongs() {
    let desk = Steps2.desk()
    desk.open(path: "/server/backups")
    #expect(desk.leaves.map(\.place) == [.server, .backups])
    desk.back()
    #expect(desk.top.place == .server)
  }

  @Test func everyStepIsThere() {
    let ids = Standards.steps.map(\.id)
    #expect(Set(ids).count == ids.count)
    #expect(Demo.missing(ids).isEmpty)
  }
}

@MainActor enum Steps2 {
  static func desk() -> Desk {
    let choices = Choices(in: nil)
    let moi = Moi(
      transport: World(), vault: Nowhere(),
      folder: URL.temporaryDirectory.appending(path: UUID().uuidString))
    return Desk(
      moi, lock: Lock(in: Nowhere(), rounds: 10), choices: choices, ringer: Ringer(choices))
  }
}
nonisolated struct Nowhere: Vault {
  func data(for key: String) -> Data? { nil }
  func set(_ data: Data?, for key: String) -> Bool { true }
}

/// The example of RFC 8291, section 5.
@Suite struct SealedTests {
  private let key = Data(url64: "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")!
  private let auth = Data(url64: "BTBZMqHH6r4Tts7J_aSIgg")!
  private let sealed = Data(
    url64:
      "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
  )!

  @Test func whatIsSealedForThisPhoneOpens() throws {
    let text = try Sealed.open(sealed, key: key, auth: auth)
    #expect(String(decoding: text, as: UTF8.self) == "When I grow up, I want to be a watermelon")
  }
  @Test func whatIsNotOpensNothing() {
    var other = sealed
    other[other.count - 1] ^= 1
    #expect(throws: (any Error).self) { try Sealed.open(other, key: key, auth: auth) }
    #expect(throws: (any Error).self) { try Sealed.open(Data(), key: key, auth: auth) }
  }
}

/// iOS asks for a colour on whatever thread it draws on. One that only the main thread may answer ends the app.
@Suite struct InkTests {
  @Test func anInkIsReadOnAnyThread() async {
    let seen = await Task.detached {
      [UIUserInterfaceStyle.light, .dark].map { style in
        [Ink.paper, Ink.text, Ink.terminal].map { ink in
          UIColor(ink).resolvedColor(with: UITraitCollection(userInterfaceStyle: style)).cgColor
        }
      }
    }.value
    #expect(seen[0] != seen[1])
  }
}

@MainActor @Suite struct LockTests {
  private final class Pocket: Vault, @unchecked Sendable {
    var all: [String: Data] = [:]
    func data(for key: String) -> Data? { all[key] }
    func set(_ data: Data?, for key: String) -> Bool {
      all[key] = data
      return true
    }
  }

  @Test func theRightOneOpensAndTheFifthWrongOneRests() async {
    let pocket = Pocket()
    let lock = Lock(in: pocket, rounds: 10)
    #expect(!lock.isOn)
    #expect(await lock.choose("123456"))
    lock.close()
    #expect(lock.isLocked)
    for _ in 0..<4 { #expect(await lock.enter("000000") == .wrong) }
    #expect(await lock.enter("000000") == .rests)
    #expect(await lock.enter("123456") == .rests)
    // it is kept through another start of the app
    #expect(Lock(in: pocket, rounds: 10).rests != nil)
  }
  @Test func thePasscodeItselfIsNowhere() async {
    let pocket = Pocket()
    _ = await Lock(in: pocket, rounds: 10).choose("824651")
    #expect(!pocket.all.values.contains { String(decoding: $0, as: UTF8.self).contains("824651") })
  }
}
