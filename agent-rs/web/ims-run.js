"use strict";

const $ = id => document.getElementById(id);
const params = new URLSearchParams(location.search);
const projectId = params.get("projectId");
let runId = params.get("runId");
const token = decodeURIComponent(location.hash.slice(1));
let run = null;
let cursor = 0;
let initialEventsLoaded = false;
let startedAt = Date.now();
let toastTimer;
let lastTool = null;
let waitingForModel = false;
let selectionToken = null;

$("back").href = `/simple/#${encodeURIComponent(token)}`;

async function request(path, options = {}) {
  const response = await fetch(path, {
    ...options,
    cache: "no-store",
    headers: {
      Authorization: `Bearer ${token}`,
      ...(options.body ? { "Content-Type": "application/json" } : {}),
      ...options.headers,
    },
  });
  const body = await response.json();
  if (!response.ok) {
    throw Object.assign(new Error(body.error || `HTTP ${response.status}`), { status: response.status, body });
  }
  return body;
}

function showError(error) {
  $("connection").textContent = `Kunde inte bekräfta körningens tillstånd: ${error.message}`;
  $("connection").className = "ims-error";
  $("state").textContent = run ? `${run.state} (inaktuell)` : "Ej ansluten";
  for (const id of ["stop", "resume", "fork", "approve", "request-changes"]) $(id).disabled = true;
}

function fieldText(value) {
  if (typeof value === "string") return value;
  if (value == null) return "";
  return JSON.stringify(value);
}

function render(snapshot) {
  if (!snapshot || !Number.isSafeInteger(snapshot.revision) || !Number.isSafeInteger(snapshot.eventSeq)) {
    throw new Error("Ogiltig körningsbild från servern");
  }
  run = snapshot;
  $("start").hidden = true;
  $("run").hidden = false;
  $("connection").textContent = `Bekräftad revision ${run.revision} · senast uppdaterad ${run.updatedAt || "okänd tid"}`;
  $("connection").className = "";
  $("state").textContent = run.state;
  $("step").textContent = fieldText(run.step) || "Agenten förbereder nästa steg";
  const active = ["queued", "running", "stopping", "reconciling"].includes(run.state);
  $("progress").hidden = !active;
  $("progress-detail").textContent = run.state === "stopping"
    ? "Avbrott begärt; ett redan skickat anrop kan fortfarande pågå."
    : `${fieldText(run.step) || "Arbete pågår"}${waitingForModel ? " · väntar på modellen" : ""} · ${Math.floor((Date.now() - startedAt) / 1000)} s${lastTool ? ` · senaste verktyg: ${lastTool}` : ""}`;
  $("stop").disabled = !["queued", "running", "waitingForDecision"].includes(run.state);
  $("resume").disabled = !["stopped", "blocked"].includes(run.state);
  $("fork").disabled = !run.lastCheckpoint || !["stopped", "blocked", "completed"].includes(run.state);
  $("stop-detail").textContent = run.stopInfo
    ? `Avbrott: ${fieldText(run.stopInfo)}. Redan utförda externa ändringar bevaras.`
    : run.unresolvedOperations?.length
      ? `${run.unresolvedOperations.length} skrivutfall återstår att stämma av innan arbetet får fortsätta.`
      : "";
  const decision = run.pendingDecision;
  $("decision-card").hidden = !decision;
  if (decision) {
    $("decision-detail").textContent = fieldText(decision.summary || decision.message || decision);
    $("decision-policy").textContent = fieldText(decision.policy || decision.scope || "");
    $("approve").disabled = $("request-changes").disabled = run.state !== "waitingForDecision";
  }
  const results = $("results");
  results.replaceChildren();
  for (const [label, items] of [["Käll- och arbetsartefakter", run.artifacts], ["Modeller", run.models]]) {
    const heading = document.createElement("h3");
    heading.textContent = label;
    results.append(heading);
    const list = document.createElement("ul");
    for (const item of items || []) {
      const li = document.createElement("li");
      li.textContent = typeof item === "object" && item !== null
        ? [item.name || item.title || item.artifactId || item.modelId, item.verificationStatus || item.status,
          Array.isArray(item.sourceIds) && item.sourceIds.length ? `källor: ${item.sourceIds.join(", ")}` : ""]
          .filter(Boolean).join(" · ") || fieldText(item)
        : fieldText(item);
      list.append(li);
    }
    if (!list.childElementCount) {
      const li = document.createElement("li");
      li.textContent = "Inga bekräftade resultat ännu";
      list.append(li);
    }
    results.append(list);
  }
}

function toast(event) {
  const level = event.kind === "run.failed" ? "error" : event.kind === "stop.confirmed" ? "info" : "success";
  const node = $("toast");
  node.className = `ims-toast ${level}`;
  node.textContent = event.kind === "stop.confirmed"
    ? `Avbrottet bekräftat. ${event.data?.unknownWrites ? "Skrivutfall behöver stämmas av." : "Inga okända skrivutfall."}`
    : fieldText(event.message) || (level === "error" ? "Körningen misslyckades" : "Körningen är klar");
  node.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { node.hidden = true; }, 7000);
}

function appendEvents(events, notify) {
  for (const event of events) {
    if (!Number.isSafeInteger(event.seq) || event.seq <= cursor) continue;
    const li = document.createElement("li");
    li.textContent = `${event.at || ""} · ${fieldText(event.message) || event.kind}`;
    $("events").append(li);
    cursor = event.seq;
    if (event.kind === "tool.started" || event.kind === "tool.completed") {
      lastTool = fieldText(event.data?.toolName || event.data?.name);
      waitingForModel = false;
    }
    if (event.kind === "provider.waiting") waitingForModel = true;
    if (notify && ["run.completed", "run.failed", "stop.confirmed"].includes(event.kind)) toast(event);
  }
}

async function refresh() {
  const snapshot = await request(`/v1/ims/runs/${encodeURIComponent(runId)}`);
  if (snapshot.projectId !== projectId) throw new Error("Körningen hör till ett annat projekt");
  render(snapshot);
  if (!initialEventsLoaded) {
    const baseline = snapshot.eventSeq;
    const history = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/events?after=0&limit=100`);
    for (const event of history.events || []) {
      appendEvents([event], event.seq > baseline);
    }
    cursor = Math.max(cursor, baseline);
    initialEventsLoaded = true;
    return;
  }
  const updates = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/events?after=${cursor}&limit=100`);
  if (updates.gap) {
    $("events").replaceChildren();
    initialEventsLoaded = false;
    await refresh();
    return;
  }
  appendEvents(updates.events || [], true);
}

async function command(name, extra = {}) {
  if (!run) return;
  const expectedRevision = run.revision;
  for (const id of ["stop", "resume", "fork", "approve", "request-changes"]) $(id).disabled = true;
  try {
    const next = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/commands`, {
      method: "POST",
      body: JSON.stringify({ command: name, idempotencyKey: crypto.randomUUID(), expectedRevision, ...extra }),
    });
    if (next.runId !== runId) {
      runId = next.runId;
      params.set("runId", runId);
      history.replaceState(null, "", `${location.pathname}?${params}#${encodeURIComponent(token)}`);
      $("events").replaceChildren();
      cursor = 0;
      initialEventsLoaded = false;
    }
    render(next);
    await refresh();
  } catch (error) {
    if (error.status === 409 && error.body?.run) {
      render(error.body.run);
      $("connection").textContent = "Körningen hade ändrats. Granska den nya revisionen innan du försöker igen.";
    } else {
      showError(error);
    }
  }
}

$("stop").onclick = () => {
  if (confirm("Avbryt stoppar nya skrivningar, men anrop som redan skickats till 2c8 kan ha utförts. Fortsätt?")) {
    command("stop");
  }
};
$("resume").onclick = () => command("resume");
$("fork").onclick = () => {
  const checkpoint = run?.lastCheckpoint;
  if (!checkpoint) return;
  if (confirm("Skapa en ny körning från kontrollpunkten? Tidigare historik och externa ändringar bevaras. Senare skrivningar kan kräva ett nytt isolerat målrepo.")) {
    command("forkFromCheckpoint", { checkpointId: checkpoint.checkpointId || checkpoint.id });
  }
};
$("approve").onclick = () => command("approve", { decisionId: run?.pendingDecision?.decisionId || run?.pendingDecision?.id });
$("request-changes").onclick = () => {
  const note = $("decision-note").value.trim();
  if (!note) { $("connection").textContent = "Beskriv vilken riktad ändring som behövs."; return; }
  command("requestChanges", { decisionId: run?.pendingDecision?.decisionId || run?.pendingDecision?.id, note });
};
$("pick").onclick = async () => {
  try {
    const picked = await request("/v1/system/pick-folder", { method: "POST" });
    if (picked.path && picked.selectionToken) {
      $("folder").value = picked.path;
      selectionToken = picked.selectionToken;
    }
  } catch (error) { showError(error); }
};
$("create").onclick = async () => {
  const missionText = $("mission").value.trim();
  if (!missionText || !selectionToken) { $("connection").textContent = "Ange uppdrag och välj källmapp."; return; }
  $("create").disabled = true;
  try {
    const manifest = await request("/v1/ims/source-manifests", {
      method: "POST", body: JSON.stringify({ projectId, missionText, selectionToken }),
    });
    const created = await request("/v1/ims/runs", {
      method: "POST",
      body: JSON.stringify({ projectId, sourceManifestId: manifest.manifestId, idempotencyKey: crypto.randomUUID() }),
    });
    runId = created.runId;
    params.set("runId", runId);
    history.replaceState(null, "", `${location.pathname}?${params}#${encodeURIComponent(token)}`);
    cursor = 0;
    initialEventsLoaded = false;
    render(created);
    await refresh();
  } catch (error) { showError(error); }
  finally { $("create").disabled = false; }
};

async function poll() {
  try { await refresh(); }
  catch (error) { showError(error); }
  setTimeout(poll, 3000);
}

if (!projectId || !token) {
  showError(new Error("Projekt-ID eller behörighet saknas i länken"));
} else if (runId) {
  poll();
} else {
  $("start").hidden = false;
  $("state").textContent = "Nytt uppdrag";
  $("connection").textContent = "Ange uppdrag och källor för en ny körning.";
  request(`/v1/ims/runs?projectId=${encodeURIComponent(projectId)}`).then(runs => {
    if (!Array.isArray(runs) || !runs.length) return;
    const heading = document.createElement("h3");
    heading.textContent = "Tidigare körningar";
    $("previous-runs").append(heading);
    for (const previous of runs) {
      const link = document.createElement("a");
      link.href = `/simple/ims-run?projectId=${encodeURIComponent(projectId)}&runId=${encodeURIComponent(previous.runId)}#${encodeURIComponent(token)}`;
      link.textContent = `${previous.step || "Körning"} · ${previous.state || "okänd status"}`;
      const line = document.createElement("p");
      line.append(link);
      $("previous-runs").append(line);
    }
  }).catch(showError);
}
