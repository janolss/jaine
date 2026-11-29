# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

## Bygg och start

Rust 1.98.1 eller senare krävs.

Miljövariabler som redan är satta har företräde. Agenten läser endast den första `.env` som
finns: i arbetskatalogen, bredvid binären, i `agent-rs/` för binärer byggda där, eller sist i
användarens konfigurationskatalog nedan. Filerna slås inte ihop. En oläsbar eller ogiltig fil
stoppar starten; agenten faller inte vidare till nästa.

## Installations- och användarkataloger

Installationsfilerna ligger i agentdistributionen; den medföljande modelM8 hittas relativt
agentens binär och dess launcher ansvarar för sin Node-runtime. Konfiguration och framtida
användardata hålls separata från installationen:

- macOS: `~/Library/Application Support/JAIne/Config/.env` och `~/Library/Application Support/JAIne/Data/`.
- Linux: `${XDG_CONFIG_HOME:-~/.config}/jaine/.env` och `${XDG_DATA_HOME:-~/.local/share}/jaine/`.
  Relativa eller tomma XDG-värden ignoreras.
- Windows: `%APPDATA%\JAIne\.env` och `%LOCALAPPDATA%\JAIne\`.

Endast absoluta miljösökvägar används. Om en relevant hem- eller OS-katalog saknas hoppas den
konfigurationsplatsen över; befintlig konfiguration och miljövariabler fungerar fortfarande.
Agenten skapar inte katalogerna automatiskt och skriver ännu ingen användardata dit:
sessioner ligger bara i minnet. Inga filer migreras eller kopieras automatiskt. Lägg själv
`.env` i konfigurationskatalogen med lämpliga ägarbehörigheter, till exempel från `agent-rs/`
på macOS:

```bash
mkdir -p "$HOME/Library/Application Support/JAIne/Config"
umask 077
cp -n .env.example "$HOME/Library/Application Support/JAIne/Config/.env"
```

En äldre `.env` i en katalog med högre prioritet fortsätter att användas även om
användarkonfigurationen finns. Se till att startens arbetskatalog är betrodd eftersom dess
`.env` har högst filprioritet. Hantering av cache, loggar, beständiga sessioner och
installationsprogram ingår inte ännu. Distributionen stöds för närvarande bara på macOS ARM64;
katalogkonventionerna i sig innebär inte att kompletta paket för andra OS finns.

```bash
cd agent-rs
cargo run --release
```

Om ingen konfiguration finns kan `cp -n .env.example .env` användas i `agent-rs/` för att skapa en.

Vid start visas lyssningsadress, modelM8 och Ollama-konfiguration. Loggnivån är `info` som standard och kan ändras med `RUST_LOG`, till exempel `RUST_LOG=warn`.

## Lokal modelM8-process

Standard är fortsatt Streamable HTTP via `MODELM8_URL`. I en agentdistribution används den
medföljande modelM8-processen med:

```dotenv
MODELM8_TRANSPORT=bundled
TWO_C8_BASE_URL=https://example.com/mt-backend
TWO_C8_API_KEY=replace-me
```

Agenten hittar launchern relativt den egna körbara filen, oberoende av arbetskatalog och
installationens sökväg. `MODELM8_COMMAND` ignoreras i paketläget. En saknad launcher ger
ett konfigurationsfel och ingen fallback till HTTP.

För ett separat uppackat modelM8-paket som delad underprocess, ange i stället:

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
agenten. `/health` visar `modelm8ProcessConnected` och `modelm8Process` för STDIO. Den senare
innehåller `state`, `restartAttempts` och senaste process- eller återstartsfelkod i `lastError`, utan
autentiseringsuppgifter. Felkoden finns kvar även efter en lyckad återstart. Tillstånden är
`running`, `disconnected`, `restarting`, `failed` och `stopped`.
Exempel på felkoder är `process_exited`, `transport_closed`, `restart_spawn_failed`,
`restart_initialization_failed`, `restart_timeout` och `cleanup_failed`.

Om processen eller anslutningen försvinner görs högst tre återstartsförsök med 1, 2 respektive
4 sekunders fördröjning. Även en process som startar men kraschar igen räknas mot gränsen;
efter minst 60 sekunders stabil drift börjar en ny felserie med en ny försöksbudget. När gränsen
nås krävs omstart av agenten. Verktyg och scheman hämtas på nytt efter varje omstart. Ett avbrutet
verktygsanrop rapporteras som misslyckat och upprepas aldrig automatiskt; dess eventuella
bieffekter kan vara okända. Nya anrop under återstarten misslyckas direkt. Vid normal avslutning
via Ctrl-C eller SIGTERM avbryts pågående återstart och processen stängs kontrollerat.

## Låst modelM8-release i CI

`modelm8.lock.json` låser release, plattform och SHA-256 för modelM8. CI hämtar paketet
från GitHub, kontrollerar arkivet mot den incheckade checksumman **innan** det packas upp och
kontrollerar sedan manifestets namn, version, releasetagg och målplattform samt att STDIO-stöd
anges före användning. Version, tagg och plattform jämförs med låsfilen. Saknade eller felaktiga
uppgifter avbryter bygget. CI kör även
integrationstestet nedan mot paketet. Checksumman är tillitsankaret; den verifierar inte en
signatur. För närvarande finns bara `macos-arm64` med i låsfilen och CI-jobbet.

Lokalt kan samma paket hämtas till en ny katalog med Python 3 och `tar`:

```bash
python3 scripts/fetch_modelm8.py /absolute/path/to/new-modelm8-directory
```

Kommandot skriver ut sökvägen till launchern och skriver inte över en befintlig katalog.
Vid uppdatering ska version, releasetagg, filnamn och granskad SHA-256 i låsfilen ändras
tillsammans och integrationstestet köras igen. Den låsta releasen är `v1.6.2`.

## Bygg en agentdistribution

På macOS ARM64, med Rust 1.98.1 eller senare, Python 3 och `tar`, byggs en ny katalog med:

```bash
python3 scripts/build_distribution.py /absolute/path/to/new-jaine-directory
```

Bygget hämtar och verifierar den låsta modelM8-releasen och innehåller agenten, modelM8 och dess
Node-runtime. HTTP är fortfarande standard; se katalogens `README.md` för konfiguration av
STDIO. Inga hemligheter eller lokala `.env`-filer kopieras med.

CI arkiverar katalogen, packar upp den på en annan plats och testar den faktiska agentbinären
mot modelM8 och en simulerad 2c8-server. Därefter laddas arkivet och dess SHA-256-checksumma
upp som en CI-artefakt.
Det är ännu inte en komplett JAIne-installation: Ollama och installationsflöde saknas.

### Valfritt: med egenbyggt plugin

ExtensionFramework är en externt tillhandahållen byggdependency, inte en del av detta paket.
Pluginets `pom.xml` anger version 2026.1.1 som `provided`; bygget kräver Java 21 och en
lokalt tillgänglig, behörigt tillhandahållen ExtensionFramework-JAR. GitHub CI antas inte
ha tillgång till den. Bygg lokalt från reproten och inkludera enbart JAIne-JAR:en:

```bash
EF_JAR=/path/to/ExtensionFrameworkMaven-2026.1.1.jar ./plugin/scripts/build.sh
python3 agent-rs/scripts/build_distribution.py /absolute/path/to/new-jaine-directory \
  --plugin-jar plugin/target/jaine-0.1.0-SNAPSHOT.jar
```

Byggsteget kopierar varken ExtensionFramework eller annan 2c8-installationskod. Inmatningen
måste vara en betrodd JAR byggd av detta repos `plugin/scripts/build.sh` med
standardkonfiguration; Maven-paketeringens extra metadata stöds inte här. Kontroll av tillåtna
JAR-poster, manifest, tjänstedeklaration och exakt standard-`jaine.properties` stoppar vanliga
oavsiktliga extrafiler och personliga inställningar, men bevisar inte kodens ursprung eller
att klassfilerna är fria från hemligheter. Granska källkod och JAR före delning.
`plugin/jaine.jar.sha256` identifierar de kopierade byten, men är inte en signatur.

Inkludering bygger inte pluginet automatiskt, aktiverar det inte i Modeling Tool och bevisar
inte kompatibilitet med en viss installation. Testa och installera manuellt enligt paketets
`README.md`. Alternativet påverkar inte standard-CI eller publiceringsflödet, som fortsatt
endast producerar agentdistributionen.

En tagg `v<version>` som matchar versionen i `Cargo.toml` startar releaseflödet. Det kör samma
CI-kontroller och publicerar den testade macOS ARM64-agentdistributionen med checksumma.
Om releasen redan finns bevaras dess information; endast saknade filer läggs till och befintliga
filer måste matcha checksummorna. Arkivet är inte signerat. Releaseflödet publicerar inte pluginet.

När den medföljande modelM8-launchern används kontrollerar agenten före start manifestets
plattform, STDIO-stöd och exakta JAIne-versionskrav. Saknad eller inkompatibel metadata stoppar
starten. Utöver den ursprungliga `jaine`/`jaineRevision`-posten kan manifestet ange fler
exakta, testade versioner i `additionalJaine`, med samma två fält per post. Intervall och
felaktiga poster avvisas. Den låsta releasen `v1.6.2` anger `=0.3.0` och `=0.3.1`.
Manifestets JAIne-revisioner identifierar källrevisioner som modelM8 testades mot;
de jämförs inte med agentens aktuella revision. JAIne:s CI testar i stället den aktuella
agenten tillsammans med det låsta paketet. En matchande version ensam bevisar inte att andra
utvecklingsrevisioner fungerar. Externa STDIO-kommandon och HTTP påverkas inte av kontrollen.

## Källstyrda svar

`SOURCE_GROUNDED=true` är standard. Ollama väljer fråga och objekt, men faktasvaret byggs av agenten från modelM8-resultat och visar repo och objekt. Första versionen stöder roller, processbeskrivningar, modellistor, roller i en modell och repolistor. Vid saknat eller tvetydigt underlag ber agenten om förtydligande; verktygsfel rapporteras i stället för att ersättas med ett LLM-svar. Rollsökning och genomsökning av modeller kan vara ofullständiga. Om modelM8 inte anger sökningens omfattning visas den som okänd.

Följdfrågor om ett verifierat objekt hämtar underlaget igen. Frågor om vad en tidigare roll gör i en process besvaras med rollens RACI-ansvar i den valda modellen. En enda matchande delträff kan väljas automatiskt; vid flera möjliga träffar efterfrågas UUID. Vid byte av repo återanvänds inte det tidigare objektet. För frågor om roller och processer krävs `USE_LLM=true`; med `USE_LLM=false` stöds bara enkla repolistor i källstyrt läge.

En namngiven rolls förekomst i en namngiven processmodell jämförs med exakta rollnamn i modellens returnerade underlag. En utebliven träff bevisar inte att rollen saknas i andra versioner eller i data som inte returnerats.

Dokumentfrågor och modellgranskningar stöds ännu inte i källstyrt läge. `SOURCE_GROUNDED=false` aktiverar den tidigare verktygsloopen, inklusive granskningar, men **garanterar inte** att svaren är baserade på 2c8.

## Kontrakt

- Ett internt, tunt LLM-providerkontrakt används för modellista och fullständiga svar; den enda
  implementeringen är Ollama. JAIne äger historik, agentloop, verktygspolicy och exekvering.
  Ollama skickar hela meddelandelistan med `stream: false`; streaming, providerbyte per session
  och ett gemensamt fel- eller avbrottskontrakt är inte implementerade. Modellval och timeout
  använder fortsatt de befintliga Ollama-inställningarna; genereringsparametrar skickas inte.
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
