import AVFoundation
import CoreHaptics
import UIKit

/// What is heard. The instruments are a print shop's. Everything is made here from noise and tones.
nonisolated enum Sound: String, CaseIterable, Sendable {
  case paper, squeegee, register, ink, stamp, dry, bell, tube, dive, open, no, down, up, peel
}

/// What is felt.
nonisolated enum Haptic: String, CaseIterable, Sendable {
  case tick, tap, thud, rise, success, warning, error, stamp
}

/// `Feel.play(.tap, .paper)`. Sounds follow the silent switch and go beside music.
enum Feel {
  /// The two switches of Settings.
  static var sound: Bool {
    get { UserDefaults.standard.object(forKey: "feel.sound") as? Bool ?? true }
    set { UserDefaults.standard.set(newValue, forKey: "feel.sound") }
  }
  static var haptics: Bool {
    get { UserDefaults.standard.object(forKey: "feel.haptics") as? Bool ?? true }
    set { UserDefaults.standard.set(newValue, forKey: "feel.haptics") }
  }

  static func play(_ haptic: Haptic?, _ sound: Sound? = nil) {
    if let haptic, haptics { Hand.shared.play(haptic) }
    if let sound, self.sound { Shop.shared.play(sound) }
  }
  static func play(_ sound: Sound) { play(nil, sound) }

  /// Makes the sounds ready, away from the main thread. Once, while the opening runs.
  static func ready() { Shop.shared.make() }
}

// MARK: - heard

/// One small noise or tone of a sound.
nonisolated private enum Piece: Sendable {
  /// White noise through a band-pass whose middle goes from `from` to `to`.
  case noise(at: Double, ms: Double, from: Double, to: Double, q: Double, loud: Double)
  case tone(at: Double, ms: Double, from: Double, to: Double, loud: Double, triangle: Bool)

  var end: Double {
    switch self {
    case .noise(let at, let ms, _, _, _, _): at + ms / 1000
    case .tone(let at, let ms, _, _, _, _): at + ms / 1000
    }
  }
}

nonisolated private func noise(
  _ at: Double, _ ms: Double, _ from: Double, _ to: Double, _ q: Double, _ loud: Double
) -> Piece { .noise(at: at, ms: ms, from: from, to: to, q: q, loud: loud) }
nonisolated private func tone(
  _ at: Double, _ ms: Double, _ from: Double, _ to: Double, _ loud: Double, triangle: Bool = false
) -> Piece { .tone(at: at, ms: ms, from: from, to: to, loud: loud, triangle: triangle) }

nonisolated extension Sound {
  fileprivate var pieces: [Piece] {
    switch self {
    case .paper: [noise(0, 34, 2600, 1800, 1.2, 0.16)]
    case .squeegee: [noise(0, 210, 700, 2400, 2.2, 0.09)]
    case .register:
      [
        noise(0, 40, 900, 500, 3, 0.2), noise(0.045, 40, 1400, 800, 3, 0.16),
        tone(0.09, 90, 190, 120, 0.2),
      ]
    case .ink: [tone(0, 90, 420, 760, 0.1)]
    case .stamp:
      [
        tone(0, 260, 120, 42, 0.75), noise(0, 60, 480, 200, 1, 0.5),
        noise(0.24, 110, 1500, 3200, 4, 0.07),
      ]
    case .dry: [tone(0, 130, 150, 80, 0.35), noise(0, 45, 900, 500, 1, 0.25)]
    case .bell:
      (0..<6).flatMap { i in
        let d = Double(i) * 0.05
        return [
          tone(d, 260, 1480, 1470, 0.045, triangle: true),
          tone(d + 0.012, 240, 1870, 1860, 0.035, triangle: true),
        ]
      }
    case .tube:
      [
        noise(0, 30, 3000, 1500, 1, 0.4), tone(0.03, 420, 60, 9000, 0.02),
        noise(0.16, 420, 5200, 2600, 0.6, 0.05),
      ]
    case .dive: [noise(0, 760, 260, 2600, 1.4, 0.12), tone(0, 700, 90, 240, 0.08)]
    case .open:
      [noise(0, 30, 2400, 1600, 5, 0.35), tone(0.02, 180, 620, 930, 0.1, triangle: true)]
    case .no: [tone(0, 80, 150, 110, 0.4), tone(0.12, 80, 130, 95, 0.35)]
    case .down:
      [
        tone(0, 150, 170, 60, 0.45), noise(0, 80, 700, 240, 1, 0.3), tone(0.17, 90, 120, 70, 0.2),
      ]
    case .up: [tone(0, 110, 210, 170, 0.25), tone(0.1, 170, 420, 560, 0.08, triangle: true)]
    case .peel: [noise(0, 170, 1800, 5200, 1.6, 0.08)]
    }
  }

  /// The whole sound, one channel.
  func samples(rate: Double) -> [Float] {
    let pieces = self.pieces
    let length = (pieces.map(\.end).max() ?? 0) + 0.02
    var all = [Float](repeating: 0, count: Int(length * rate))
    var seed: UInt64 = 0x9E37_79B9_7F4A_7C15
    for piece in pieces {
      switch piece {
      case .noise(let at, let ms, let from, let to, let q, let loud):
        let n = Int(ms / 1000 * rate)
        let start = Int(at * rate)
        let rises = max(1, Int(min(0.02, ms / 4000) * rate))
        var x1 = 0.0
        var x2 = 0.0
        var y1 = 0.0
        var y2 = 0.0
        for i in 0..<n where start + i < all.count {
          seed ^= seed << 13
          seed ^= seed >> 7
          seed ^= seed << 17
          let x = Double(seed >> 11) / Double(UInt64(1) << 52) - 1
          let w = 2 * .pi * from * pow(to / from, Double(i) / Double(n)) / rate
          let alpha = sin(w) / (2 * q)
          let a0 = 1 + alpha
          let y = (alpha * x - alpha * x2 + 2 * cos(w) * y1 - (1 - alpha) * y2) / a0
          (x2, x1, y2, y1) = (x1, x, y1, y)
          all[start + i] += Float(y * Self.loudness(i, of: n, rises: rises, to: loud))
        }
      case .tone(let at, let ms, let from, let to, let loud, let triangle):
        let n = Int(ms / 1000 * rate)
        let start = Int(at * rate)
        let rises = max(1, Int(0.004 * rate))
        var phase = 0.0
        for i in 0..<n where start + i < all.count {
          phase += from * pow(to / from, Double(i) / Double(n)) / rate
          let p = phase - phase.rounded(.down)
          let wave =
            triangle
            ? 1 - 4 * abs((p + 0.25).truncatingRemainder(dividingBy: 1) - 0.5) : sin(2 * .pi * p)
          all[start + i] += Float(wave * Self.loudness(i, of: n, rises: rises, to: loud))
        }
      }
    }
    return all.map { max(-1, min(1, $0)) }
  }

  /// From nothing to `loud` in `rises`, and down to nothing, both by the same factor in the same time.
  private static func loudness(_ i: Int, of n: Int, rises: Int, to loud: Double) -> Double {
    let quiet = 0.0001
    return i < rises
      ? quiet * pow(loud / quiet, Double(i) / Double(rises))
      : loud * pow(quiet / loud, Double(i - rises) / Double(max(1, n - rises)))
  }
}

/// The one engine, and a few voices, so that one sound does not cut off another.
private final class Shop {
  static let shared = Shop()
  private let engine = AVAudioEngine()
  private var voices: [AVAudioPlayerNode] = []
  private var buffers: [Sound: AVAudioPCMBuffer] = [:]
  private var next = 0, asked = false
  private var last = (sound: Sound?.none, at: 0.0)
  private let format = AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 1)

  func make() {
    guard !asked else { return }
    asked = true
    Task {
      let made = await Task.detached(priority: .utility) {
        Sound.allCases.map { ($0, $0.samples(rate: 44_100)) }
      }.value
      for (sound, samples) in made { buffers[sound] = buffer(samples) }
      start()
    }
  }

  private func buffer(_ samples: [Float]) -> AVAudioPCMBuffer? {
    guard let format,
      let b = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
      let to = b.floatChannelData
    else { return nil }
    b.frameLength = AVAudioFrameCount(samples.count)
    for (i, v) in samples.enumerated() { to[0][i] = v }
    return b
  }

  private func start() {
    if voices.isEmpty {
      for _ in 0..<5 {
        let voice = AVAudioPlayerNode()
        engine.attach(voice)
        do { try engine.connectNode(voice, to: engine.mainMixerNode, format: format) } catch {
          continue
        }
        voices.append(voice)
      }
    }
    guard !engine.isRunning else { return }
    try? AVAudioSession.sharedInstance().setCategory(.ambient, options: .mixWithOthers)
    try? engine.start()
  }

  func play(_ sound: Sound) {
    let now = CACurrentMediaTime()
    // the same twice within 40 ms would only be louder
    guard last.sound != sound || now - last.at > 0.04 else { return }
    last = (sound, now)
    make()
    guard UIApplication.shared.applicationState == .active, let buffer = buffers[sound] else {
      return
    }
    // a call or another app may have stopped it
    start()
    guard engine.isRunning, !voices.isEmpty else { return }
    let voice = voices[next % voices.count]
    next += 1
    voice.stop()
    voice.scheduleBuffer(buffer)
    try? voice.playAudio()
  }
}

// MARK: - felt

nonisolated extension Haptic {
  /// When (ms), how hard (0 to 1), how long (ms; 0 is a tap).
  fileprivate var beats: [(Double, Double, Double)] {
    switch self {
    case .tick: [(0, 0.3, 0)]
    case .tap: [(0, 0.5, 0)]
    case .thud: [(0, 1, 0), (24, 0.45, 90)]
    case .rise: [(0, 0.15, 60), (60, 0.3, 60), (120, 0.45, 60), (180, 0.6, 60), (240, 0.8, 60)]
    case .success: [(0, 0.5, 0), (110, 0.9, 0)]
    case .warning: [(0, 0.8, 0), (150, 0.5, 0)]
    case .error: [(0, 0.8, 0), (80, 0.8, 0), (160, 0.6, 0)]
    case .stamp: [(0, 1, 0), (8, 1, 70), (240, 0.25, 0)]
    }
  }
  fileprivate var sharp: Double {
    switch self {
    case .tick: 0.7
    case .thud, .stamp: 0.25
    default: 0.5
    }
  }
}

private final class Hand {
  static let shared = Hand()
  private var engine: CHHapticEngine?
  private let can = CHHapticEngine.capabilitiesForHardware().supportsHaptics

  func play(_ haptic: Haptic) {
    guard can else { return }
    do {
      if engine == nil {
        let made = try CHHapticEngine()
        made.playsHapticsOnly = true
        made.isAutoShutdownEnabled = true
        engine = made
      }
      try engine?.start()
      let events = haptic.beats.map { at, hard, long in
        let how = [
          CHHapticEventParameter(parameterID: .hapticIntensity, value: Float(hard)),
          CHHapticEventParameter(parameterID: .hapticSharpness, value: Float(haptic.sharp)),
        ]
        return long == 0
          ? CHHapticEvent(eventType: .hapticTransient, parameters: how, relativeTime: at / 1000)
          : CHHapticEvent(
            eventType: .hapticContinuous, parameters: how, relativeTime: at / 1000,
            duration: long / 1000)
      }
      let player = try engine?.makePlayer(with: CHHapticPattern(events: events, parameters: []))
      try player?.start(atTime: CHHapticTimeImmediate)
    } catch {
      // the engine was taken away: the next one makes another
      engine = nil
    }
  }
}
