import Core
import Foundation
import Standards

// What only the pages say. Times, sizes and the titles are Core's `Say`.
extension Say {
  /// 2.4 GB, 340 MB, from gigabytes.
  static func gb(_ n: Double?) -> String {
    guard let n else { return "–" }
    return n < 1 ? "\(Int((n * 1000).rounded())) MB" : String(format: "%.1f GB", n)
  }
  static func percent(_ n: Double?) -> String { n.map { "\(Int($0.rounded())) %" } ?? "–" }
  /// 0.4 %, 12 %
  static func finely(_ n: Double?) -> String {
    guard let n else { return "–" }
    return (n < 10 ? short(n) : String(Int(n.rounded()))) + " %"
  }
  /// 1.2, and 1 for 1.0
  static func short(_ n: Double) -> String {
    let words = String(format: "%.1f", n)
    return words.hasSuffix(".0") ? String(words.dropLast(2)) : words
  }
  /// Without its full stop and its capital, for the middle of a sentence.
  static func inside(_ t: String) -> String {
    let s = t.hasSuffix(".") ? String(t.dropLast()) : t
    return s.prefix(1).lowercased() + s.dropFirst()
  }
  /// The name of a session without the device it is on.
  static func whom(_ name: String) -> String {
    name.split(separator: ",").first.map(String.init) ?? name
  }
}

extension [String?] {
  /// What there is of them, with a dot between.
  func dotted() -> String {
    compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · ")
  }
}

/// How a page stands at a step that no server's state makes: its other half, something opened.
func isStep(_ id: String) -> Bool {
  #if STEPS
    Standards.demo == id
  #else
    false
  #endif
}
