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
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  let session = null;
  let generation = 0;
  let pending = null;

  function reset() {
    generation += 1;
    if (pending) pending.abort();
    pending = null;
    session = null;
    conversation.replaceChildren();
    message.value = "";
    status.textContent = "";
    send.disabled = false;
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

  token.addEventListener("input", reset);
  repository.addEventListener("input", reset);
  newSession.addEventListener("click", reset);
  window.addEventListener("pagehide", () => {
    token.value = "";
    repository.value = "";
    reset();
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
    send.disabled = true;
    message.value = "";
    addTurn("Du", text);
    status.textContent = "Väntar på agenten …";
    try {
      const response = await fetch("/v1/chat", {
        method: "POST",
        headers: { "Authorization": `Bearer ${token.value}`, "Content-Type": "application/json" },
        body: JSON.stringify({ sessionId: currentSession, message: text, context: { repositoryId: repository.value } }),
        cache: "no-store",
        credentials: "omit",
        mode: "same-origin",
        redirect: "error",
        referrerPolicy: "no-referrer",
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
      status.textContent = "";
    } catch {
      controller.abort();
      if (current === generation) {
        status.textContent = "Svar kunde inte läsas. Utfallet kan vara okänt; en redan skickad begäran kan ha slutförts.";
      }
    } finally {
      if (current === generation) {
        pending = null;
        send.disabled = false;
      }
    }
  });
})();
