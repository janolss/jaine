# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

## Bygg och start

Rust 1.98.1 eller senare krävs.

Miljövariabler som redan är satta har företräde. Agenten läser den första `.env` som finns: i arbetskatalogen, bredvid binären eller i `agent-rs/` för binärer byggda där.

```bash
cd agent-rs
cargo run --release
```

Om ingen konfiguration finns kan `cp -n .env.example .env` användas i `agent-rs/` för att skapa en.

Vid start visas lyssningsadress, modelM8 och Ollama-konfiguration. Loggnivån är `info` som standard och kan ändras med `RUST_LOG`, till exempel `RUST_LOG=warn`.

## Lokal modelM8-process

Standard är fortsatt Streamable HTTP via `MODELM8_URL`. För att i stället starta ett uppackat
modelM8-paket som en delad underprocess, ange till exempel i agentens `.env`:

```dotenv
MODELM8_TRANSPORT=stdio
MODELM8_COMMAND=/absolute/path/to/modelm8/bin/modelm8
TWO_C8_BASE_URL=https://example.com/mt-backend
TWO_C8_API_KEY=replace-me
```

Kommandot måste vara en absolut sökväg till en betrodd launcher. Agenten startar en process,
genomför MCP-handshake och hämtar verktyg och scheman från servern. Bara verktyg i JAIne:s
befintliga läspolicy exponeras till Ollama. Alla sessioner delar processen; anrop och initiering
begränsas av `MODELM8_TIMEOUT_MS`. I HTTP-läget används den befintliga statiska verktygslistan.

Processen får en begränsad miljö: `PATH`, `NODE_ENV`, `TWO_C8_BASE_URL`, `TWO_C8_API_KEY`,
`KNOWLEDGE_DIR` och modelM8:s `TWO_C8_ALLOW_*`/`TWO_C8_WRITE_*`-inställningar. Andra
agenthemligheter skickas inte vidare. Processens arbetskatalog är launcherns katalog, som därför
måste vara betrodd; modelM8 kan själv läsa en `.env` där. Fel vid start eller handshake stoppar
agenten. `/health` visar `modelm8ProcessConnected` för STDIO. Vid processfel rapporteras anropet
som misslyckat; ingen automatisk omstart eller upprepning av anrop sker ännu. Starta om agenten
för att återansluta. Vid normal avslutning via Ctrl-C eller SIGTERM stängs processen kontrollerat.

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
- modelM8 anropas via `rmcp`. HTTP använder en separat MCP-anslutning per verktygsanrop; STDIO återanvänder en gemensam process. `MODELM8_TIMEOUT_MS` begränsar hela anropet.

## Tester

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

För ett integrationstest mot ett uppackat modelM8-paket och en simulerad lokal 2c8-server:

```bash
JAINE_TEST_MODELM8_COMMAND=/absolute/path/to/modelm8/bin/modelm8 \
  cargo test packaged_modelm8_stdio_with_mock_backend -- --ignored
```

För ett läsprov av `find_models`, `describe_process` och `review_process_model` mot en startad, skrivskyddad modelM8 med åtkomst till minst en processmodell:

```bash
MODELM8_SMOKE_URL=http://127.0.0.1:3028/mcp cargo test live_modelm8_process_tools -- --ignored
```

## Status

Rust-agenten är standard. Se `PLAN-RUST-PORT.md` i reproten för den ursprungliga utvecklingsplanen.
