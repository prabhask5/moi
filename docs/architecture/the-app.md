# The app

moi's app is the server on a phone and in a browser: what needs the user, how everything is, and a button for what is done often. It is optional, and does nothing that the terminal can't: a button is a moi command. It is one page that draws itself (`src/web/`), plain modules without a build step, built into the binary.

**The pages.** Five places, Home, Apps, Terminal, MCP and Server, and Settings. Each page is a function of two things (`pages.js`, `asking.js`): the server's state, one JSON object, and what is chosen on this device. It gives the page's prints, its headline, its blocks and its buttons; `app.js` lays them out, on a phone with the places at the bottom, on a computer at the left with cards side by side. A first line says in words how things are ("1 of 6 is down").

**One page, changed in place.** When the state changes, the page is made again as text and compared with the one that is shown (`patch.js`): each thing is found by its key (`data-k`), and only what differs changes. So what the user typed stays, and every change plays as what it is: a print whose inks changed is inked again or loses them, a row that is gone leaves and the others close up, a dot pops, a digit rolls. No movement is written for a button; it follows from what the server said. That also makes it true: a print has its colours only when the server said so.

*Why no framework.* What a page needs is a function that gives text and a comparison of two trees, about 150 lines. A framework would be most of the 120 KB that all of the scripts and styles may weigh, and its own rules for movements would stand between the state and the dots.

**The look.** Silkscreen prints on Riso paper: two inks, blue and pink, on grain; titles in New York with the pink ink 2 px right and 1.5 px down, the rest in SF Pro. Green and red mean good and bad and nothing else does; red always has a cross, and a word stands beside both. Every list of blocks is spaced the same: 12 px between blocks, 16 px under what heads them. Everyday objects are printed as Ben-Day dots over flat, cut colours a little out of register (`dots.js`): an object means one thing everywhere, and a row of them counts something. White on its ground is planned; in its inks, made or running; dots alone, off, down or denied. The 20 pictures and the rubber stamp are `pictures.bin`: a grey picture of 128 × 128 with 16 steps and the outlines of its colours each. The dots are set pixel by pixel, two pixels to a point while they move: as shapes, thousands of circles cost Safari several times that. A graph is a print too (`graph.js`): its dots stand still and the value moves through them.

**Motion.** Something moves only when something happened; the only loops are waiting. Everything rests where it ends, and a movement only plays the way there (`moves.js`), so a page that is left in the middle of one has nothing to clean up. A press takes 220 ms, what lands 450 to 760 ms, a picture 900 ms to develop. moi opens with the television of its icon being switched on, and its stars open onto Home (`opening.js`); it plays when moi is started, not when a tab or a link comes back to it. An approval ends with a stamp (`stamp.js`). With Reduce Motion nothing travels. A graph and a print draw only while something of them changes, so a page at rest draws nothing.

**Terminal** is drawn by xterm.js (`src/web/xterm/`, MIT, as its makers ship it), fetched only when Terminal is opened (`terminal.js`): under the text a row of the keys a phone lacks, hold and drag to select, two fingers for the size. xterm.js writes style elements, which the page's policy forbids; while it opens, they are turned into stylesheets of the document.

**The files.** `src/web.rs` serves them under an address that holds a hash of all of them (`/app/<hash>/…`), kept for a year, gzipped where that helps. The page may load its own files only, and nothing written into it runs (Content-Security-Policy).

**Offline.** A service worker keeps what the app opens with, so it opens at once; it never keeps a page's state or an answer of the server.

**The demo.** `/demo` is the same app on an invented server in the browser's tab (`demo.js`, `world.js`): every page, with no request to the server but for the demo's own files. It exists so that the look and the feel of every state can be judged without making that state happen, and so that the tests can play each. `[app] demo` turns it on for the server; a browser opts in at `/demo/start`, which sets a cookie; until then every address under `/demo` leads there, and while it is on, the app's own addresses lead to the demo's.

Everything the demo needs is under `/demo`, files, manifest and service worker too, and none of it says anything of the server. So where the app stands behind a sign-in (Cloudflare Access), this one path can be left open.

A bar at the top shows what is played. Its list holds a scene for every screen, state, message and movement (`scenes.js`): a scene starts from the same fresh server, changes it (`set`), goes to a page (`at`) and does what a person or the server would do next (`play`). **A new state of the app gets its scene in the change that brings it.** Again plays a scene once more, slow motion and less motion change how, Night turns the page.

## Limits

| What | At most |
|---|---|
| The scripts and styles without Terminal | 120 KB |
| Terminal's own | 350 KB |
| All pictures; the television that opens moi | 40 KB; 60 KB |
| A frame of any movement | 16.7 ms |

## Testing the app

- `tests/suite/web.rs`: what is served, to whom, with which headers, and the sizes above.
- `tests/pages/approved.spec.ts`: the built app against the design that was approved (`tests/pages/approved/app.html`, that design as a page of its own). Both run in one browser on a clock the test turns (`clock.ts`), so a page or the middle of a movement is compared pixel by pixel at the same millisecond: every kind of page and movement, on a phone's and a computer's size, by day and by night.
- `tests/pages/demo.spec.ts`: every scene plays without a fault in Chromium, on both sizes, and in WebKit, Safari's engine; nothing is wider than the screen; nothing outside `/demo` is asked for; with Reduce Motion nothing moves.
