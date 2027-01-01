import AppIntents
import Core
import Standards
import SwiftUI
import WidgetKit

@main
struct Widgets: WidgetBundle {
  var body: some Widget {
    NeedsWidget()
    AppsWidget()
    ReadingWidget()
    ServerWidget()
    AppsRing()
    MemoryLine()
    GoingOn()
    NeedsControl()
    BackupControl()
    TerminalControl()
  }
}

nonisolated struct Entry: TimelineEntry {
  let date: Date
  let it: Glance?
  var reading = Reading.memory
}

/// Asked again after a quarter of an hour; anew whenever the app gets another state. One that is not asked in time turns
/// gray by itself.
nonisolated struct Provider: TimelineProvider {
  func placeholder(in context: Context) -> Entry { Entry(date: .now, it: nil) }
  func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
    completion(Entry(date: .now, it: Glance.kept(in: Standards.shared)))
  }
  func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<Entry>) -> Void) {
    Task { completion(Self.line(await Glance.read(in: Standards.shared), .memory)) }
  }
  static func line(_ it: Glance?, _ reading: Reading) -> Timeline<Entry> {
    var all = [Entry(date: .now, it: it, reading: reading)]
    if let it {
      all.append(Entry(date: max(.now, it.at) + Glance.old + 1, it: it, reading: reading))
    }
    return Timeline(entries: all, policy: .after(.now + 900))
  }
}

// MARK: The Home Screen

struct NeedsWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "needs", provider: Provider()) { NeedsView(entry: $0) }
      .configurationDisplayName("Needs you")
      .description("How many things wait for you.")
      .supportedFamilies([.systemSmall])
      .contentMarginsDisabled()
  }
}

private struct NeedsView: View {
  let entry: Entry
  var body: some View {
    Aged(entry: entry) { it in
      let n = it.needs.count
      VStack(alignment: .leading, spacing: 0) {
        Wide(print: Print(.phone, n > 0 ? .a : .ghost, cell: 2.8), height: 92)
        VStack(alignment: .leading, spacing: 2) {
          Text(n > 0 ? Say.needs(n) : "All is well")
            .font(.system(size: 18, weight: .semibold, design: .serif)).minimumScaleFactor(0.8)
          if n == 0 {
            Text("\(it.up) of \(it.apps.count) are up")
              .font(.system(size: 12.5)).foregroundStyle(Ink.quiet)
          }
        }
        .lineLimit(2)
        .padding(.horizontal, 15).padding(.top, 9)
        Spacer(minLength: 0)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
    .widgetURL(Ways.url("/"))
  }
}

struct AppsWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "apps", provider: Provider()) { AppsView(entry: $0) }
      .configurationDisplayName("Apps")
      .description("Your apps, and how they did in the last 24 hours.")
      .supportedFamilies([.systemMedium])
  }
}

private struct AppsView: View {
  let entry: Entry
  @Environment(\.dynamicTypeSize) private var type
  var body: some View {
    Aged(entry: entry) { it in
      let down = it.apps.count { $0.state == .down }
      // (those that are down first)
      let apps = it.apps.filter { $0.state == .down } + it.apps.filter { $0.state != .down }
      VStack(alignment: .leading, spacing: 9) {
        Text(
          down > 0
            ? "\(down) of \(it.apps.count) \(down == 1 ? "is" : "are") down"
            : "\(it.up) of \(it.apps.count) are up"
        )
        .font(.system(size: 18, weight: .semibold, design: .serif))
        ForEach(apps.prefix(type > .xLarge ? 4 : 5)) { app in
          HStack(spacing: 8) {
            Text(app.name).font(.system(size: 12.5, weight: .semibold)).lineLimit(1)
              .frame(width: 62, alignment: .leading)
            Hours(day: app.day)
          }
          .accessibilityElement()
          .accessibilityLabel("\(app.name), \(app.state.rawValue)")
        }
        Spacer(minLength: 0)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
    .widgetURL(Ways.url("/apps"))
  }
}

/// Which reading a widget has, chosen in the widget.
nonisolated enum Reading: String, AppEnum {
  case memory, processor, heat
  static let typeDisplayRepresentation: TypeDisplayRepresentation = "Reading"
  static let caseDisplayRepresentations: [Reading: DisplayRepresentation] = [
    .memory: "Memory", .processor: "Processor", .heat: "Heat",
  ]
}
struct Which: WidgetConfigurationIntent {
  static let title: LocalizedStringResource = "Which reading"
  @Parameter(title: "Reading", default: .memory) var reading: Reading
}
nonisolated struct ReadingProvider: AppIntentTimelineProvider {
  func placeholder(in context: Context) -> Entry { Entry(date: .now, it: nil) }
  func snapshot(for which: Which, in context: Context) async -> Entry {
    Entry(date: .now, it: Glance.kept(in: Standards.shared), reading: which.reading)
  }
  func timeline(for which: Which, in context: Context) async -> Timeline<Entry> {
    Provider.line(await Glance.read(in: Standards.shared), which.reading)
  }
}

struct ReadingWidget: Widget {
  var body: some WidgetConfiguration {
    AppIntentConfiguration(kind: "reading", intent: Which.self, provider: ReadingProvider()) {
      ReadingView(entry: $0)
    }
    .configurationDisplayName("A reading")
    .description("Memory, processor or heat, and its last 24 hours.")
    .supportedFamilies([.systemMedium, .systemSmall])
  }
}

private struct ReadingView: View {
  let entry: Entry
  var body: some View {
    Aged(entry: entry) { it in
      let (title, unit, now, metric) = parts(it)
      VStack(alignment: .leading, spacing: 6) {
        HStack(alignment: .firstTextBaseline, spacing: 3) {
          Text(title).font(.system(size: 13, weight: .semibold))
          Spacer(minLength: 0)
          Text(now).font(.system(size: 25, weight: .semibold, design: .serif)).monospacedDigit()
          Text(unit).font(.system(size: 13, weight: .semibold, design: .serif))
        }
        .lineLimit(1)
        DayCurve(day: it.day(metric), warm: metric != .cpu)
      }
    }
    .widgetURL(Ways.url("/server/metrics"))
  }
  private func parts(_ it: Glance) -> (String, String, String, Metric) {
    switch entry.reading {
    case .memory: ("Memory", "GB", Say.fixed(it.memory), .mem)
    case .processor: ("Processor", "%", Say.fixed(it.cpu, 0), .cpu)
    case .heat: ("Heat", "°C", Say.fixed(it.heat, 0), .heat)
    }
  }
}

struct ServerWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "server", provider: Provider()) { ServerView(entry: $0) }
      .configurationDisplayName("The server")
      .description("What waits for you, memory and processor.")
      .supportedFamilies([.systemLarge])
      .contentMarginsDisabled()
  }
}

private struct ServerView: View {
  let entry: Entry
  private static let inks = [Inks.a, .d, .c, .b]
  var body: some View {
    Aged(entry: entry) { it in
      VStack(alignment: .leading, spacing: 0) {
        HStack(spacing: 0) {
          ForEach(0..<4, id: \.self) { i in
            Wide(
              print: Print(.phone, i < it.needs.count ? Self.inks[i] : .ghost, cell: 2.8),
              height: 96)
          }
        }
        VStack(alignment: .leading, spacing: 8) {
          Text(Say.needs(it.needs.count))
            .font(.system(size: 21, weight: .semibold, design: .serif))
          Text(it.needs.first ?? "\(it.up) of \(it.apps.count) apps are up")
            .font(.system(size: 13)).foregroundStyle(Ink.quiet).lineLimit(1)
          part("Memory", Say.fixed(it.memory) + " GB", it.day(.mem), true)
          part("Processor", Say.fixed(it.cpu, 0) + " %", it.day(.cpu), false)
        }
        .padding(.horizontal, 17).padding(.top, 12).padding(.bottom, 15)
      }
    }
    .widgetURL(Ways.url("/"))
  }
  private func part(_ title: String, _ now: String, _ day: [Double?], _ warm: Bool) -> some View {
    VStack(alignment: .leading, spacing: 3) {
      HStack {
        Text(title)
        Spacer()
        Text(now).monospacedDigit()
      }
      .font(.system(size: 13, weight: .semibold))
      DayCurve(day: day, warm: warm)
    }
  }
}

// MARK: The Lock Screen

struct AppsRing: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "ring", provider: Provider()) { RingView(entry: $0) }
      .configurationDisplayName("Apps that are up")
      .description("Or how many things need you.")
      .supportedFamilies([.accessoryCircular])
  }
}
private struct RingView: View {
  let entry: Entry
  var body: some View {
    let (up, all) = (entry.it?.up ?? 0, max(entry.it?.apps.count ?? 0, 1))
    let n = entry.it?.needs.count ?? 0
    ZStack {
      AccessoryWidgetBackground()
      DotRing(Double(up) / Double(all))
      Text(entry.it == nil ? "–" : n > 0 ? "\(n)" : "\(up)/\(all)")
        .font(.system(size: n > 0 ? 24 : 16, weight: .semibold, design: .serif))
        .minimumScaleFactor(0.6).padding(12)
    }
    .widgetAccentable()
    .accessibilityElement()
    .accessibilityLabel("\(up) of \(all) apps are up. \(Say.needs(n)).")
    .widgetURL(Ways.url(n > 0 ? "/" : "/apps"))
    .containerBackground(.clear, for: .widget)
  }
}

struct MemoryLine: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "memory", provider: Provider()) { LineView(entry: $0) }
      .configurationDisplayName("Memory")
      .description("The server's memory, and its last 24 hours.")
      .supportedFamilies([.accessoryRectangular])
  }
}
private struct LineView: View {
  let entry: Entry
  var body: some View {
    let day = entry.it?.day(.mem) ?? []
    VStack(alignment: .leading, spacing: 3) {
      Text("Memory \(Say.fixed(entry.it?.memory)) GB")
        .font(.system(size: 14, weight: .semibold)).monospacedDigit()
      Canvas { @Sendable c, size in
        let (columns, rows) = (19, 5)
        let step = min(size.width / Double(columns), size.height / Double(rows))
        for x in 0..<columns {
          let high = day.isEmpty ? 0 : day[x * (day.count - 1) / (columns - 1)] ?? 0
          for y in 0..<rows {
            let on = Double(rows - y) / Double(rows) <= high + 0.1
            let at = CGPoint(x: (Double(x) + 0.5) * step, y: (Double(y) + 0.5) * step)
            c.fill(Path.dot(at, step * (on ? 0.4 : 0.14)), with: .color(.white))
          }
        }
      }
      .accessibilityHidden(true)
    }
    .widgetAccentable()
    .widgetURL(Ways.url("/server/metrics"))
    .containerBackground(.clear, for: .widget)
  }
}

// MARK: What they are made of

nonisolated extension Path {
  static func dot(_ at: CGPoint, _ r: Double) -> Path {
    Path(ellipseIn: CGRect(x: at.x - r, y: at.y - r, width: 2 * r, height: 2 * r))
  }
}

/// A print as wide as its place.
private struct Wide: View {
  let print: Print
  let height: Double
  var body: some View {
    GeometryReader { room in PrintPicture(print, width: room.size.width, height: height) }
      .frame(height: height)
  }
}

/// A widget's contents on the paper; gray with its age once they are older than half an hour.
private struct Aged<Content: View>: View {
  let entry: Entry
  @ViewBuilder let content: (Glance) -> Content
  var body: some View {
    Group {
      if let it = entry.it {
        let old = it.isOld(entry.date)
        content(it)
          .saturation(old ? 0 : 1)
          .opacity(old ? 0.75 : 1)
          .overlay(alignment: .bottomTrailing) {
            if old {
              Text(it.at, style: .relative)
                .font(.system(size: 10.5)).foregroundStyle(Ink.quiet)
                .multilineTextAlignment(.trailing).padding(6)
            }
          }
      } else {
        VStack(alignment: .leading, spacing: 6) {
          Text("moi").font(.system(size: 22, weight: .semibold, design: .serif).italic())
          Text("Open it and connect your server.")
            .font(.system(size: 12.5)).foregroundStyle(Ink.quiet)
        }
        .padding()
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      }
    }
    .foregroundStyle(Ink.text)
    .containerBackground(Ink.paper, for: .widget)
  }
}

/// 24 hours, a dot each; a cross where it was down.
private struct Hours: View {
  let day: [Bool?]
  var body: some View {
    let day = day
    let (up, bad, none) = (Ink.up, Ink.bad, Ink.quiet)
    Canvas { @Sendable c, size in
      guard !day.isEmpty else { return }
      let step = size.width / Double(day.count)
      for (i, v) in day.enumerated() {
        let at = CGPoint(x: (Double(i) + 0.5) * step, y: size.height / 2)
        let r = v == nil ? 1.2 : min(step * 0.38, 4)
        if v == false {
          var cross = Path()
          cross.move(to: CGPoint(x: at.x - r, y: at.y - r))
          cross.addLine(to: CGPoint(x: at.x + r, y: at.y + r))
          cross.move(to: CGPoint(x: at.x + r, y: at.y - r))
          cross.addLine(to: CGPoint(x: at.x - r, y: at.y + r))
          c.stroke(cross, with: .color(bad), style: StrokeStyle(lineWidth: 2, lineCap: .round))
        } else {
          c.fill(Path.dot(at, r), with: .color(v == nil ? none : up))
        }
      }
    }
    .frame(height: 11)
  }
}

/// A day as a curve in dots, as the app's graphs are.
private struct DayCurve: View {
  let day: [Double?]
  let warm: Bool
  var body: some View {
    let day = day
    let (ink, second) = (Ink.text, warm ? Ink.pink : Ink.soft)
    Canvas { @Sendable c, size in
      guard day.count > 1, size.width > 0 else { return }
      let pitch = 5.0
      let s = pitch * 0.7071
      // three inks, and a path for each: iOS keeps a widget as a list of what is drawn, and a dot each is too long a one
      var (faint, first, under) = (Path(), Path(), Path())
      for i in 0...Int(size.width / s) {
        let at = min(
          Int((Double(i) * s / size.width * Double(day.count - 1)).rounded()), day.count - 1)
        let top = size.height * (1 - (day[at] ?? 0))
        for j in 0...Int(size.height / s) where (i + j).isMultiple(of: 2) {
          let y = Double(j) * s
          let on = min(1, max(0, (y - top) / pitch + 0.8))
          let q = min(1, max(0, (y - top) / max(size.height - top, 1)))
          let r = 0.5 + (pitch * (0.62 - 0.4 * pow(q, 0.7)) - 0.5) * on
          let dot = CGRect(x: Double(i) * s - r, y: y - r, width: 2 * r, height: 2 * r)
          if on == 0 {
            faint.addEllipse(in: dot)
          } else if q < 0.16 + 3 * pitch / size.height {
            first.addEllipse(in: dot)
          } else {
            under.addEllipse(in: dot)
          }
        }
      }
      c.fill(faint, with: .color(ink.opacity(0.4)))
      c.fill(under, with: .color(second))
      c.fill(first, with: .color(ink))
    }
    .accessibilityHidden(true)
  }
}

// MARK: Controls

struct NeedsControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "needs.control") {
      let n = Glance.kept(in: Standards.shared)?.needs.count ?? 0
      ControlWidgetButton(action: OpenPage("/")) {
        Label(Say.needs(n), systemImage: n > 0 ? "phone.badge.waveform.fill" : "phone.fill")
      }
    }
    .displayName("Needs you")
    .description("How many things wait for you in moi.")
  }
}
struct BackupControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "backup.control") {
      ControlWidgetButton(action: BackUpNow()) {
        Label("Back up", systemImage: "externaldrive.fill")
      }
    }
    .displayName("Back up")
    .description("Your server makes a backup now.")
  }
}
struct TerminalControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "terminal.control") {
      ControlWidgetButton(action: OpenPage("/terminal")) {
        Label("Terminal", systemImage: "apple.terminal.fill")
      }
    }
    .displayName("Terminal")
    .description("The server's shell. It asks for the passcode.")
  }
}
