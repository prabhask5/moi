# Motion

What moves, sounds and is felt in moi. Nothing here knows the server or a page. Everything is drawn from the time alone, can be broken off at any moment, stops when it is not seen, and stands still with *Reduce Motion*.

Day and night follow the SwiftUI `colorScheme`.

## Prints

```swift
PrintView(Print(.box, .a), height: 200)                 // one print; `Print("box", "a")` from the server's words
PrintRow([Print(.phone, .a), Print(.phone)], height: 130, rises: 98)  // edge to edge; `rises`: how far it goes up behind the clock
PrintCrowd(boxes, rises: 98)                            // as many as there are apps, in one to three rows
SmallPrint(Print("bell", "e"))                          // 44 × 44, in a row; `size: 52` on an app's card
```

A print that gets another `Print` moves to it by itself: other inks are laid on it, `.ghost` lifts the colour off, `fell: true` drops it, `waits: true` leaves dots that swell (`PrintView(…, done: 0.4)` lets the picture come out of them). Keep the identity of the view (the same place in a `ForEach` by the thing's id).

What happens once is a cue. A new `id` plays it:

```swift
PrintView(print, height: 200, cue: PrintCue(.rings, id: rung))   // .lays() .rings .pressed .leaves(side: -1) .swells .seeks (goes on)
```

A tap on a print presses it. `Picture.inks` are the inks a picture has where nothing else says so.

`Print`, the inks, the curves and the pictures are in `Shared`, for widgets too, with what stands still there (`Shared/PrintPicture.swift`): `PrintPicture(print, width:height:)`, `DotLine(0.4)`, `DotRing(0.8)`.

## The stamp

```swift
@State private var stamp = StampTool()
page.givesWay(to: stamp)                                   // the page gives way when it lands
StampMark(.approved, line: "24 DEC · 09:41 · MOI", stamp: stamp)   // where it falls; without `stamp`: the mark at rest
root.stampOver(stamp)                                      // once, over everything of the app
```

`stamp.hangs()` when the keypad comes, `stamp.digits = 3`, `stamp.wrong()`, `stamp.goes()` when it is called off. When the passcode was right: show the page with the `StampMark`, then `await stamp.falls()` (`dry: true` for a No). It returns when it touches the paper, felt and heard; the mark is there then, and dries. `stamp.landed` is a good `id` for `PrintCue(.pressed, id:)` of the page's prints. Leaving the page takes the tool away.

## 3D

One of them on a screen at a time. Each is paused by leaving the screen.

```swift
Padlock3D(lock)        // LockMotion: digits, looks, refused(), await opens(), locks()
Television3D(set)      // TelevisionMotion: signal 0…1, hops(), await dives()
Pins3D(rows: week, cool: false, picked: $pin)   // 7 days of 14 readings, 0…1, today last; 520 high
```

`await lock.opens()` returns when the page may come; the lock grows and clears by itself. `await set.dives()` the same; take the television away 630 ms later. `refused()` and `opens()` are felt and heard.

## Graphs and waits

```swift
DotGraph(values, kind: .warm, finger: $finger, range: range)   // 97 readings 0…1, nil where nothing was read; nil instead of the array: on its way
DotMeter(0.4)               // how far something is
TimeLeftDots(0.97)          // time left, the one that goes in pink
ComingDots(seconds: 20, since: date)   // on its way for about so long
WaitingDots()               // three dots, in a button's place
DotField()                  // the even dots of what is not there yet
DayDots(hours)              // the last 24 hours
PrintDrum()                 // the server is slow
DigitRoll("8.1")            // only the digits that changed roll
```

## The opening

```swift
Opening(home: { /* the page may arrive now */ }, end: { /* take it away */ })
```

2.6 s. A tap ends it: `home` and `end` come at once.

## Sound and haptics

`Feel.play(.tap, .paper)`: a haptic, a sound, or both; `Feel.play(.warning)`, `Feel.play(.paper)` one alone. `Feel.sound` and `Feel.haptics` are the switches of Settings, kept by it. `Feel.ready()` once at the start.

| When | |
|---|---|
| A choice, a key of Terminal, a reading under the finger | `.tick, .paper` |
| A button, a row, a switch | `.tap, .paper` |
| Another place / a page | `.tick, .squeegee` / `.tap, .squeegee` |
| A digit | `.tap, .ink` |
| Something needs you / is down | `.warning, .bell` / `.warning, .down` |
| It is up, a backup is made, an undo went through | `.success, .up` |
| Wrong, refused | `.error, .no` |
| It leaves a list, is hidden, the signal goes | `.thud, .peel` |
| The signal is back | `.success, .register` |

Prints that land, the stamp, the lock, the television and the opening play their own.
