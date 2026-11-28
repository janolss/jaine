# JAIne

**JAIne** = 2c8 Modeling Tool-plugin + tunn agent-host. Enkel Swing-chattflik i MT som pratar HTTP med en AI-agent; agenten använder **modelM8** mot 2c8 Open API.

| | |
|---|---|
| **Plugin** | `plugin/` — Extension Framework (Java/OSGi), flik **JAIne** |
| **Agent** | `agent-rs/` — Rust-agent med HTTP `POST /v1/chat` + MCP-klient mot modelM8 |
| **Docs** | `docs/skiss.md`, `docs/POC-PLAN.md`, `docs/consume-tools.md` |
| **Git** | Lokalt repo (ingen remote ännu) |

## Läsordning

1. [docs/skiss.md](docs/skiss.md) — målbild och arkitektur  
2. [docs/POC-PLAN.md](docs/POC-PLAN.md) — minimal PoC, steg och definition of done  

## Relation till modelM8

- modelM8 bor i eget repo (`modelm8` / motsv.).  
- JAIne **beror på** en körande modelM8 (≥ 1.4.0 rekommenderat) men innehåller inte MCP-servern.  
- Plugin skriver inte modeller via Extension Framework `store` i PoC — all modell-I/O via modelM8.

## Status

Rust-agenten är standard. Node-agenten i `agent/` finns kvar som referens och reserv. Se [PLAN-RUST-PORT.md](PLAN-RUST-PORT.md).

### Startordning (PoC)

1. modelM8 på `http://127.0.0.1:3028/mcp`  
2. Ollama på `http://localhost:11434`  
3. Agent: `cd agent-rs && cp -n .env.example .env && cargo run --release`
4. Starta Modeling Tool och **öppna det repo** du vill arbeta i  
5. Kopiera plugin-jar till `ext/` (se nedan) — **efter** steg 4  

Rust 1.98.1 eller senare krävs. Vid byte från Node-agenten kan dess befintliga konfiguration återanvändas med `cp -n agent/.env agent-rs/.env` från reproten **innan** steg 3. Kontrollera att agentens `AGENT_TOKEN` matchar pluginens token. Kör bara en agent på port 8787 åt gången.

Reserv: `cd agent && npm install && npm start`.

### Plugin (MT) — PoC-install mot remote-repo

På server-repo (t.ex. `https://406olsson.2c8.com`) synkar MT `ext/` mot serverns **active plugins**. Egna jar-filer som inte finns i den listan **raderas** när repot öppnas. Därför:

1. Bygg: `cd plugin && ./scripts/build.sh`  
2. Öppna MT + önskat repo  
3. Kopiera jar **medan MT redan har repot öppet**:

```bash
cp plugin/target/jaine-0.1.0-SNAPSHOT.jar ~/.2conciliate/local/2026.1.12/ext/
```

4. Vänta ~2–4 s (Felix fileinstall).  
5. I MT: öppna vänsterpanel **JAIne** (samma rad som Träd/Listor — ingen Tools-meny).  

Vid byte av repo eller omstart av MT försvinner jar igen tills du upprepar steg 3–5.  
Långsiktigt: registrera/aktivera pluginen på MT-servern (Admin / plugin-katalog) så den ingår i active plugins.

Lokalt fil-repo (`isRemote=false`): jar kan ligga i `ext-local/` och kopieras in vid start.

Config: `jaine.properties` / system properties `jaine.agent.*`, `jaine.context.repositoryId`.

### Agent-smoke

```bash
curl -s http://127.0.0.1:8787/health
curl -s -H "Authorization: Bearer dev-change-me" -H "Content-Type: application/json" \
  -d '{"message":"lista repon","context":{"repositoryId":"46771adc-9ad0-4732-bad5-168514e2a53b"}}' \
  http://127.0.0.1:8787/v1/chat
```
