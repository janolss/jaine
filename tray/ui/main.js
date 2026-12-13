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
    $("codex-enabled").checked = !!(view.settings.codex || {}).enabled;
  }
  $("key-hint").textContent = two.hasKey
    ? "En nyckel är sparad. Lämna tomt för att behålla den."
    : "Ingen nyckel är sparad.";
  const copilot = ((view.settings || {}).providers || []).find((p) => p.id === "copilot-2c8-grounded");
  $("copilot-status").textContent = copilot ? COPILOT_LOGIN[copilot.login] || "Okänd" : "Ej tillgängligt";
  $("copilot-login").disabled = !copilot || copilot.login === "ready" || copilot.login === "pending";
  const codex = ((view.settings || {}).providers || []).find((p) => p.id === "codex");
  const codexSettings = (view.settings || {}).codex || {};
  $("codex-status").textContent = codex ? COPILOT_LOGIN[codex.login] || "Okänd" : codexSettings.enabled && !codexSettings.available ? "Avstängd av miljöinställningen" : "Ej tillgängligt";
  $("codex-login").disabled = !codex || codex.login === "ready" || codex.login === "pending";
  $("codex-sandbox-row").hidden = !codexSettings.windowsSandbox;
  $("codex-sandbox").disabled = !codexSettings.available || codexSettings.sandboxSetup === "pending";
  $("codex-sandbox-status").textContent = ({pending: "Förbereder…", ready: "Klar", failed: "Kunde inte förbereda sandlådan"})[codexSettings.sandboxSetup] || "";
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
$("clear-log").addEventListener("click", () => run($("clear-log"), () => invoke("clear_log").then(() => say("Debugloggen är nollställd.")).catch((e) => say(e))));
$("codex-login").addEventListener("click", () => run($("codex-login"), () => invoke("codex_login").catch((e) => say(e))));
$("codex-sandbox").addEventListener("click", () => {
  if (!window.confirm("Förbereda Codex Windows-sandlåda? Det kan ändra lokala sandlådeinställningar och behörigheter.")) return;
  run($("codex-sandbox"), () => invoke("setup_codex_sandbox").catch((e) => say(e)));
});
$("codex-enabled").addEventListener("change", () => {
  const enabled = $("codex-enabled").checked;
  invoke("save_codex", { enabled }).catch((error) => { $("codex-enabled").checked = !enabled; say(error); });
});
$("restart").addEventListener("click", () => run($("restart"), () => invoke("restart").catch((e) => say(e))));
for (const id of ["autostart", "notify", "check-updates", "debug-log"]) {
  $(id).addEventListener("change", () =>
    invoke("set_options", { notify: $("notify").checked, autostart: $("autostart").checked, checkUpdates: $("check-updates").checked, debugLog: $("debug-log").checked })
      .catch((error) => { $(id).checked = !$(id).checked; say(error); }));
}
refresh();
setInterval(refresh, 2000);
