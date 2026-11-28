# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

## Bygg och start

Rust 1.98.1 eller senare krävs.

Om Node-agenten redan har en konfigurerad `.env`, kopiera den först från reproten med `cp -n agent/.env agent-rs/.env`. Annars används exemplet nedan. Miljövariabler som redan är satta har företräde. Agenten läser `.env` i arbetskatalogen, annars bredvid den körbara filen; vid utvecklingsbyggen söks även i `agent-rs/`.

```bash
cd agent-rs
cp -n .env.example .env
cargo run --release
```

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

Testerna jämför rule-based-flödet, verktygsloop, reponamn, sessionshistorik, granskning, validering och fel mot kontrollerade tjänster. TTL-gränsen och maxantalet turer kontrolleras separat i båda implementationerna.

Kvarvarande skillnader: feltexter från JSON-validering och MCP-transport kan skilja sig; Rust avvisar ogiltiga verktygsargument i stället för att köra med tomma argument. Vid trunkering mitt i ett Unicode-tecken behåller Rust endast hela tecken. Rust accepterar även `0` och `no` som `USE_LLM=false`.

För ett läsprov av `find_models`, `describe_process` och `review_process_model` mot en startad, skrivskyddad modelM8 med åtkomst till minst en processmodell:

```bash
MODELM8_SMOKE_URL=http://127.0.0.1:3028/mcp cargo test live_modelm8_process_tools -- --ignored
```

## Status

Fas 1–4 är implementerade. Node-agenten behålls som referens och reserv; fas 5 är valfri. Se `PLAN-RUST-PORT.md` i reproten.
