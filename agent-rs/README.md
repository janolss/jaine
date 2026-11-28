# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

## Bygg och start

Rust 1.98.1 eller senare krävs.

Miljövariabler som redan är satta har företräde. Agenten läser den första `.env` som finns: i arbetskatalogen, bredvid binären, i `agent-rs/` för binärer byggda där, eller i `agent/.env` i arbetskatalogen eller projektet. Den befintliga Node-konfigurationen kan därmed användas direkt.

```bash
cd agent-rs
cargo run --release
```

Om ingen konfiguration finns kan `cp -n .env.example .env` användas i `agent-rs/` för att skapa en.

Vid start visas lyssningsadress, modelM8 och Ollama-konfiguration. Loggnivån är `info` som standard och kan ändras med `RUST_LOG`, till exempel `RUST_LOG=warn`.

## Källstyrda svar

`SOURCE_GROUNDED=true` är standard. Ollama väljer fråga och objekt, men faktasvaret byggs av agenten från modelM8-resultat och visar repo och objekt. Första versionen stöder roller, processbeskrivningar, modellistor, roller i en modell och repolistor. Vid saknat eller tvetydigt underlag ber agenten om förtydligande; verktygsfel rapporteras i stället för att ersättas med ett LLM-svar. Rollsökning och genomsökning av modeller kan vara ofullständiga. Om modelM8 inte anger sökningens omfattning visas den som okänd.

Följdfrågor om ett verifierat objekt hämtar underlaget igen. Frågor om vad en tidigare roll gör i en process besvaras med rollens RACI-ansvar i den valda modellen. En enda matchande delträff kan väljas automatiskt; vid flera möjliga träffar efterfrågas UUID. Vid byte av repo återanvänds inte det tidigare objektet. För frågor om roller och processer krävs `USE_LLM=true`; med `USE_LLM=false` stöds bara enkla repolistor i källstyrt läge.

En namngiven rolls förekomst i en namngiven processmodell jämförs med exakta rollnamn i modellens returnerade underlag. En utebliven träff bevisar inte att rollen saknas i andra versioner eller i data som inte returnerats.

Dokumentfrågor och modellgranskningar stöds ännu inte i källstyrt läge. `SOURCE_GROUNDED=false` aktiverar den tidigare verktygsloopen, inklusive granskningar, men **garanterar inte** att svaren är baserade på 2c8.

## Kontrakt

- `GET /health` → `{"ok": true, ...}`
- `POST /v1/chat` (Bearer `AGENT_TOKEN`) → `{"sessionId","reply","toolsUsed","error"}`; 503 vid fel, 400 vid ogiltig request, 401 utan token
- Med `USE_LLM=true` krävs Ollama och den konfigurerade modellen. `/health` visar tillgängliga modeller eller ett anslutningsfel.
- Ogiltiga verktygsargument från Ollama ger ett tydligt fel i stället för att köras med tomma argument.
- modelM8 anropas via `rmcp` och Streamable HTTP, med en separat MCP-anslutning per verktygsanrop. `MODELM8_TIMEOUT_MS` begränsar hela anropet.

## Tester

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

Paritet mot Node-referensen (från reproten; kräver Node-agentens installerade beroenden):

```bash
npm --prefix agent run build
cargo build --locked --manifest-path agent-rs/Cargo.toml
node --test agent-rs/tests/parity.mjs
```

Testerna jämför det tidigare läget (`SOURCE_GROUNDED=false`) med Node-agentens rule-based-flöde, verktygsloop, reponamn, sessionshistorik, granskning, validering och fel mot kontrollerade tjänster. TTL-gränsen och maxantalet turer kontrolleras separat i båda implementationerna.

Kvarvarande skillnader: feltexter från JSON-validering och MCP-transport kan skilja sig; Rust avvisar ogiltiga verktygsargument i stället för att köra med tomma argument. Vid trunkering mitt i ett Unicode-tecken behåller Rust endast hela tecken. Rust accepterar även `0` och `no` som `USE_LLM=false`.

För ett läsprov av `find_models`, `describe_process` och `review_process_model` mot en startad, skrivskyddad modelM8 med åtkomst till minst en processmodell:

```bash
MODELM8_SMOKE_URL=http://127.0.0.1:3028/mcp cargo test live_modelm8_process_tools -- --ignored
```

## Status

Fas 1–4 är implementerade. Node-agenten behålls som referens och reserv; fas 5 är valfri. Se `PLAN-RUST-PORT.md` i reproten.
