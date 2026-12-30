/* Night, where this device was told so, before anything is painted. ARCHITECTURE.md § The app (The look). */
(() => {
  try {
    let is = localStorage.getItem("moi:night");
    // the demo opens as moi is seen here, and what is changed in it stays in its tab
    if (/^\/demo(\/|$)/.test(location.pathname)) {
      const at = "moi/demo:live", was = sessionStorage.getItem(at);
      if (was === (is || "")) is = sessionStorage.getItem("moi/demo:night");
      else {
        sessionStorage.setItem(at, is || "");
        is ? sessionStorage.setItem("moi/demo:night", is) : sessionStorage.removeItem("moi/demo:night");
      }
    }
    if (!is) return;
    document.documentElement.classList.add(is === "on" ? "dark" : "light");
    for (const m of document.querySelectorAll('meta[name="theme-color"]')) m.content = is === "on" ? "#17181F" : "#F5F0E6";
  } catch {
    /* a private window keeps nothing */
  }
})();
