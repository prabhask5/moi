import Foundation
import Observation
import SwiftUI

/// What is chosen on this iPhone, and kept on it alone.
@MainActor @Observable
final class Choices {
  @ObservationIgnored private let kept: UserDefaults?

  /// `kept` nil: nothing is written down, for the steps of a test.
  init(in kept: UserDefaults? = .standard) {
    self.kept = kept
    night = kept?.object(forKey: "night") as? Bool
    rings = kept?.bool(forKey: "rings") ?? false
    ringsDown = kept?.object(forKey: "rings.down") as? Bool ?? true
    activities = kept?.object(forKey: "activities") as? Bool ?? true
    wasAsked = kept?.bool(forKey: "rings.asked") ?? false
  }

  /// Night or day, whatever the iPhone has. Nil: as it has.
  var night: Bool? { didSet { kept?.set(night, forKey: "night") } }
  /// This iPhone rings.
  var rings: Bool { didSet { kept?.set(rings, forKey: "rings") } }
  /// Also when something is down.
  var ringsDown: Bool { didSet { kept?.set(ringsDown, forKey: "rings.down") } }
  var activities: Bool { didSet { kept?.set(activities, forKey: "activities") } }
  /// *Let it ring* was shown once.
  var wasAsked: Bool { didSet { kept?.set(wasAsked, forKey: "rings.asked") } }

  var sound = Feel.sound { didSet { Feel.sound = sound } }
  var haptics = Feel.haptics { didSet { Feel.haptics = haptics } }

  var scheme: ColorScheme? { night.map { $0 ? .dark : .light } }

  /// With the server all of it goes but how the app looks.
  func forgets() { (rings, ringsDown, wasAsked) = (false, true, false) }
}
