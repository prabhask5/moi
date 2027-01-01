import Core
import SwiftUI

/// A metric opened: its week as a field of pins, a row for each day, now at the front. A finger reads it.
struct MetricOpened: View {
  let metric: Metric
  @Environment(Desk.self) private var desk
  @Environment(\.screen) private var screen
  @State private var readings = Readings()
  @State private var picked = Pins3D.Pin(day: 6, reading: 13)

  var body: some View {
    let week = days
    let words = metric.words(week[safe: picked.day]?[safe: picked.reading] ?? nil)
    VStack(spacing: 0) {
      HStack(alignment: .top) {
        VStack(alignment: .leading, spacing: 6) {
          Text(metric.title).face(31, .semibold, .serif, most: 1.3).slipped()
          Text(readings.says ?? when(picked)).face(13.5, most: 1.3).foregroundStyle(Ink.quiet)
          HStack(alignment: .firstTextBaseline, spacing: 6) {
            DigitRoll(words.number).face(64, .semibold, .serif, most: 1.1).slipped()
            Text(words.unit).face(24, .semibold, .serif, most: 1.1)
          }
          .padding(.top, 8)
        }
        .accessibilityElement(children: .combine)
        // for who sees no pins: a day at a time
        .accessibilityAdjustableAction { way in
          let next = picked.day + (way == .increment ? 1 : -1)
          if (0..<7).contains(next) { picked.day = next }
        }
        Spacer(minLength: 0)
        Button {
          Feel.play(.tap, .paper)
          desk.opened = nil
        } label: {
          Drawn(.close).frame(width: 24, height: 24).frame(width: 44, height: 44)
            .contentShape(.circle)
        }
        .glassEffect(.regular.interactive(), in: .circle)
        .accessibilityLabel("Close")
      }
      .padding(.horizontal, 20).padding(.top, screen.top + 7)
      Spacer(minLength: 0)
      Pins3D(rows: heights(week), cool: metric.kind == .cool, picked: $picked)
        .frame(height: min(520, screen.height * 0.6))
      HStack {
        ForEach(0..<7, id: \.self) { i in
          if i > 0 { Spacer(minLength: 0) }
          Text(name(i).prefix(3))
        }
      }
      .face(13, .semibold, most: 1.1).foregroundStyle(Ink.quiet)
      .padding(.horizontal, 24).padding(.bottom, 44)
      .accessibilityHidden(true)
    }
    .foregroundStyle(Ink.text)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background { Paper() }
    .ignoresSafeArea()
    .task { await readings.read(metric, .week, nil, from: desk.moi) }
    .accessibilityAction(.escape) { desk.opened = nil }
  }

  /// 7 days of 14 readings each, the oldest first.
  private var days: [[Double?]] {
    guard let values = readings.graph?.values, values.count > 1 else {
      return Array(repeating: Array(repeating: nil, count: 14), count: 7)
    }
    return (0..<7).map { j in
      (0..<14).map { i in
        let at = Double(j * 14 + i) / 97 * Double(values.count - 1)
        return values[min(values.count - 1, Int(at.rounded()))]
      }
    }
  }
  private func heights(_ week: [[Double?]]) -> [[Double?]] {
    let top = max(readings.graph?.max ?? 1, 0.001)
    return week.map { $0.map { $0.map { max(0, min(1, $0 / top)) } } }
  }
  private func name(_ day: Int) -> String {
    Date(timeIntervalSince1970: Double(desk.now - (6 - day) * 86_400))
      .formatted(.dateTime.weekday(.wide).locale(Locale(identifier: "en_US")))
  }
  private func when(_ at: Pins3D.Pin) -> String {
    if at.day == 6, at.reading == 13 { return "Now. The week behind it, a row a day." }
    let t = desk.now - Int(Double((6 - at.day) * 14 + 13 - at.reading) / 97 * 7 * 86_400)
    let day = Say.dayOf(t, desk.now)
    return "\(Say.capital(day.isEmpty ? "today" : day)), about \(Say.clock(t).prefix(2)):00"
  }
}
