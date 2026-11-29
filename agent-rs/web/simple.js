"use strict";

const $ = id => document.getElementById(id);
const token = decodeURIComponent(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
let loggedIn = false;
let session = null;
let repository = null;
let models = [];
let providers = [];
let providerGeneration = 0;
let sessionProvider = null;
let sessionGeneration = 0;
let chatPending = false;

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

function resetSession() {
  sessionGeneration++;
  chatPending = false;
  session = null;
  sessionProvider = null;
  repository = null;
  $("message").disabled = true;
  $("send").disabled = true;
  $("open-workspace").disabled = true;
  $("conversation").replaceChildren();
  $("session-status").textContent = "";
  $("chat-status").textContent = "";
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
  $("models-status").textContent = "Hämtar tillgängliga modeller …";
  const provider = $("provider").value;
  const generation = providerGeneration;
  updateStart();
  try {
    const data = await request(`/v1/providers/${encodeURIComponent(provider)}/models`);
    if (generation !== providerGeneration) return;
    if (!Array.isArray(data.models) || !data.models.length) {
      throw new Error("Inga tillgängliga modeller hittades.");
    }
    models = data.models;
    select.replaceChildren();
    for (const model of data.models) select.add(new Option(model.name, model.id));
    select.value = data.models[0].id;
    select.disabled = false;
    showModelDetails();
    $("models-status").textContent = `${data.models.length} modeller tillgängliga.`;
  } catch (error) {
    if (generation !== providerGeneration) return;
    select.replaceChildren(new Option("Inga modeller hämtade", ""));
    $("models-status").textContent = error.message;
    $("retry-models").hidden = false;
  }
  updateStart();
}

$("retry-models").addEventListener("click", loadModels);
$("model").addEventListener("change", () => { showModelDetails(); updateStart(); });

async function selectProvider() {
  providerGeneration++;
  resetSession();
  loggedIn = false;
  models = [];
  showModelDetails();
  $("model").disabled = true;
  $("model").replaceChildren(new Option("Välj eller logga in på provider", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "";
  const provider = providers.find(item => item.id === $("provider").value);
  const generation = providerGeneration;
  $("login").disabled = !provider || !provider.enabled || !provider.requiresLogin;
  $("login-status").textContent = provider?.requiresLogin ? "Logga in för att hämta modeller." : "";
  if (provider?.enabled && provider.requiresLogin) {
    try {
      const status = await request(`/v1/providers/${encodeURIComponent(provider.id)}/login`);
      if (generation !== providerGeneration) return;
      if (status.status === "ready") {
        loggedIn = true;
        $("login").disabled = true;
        $("login-status").textContent = "Inloggad.";
        await loadModels();
      } else if (status.status === "pending") {
        $("login").disabled = true;
        $("login-status").textContent = "Inloggning pågår.";
        await waitForLogin(provider.id, generation);
      } else if (status.status === "failed") {
        $("login-status").textContent = status.error || "Inloggningen misslyckades.";
      }
    } catch (error) {
      if (generation !== providerGeneration) return;
      $("login-status").textContent = error.message;
      $("login").disabled = false;
    }
  }
  if (provider?.enabled && !provider.requiresLogin) {
    loggedIn = true;
    await loadModels();
  }
  updateStart();
}

$("provider").addEventListener("change", selectProvider);

async function loadProviders() {
  try {
    const data = await request("/v1/providers");
    if (!Array.isArray(data.providers)) throw new Error("Ogiltigt providersvar.");
    providers = data.providers.filter(provider => provider.enabled);
    if (!providers.length) throw new Error("Inga aktiva providers hittades.");
    $("provider").replaceChildren();
    for (const provider of providers) $("provider").add(new Option(provider.id, provider.id));
    $("provider").value = providers[0].id;
    $("provider").disabled = false;
    await selectProvider();
  } catch (error) {
    $("login-status").textContent = error.message;
  }
}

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

async function waitForLogin(provider, generation) {
  for (let attempt = 0; attempt < 300; attempt++) {
    await new Promise(resolve => setTimeout(resolve, 1500));
    const result = await request(`/v1/providers/${encodeURIComponent(provider)}/login`);
    if (generation !== providerGeneration) return;
    if (result.status === "ready") {
      loggedIn = true;
      $("login-status").textContent = "Inloggad.";
      await loadModels();
      return;
    }
    if (result.status === "failed") throw new Error(result.error || "Inloggningen misslyckades.");
    if (result.status !== "pending") throw new Error("Ogiltig inloggningsstatus.");
  }
  throw new Error("Inloggningen tog för lång tid.");
}

$("login").addEventListener("click", async () => {
  $("login").disabled = true;
  $("login-status").textContent = "Slutför inloggningen i sidan som öppnas.";
  const provider = $("provider").value;
  const generation = providerGeneration;
  try {
    await request(`/v1/providers/${encodeURIComponent(provider)}/login`, { method: "POST" });
    await waitForLogin(provider, generation);
  } catch (error) {
    if (generation !== providerGeneration) return;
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

$("repository").addEventListener("change", () => { resetSession(); updateStart(); });
$("start").addEventListener("click", async () => {
  $("start").disabled = true;
  try {
    const selectedRepository = $("repository").value;
    const selectedProvider = $("provider").value;
    const selectedModel = $("model").value.trim();
    const generation = providerGeneration;
    const previousSessionGeneration = sessionGeneration;
    const result = await request("/v1/sessions", { method: "POST", body: JSON.stringify({
      repositoryId: selectedRepository, model: selectedModel,
      authMode: "server", provider: selectedProvider
    }) });
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value) {
      throw new Error("Repo eller provider ändrades; starta sessionen igen.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== selectedProvider || result.model !== selectedModel) {
      throw new Error("Ogiltigt sessionssvar från agenten.");
    }
    repository = selectedRepository;
    sessionGeneration++;
    session = result.sessionId;
    sessionProvider = result.provider;
    $("conversation").replaceChildren();
    $("session-status").textContent = `Chatt för ${$("repository").selectedOptions[0].textContent} är klar.`;
    $("message").disabled = false;
    $("send").disabled = false;
    $("open-workspace").disabled = false;
    $("message").focus();
  } catch (error) {
    $("session-status").textContent = error.message;
  } finally { updateStart(); }
});

$("open-workspace").addEventListener("click", () => {
  if (!session || !repository || !sessionProvider || chatPending) return;
  const handoff = { token, sessionId: session, repositoryId: repository, provider: sessionProvider };
  location.href = `/ui/#${encodeURIComponent(JSON.stringify(handoff))}`;
});

$("chat-form").addEventListener("submit", async event => {
  event.preventDefault();
  const message = $("message").value.trim();
  if (!session || !message || chatPending) return;
  const generation = sessionGeneration;
  const activeSession = session;
  const activeRepository = repository;
  const activeProvider = sessionProvider;
  $("message").value = "";
  showMessage("Du", message);
  $("send").disabled = true;
  $("open-workspace").disabled = true;
  chatPending = true;
  $("chat-status").textContent = "JAIne arbetar …";
  try {
    const result = await request("/v1/chat", { method: "POST", body: JSON.stringify({
      sessionId: activeSession, message, context: { repositoryId: activeRepository },
      expectedProvider: activeProvider
    }) });
    if (generation !== sessionGeneration) return;
    if (result.error) throw new Error(result.error);
    showMessage("JAIne", result.reply);
    $("chat-status").textContent = "";
  } catch (error) {
    if (generation !== sessionGeneration) return;
    $("chat-status").textContent = error.message;
  } finally {
    if (generation === sessionGeneration) {
      chatPending = false;
      $("send").disabled = false;
      $("open-workspace").disabled = false;
    }
  }
});

if (!token) {
  $("login").disabled = true;
  $("connect").disabled = true;
  $("login-status").textContent = "Öppna länken som JAIne skrev ut vid start.";
} else loadProviders();
