import Foundation
import Testing

/// The steps of the app have the invented server of these tests, as a copy in `#if STEPS`.
@Suite struct CopyTests {
  /// The repository. standards builds the core in a folder of its own, somewhere else or within it.
  private static let root: URL? = {
    let given = ["GITHUB_WORKSPACE", "PWD"].compactMap { ProcessInfo.processInfo.environment[$0] }
    for start in [FileManager.default.currentDirectoryPath, #filePath] + given {
      var at = URL(fileURLWithPath: start)
      while at.path != "/" {
        let here = at.appendingPathComponent("ios/Tests/Core/World.swift")
        if FileManager.default.fileExists(atPath: here.path) { return at }
        at.deleteLastPathComponent()
      }
    }
    return nil
  }()

  @Test(.enabled(if: root != nil, "it is run from the repository alone"))
  func theStepsHaveTheSameServer() throws {
    let root = try #require(Self.root)
    let here = root.appendingPathComponent("ios/Tests/Core")
    let steps = root.appendingPathComponent("ios/App/Demo/World.swift")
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
