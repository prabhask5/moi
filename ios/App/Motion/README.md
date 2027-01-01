# Motion

What moves, sounds and is felt in moi. Nothing here knows the server or a page. Everything is drawn from the time alone, can be broken off at any moment, stops when it is not seen, and stands still with *Reduce Motion*.

Day and night follow the SwiftUI `colorScheme`.

## Prints

```swift
PrintView(Print(.box, .a), height: 200)                 // one print
PrintRow([Print(.phone, .a), Print(.phone)], height: 130, rises: 98)  // edge to edge; `rises`: how far it goes up behind the clock
PrintView(.small(.bell, .e))                            // 44 × 44, in a row
```

A print that gets another `Print` moves to it by itself: other inks are laid on it, `.ghost` lifts the colour off, `fell: true` drops it, `waits: true` leaves dots that swell. Keep the identity of the view (the same place in a `ForEach` by the thing's id).

What happens once is a cue. A new `id` plays it:

```swift
PrintView(print, height: 200, cue: PrintCue(.rings, id: rung))   // .lays .rings .pressed .leaves(.leading) .seeks (goes on)
```

A tap on a print presses it. `Picture.inks` are the inks a picture has where nothing else says so.

## The stamp

```swift
StampMark(.approved, line: "24 DEC · 09:41 · MOI", land: land)    // the print of it; `land` nil: it is there
.stampOver(stamp)                                                 // on the whole screen: the tool itself
```

`StampTool` is an `@Observable` that the page holds: `hangs()`, `digits = 3`, `wrong()`, `goes()` (called off), `await falls(on: rect, dry: false)` returns when it touches the paper. The ink then dries by itself. `rect` is the mark's place in the space `StampTool.space`.

## 3D

```swift
Padlock3D(lock)            // `LockMotion`: digits, looks, `refused()`, `await opens()`
Television3D(set)          // `TelevisionMotion` for Connect: `signal` 0…1, `await dives()`
Pins3D(rows: [[Double]], picked: $pin)   // a metric opened: 7 days of 14 readings, 0…1
```

One of them on a screen at a time.

## Graphs and waits

```swift
DotGraph(values, kind: .warm, finger: $finger)   // 97 readings 0…1, nil where nothing was read; nil instead of the array: on its way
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

`Feel.play(.stamp)` plays the haptic and the sound that belong together. `Feel.sound` and `Feel.haptics` are the switches of Settings, kept by it. Sounds follow the silent switch and go beside music.

| | |
|---|---|
| `.tick` | a selection moves |
| `.press` | a key, a row, a switch |
| `.turn` | another page |
| `.land` | prints snap in |
| `.digit` | a digit of a passcode |
| `.stamp`, `.dryStamp` | approved, denied |
| `.ring` | something needs you |
| `.tube`, `.dive` | the opening |
| `.open`, `.refused` | the lock |
| `.down`, `.up` | an app went down, is up |
| `.peel` | something left a list |
| `.done` | it is done |
