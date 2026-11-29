# JAIne-agentdistribution (macOS ARM64)

Den här katalogen innehåller Rust-agenten och den låsta modelM8-releasen, inklusive dess
Node.js-runtime. Pluginet för Modeling Tool, Ollama och autentiseringsuppgifter ingår inte.
Vid start av den medföljande modelM8 kontrollerar agenten manifestets plattform, STDIO-stöd
och en av manifestets exakta JAIne-versioner. Manifestets testade JAIne-revisioner är
spårbarhetsinformation och jämförs inte med agentens revision.

- `bin/jaine-agent` — agentens körbara fil
- `bin/.env.example` — exempelkonfiguration
- `modelm8/bin/modelm8` — startkommando för modelM8
- `modelm8.lock.json` — modelM8-release och verifierad arkivchecksumma

Kör `bin/jaine-agent setup` i en betrodd terminal för att skapa användarkonfigurationen.
Välj medföljande modelM8, ange 2c8-backendens URL och API-nyckel (inmatningen döljs),
och välj Ollama-modell. Flödet genererar `AGENT_TOKEN`; ange samma token i klienten/pluginet
genom att läsa den privata konfigurationsfilen. Ollama och modellen installeras separat.
För en befintlig modelM8-server kan HTTP väljas i stället. Setup verifierar inte anslutningen.

För manuell konfiguration är HTTP fortsatt standard. `MODELM8_TRANSPORT=bundled` väljer
den medföljande processen, och `TWO_C8_BASE_URL`, `TWO_C8_API_KEY` och `AGENT_TOKEN`
behöver anges. Agenten hittar launchern relativt sin egen körbara fil;
`MODELM8_COMMAND` används inte i detta läge. Se `bin/.env.example`. Agenten
läser endast den första `.env` som finns: i arbetskatalogen, bredvid agentens körbara fil
eller sist i `~/Library/Application Support/JAIne/Config/.env`. Filerna slås inte ihop.
Miljövariabler har företräde. Setup varnar om en fil med högre prioritet finns, men
ersätter aldrig en befintlig användarfil. En oläsbar eller ogiltig fil stoppar starten.
Använd en betrodd arbetskatalog och skydda befintliga överordnade kataloger. Nya
konfigurationskataloger skapas med högst `0700` och filen med högst `0600`.

Som standard är sessioner bara i minnet. Med uttryckligt `JAINE_PERSIST_SESSIONS=true`
sparas de i klartext under `~/Library/Application Support/JAIne/Data/sessions/` med
privata filbehörigheter. En enda agent får använda lagret åt gången. Stoppa agenten
och radera katalogen för att ta bort lagrade sessioner; även säkerhetskopior kan
innehålla texten. Se agentens README för TTL, felhantering och begränsningar.
Inkludera aldrig en ifylld `.env` eller autentiseringsuppgifter när distributionen delas.

Starta `bin/jaine-agent` efter konfigurationen. Hela katalogen kan flyttas utan att ändra
konfigurationen för modelM8. Ollama och en lämplig modell krävs om inte
`USE_LLM=false`. Detta är ett preliminärt agentpaket, inte en komplett JAIne-installation.
