"use strict";

(() => {
  const token = document.getElementById("token");
  const repository = document.getElementById("repository");
  const message = document.getElementById("message");
  const form = document.getElementById("chat-form");
  const send = document.getElementById("send");
  const conversation = document.getElementById("conversation");
  const status = document.getElementById("status");
  const newSession = document.getElementById("new-session");
  const loadModels = document.getElementById("load-models");
  const models = document.getElementById("models");
  const selectModel = document.getElementById("select-model");
  const currentModel = document.getElementById("current-model");
  const modelStatus = document.getElementById("model-status");
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  let session = null;
  let generation = 0;
  let pending = null;
  let availableModels = new Set();
  let sessionReady = false;

  function controls() {
    send.disabled = Boolean(pending);
    loadModels.disabled = Boolean(pending) || !sessionReady;
    models.disabled = Boolean(pending) || availableModels.size === 0;
    selectModel.disabled = Boolean(pending) || availableModels.size === 0;
  }

  function reset() {
    generation += 1;
    if (pending) pending.abort();
    pending = null;
    session = null;
    sessionReady = false;
    availableModels = new Set();
    models.replaceChildren();
    currentModel.textContent = "Aktuell modell: okänd";
    modelStatus.textContent = "";
    conversation.replaceChildren();
    message.value = "";
    status.textContent = "";
    controls();
  }

  function addTurn(label, content) {
    const item = document.createElement("p");
    item.textContent = `${label}: ${content}`;
    conversation.appendChild(item);
  }

  async function readJson(response) {
    if (!response.body) throw new Error("empty response");
    const reader = response.body.getReader();
    const decoder = new TextDecoder("utf-8", { fatal: true });
    let bytes = 0;
    let text = "";
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        bytes += value.byteLength;
        if (bytes > 1024 * 1024) throw new Error("response too large");
        text += decoder.decode(value, { stream: true });
      }
      text += decoder.decode();
      return JSON.parse(text);
    } finally {
      reader.releaseLock();
    }
  }

  function api(path, options) {
    return fetch(path, {
      ...options,
      headers: { "Authorization": `Bearer ${token.value}`, "Content-Type": "application/json" },
      cache: "no-store",
      credentials: "omit",
      mode: "same-origin",
      redirect: "error",
      referrerPolicy: "no-referrer",
    });
  }

  async function readCurrentModel(id, signal) {
    const response = await api(`/v1/session/model?sessionId=${encodeURIComponent(id)}`, { signal });
    if (!response.ok) throw new Error("model lookup failed");
    const result = await readJson(response);
    if (result.sessionId !== id ||
        !(result.provider === null && result.model === null) &&
        !(result.provider === "ollama" && typeof result.model === "string" && result.model.length <= 512)) {
      throw new Error("invalid model response");
    }
    return result.model === null ? "Aktuell modell: ingen" : `Aktuell modell: ${result.model}`;
  }

  token.addEventListener("input", reset);
  repository.addEventListener("input", reset);
  newSession.addEventListener("click", reset);
  window.addEventListener("pagehide", () => {
    token.value = "";
    repository.value = "";
    reset();
  });
  loadModels.addEventListener("click", async () => {
    if (pending || !sessionReady) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    availableModels = new Set();
    models.replaceChildren();
    controls();
    modelStatus.textContent = "Hämtar modeller …";
    try {
      const response = await api("/v1/providers", { signal: controller.signal });
      if (!response.ok) throw new Error("provider lookup failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (!Array.isArray(result.providers)) throw new Error("invalid provider response");
      const provider = result.providers.find(item => item && item.id === "ollama");
      if (!provider || provider.status !== "reachable" || !Array.isArray(provider.models) ||
          provider.models.length > 1000 ||
          provider.models.some(name => typeof name !== "string" || !name || name.length > 512 || /[\u0000-\u001f\u007f]/.test(name))) {
        throw new Error("unavailable provider");
      }
      const current = await readCurrentModel(id, controller.signal);
      if (generationAtStart !== generation) return;
      availableModels = new Set(provider.models);
      for (const name of availableModels) {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        models.appendChild(option);
      }
      currentModel.textContent = current;
      modelStatus.textContent = availableModels.size ? "" : "Inga modeller är tillgängliga.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        currentModel.textContent = "Aktuell modell: okänd";
        modelStatus.textContent = "Modellerna eller sessionens modell kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  });
  selectModel.addEventListener("click", async () => {
    if (pending || !sessionReady || !availableModels.has(models.value)) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    controls();
    modelStatus.textContent = "Väljer modell …";
    try {
      let accepted = null;
      try {
        const response = await api("/v1/session/model", {
          method: "POST",
          body: JSON.stringify({ sessionId: id, provider: "ollama", model: models.value }),
          signal: controller.signal,
        });
        if (response.ok) accepted = true;
        else if (response.status < 500) accepted = false;
      } catch {
        // The server may have applied the selection before the response was lost.
      }
      if (generationAtStart !== generation) return;
      const current = await readCurrentModel(id, controller.signal);
      if (generationAtStart !== generation) return;
      currentModel.textContent = current;
      modelStatus.textContent = accepted === true ? "" : accepted === false
        ? "Valet avvisades. Den aktuella modellen har lästs om."
        : "Valets utfall var osäkert. Den aktuella modellen har lästs om.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        currentModel.textContent = "Aktuell modell: okänd";
        modelStatus.textContent = "Modellvalets utfall är okänt. Hämta modeller igen för att läsa aktuell modell.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  });
  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (pending) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      status.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    if (!token.value || !uuid.test(repository.value) || !message.value.trim()) {
      status.textContent = "Ange agenttoken, giltigt repository-UUID och ett meddelande.";
      return;
    }
    const current = generation;
    const text = message.value;
    session ??= crypto.randomUUID();
    const currentSession = session;
    const controller = new AbortController();
    pending = controller;
    controls();
    message.value = "";
    addTurn("Du", text);
    status.textContent = "Väntar på agenten …";
    try {
      const response = await api("/v1/chat", {
        method: "POST",
        body: JSON.stringify({ sessionId: currentSession, message: text, context: { repositoryId: repository.value } }),
        signal: controller.signal,
      });
      if (current !== generation) return;
      if (response.status === 401) {
        status.textContent = "Agenten avvisade token.";
        return;
      }
      if (response.status === 400 || response.status === 409) {
        status.textContent = "Agenten avvisade begäran eller sessionskontexten. Kontrollera inmatningen eller starta en ny session.";
        return;
      }
      if (!response.ok) throw new Error("request failed");
      const result = await readJson(response);
      if (result.sessionId !== currentSession || typeof result.reply !== "string" || result.error) {
        throw new Error("invalid response");
      }
      if (current !== generation) return;
      addTurn("JAIne", result.reply);
      sessionReady = true;
      status.textContent = "";
    } catch {
      controller.abort();
      if (current === generation) {
        status.textContent = "Svar kunde inte läsas. Utfallet kan vara okänt; en redan skickad begäran kan ha slutförts.";
      }
    } finally {
      if (current === generation) {
        pending = null;
        controls();
      }
    }
  });
})();
