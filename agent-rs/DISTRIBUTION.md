# JAIne-agentdistribution (macOS ARM64)

Den här katalogen innehåller Rust-agenten och den låsta modelM8-releasen, inklusive dess
Node.js-runtime. En lokalt byggd distribution kan valfritt även innehålla JAIne-pluginet
som `plugin/jaine.jar` och dess SHA-256 i `plugin/jaine.jar.sha256`. Den vanliga
CI-distributionen innehåller inte pluginet. Ollama och autentiseringsuppgifter ingår inte.
Vid start av den medföljande modelM8 kontrollerar agenten manifestets plattform, STDIO-stöd
och en av manifestets exakta JAIne-versioner. Manifestets testade JAIne-revisioner är
spårbarhetsinformation och jämförs inte med agentens revision.

- `bin/jaine-agent` — agentens körbara fil
- `bin/.env.example` — exempelkonfiguration
- `modelm8/bin/modelm8` — startkommando för modelM8
- `modelm8.lock.json` — modelM8-release och verifierad arkivchecksumma

HTTP är fortsatt standard. För att använda den medföljande modelM8-processen, ange
`MODELM8_TRANSPORT=bundled`. Agenten hittar launchern relativt sin egen körbara fil;
`MODELM8_COMMAND` används inte i detta läge. Ange även `TWO_C8_BASE_URL`, `TWO_C8_API_KEY` och en
egen `AGENT_TOKEN`. Se `bin/.env.example`; redan satta miljövariabler har företräde. Agenten
läser endast den första `.env` som finns: i arbetskatalogen, bredvid agentens körbara fil
eller sist i `~/Library/Application Support/JAIne/Config/.env`. Filerna slås inte ihop.
En oläsbar eller ogiltig fil stoppar starten. Använd en betrodd arbetskatalog.

För användarkonfiguration utanför distributionen kan filen skapas på macOS:

```bash
mkdir -p "$HOME/Library/Application Support/JAIne/Config"
umask 077
cp -n bin/.env.example "$HOME/Library/Application Support/JAIne/Config/.env"
```

Redigera sedan filen. En befintlig `.env` i arbetskatalogen eller bredvid binären har
fortfarande företräde. Agenten skapar inga användarkataloger automatiskt. Framtida
användardata är avsedda för `~/Library/Application Support/JAIne/Data/`; sessioner är
ännu bara i minnet. Inkludera aldrig en ifylld `.env` eller autentiseringsuppgifter när
distributionen delas.

Om `plugin/jaine.jar` finns, kontrollera först dess checksumma med
`(cd plugin && shasum -a 256 -c jaine.jar.sha256)` och installera den manuellt i den
kompatibla Modeling Tool-installationens `ext/`. En checksumma i samma paket är inte en
signatur och bevisar inte ursprung. Kontrollera pluginets agentadress och token mot agenten;
JAR-filen innehåller enbart standardkonfigurationen med utvecklingstoken `dev-change-me`,
inte en användares token. Konfigurera en egen token via systemegenskapen
`jaine.agent.token` och motsvarande `AGENT_TOKEN` hos agenten.

För server-repon kan Modeling Tool ta bort lokala JAR-filer vid repoöppning: öppna därför
repot först och kopiera därefter JAR-filen till rätt versions `ext/` medan repot är öppet.
Vid omstart eller repobyte kan kopieringen behöva upprepas. För permanent installation krävs
ett separat godkänt serverflöde; för lokala fil-repon kan `ext-local/` användas.
Katalogerna varierar med installation och version. Paketet installerar inte själv pluginet.

Starta `bin/jaine-agent` efter konfigurationen. Hela katalogen kan flyttas utan att ändra
konfigurationen för modelM8. Ollama och en lämplig modell krävs om inte
`USE_LLM=false`. Detta är ett preliminärt paket, inte en komplett JAIne-installation.
