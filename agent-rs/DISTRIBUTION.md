# JAIne-agentdistribution

## Prova Copilot och 2c8 i webben

Starta `bin/jaine-agent web`. Webbläsaren öppnas med en enkel testvy;
om den inte öppnas, använd länken som skrivs i terminalen.
Välj provider och logga in om den kräver det. Ange 2c8-backendens adress
och API-nyckel, välj ett repo och en tillgänglig modell i listorna och
starta chatten. Ingen repo-UUID eller agenttoken
behöver matas in. Ändringar och radering är avstängda från start. De kan
aktiveras i vyn före anslutning till 2c8 och utförs då utan bekräftelse per
verktygsanrop; använd en testmiljö.
Den valda modellens tillgängliga metadata från Copilot SDK visas under
modellvalet, inklusive eventuell faktureringsinformation.

GitHub-inloggningen hanteras av medföljande Copilot CLI. Den använder
den inloggade macOS-användarens nyckelring och en separat privat
Copilot-katalog, eller en klartextfil i JAIne:s privata
Copilot-katalog om credential store inte är tillgänglig. Den faktiska
inloggningen och modellåtkomsten beror på kontot och har inte verifierats
med riktiga användaruppgifter i de syntetiska testerna.

Copilot-katalogen är
`~/Library/Application Support/JAIne/Data/copilot-web` och återanvänds mellan
starter. Den kan innehålla inloggningsuppgifter och loggar. Webbvyn kräver
fortfarande att du väljer **Logga in** efter varje start. Stoppa agenten och
radera katalogen för att ta bort innehållet; det tar inte bort uppgifter i
nyckelringen. Tidigare testbyggen skapade en ny `~/.jaine-copilot-<uuid>` vid
varje start. De katalogerna används inte längre och raderas inte automatiskt.

Den här katalogen innehåller Rust-agenten och den låsta modelM8-releasen, inklusive dess
Node.js-runtime. En lokalt byggd distribution kan valfritt även innehålla JAIne-pluginet
som `plugin/jaine.jar` och dess SHA-256 i `plugin/jaine.jar.sha256`. Den vanliga
CI-distributionen innehåller inte pluginet. Ollama och autentiseringsuppgifter ingår inte.
Vid start av den medföljande modelM8 kontrollerar agenten manifestets plattform, STDIO-stöd
och en av manifestets exakta JAIne-versioner. Manifestets testade JAIne-revisioner är
spårbarhetsinformation och jämförs inte med agentens revision.
Agentens och doctors kompatibilitetskontroll stöder även ett korrekt `linux-x64`-manifest
på Linux x86_64. Låsfilen anger modelM8 `v2.0.2` för macOS ARM64 och Linux x86_64.
Linux-distributionen är ett CI-test, inte en publicerad eller stödd Linux-release.
Releaseflödet publicerar endast macOS.

CI bygger även en nedladdningsbar `jaine-macos-arm64`-artefakt utan release eller tagg.
Välj en **godkänd** körning för den exakta önskade committen i GitHub Actions och hämta
dess artefakt med `gh run download RUN_ID -R janolss/jaine -n jaine-macos-arm64 -D NY_KATALOG`.
Kontrollera sedan arkivet med
`(cd NY_KATALOG && shasum -a 256 -c jaine-macos-arm64.tar.gz.sha256)` och packa upp det i
en separat betrodd katalog. Kontrollsumman upptäcker korruption men är inte en signatur.
CI testar det uppackade paketets inbyggda webbfiler, lås och manifest, modelM8-handshake
mot syntetisk lokal backend och Copilot-konfiguration med hashverifierad CLI utan token.
På macOS startas även `web`-läget för att kontrollera testvyns filer och Copilot-katalog.
Det verifierar inte Copilot-inloggning, modellåtkomst eller det paketerade
Copilot-2c8-flödet. Ett separat isolerat CLI-prov använder enbart syntetisk
modell och syntetisk modelM8; se `tests/copilot-byok-inherited.md` i källträdet.
Hämta inte ett bygge från en pågående eller misslyckad körning.

- `bin/jaine-agent` — agentens körbara fil
- `bin/.env.example` — exempelkonfiguration
- `modelm8/bin/modelm8` — startkommando för modelM8
- `modelm8.lock.json` — modelM8-release och verifierad arkivchecksumma
- `copilot/bin/copilot` och `copilot/LICENSE.md` — oförändrad GitHub Copilot CLI
  1.0.117 och dess separata licens, endast macOS ARM64. Arkiv och körbar fil
  verifieras med låsta SHA-256 vid paketering och filen på nytt före varje användning.

Copilot är avstängt som standard. För separat experimentell textchatt utan 2c8,
konfigurera `JAINE_COPILOT_CHAT=true`, `JAINE_COPILOT_MODEL` och en befintlig
privat `JAINE_COPILOT_STATE`-katalog. Välj sedan **Ny Copilot-chatt** i
webbgränssnittet; medföljande CLI hittas automatiskt. För serverns token krävs
även `JAINE_COPILOT_TOKEN`; alternativet **Egen PAT** finns i webbvyn.
Sessionsskapandet är en lokal bindning: det startar inte CLI:n och verifierar
inte GitHub-autentisering, konto eller modellåtkomst. En chattur startar CLI:n
och kan misslyckas. Detta är inte produktionsklart: faktisk autentisering,
modellbehörighet, villkor, dataskydd och CLI:ns statehantering har inte
verifierats för verklig användning. Börja med ett begränsat testrepo och data
du har rätt att använda; bedöm riskerna innan känsliga uppgifter används.
State-katalogen ska ägas
av agentanvändaren, ha högst 0700 och sakna utökad ACL. Överordnade kataloger
måste ägas av root eller agentanvändaren, sakna grupp-/världsskrivning och
ACL-bidrag; symlänkar avvisas. Skydda binär och kataloger mot ändring: de
kontrolleras men används sedan via sökväg, så ett byte mellan kontroll och
användning kan inte uteslutas. CLI:n är inte OS-sandboxad. Efter krasch kan
privata runtime-data bli kvar; stoppa alla agent- och CLI-processer innan
state-katalogens innehåll raderas manuellt. Riktig GitHub-autentisering och
Copilot-modellåtkomst har inte verifierats. Textläget använder inga
2c8-verktyg och kräver inte Ollama. Linux Copilot stöds inte ännu.

För det separata **experimentella 2c8-läget** krävs dessutom
`JAINE_COPILOT_2C8=true` och uttryckligt val av läget när en ny Copilot-session
skapas i webben. JAIne upptäcker hela modelM8-katalogen och styr en
flerturnsverktygsloop; Copilot föreslår anrop i text utan egna verktyg eller
MCP-servrar. **Skrivning och radering kan utföras utan bekräftelse per anrop.**
Frågor, scheman, repo-ID och verktygsresultat skickas till GitHub. Lokala
projektkällor stöds inte. Webbnyckelstyrd modelM8 kan användas när den har startat; turen spärras
medan start väntar eller misslyckats. Ogiltiga planer avvisas utan fallback.
Det är JAIne:s verktygsloop med ett separat textprotokoll, inte en SDK-styrd loop. Separat
syntetisk verifiering bevisar inte säker användning av riktiga credentials,
2c8-data eller produktionsdata. Se README för konfiguration, gränser och verifiering.

Praktiskt test: konfigurera även `MODELM8_TRANSPORT=bundled`,
`JAINE_WEB_MODELM8_KEY=true`, `JAINE_PERSIST_SESSIONS=false`, en unik
`AGENT_TOKEN` och `TWO_C8_BASE_URL` enligt webbnyckelavsnittet nedan. Starta
agenten, öppna webben på `127.0.0.1`, ange agenttoken och repository-UUID,
ange 2c8-nyckeln i dess särskilda fält och bekräfta start. Vänta tills `/health`
visar `running`. Välj modell, **Experimentellt 2c8**, **Egen PAT** och ange en
GitHub PAT med Copilot-åtkomst i PAT-fältet; välj sedan **Ny Copilot-chatt**.
Webben erbjuder ingen device flow. Den första chatturen prövar CLI:n; varken
sessionen eller modelM8-starten bevisar autentisering. PAT finns i flikens
minne och skickas till den lokala agenten vid varje tur; skydda datorn och
agenttoken, undvik lösenordshanterarens lagring och ange aldrig PAT eller
2c8-nyckel i chatten. Avsluta sessionen när du är klar; vid behov återkalla PAT
hos GitHub. Använd endast ett isolerat testrepo och börja med en begränsad fråga.
För skrivning och radering i testmiljön måste användaren uttryckligen ställa in
`TWO_C8_ALLOW_WRITES=true`, `TWO_C8_ALLOW_DELETES=true` och
`TWO_C8_WRITE_MODE=direct` före modelM8-start. Standardläget är `draft`;
modelM8:s låskrav gäller normalt, och agenten kan använda
`lock_write_repository` för testrepot. För extern HTTP-server sätts
inställningarna där. Agenten avgränsar verktygsargumentet `repositoryId` till
sessionens repo, men globala verktyg saknar det och styrs av modelM8:s policy.

Kör `bin/jaine-agent setup` i en betrodd terminal för att skapa användarkonfigurationen.
Välj medföljande modelM8, ange 2c8-backendens URL och API-nyckel (inmatningen döljs),
och välj Ollama-modell. Flödet genererar `AGENT_TOKEN`; ange samma token i klienten/pluginet
genom att läsa den privata konfigurationsfilen. Ollama och modellen installeras separat.
För en befintlig modelM8-server kan HTTP väljas i stället. Setup verifierar inte anslutningen.

För manuell konfiguration är HTTP fortsatt standard. `MODELM8_TRANSPORT=bundled` väljer
den medföljande processen, och `TWO_C8_BASE_URL`, `TWO_C8_API_KEY` och `AGENT_TOKEN`
behöver anges vid vanlig start. Agenten hittar launchern relativt sin egen körbara fil;
`MODELM8_COMMAND` används inte i detta läge. Se `bin/.env.example`. Agenten
förmedlar inställningarna till modelM8 `v2.0.2`, vars paketerade launcher inte
läser arbetskatalogens `.env` själv. Agenten
läser endast den första `.env` som finns: i arbetskatalogen, bredvid agentens körbara fil
eller sist i användarens konfigurationskatalog. På macOS är den
`~/Library/Application Support/JAIne/Config/.env`, på Linux
`${XDG_CONFIG_HOME:-~/.config}/jaine/.env`. Filerna slås inte ihop.
Miljövariabler har företräde. Setup varnar om en fil med högre prioritet finns, men
ersätter aldrig en befintlig användarfil. En oläsbar eller ogiltig fil stoppar starten.
Använd en betrodd arbetskatalog och skydda befintliga överordnade kataloger. Nya
konfigurationskataloger skapas med högst `0700` och filen med högst `0600`.

För uttrycklig engångsinmatning av 2c8-nyckeln via webben, ange i den privata
agentkonfigurationen `MODELM8_TRANSPORT=bundled`, `JAINE_WEB_MODELM8_KEY=true`,
`JAINE_PERSIST_SESSIONS=false`, en unik hemlig `AGENT_TOKEN` och en
`TWO_C8_BASE_URL` med HTTPS utan inloggningsuppgifter, query eller fragment.
Numerisk loopback-HTTP tillåts för lokal testning. Starta agenten och bekräfta
**Starta med 2c8-nyckel** i webbvyn. Ett accepterat startanrop eller en
lyckad MCP-handshake verifierar inte 2c8-autentisering. Alla med agenttoken
delar konfigurationen; byte av nyckel kräver omstart. Nyckeln finns i minne
och processmiljö och kan exponeras för lokala processer med samma behörighet.
En separat Copilot-textsession kan användas medan modelM8 väntar på nyckel.

Som standard är sessioner bara i minnet. Med uttryckligt `JAINE_PERSIST_SESSIONS=true`
sparas de i klartext under `~/Library/Application Support/JAIne/Data/sessions/` på macOS
eller `${XDG_DATA_HOME:-~/.local/share}/jaine/sessions/` på Linux, med
privata filbehörigheter. En enda agent får använda lagret åt gången. Stoppa agenten
och radera katalogen för att ta bort lagrade sessioner; även säkerhetskopior kan
innehålla texten. Se agentens README för TTL, felhantering och begränsningar.
Som standard behålls högst 16 turer. Det separata tillvalet
`JAINE_EXTENDED_SESSION_HISTORY=true` kräver beständig lagring och sparar mer
känslig text; avstängning och nedgradering kräver särskild lagringshantering.
Läs agentens README innan tillvalet aktiveras.
Inkludera aldrig en ifylld `.env` eller autentiseringsuppgifter när distributionen delas.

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
konfigurationen för modelM8. Ollama och en lämplig modell krävs för Ollama-chatten
om inte `USE_LLM=false`. Detta är ett preliminärt katalogbaserat paket som startas
från terminalen, inte en macOS `.app` eller en komplett JAIne-installation.

Agenten innehåller en första webbchatt på `http://127.0.0.1:8787/ui/` (anpassa
porten till konfigurationen). Ange den hemliga agenttoken och ett repository-UUID.
Utvecklingstoken `dev-change-me` avvisas av webbgränssnittet. Gränssnittet kräver
ingen separat tjänst. Efter första lyckade chattmeddelandet kan användaren
hämta och välja Ollama-modell för sessionen. Gränssnittet har även projekt-,
artefakt- och källfunktioner samt uttryckliga Copilot- och 2c8-nyckelval enligt
begränsningarna ovan, men är ännu inte likvärdigt med pluginet. Agentens befintliga
skrivpolicy gäller. Token och visad chatt sparas inte av vyn i webbläsarlagring;
skydda agenttoken och tänk på att en redan skickad begäran kan slutföras även om
vyn stängs eller kontexten ändras.

Kör `bin/jaine-agent doctor` från samma arbetskatalog och med samma miljö som vid start
för lokal diagnostik. `FAIL` ger exitkod 1; varningar ensamma ger 0. Den kontrollerar
konfiguration, launcher, manifest och Node-fil utan att skriva ut värden eller hemligheter.
Den startar inga processer, kontaktar inga tjänster och verifierar inte autentisering,
modell, kunskapspaket eller allmän filintegritet. URL-kontrollen kräver HTTP(S) utan
inloggningsuppgifter, query eller fragment och är striktare än vanlig start.
Separata STDIO-launchers konfiguration och beroenden granskas inte.
Doctor validerar även `JAINE_PERSIST_SESSIONS`, men öppnar eller ändrar inte lagret
och kontrollerar inte dess behörigheter. Vid aktiverad lagring visas en varning.
För aktiverad Copilot används startens lokala kontroller av inställningar, CLI-filens
betrodda sökväg och hash samt state-katalogens behörigheter. Doctor rapporterar första
konfigurationsfelet med generell vägledning utan värden, kör inte Copilot CLI och
verifierar varken autentisering eller modellåtkomst. Är Copilot avstängt hoppas
kontrollerna över. En servertoken kan utelämnas för PAT per session; en angiven
servertoken kontrolleras bara för att vara icke-tom. Hashkontrollen gäller endast
Copilot-CLI-filen, inte övriga distributionsfiler.

`bin/jaine-agent doctor --ollama` är ett separat, uttryckligt tillval som kontaktar
konfigurerade Ollamas `/api/tags` och kontrollerar exakt modellnamn, men bara om
lokal konfiguration är godkänd och `USE_LLM` inte är false. Timeout begränsas till
fem sekunder eller ett lägre positivt `OLLAMA_TIMEOUT_MS`. Proxy och omdirigeringar
används inte. Ingen modell körs och MCP/modelM8/2c8 kontaktas inte. Fel skrivs utan
konfigurationsvärden, svar eller hemligheter.

`bin/jaine-agent doctor --modelm8` läser uttryckligen modelM8:s MCP-resurs för
diagnostikdeklaration utan att anropa verktyg eller 2c8. Äldre servrar, inklusive
den låsta medföljande modelM8 2.0.2, saknar resursen och ger `FAIL`. HTTP kan
betjäna olika instanser och STDIO startar en separat process med syntetisk backend
och platshållarnyckel; ingen konfigurerad hemlighet skickas vidare. Processen är
inte sandboxad och launchern måste vara betrodd. En giltig deklaration bevisar
varken identitet eller beteende och aktiverar inte 2c8-kontrollen. Se
[diagnostik](README.md#diagnostik) för begränsningar och detaljer.
Transporten begränsar enskilda STDIO-rader, HTTP-JSON-svar och SSE-händelser till
64 KiB före JSON-tolkning, men inte den totala trafikvolymen eller processens resurser.
