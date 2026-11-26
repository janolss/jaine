# Skiss: JAIne — agent-flik i 2c8 Modeling Tool

> **Produktnamn:** **JAIne** (plugin + agent-host).  
> **Syfte:** En MT-plugin öppnar en enkel Swing-flik (chat) som pratar HTTP med en AI-agent. Agenten använder **modelM8** mot 2c8 Open API.  
> **Scope:** det “lätta” spåret — inte inbäddad web-app / Cursor-klon.  
> **Status:** konceptskiss (2026-11-26). Detaljerad PoC: [POC-PLAN.md](POC-PLAN.md).

---

## 1. Målbild

Användaren arbetar i Modeling Tool, öppnar fliken **JAIne**, skriver en fråga (t.ex. “Beskriv den öppna processen” / “Lägg till aktivitet X”), och får svar. Agenten läser/skriver i **samma repo** via modelM8.

| Komponent | Ansvar |
|---|---|
| **JAIne plugin (EF)** | Flik/UI, skicka kontext + chatmeddelanden, visa svar |
| **JAIne agent** | LLM + verktygsloop, anropar modelM8 |
| **modelM8** | MCP → 2c8 Open API (write-scope, metodik, propose/apply, …) |
| **2c8 backend** | Källa till sanning för modeller |

Plugin skriver **inte** direkt till modeller via Extension Framework `store` i v1 — all modell-I/O går via modelM8.

---

## 2. Övergripande arkitektur

```mermaid
flowchart LR
  subgraph MT["2c8 Modeling Tool"]
    UI["JAIne-flik<br/>Swing chat"]
    Ctx["Kontext<br/>repo / modell / språk"]
  end

  subgraph AgentHost["JAIne agent (URL)"]
    API["HTTP chat API"]
    Loop["LLM + tool loop"]
  end

  subgraph MCP["modelM8"]
    Tools["MCP tools"]
  end

  Backend["2c8 MT backend<br/>Open API"]

  UI --> Ctx
  UI -->|"POST /v1/chat<br/>+ kontext"| API
  API --> Loop
  Loop -->|"MCP"| Tools
  Tools -->|"REST + API-key"| Backend
  Loop -->|"svar / progress"| API
  API -->|"JSON"| UI
```

---

## 3. Sekvens — en användarfråga

```mermaid
sequenceDiagram
  actor User as Användare
  participant Tab as JAIne-flik
  participant Agent as JAIne agent
  participant M8 as modelM8
  participant API as 2c8 Open API

  User->>Tab: Öppnar JAIne / skriver fråga
  Tab->>Tab: Samla kontext (repoId, modelId, …)
  Tab->>Agent: POST /v1/chat {message, context, sessionId}
  Agent->>M8: tools/list + tools/call …
  M8->>API: GET/POST/PATCH …
  API-->>M8: JSON
  M8-->>Agent: tool result
  Note over Agent: Flera tool-rundor tills svar klart
  Agent-->>Tab: {reply, toolSummary?}
  Tab-->>User: Visa svar (+ ev. “öppna modell igen”)
```

---

## 4. Plugin-flik (UI — “lätt”)

Minimal Swing-yta:

- Rubrik **JAIne** + status (ansluten / fel)
- Textarea för historik (read-only)
- Input + knappar: **Skicka**, **Avbryt**, ev. **Ny session**
- Valfri read-only rad: aktuellt repo / modell (från MT)

```mermaid
flowchart TB
  subgraph Page["Page / Editor-flik: JAIne"]
    H["Header: repo + modell"]
    Log["Chat-historik JTextArea"]
    In["Input JTextField / JTextArea"]
    B["Skicka | Avbryt | Ny session"]
  end
  H --> Log --> In --> B
```

**Extension Framework-krokar (förväntat):**

- `Page` (eller `Editor` + `EditorFactory`) för fliken
- `ModelingAction` / meny: “Öppna JAIne”
- Kontext från `store` / öppet workspace (repo UUID, vald modell om tillgänglig)

Inget WebView i v1.

---

## 5. HTTP-kontrakt (skiss)

Base URL konfigureras i plugin (t.ex. `http://127.0.0.1:8787`).

### `POST /v1/chat`

```json
{
  "sessionId": "optional-uuid",
  "message": "Beskriv processen Sell managed service",
  "context": {
    "repositoryId": "…",
    "repositoryName": "loop4_TechSeed-IMS",
    "modelId": "…",
    "modelTitle": "…",
    "languageId": "…"
  }
}
```

### Svar (synkront, v1)

```json
{
  "sessionId": "…",
  "reply": "Processen har 7 aktiviteter …",
  "toolsUsed": ["find_models", "describe_process"],
  "error": null
}
```

**Senare (valfritt):** SSE/`streaming` för token- och tool-progress.

### Fel

| HTTP | Betydelse |
|---|---|
| 401 | Agent/API-auth saknas |
| 503 | modelM8 / 2c8 otillgänglig |
| 4xx | Ogiltig kontext / saknad repoId |

---

## 6. Agent ↔ modelM8

```mermaid
flowchart TB
  Chat["Chat request + context"] --> Prompt["System: 2c8 metodik + write-scope"]
  Prompt --> LLM["LLM"]
  LLM -->|tool call| M8["modelM8 MCP"]
  M8 -->|result| LLM
  LLM -->|klart| Reply["reply till JAIne-flik"]
```

**Policy (v1):**

- Write scope låst till `context.repositoryId` (samma regler som IMS-planer).
- Föredra consume-verktyg först; muterande verktyg endast när användaren uttryckligen ber om ändring.
- Plugin skickar kontext — agenten **gissar inte** repo.
- modelM8 instructions har företräde framför agent-prompten.

---

## 7. Deployment (PoC-läge)

```mermaid
flowchart LR
  subgraph Local["Lokal PoC"]
    MT1[MT + JAIne plugin] --> A1[JAIne agent localhost]
    A1 --> M1[modelM8]
    M1 --> B1[2c8 server]
  end
```

Auth: Bearer mot agent-URL; 2c8 API-key ligger **hos modelM8**, inte i chat-UI:t i klartext.

---

## 8. Medvetet utanför v1 / PoC

- Inbäddad React/Cursor-UI / WebView  
- Plugin som skriver modeller via Extension Framework parallellt med modelM8  
- Publiceringsprofiler / webbpublicering  
- Multi-tenant agent utan auth  
- Full IMS-körning från fliken utan bekräftelser  

Se [POC-PLAN.md](POC-PLAN.md) för vad som *ingår* i den minimala PoC:n.

---

## 9. Risker (kort)

| Risk | Mitigering |
|---|---|
| Agent skriver fel repo | Kräv `repositoryId` i context + modelM8 write-scope |
| Långa tool-loopar | Timeout + Avbryt i UI; max tool-rundor |
| MT UI-tråd blockeras | HTTP off EDT (`SwingWorker` / executor) |
| Hemligheter i plugin | Endast agent-token; 2c8-nyckel hos modelM8 |

---

*Ursprunglig skiss från modelM8-workspace; anpassad till JAIne-repo.*
