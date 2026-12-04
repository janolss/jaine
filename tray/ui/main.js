// The settings window of the JAIne tray app. All work happens in the Rust side.
const invoke = window.__TAURI__.core.invoke;
const $ = (id) => document.getElementById(id);
const COPILOT_LOGIN = { not_started: "Inte inloggad", pending: "Väntar på inloggning i webbläsaren…", ready: "Inloggad", failed: "Inloggningen misslyckades" };
let filled = false;
let busy = false;

function say(message) { $("message").textContent = String(message || ""); }

function show(view) {
  $("status").textContent = view.label;
  $("status").className = "status " + view.phase;
  $("problem").hidden = !view.problem;
  $("problem").textContent = view.problem || "";
  const two = (view.settings || {}).twoC8 || {};
  // Fields are filled once, so that typing is never overwritten by a refresh.
  if (!filled && view.settings) {
    filled = true;
    $("base-url").value = two.baseUrl || "";
    $("allow-writes").checked = !!two.allowWrites;
    $("autostart").checked = view.autostart;
    $("notify").checked = view.notify;
    $("check-updates").checked = view.checkUpdates;
    $("debug-log").checked = view.debugLog;
  }
  $("key-hint").textContent = two.hasKey
    ? "En nyckel är sparad. Lämna tomt för att behålla den."
    : "Ingen nyckel är sparad.";
  const copilot = ((view.settings || {}).providers || []).find((p) => p.requiresLogin);
  $("copilot-status").textContent = copilot ? COPILOT_LOGIN[copilot.login] || "Okänd" : "Ej tillgängligt";
  $("copilot-login").disabled = !copilot || copilot.login === "ready" || copilot.login === "pending";
}

async function refresh() {
  try { show(await invoke("get_view")); } catch (error) { $("problem").hidden = false; $("problem").textContent = String(error); }
}

async function run(button, work) {
  if (busy) return;
  busy = true; button.disabled = true;
  try { await work(); } finally { busy = false; button.disabled = false; refresh(); }
}

$("two-c8").addEventListener("submit", (event) => {
  event.preventDefault();
  run($("save"), async () => {
    $("save-result").textContent = "Sparar…";
    try {
      $("save-result").textContent = await invoke("save_2c8", {
        baseUrl: $("base-url").value,
        apiKey: $("api-key").value || null,
        allowWrites: $("allow-writes").checked,
      });
      $("api-key").value = "";
    } catch (error) { $("save-result").textContent = String(error); }
  });
});
$("copilot-login").addEventListener("click", () => run($("copilot-login"), () => invoke("copilot_login").catch((e) => say(e))));
$("open-log").addEventListener("click", () => run($("open-log"), () => invoke("open_log").catch((e) => say(e))));
$("restart").addEventListener("click", () => run($("restart"), () => invoke("restart").catch((e) => say(e))));
for (const id of ["autostart", "notify", "check-updates", "debug-log"]) {
  $(id).addEventListener("change", () =>
    invoke("set_options", { notify: $("notify").checked, autostart: $("autostart").checked, checkUpdates: $("check-updates").checked, debugLog: $("debug-log").checked })
      .catch((error) => { $(id).checked = !$(id).checked; say(error); }));
}
refresh();
setInterval(refresh, 2000);
