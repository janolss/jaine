# JAIne — detaljerad plan för minimal PoC

> **Mål:** Bevisa kedjan *MT-flik → HTTP → agent → modelM8 → 2c8* med minsta möjliga yta.  
> **Icke-mål:** produktions-UI, streaming, multi-user, IMS-automation, WebView.  
> **Förutsättning:** modelM8 ≥ 1.4.0 tillgänglig lokalt; sandbox-repo i 2c8; Extension Framework-deps för er MT-version.

---

## 0. Definition of done (PoC klar när)

Alla punkter måste vara sanna:

1. **JAIne-flik** syns i Modeling Tool (meny eller action → flik öppnas).
2. Användaren kan skriva en fråga och få **text-svar** i fliken.
3. Svaret bygger på minst **ett riktigt modelM8-anrop** (t.ex. `list_repositories` eller `describe_process`) — inte mockad LLM-hallucination utan tool.
4. Agenten tar emot `repositoryId` (hårdkodad OK i steg A–B; från MT i steg C).
5. HTTP går **off EDT** (UI fryser inte under anrop).
6. Fel från agent/modelM8 visas som läsbar text i fliken (inte tyst fail).
7. README i detta repo beskriver hur man startar agent + installerar plugin-jar i `ext/`.

**Valfritt stretch (inte krav för “PoC klar”):** en write-smoke (`update_titles` på testsymbol) i sandbox med write-scope låst.

---

## 1. PoC-scope vs senare

```mermaid
flowchart TB
  subgraph In["PoC IN"]
    P1[Swing-flik JAIne]
    P2[POST /v1/chat synkront]
    P3[modelM8 consume-tool]
    P4[Lokal agent + lokal modelM8]
  end
  subgraph Out["PoC OUT"]
    O1[WebView / React]
    O2[SSE streaming]
    O3[Full tool-policy / IMS]
    O4[EF store-skrivningar]
  end
```

| Ingår | Ingår inte |
|---|---|
| En flik, chat-historik, Skicka | Avbryt/stream (nice-to-have) |
| Agent stub → MCP tools | Sofistikerad agent-ram (LangGraph m.m. om det bromsar) |
| Consume-first | Masskriv / propose/apply-kedjor |
| `.env` lokalt | CI, Docker, remote git |

---

## 2. Föreslagen mappstruktur (när kod tillkommer)

```
jaine/
├── README.md
├── docs/
│   ├── skiss.md
│   └── POC-PLAN.md          ← denna fil
├── plugin/                  ← OSGi/Maven Extension Framework
│   ├── pom.xml
│   └── src/main/java/.../jaine/
└── agent/                   ← Node (eller Python) HTTP + MCP
    ├── package.json
    ├── src/
    └── .env.example
```

**Rekommenderad agent-stack för PoC:** Node/TypeScript + enkel HTTP (`http`/`express`/`hono`) + MCP-klient mot modelM8 (stdio eller HTTP transport). Håll LLM valfri i steg A (fast tool-svar utan LLM först).

---

## 3. Fasindelning

### Fas 0 — Förutsättningar (0,5–1 dag)

| # | Aktivitet | Klart när |
|---|---|---|
| 0.1 | Bekräfta MT-version + hämta Extension Framework-deps (Maven `install-file`) | `mvn` kan bygga hello-bundle |
| 0.2 | modelM8 kör lokalt; `list_repositories` funkar med API-key | Manuell smoke OK |
| 0.3 | Sandbox-repo-namn + `repositoryId` noterat i `docs/poc-notes.local.md` (gitignored) eller `.env` | ID finns |
| 0.4 | Bestäm agent-port (default **8787**) och agent-token (dev) | Dokumenterat i `.env.example` |

**Stopp:** Om EF-deps/MT-version är oklart — lös innan plugin-UI.

---

### Fas A — Agent utan LLM (1 dag)

**Syfte:** Stabil HTTP-yta + bevis att modelM8 nås.

```mermaid
sequenceDiagram
  participant C as curl / plugin
  participant A as JAIne agent
  participant M as modelM8

  C->>A: POST /v1/chat {message, context.repositoryId}
  A->>M: call list_repositories (eller find_models)
  M-->>A: result
  A-->>C: { reply: "…formaterad text…", toolsUsed: [...] }
```

| # | Aktivitet | Klart när |
|---|---|---|
| A.1 | `agent/`: `GET /health` → `{ ok: true }` | curl 200 |
| A.2 | `POST /v1/chat` enligt [skiss §5](skiss.md) | Validerar JSON |
| A.3 | Utan LLM: om message innehåller “list” / alltid → anropa `list_repositories` via MCP | `toolsUsed` non-empty |
| A.4 | Formatera kort text-svar till `reply` | Läsbart i terminal |
| A.5 | Bearer-check (enkel shared secret) | 401 utan token |
| A.6 | Timeout mot MCP (t.ex. 60 s) + 503 vid fel | Fel i `error` / HTTP |

**DoD Fas A:** `curl -H "Authorization: Bearer …" -d '{…}' localhost:8787/v1/chat` returnerar repo-lista från riktig 2c8.

**Ingen plugin krävs för att stänga Fas A.**

---

### Fas B — Plugin hello + HTTP (1–2 dagar)

**Syfte:** Flik i MT som anropar agenten.

| # | Aktivitet | Klart när |
|---|---|---|
| B.1 | Maven OSGi-bundle `se.…jaine` / symbolic name `jaine` | `mvn package` → jar |
| B.2 | Installera jar i MT `ext/`; bundle startar | Inga resolve-fel i logg |
| B.3 | OSGi `Sidebar` → vänsterpanel JAIne | Panel synlig (ersätter flik/Tools-meny) |
| B.4 | UI: historik + input + Skicka | Layout OK |
| B.5 | HTTP-klient (Java 11+ `HttpClient`) mot agent; **off EDT** | UI responsiv |
| B.6 | Hårdkodad `repositoryId` + agent URL/token i plugin-config (fil eller system props) | Första lyckade chat-svar i fliken |
| B.7 | Visa `reply` + vid fel `error`/HTTP-kod | Användaren förstår fail |

**DoD Fas B:** Från MT: fråga → svar som innehåller data från modelM8 (samma som curl i A).

```mermaid
flowchart LR
  MT[JAIne flik] -->|Bearer + JSON| Agent
  Agent -->|MCP| modelM8
  modelM8 --> API[2c8]
```

---

### Fas C — Kontext från MT (0,5–1 dag)

| # | Aktivitet | Klart när |
|---|---|---|
| C.1 | Läs öppet repository UUID/namn från Extension Framework | Header visar rätt repo |
| C.2 | Om modell öppen: skicka `modelId` / titel | Context ifylld |
| C.3 | Ta bort hårdkodad repoId (fallback kvar om kontext saknas + tydligt fel) | Inget tyst fel-repo |

**DoD Fas C:** Byt workspace → nya anrop använder nya `repositoryId`.

---

### Fas D — En “riktig” consume-fråga (0,5 dag)

| # | Aktivitet | Klart när |
|---|---|---|
| D.1 | Agent: enkel routing eller minimal LLM som får **endast** consume-tools (`find_models`, `describe_process`, …) | Tool call syns i logg |
| D.2 | Fråga: “Beskriv modellen &lt;titel&gt;” med `modelId` i context | Begripligt `describe_process`-svar i fliken |

**LLM:** Om LLM bromsar PoC — behåll regelbaserad router (“describe” → `describe_process`) och markera LLM som stretch.

---

### Fas E — Hardening lite (0,5 dag)

| # | Aktivitet |
|---|---|
| E.1 | Max body-size / max reply-längd i fliken |
| E.2 | SessionId: behåll historik lokalt i fliken (agent behöver inte persist) |
| E.3 | Dokumentera startordning i README: modelM8 → agent → MT |
| E.4 | `.env.example` utan hemligheter |

**Stretch E.5:** Write-smoke i sandbox — endast efter explicit bekräftelse i chatten (“skriv …”); `get_write_scope` först.

---

## 4. API-kontrakt (PoC-låst)

### Request

```ts
type ChatRequest = {
  sessionId?: string;
  message: string;           // required, max ~8k chars
  context: {
    repositoryId: string;    // required in PoC
    repositoryName?: string;
    modelId?: string;
    modelTitle?: string;
    languageId?: string;
  };
};
```

### Response

```ts
type ChatResponse = {
  sessionId: string;
  reply: string;
  toolsUsed: string[];
  error: string | null;
};
```

Inga breaking fields under PoC utan att uppdatera denna fil.

---

## 5. Konfiguration

### Agent `.env.example`

```bash
PORT=8787
AGENT_TOKEN=dev-change-me
# modelM8 Streamable HTTP (lokal PoC)
MODELM8_TRANSPORT=http
MODELM8_URL=http://127.0.0.1:3028/mcp
# TWO_C8_* sätts i modelM8-miljön, inte i JAIne-agenten
```

### Plugin (förslag)

```
jaine.agent.baseUrl=http://127.0.0.1:8787
jaine.agent.token=dev-change-me
# optional fallback:
jaine.context.repositoryId=
```

---

## 6. Testplan (manuell)

| # | Steg | Förväntat |
|---|---|---|
| T1 | `GET /health` | 200 |
| T2 | `POST /v1/chat` utan token | 401 |
| T3 | chat “lista repon” | `toolsUsed` innehåller list-tool; reply har namn |
| T4 | Öppna JAIne i MT, samma fråga | Samma typ av svar i UI |
| T5 | Stoppa agent, Skicka | Tydligt fel i fliken |
| T6 | Fel `repositoryId` | Begripligt fel, ingen skrivning |

---

## 7. Risker specifika för PoC

| Risk | Plan |
|---|---|
| EF `Page`/action API oklart för versionen | Fas 0 spike: minimal blank page innan chat |
| MCP från Node mot lokal modelM8 struligt | Börja med modelM8 HTTP-transport om stdio krånglar |
| EDT-låsning | Endast UI-uppdatering på EDT efter `CompletableFuture` |
| Scope creep (IMS, propose) | Avvisa tills DoD §0 är grön |

---

## 8. Tidsuppskattning (kalender)

| Fas | Ordning | Rough |
|---|---|---|
| 0 | Förutsättningar | 0,5–1 d |
| A | Agent | 1 d |
| B | Plugin + HTTP | 1–2 d |
| C | Kontext | 0,5–1 d |
| D | Consume-fråga | 0,5 d |
| E | Hardening/docs | 0,5 d |
| **Summa** | | **~4–6 arbetsdagar** |

---

## 9. Beslut logg (fyll i under PoC)

| Datum | Beslut |
|---|---|
| 2026-11-26 | Separat repo `jaine`; inte inuti modelM8 |
| 2026-11-26 | PoC = Swing + synkron HTTP + modelM8 consume-first |
| 2026-11-26 | Fas 0: MT-mål **2026.1.12** + EF **ExtensionFrameworkMaven 2026.1.1**; modelM8 HTTP `http://127.0.0.1:3028/mcp`; agent-port **8787**; PoC-repo **loop4_TechSeed-IMS** |
| | |

---

## 10. Nästa konkreta kodsteg (när ni startar)

1. Fas 0.2–0.3 (modelM8 + sandbox-ID).  
2. Scaffold `agent/` med `/health` + `/v1/chat` stub.  
3. Koppla MCP `list_repositories`.  
4. EF hello-page + HTTP i Fas B.

*Uppdatera denna plan när DoD eller kontrakt ändras.*
