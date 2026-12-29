/* Night, where this device was told so, before anything is painted. ARCHITECTURE.md § The app (The look). */
(() => {
  try {
    const demo = /^\/demo(\/|$)/.test(location.pathname), is = (demo ? sessionStorage : localStorage).getItem(`moi${demo ? "/demo" : ""}:night`);
    if (!is) return;
    document.documentElement.classList.add(is === "on" ? "dark" : "light");
    for (const m of document.querySelectorAll('meta[name="theme-color"]')) m.content = is === "on" ? "#17181F" : "#F5F0E6";
  } catch {
    /* a private window keeps nothing */
  }
})();
