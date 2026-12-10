// One place for every notice in the app, shared by the start page and the run page.
// Work in progress ("…") is shown inline where the status line sits, with a spinner, and goes away
// when the work ends. A notice is only for something that has just happened:
//   - an error stays until it is closed or the cause is gone, is read out at once (role "alert"),
//     and says "Fel" in words and with a symbol, so colour is never the only signal;
//   - a success or information closes by itself, and stays open while the pointer or focus is on it.
// Opening a page or loading a list is not an event, so it gives no notice.
(function () {
  const $ = (id) => document.getElementById(id);
  const KINDS = {
    error: { label: "⚠ Fel", role: "alert" },
    success: { label: "✓ Klart", role: "status" },
    info: { label: "ℹ Information", role: "status" },
  };
  let bar, label, kindLabel, text, source = null, key = null, timer = null, paused = false, lastAction = 0;

  function ensure() {
    if (bar) return true;
    bar = $("app-feedback");
    if (!bar) return false;
    label = $("app-feedback-context");
    kindLabel = $("app-feedback-kind");
    text = $("app-feedback-text");
    for (const [start, end] of [["mouseenter", "mouseleave"], ["focusin", "focusout"]]) {
      bar.addEventListener(start, () => (paused = true));
      bar.addEventListener(end, () => (paused = false));
    }
    $("app-feedback-close").addEventListener("click", hide);
    return true;
  }

  function hide() {
    if (!bar) return;
    bar.hidden = true;
    source = null;
    key = null;
    clearTimeout(timer);
  }

  function schedule(milliseconds) {
    clearTimeout(timer);
    timer = setTimeout(() => (paused ? schedule(2000) : hide()), milliseconds);
  }

  // kind: "error" | "success" | "info". context names where the notice comes from.
  // key lets the cause take the notice away again (clear), e.g. when the connection is back.
  function notify(message, options = {}) {
    if (!ensure()) return;
    const kind = KINDS[options.kind] ? options.kind : options.error ? "error" : "success";
    const where = options.context || "";
    source = options.source || null;
    key = options.key || null;
    label.textContent = where;
    label.hidden = !where;
    kindLabel.textContent = KINDS[kind].label;
    text.setAttribute("role", KINDS[kind].role);
    text.textContent = message;
    bar.classList.remove("error", "success", "info", "working");
    bar.classList.add(kind);
    bar.hidden = false;
    clearTimeout(timer);
    if (kind !== "error") schedule(6000);
  }

  function clear(wantedKey) {
    if (bar && key !== null && key === wantedKey) hide();
  }

  // Status lines marked role="status" give their notices automatically when their text changes.
  // quiet: lines that only describe what is on the screen. stays: lines that belong to a control.
  function watch(options = {}) {
    if (typeof MutationObserver !== "function" || !ensure()) return;
    const quiet = new Set(options.quiet || []);
    const stays = new Set(options.stays || []);
    for (const type of ["click", "submit", "change"]) {
      document.addEventListener(type, () => (lastAction = Date.now()), true);
    }
    const isError = (message) => /kunde inte|misslyck|uppdaterades inte|nekade|nekad|avstängd|fel:|fel\b/i.test(message);
    // The nearest heading above the status line says where the message comes from.
    const contextOf = (element) => {
      for (let node = element.parentElement; node; node = node.parentElement) {
        const heading = node.querySelector(":scope > h1, :scope > h2, :scope > h3, :scope > legend, :scope > summary");
        if (heading && heading.textContent.trim()) {
          return heading.textContent.trim().replace(/^\d+\s*\/\s*\d+\s*·\s*/, "").replace(/^\d+\.\s*/, "").slice(0, 60);
        }
      }
      return "";
    };
    const show = (element) => {
      const message = element.textContent.trim();
      const working = element.dataset.busy === message || /…$/.test(message)
        || /^(Analyserar|Bygger|Läser|Sparar|Kör|Skapar|Hämtar|Kontrollerar|Startar|Stoppar|Översätter|Länkar|Ansluter|Väntar|Importerar|Rensar|Skickar)\b/.test(message);
      element.classList.toggle("inline-working", working && !isError(message));
      if (!message || working) {
        if (source === element) hide();
        return;
      }
      if (quiet.has(element.id)) return;
      const error = isError(message);
      if (!error && Date.now() - lastAction >= 120000) return;
      notify(message, {
        error,
        source: element,
        context: element.getAttribute("data-context") || contextOf(element),
      });
    };
    document.querySelectorAll('[role="status"]').forEach((element) => {
      if (element === text || stays.has(element.id) || element.classList.contains("check-status") || element.closest("dialog")) return;
      element.removeAttribute("role");
      element.setAttribute("data-feedback", "");
    });
    new MutationObserver((records) => {
      for (const record of records) {
        const element = record.target.nodeType === 3 ? record.target.parentElement : record.target;
        const owner = element && element.closest("[data-feedback]");
        if (owner) show(owner);
      }
    }).observe(document.body, { childList: true, characterData: true, subtree: true });
  }

  globalThis.JAIneFeedback = { notify, clear, hide, watch };
})();
