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
- JAIne använder modelM8 (≥ 1.4.0 rekommenderat), antingen som extern server eller som lokal STDIO-process. modelM8 installeras separat.
- Plugin skriver inte modeller via Extension Framework `store` i PoC — all modell-I/O via modelM8.

## Status

Rust-agenten är JAIne:s agent. Se [agent-rs/README.md](agent-rs/README.md) för konfiguration.
En lokalt byggd agentdistribution kan valfritt innehålla den egenbyggda plugin-JAR:en;
se [agent-rs/README.md](agent-rs/README.md#valfritt-med-egenbyggt-plugin). Det är inte
automatisk installation, och CI-distributionen innehåller inte pluginet.

### Startordning (PoC)

1. modelM8 på `http://127.0.0.1:3028/mcp`  
2. Ollama på `http://localhost:11434`  
3. Agent: `cd agent-rs && cargo run --release`
4. Starta Modeling Tool och **öppna det repo** du vill arbeta i  
5. Kopiera plugin-jar till `ext/` (se nedan) — **efter** steg 4  

Rust 1.98.1 eller senare krävs. Se [agent-rs/README.md](agent-rs/README.md) för konfiguration och sökordning för `.env`. Kontrollera att agentens `AGENT_TOKEN` matchar pluginens token. Kör bara en agent på port 8787 åt gången.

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

Pluginet hämtar aktivt repos namn och UUID från 2c8, och stoppar förfrågan om inget giltigt repo är öppet. Vid repo- eller workspacebyte startas en ny chattsession. `jaine.properties` / system properties `jaine.agent.*` används för agentadress och token, inte för repoval. modelM8 måste vara ansluten till en server där samma repo finns; aktivt workspace innebär inte nödvändigtvis att osparade ändringar syns i modelM8.

Pluginets repokontexttest kan köras från reproten efter bygget:

```bash
mkdir -p plugin/target/test-classes
javac --release 21 --add-modules jdk.httpserver -cp "plugin/target/classes:$HOME/.m2/repository/se/conciliate/ExtensionFrameworkMaven/2026.1.1/ExtensionFrameworkMaven-2026.1.1.jar" -d plugin/target/test-classes plugin/src/test/java/se/jaine/RepositoryContextTest.java
java -Djava.awt.headless=true --add-modules jdk.httpserver -cp "plugin/target/test-classes:plugin/target/classes:$HOME/.m2/repository/se/conciliate/ExtensionFrameworkMaven/2026.1.1/ExtensionFrameworkMaven-2026.1.1.jar" se.jaine.RepositoryContextTest
```

### Agent-smoke

```bash
curl -s http://127.0.0.1:8787/health
curl -s -H "Authorization: Bearer dev-change-me" -H "Content-Type: application/json" \
  -d '{"message":"lista repon","context":{"repositoryId":"46771adc-9ad0-4732-bad5-168514e2a53b"}}' \
  http://127.0.0.1:8787/v1/chat
```
