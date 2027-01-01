import Accessibility
import Core
import SwiftUI

/// How a metric is called and read.
extension Metric {
  var title: String {
    switch self {
    case .mem, .amem: "Memory"
    case .cpu, .acpu: "Processor"
    case .heat: "Heat"
    case .disk: "Disks, speed"
    case .dns: "Blocked"
    case .ping: "Answers in"
    }
  }
  var kind: DotGraph.Kind {
    switch self {
    case .mem, .heat, .amem: .warm
    default: .cool
    }
  }
  /// The number and its unit: 8.1 GB, 340 MB, 12 %.
  func words(_ v: Double?) -> (number: String, unit: String) {
    let unit =
      switch self {
      case .mem, .amem: "GB"
      case .cpu, .acpu, .dns: "%"
      case .heat: "°C"
      case .disk: "MB/s"
      case .ping: "ms"
      }
    guard let v else { return ("–", unit) }
    switch self {
    case .amem where v < 1: return ("\(Int((v * 1000).rounded()))", "MB")
    case .mem, .amem: return (String(format: "%.1f", v), unit)
    case .disk where v < 10, .acpu where v < 10: return (String(format: "%.1f", v), unit)
    default: return ("\(Int(v.rounded()))", unit)
    }
  }
}

extension Past {
  var words: String {
    switch self {
    case .hour: "1 h"
    case .day: "24 h"
    case .week: "7 d"
    case .month: "30 d"
    }
  }
  var axis: [String] {
    switch self {
    case .hour: ["1 hour ago", "30 min", "now"]
    case .day: ["24 h ago", "12 h", "now"]
    case .week: ["a week ago", "3 days ago", "today"]
    case .month: ["a month ago", "2 weeks ago", "today"]
    }
  }
  /// A reading that lies so far back, 0 (now) to 1.
  func ago(_ f: Double) -> String {
    let hours = f * Double(seconds) / 3600
    if hours < 0.02 { return "now" }
    if hours < 1 { return "\(Int((hours * 60).rounded())) min ago" }
    if hours < 30 { return "\(Int(hours.rounded())) h ago" }
    return Say.plural(Int((hours / 24).rounded()), "day", "days") + " ago"
  }
}

/// The readings of one metric, kept while its card is there: read once for a range, then one step each second.
@Observable
final class Readings {
  private(set) var graph: Graph?
  /// Why there is nothing to see.
  private(set) var says: String?
  @ObservationIgnored private var past = Past.day

  func read(_ metric: Metric, _ past: Past, _ app: String?, from moi: Moi) async {
    if graph == nil || past != self.past,
      let kept = await moi.keptGraph(metric, past, app: app)
    {
      (self.past, graph) = (past, kept)
    }
    let came = await moi.graph(metric, past, app: app)
    guard !Task.isCancelled else { return }
    self.past = past
    switch came {
    case .graph(let it), .kept(let it): (graph, says) = (it, nil)
    case .none: (graph, says) = (nil, "Nobody measured this.")
    case .failed: says = graph == nil ? "It could not be read." : nil
    }
  }

  func steps(to value: Double?, now: Int) {
    graph = graph?.stepped(to: value, now: now, over: past)
  }
}

/// A card with a graph: its name, its number, and the curve. A finger on it reads it.
struct GraphCard: View {
  let metric: Metric
  let app: String?
  let past: Past
  let line: String
  let height: Double
  /// A press on its head.
  let open: (() -> Void)?

  @Environment(Desk.self) private var desk
  @Environment(\.seen) private var seen
  @State private var readings = Readings()
  @State private var finger: Double?

  init(
    _ metric: Metric, of app: String? = nil, past: Past = .day, line: String = "",
    height: Double = 92, open: (() -> Void)? = nil
  ) {
    (self.metric, self.app, self.past, self.line) = (metric, app, past, line)
    (self.height, self.open) = (height, open)
  }

  var body: some View {
    let graph = readings.graph
    Card(inside: 17) {
      if let open {
        Button {
          Feel.play(.tap, .paper)
          open()
        } label: {
          head.contentShape(.rect)
        }
        .buttonStyle(Gives())
        .accessibilityHint("Opens the week")
      } else {
        head
      }
      Group {
        if let says = readings.says, graph == nil {
          Text(says).face(12.5).foregroundStyle(Ink.quiet)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
          DotGraph(graph?.heights, kind: metric.kind, finger: $finger, range: past)
        }
      }
      .frame(height: height)
      .clipShape(.rect(cornerRadius: 6))
      .overlay(alignment: .topLeading) { drop }
      .padding(.top, 13)
      HStack {
        ForEach(Array(past.axis.enumerated()), id: \.offset) { i, words in
          if i > 0 { Spacer(minLength: 4) }
          Text(words)
        }
      }
      .face(12.5, most: 1.3).foregroundStyle(Ink.quiet).padding(.top, 8)
      .accessibilityHidden(true)
    }
    .accessibilityElement(children: .contain)
    .accessibilityChartDescriptor(Told(metric: metric, past: past, graph: graph))
    .task(id: Asked(past: past, seen: seen, away: desk.away)) {
      guard seen else { return }
      await readings.read(metric, past, app, from: desk.moi)
      // then it goes on by itself, as long as somebody looks at it
      while !Task.isCancelled, !desk.away {
        if metric == .ping {
          try? await Task.sleep(for: .seconds(60))
          if !Task.isCancelled { await readings.read(metric, past, app, from: desk.moi) }
        } else {
          try? await Task.sleep(for: .seconds(1))
          if !Task.isCancelled, finger == nil {
            readings.steps(to: desk.moi.reading(metric, app: app), now: desk.moi.now)
          }
        }
      }
    }
  }

  private struct Asked: Equatable {
    var past: Past
    var seen: Bool
    var away: Bool
  }

  private var head: some View {
    let last = readings.graph?.values.compactMap(\.self).last
    let value = metric == .ping ? last : desk.moi.reading(metric, app: app)
    let words = metric.words(value)
    return HStack(alignment: .top, spacing: 10) {
      VStack(alignment: .leading, spacing: 1) {
        Text(metric.title).face(21, .semibold, .serif).slipped(1.5, 1)
        if !line.isEmpty { Text(line).face(12.5).foregroundStyle(Ink.quiet) }
      }
      .multilineTextAlignment(.leading)
      Spacer(minLength: 0)
      HStack(alignment: .firstTextBaseline, spacing: 4) {
        DigitRoll(words.number, value: value).face(30, .semibold, .serif, most: 1.3).slipped()
        Text(words.unit).face(14, .semibold, .serif, most: 1.3)
      }
      .fixedSize()
    }
    .foregroundStyle(Ink.text)
    .accessibilityElement(children: .combine)
  }

  /// A drop of glass over the reading the finger is at.
  @ViewBuilder private var drop: some View {
    if let finger, let values = readings.graph?.values {
      let i = Int((finger * Double(values.count - 1)).rounded())
      let words = metric.words(values[safe: i] ?? nil)
      GeometryReader { box in
        VStack(spacing: 0) {
          Text("\(words.number) \(words.unit)").face(16, .semibold, .serif, most: 1.2)
          Text(past.ago(1 - finger)).face(11, most: 1.2).foregroundStyle(Ink.quiet)
        }
        .monospacedDigit()
        .foregroundStyle(Ink.text)
        .padding(.horizontal, 14).padding(.vertical, 6)
        .fixedSize()
        .glassEffect(.regular, in: .capsule)
        .position(x: min(max(finger * box.size.width, 52), max(52, box.size.width - 52)), y: -30)
      }
      .allowsHitTesting(false)
      .accessibilityHidden(true)
    }
  }
}

extension Graph {
  /// From 0 to 1, with a little room over and under.
  var heights: [Double?] {
    values.map { $0.map { Swift.min(0.97, Swift.max(0.02, max > 0 ? $0 / max : 0)) } }
  }
}

/// The graph for an ear.
private struct Told: AXChartDescriptorRepresentable {
  let metric: Metric
  let past: Past
  let graph: Graph?

  func makeChartDescriptor() -> AXChartDescriptor {
    let values = graph?.values ?? []
    let past = past
    let points = values.enumerated().compactMap { i, v in v.map { AXDataPoint(x: Double(i), y: $0) }
    }
    let n = Double(max(1, values.count - 1))
    return AXChartDescriptor(
      title: metric.title, summary: nil,
      xAxis: AXNumericDataAxisDescriptor(title: "Time", range: 0...n, gridlinePositions: []) {
        past.ago(1 - $0 / n)
      },
      yAxis: AXNumericDataAxisDescriptor(
        title: metric.title, range: 0...max(graph?.max ?? 1, 0.001), gridlinePositions: []
      ) { String(format: "%.1f", $0) },
      series: [AXDataSeriesDescriptor(name: metric.title, isContinuous: true, dataPoints: points)])
  }
}

extension Array {
  subscript(safe i: Int) -> Element? { indices.contains(i) ? self[i] : nil }
}
