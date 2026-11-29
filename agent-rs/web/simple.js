"use strict";

const $ = id => document.getElementById(id);
const token = decodeURIComponent(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
let loggedIn = false;
let session = null;
let repository = null;
let models = [];

async function request(path, options = {}) {
  const headers = { Authorization: `Bearer ${token}`, ...options.headers };
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, { ...options, headers, cache: "no-store" });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error || data.status || `HTTP ${response.status}`);
  return data;
}

function updateStart() {
  $("start").disabled = !loggedIn || !$("repository").value || !$("model").value;
}

function showModelDetails() {
  const model = models.find(item => item.id === $("model").value);
  $("model-details-container").hidden = !model;
  $("model-details").textContent = model ? JSON.stringify(model.metadata, null, 2) : "";
}

async function loadModels() {
  const select = $("model");
  models = [];
  showModelDetails();
  select.disabled = true;
  select.replaceChildren(new Option("Hämtar modeller …", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "Hämtar tillgängliga Copilot-modeller …";
  updateStart();
  try {
    const data = await request("/simple/models");
    if (!Array.isArray(data.models) || !data.models.length) {
      throw new Error("Inga tillgängliga Copilot-modeller hittades.");
    }
    models = data.models;
    select.replaceChildren();
    for (const model of data.models) select.add(new Option(model.name, model.id));
    select.value = data.models[0].id;
    select.disabled = false;
    showModelDetails();
    $("models-status").textContent = `${data.models.length} modeller tillgängliga.`;
  } catch (error) {
    select.replaceChildren(new Option("Inga modeller hämtade", ""));
    $("models-status").textContent = error.message;
    $("retry-models").hidden = false;
  }
  updateStart();
}

$("retry-models").addEventListener("click", loadModels);
$("model").addEventListener("change", () => { showModelDetails(); updateStart(); });

function showMessage(role, text) {
  const element = document.createElement("div");
  element.className = `message ${role === "Du" ? "user" : ""}`;
  const title = document.createElement("strong");
  title.textContent = role;
  const body = document.createElement("div");
  body.textContent = text;
  element.append(title, body);
  $("conversation").append(element);
  element.scrollIntoView({ block: "nearest" });
}

$("login").addEventListener("click", async () => {
  $("login").disabled = true;
  $("login-status").textContent = "Slutför inloggningen på GitHub-sidan som öppnas.";
  try {
    await request("/simple/login", { method: "POST" });
    for (;;) {
      await new Promise(resolve => setTimeout(resolve, 1500));
      const result = await request("/simple/login");
      if (result.status === "ready") {
        loggedIn = true;
        $("login-status").textContent = "Inloggad på GitHub.";
        await loadModels();
        return;
      }
      if (result.status === "failed") throw new Error(result.error);
    }
  } catch (error) {
    $("login-status").textContent = error.message;
    $("login").disabled = false;
  }
});

$("connect").addEventListener("click", async () => {
  $("connect").disabled = true;
  $("connect-status").textContent = "Ansluter till 2c8 …";
  try {
    await request("/simple/connect", { method: "POST", body: JSON.stringify({
      baseUrl: $("base-url").value.trim(), apiKey: $("api-key").value,
      allowWrites: $("writes").checked
    }) });
    $("api-key").value = "";
    let running = false;
    for (let attempt = 0; attempt < 60; attempt++) {
      await new Promise(resolve => setTimeout(resolve, 1000));
      const health = await request("/health");
      if (health.modelm8ProcessConnected) { running = true; break; }
      if (health.modelm8Process?.state === "failed") throw new Error("modelM8 kunde inte starta. Kontrollera inställningarna och starta om JAIne.");
    }
    if (!running) throw new Error("Anslutningen tog för lång tid. Starta om JAIne och försök igen.");
    const data = await request("/simple/repositories");
    const select = $("repository");
    select.replaceChildren(new Option("Välj repo", ""));
    for (const repo of data.repositories) select.add(new Option(repo.name, repo.id));
    if (!data.repositories.length) throw new Error("Inga repon hittades. Kontrollera 2c8-adressen och nyckeln.");
    select.disabled = false;
    $("connect-status").textContent = `${data.repositories.length} repon hämtade.`;
    updateStart();
  } catch (error) {
    $("connect-status").textContent = error.message;
    $("connect").disabled = false;
  }
});

$("repository").addEventListener("change", updateStart);
$("start").addEventListener("click", async () => {
  $("start").disabled = true;
  try {
    repository = $("repository").value;
    const result = await request("/v1/copilot/sessions", { method: "POST", body: JSON.stringify({
      repositoryId: repository, model: $("model").value.trim(),
      authMode: "server", provider: "copilot-2c8-grounded"
    }) });
    session = result.sessionId;
    $("conversation").replaceChildren();
    $("session-status").textContent = `Chatt för ${$("repository").selectedOptions[0].textContent} är klar.`;
    $("message").disabled = false;
    $("send").disabled = false;
    $("message").focus();
  } catch (error) {
    $("session-status").textContent = error.message;
  } finally { updateStart(); }
});

$("chat-form").addEventListener("submit", async event => {
  event.preventDefault();
  const message = $("message").value.trim();
  if (!session || !message) return;
  $("message").value = "";
  showMessage("Du", message);
  $("send").disabled = true;
  $("chat-status").textContent = "JAIne arbetar …";
  try {
    const result = await request("/v1/chat", { method: "POST", body: JSON.stringify({
      sessionId: session, message, context: { repositoryId: repository },
      expectedProvider: "copilot-2c8-grounded"
    }) });
    if (result.error) throw new Error(result.error);
    showMessage("JAIne", result.reply);
    $("chat-status").textContent = "";
  } catch (error) {
    $("chat-status").textContent = error.message;
  } finally { $("send").disabled = false; }
});

if (!token) {
  $("login").disabled = true;
  $("connect").disabled = true;
  $("login-status").textContent = "Öppna länken som JAIne skrev ut vid start.";
}
