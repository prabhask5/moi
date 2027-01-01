import Foundation
import Testing

/// The steps of the app have the invented server of these tests, as a copy in `#if STEPS`.
@Suite struct CopyTests {
  @Test func theStepsHaveTheSameServer() throws {
    let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let steps = here.deletingLastPathComponent().deletingLastPathComponent()
      .appendingPathComponent("App/Demo/World.swift")
    let copy = Self.squeezed(try String(contentsOf: steps, encoding: .utf8))
    for file in ["World.swift", "Scenes.swift"] {
      let text = try String(contentsOf: here.appendingPathComponent(file), encoding: .utf8)
      // (what it imports stands once at the top of the copy)
      let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
      let from = lines.firstIndex { $0.hasPrefix("///") } ?? 0
      let body = Self.squeezed(lines[from...].joined(separator: "\n"))
      #expect(
        copy.contains(body),
        "\(file) changed: put it into ios/App/Demo/World.swift too, inside `#if STEPS`")
    }
  }
  private static func squeezed(_ text: String) -> String {
    String(text.unicodeScalars.filter { !CharacterSet.whitespacesAndNewlines.contains($0) })
  }
}
