// What the journeys of the demo do not show, each with the reason: a piece of the code, by a few of its own
// words, in the file it is in. Anything else that never runs fails shown.spec.ts.
type Unshown = [file: string, code: string, why: string];

const INSTEAD = "Said where the server gives no words of its own, and it always does.";
const DEVICE = "What the device is called that moi runs on: another one has another name.";
const KEYBOARD = "A key of a real keyboard: the hand presses what is on the page. app.spec.ts and demo.spec.ts type.";
const FINGERS = "Two real fingers, or one that holds and drags. terminal.spec.ts does it.";
const SAME = "The same button with the same movement, and it is shown on another thing.";
const RARE = "The passcode was changed on another device in the moment between. shared.spec.ts does it.";
const NOTHING = "Nothing of it is to be seen: it takes back what was said, or gives the clipboard no link.";
const EMPTY = "The demo's server has been looked after for a while. worlds.spec.ts has one with nothing yet.";

export const UNSHOWN: Unshown[] = [
  ["pages", "nothing measured yet", EMPTY],
  ["pages", "none kept", EMPTY],
  ["pages", "It does not answer", INSTEAD],
  ["pages", "Starting it", INSTEAD],
  ["pages", "It may come back by itself.", INSTEAD],
  ["pages", "the newest", INSTEAD],
  ["settings", "Five minutes", INSTEAD],
  ["settings", "your server", INSTEAD],
  ["asking", "kept on this device", DEVICE],
  ["gate", "Not that one.\"); }", RARE],
  ["gate", "Nobody has a passcode yet", "A server where nobody chose one, or whoever came in with a passkey only. app.spec.ts signs in there."],
  ["app", "It could not be loaded. Try again.", "The signal went in the first three seconds, before the window that asks was here."],
  ["gate", "Choose a passcode first, in Settings.", "Whoever is signed in has a passcode or a passkey."],
  ["gate", "The new passcode is checked by your server.", RARE],
  ["passcode", "Backspace", KEYBOARD],
  ["passcode", "this.early.push(k)", "A digit typed while the last ones are looked at: it stands with the next ones."],
  ["passcode", "Not that one.", INSTEAD],
  ["messages", "Nothing was changed.", INSTEAD],
  ["messages", "() => gone(kind)", NOTHING],
  ["parts", "it fails", INSTEAD],
  ["app", "Touch ID", DEVICE],
  ["app", "iPad", DEVICE],
  ["app", "&& wait(c)", "The waiting of a print, on a page that stands there without coming in."],
  ["app", '() => act("apps start"', SAME],
  ["app", "iPhone app", "The name of a token where none was written: the field says it already."],
  ["app", "no link", NOTHING],
  ["app", "Escape", KEYBOARD],
  ["terminal", "e.touches.length === 2", FINGERS],
  ["terminal", "copies()", FINGERS],
];
