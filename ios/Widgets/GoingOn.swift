import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

/// What goes on after moi is left, in the Dynamic Island and on the Lock Screen.
struct GoingOn: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: MoiActivityAttributes.self) { context in
      Opened(it: context.attributes, now: context.state)
        .padding(14)
        .activityBackgroundTint(Color(uiColor: .of(0x17181F, 0.72)))
        .activitySystemActionForegroundColor(Color(uiColor: .of(0xFF8CC0)))
        .environment(\.colorScheme, .dark)
        .widgetURL(Ways.url(context.attributes.url))
    } dynamicIsland: { context in
      let (it, now) = (context.attributes, context.state)
      return DynamicIsland {
        DynamicIslandExpandedRegion(.leading) { Badge(it: it, size: 52) }
        DynamicIslandExpandedRegion(.center) { Told(now: now) }
        DynamicIslandExpandedRegion(.trailing) {
          Count(now: now).font(.system(size: 22, weight: .semibold, design: .serif))
        }
        DynamicIslandExpandedRegion(.bottom) {
          VStack(spacing: 10) {
            Dots(now: now)
            Keys(it: it, now: now)
          }
        }
      } compactLeading: {
        Badge(it: it, size: 25)
      } compactTrailing: {
        Count(now: now).font(.system(size: 13, weight: .semibold)).frame(maxWidth: 52)
      } minimal: {
        Badge(it: it, size: 24)
      }
      .widgetURL(Ways.url(it.url))
      .keylineTint(Color(uiColor: .of(0xFF8CC0)))
    }
  }
}

private struct Badge: View {
  let it: MoiActivityAttributes
  let size: Double
  var body: some View {
    PrintPicture(print, size: size)
      .clipShape(.rect(cornerRadius: size * 0.23, style: .continuous))
      .environment(\.colorScheme, .dark)
  }
  private var print: Print {
    let cell = size < 30 ? 1.3 : 1.9
    return switch it.what {
    case "approval": Print(.phone, .b, cell: cell)
    case "window":
      it.url.hasSuffix("/root") ? Print(.match, .g, cell: cell) : Print(.pencil, .d, cell: cell)
    case "backup": Print(.safe, .h, cell: cell)
    case "boot": Print(.box, .c, cell: cell)
    default: Print(.box, .a, cell: cell)
    }
  }
}

private struct Opened: View {
  let it: MoiActivityAttributes
  let now: MoiActivityAttributes.ContentState
  var body: some View {
    VStack(spacing: 11) {
      HStack(spacing: 12) {
        Badge(it: it, size: 52)
        Told(now: now)
        Count(now: now).font(.system(size: 22, weight: .semibold, design: .serif))
          .frame(maxWidth: 92, alignment: .trailing)
      }
      Dots(now: now)
      Keys(it: it, now: now)
    }
    .foregroundStyle(.white)
  }
}

private struct Told: View {
  let now: MoiActivityAttributes.ContentState
  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(now.title).font(.system(size: 15, weight: .semibold)).lineLimit(2)
      if !now.text.isEmpty {
        Text(now.text).font(.system(size: 12.5)).opacity(0.75).lineLimit(1)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }
}

/// How long is left, counting by itself; else how far it is.
private struct Count: View {
  let now: MoiActivityAttributes.ContentState
  var body: some View {
    Group {
      if now.isOver {
        Image(systemName: now.state == "failed" ? "xmark" : "checkmark")
      } else if let ends = now.endsAt, Double(ends) > Date.now.timeIntervalSince1970 {
        Text(
          timerInterval: Date.now...Date(timeIntervalSince1970: Double(ends)), countsDown: true,
          showsHours: true)
      } else if let done = now.done {
        Text("\(Int((done * 100).rounded())) %")
      }
    }
    .monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
    .multilineTextAlignment(.trailing)
  }
}

/// How far it is, or how much of its time is left.
private struct Dots: View {
  let now: MoiActivityAttributes.ContentState
  var body: some View {
    if !now.isOver {
      if let done = now.done {
        DotLine(done, count: 36).frame(height: 8)
      } else if let ends = now.endsAt, let began = now.startedAt, ends > began {
        DotLine(
          min(1, max(0, (Double(ends) - Date.now.timeIntervalSince1970) / Double(ends - began))),
          count: 36, left: true
        ).frame(height: 8)
      }
    }
  }
}

/// *Deny*, *See it*, *End it now*. There is no *Approve* here: that needs the passcode.
private struct Keys: View {
  let it: MoiActivityAttributes
  let now: MoiActivityAttributes.ContentState
  var body: some View {
    let parts = it.url.split(separator: "/").map(String.init)
    if !now.isOver, it.what == "approval" {
      HStack(spacing: 10) {
        Button(intent: DenyIt(it.about.replacing("approval:", with: ""))) { word("Deny") }
        Button(intent: OpenPage(it.url)) { word("See it", main: true) }
      }
      .buttonStyle(.plain)
    } else if !now.isOver, it.what == "window", parts.count == 3 {
      Button(intent: EndIt(parts[1], parts[2] == "root" ? "root" : "write")) { word("End it now") }
        .buttonStyle(.plain)
    }
  }
  private func word(_ words: String, main: Bool = false) -> some View {
    Text(words).font(.system(size: 14, weight: .semibold))
      .frame(maxWidth: .infinity, minHeight: 36)
      .foregroundStyle(main ? Color(uiColor: .of(0x1B1C26)) : .white)
      .background(main ? Color(uiColor: .of(0xFF8CC0)) : .white.opacity(0.16), in: .capsule)
  }
}
