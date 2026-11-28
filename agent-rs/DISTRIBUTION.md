# JAIne-agentdistribution (macOS ARM64)

Den här katalogen innehåller Rust-agenten och den låsta modelM8-releasen, inklusive dess
Node.js-runtime. Pluginet för Modeling Tool, Ollama och autentiseringsuppgifter ingår inte.
Vid start av den medföljande modelM8 kontrollerar agenten manifestets plattform, STDIO-stöd
och exakta JAIne-version. Manifestets testade JAIne-revision är spårbarhetsinformation och
jämförs inte med agentens revision.

- `bin/jaine-agent` — agentens körbara fil
- `bin/.env.example` — exempelkonfiguration
- `modelm8/bin/modelm8` — startkommando för modelM8
- `modelm8.lock.json` — modelM8-release och verifierad arkivchecksumma

HTTP är fortsatt standard. För att använda den medföljande modelM8-processen, ange
`MODELM8_TRANSPORT=stdio` och sätt `MODELM8_COMMAND` till den **absoluta sökvägen** till
`modelm8/bin/modelm8` i denna katalog. Ange även `TWO_C8_BASE_URL`, `TWO_C8_API_KEY` och en
egen `AGENT_TOKEN`. Se `bin/.env.example`; redan satta miljövariabler har företräde. Agenten
läser den första `.env` som finns i arbetskatalogen eller bredvid agentens körbara fil.
Inkludera aldrig en ifylld `.env` eller autentiseringsuppgifter när distributionen delas.

Starta `bin/jaine-agent` efter konfigurationen. Katalogen kan flyttas, men uppdatera
`MODELM8_COMMAND` om dess absoluta sökväg ändras. Ollama och en lämplig modell krävs om inte
`USE_LLM=false`. Detta är ett preliminärt agentpaket, inte en komplett JAIne-installation.
