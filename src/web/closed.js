/* The picture of a context link that shows nothing: the words are in the page, for whoever runs no script.
   ARCHITECTURE.md § Context (The context link). */
import { load, prints, restAll } from "./dots.js";
import { GHOST, one } from "./parts.js";

const art = document.querySelector(".art");
load(`${import.meta.url.replace(/\/[^/]*$/, "")}/pictures.bin`).then(() => {
  art.innerHTML = one("tunnel", GHOST, 200, { cell: 4.6 });
  restAll(prints(art));
}).catch(() => {});
