# JAIne-agentdistribution

## Installation på macOS

Paketet kräver en Mac med Apple Silicon. Node.js och modelM8 ingår och behöver inte
installeras. Ollama installeras separat om du vill använda lokala modeller.

1. Hämta `jaine-macos-arm64.tar.gz` och `.sha256`-filen från en release eller en godkänd
   CI-körning (se nedan) till en ny mapp.
2. Kontrollera arkivet: `shasum -a 256 -c jaine-macos-arm64.tar.gz.sha256`.
3. Packa upp i en mapp som bara du kan skriva till, exempelvis
   `mkdir -p ~/Applications && tar -xzf jaine-macos-arm64.tar.gz -C ~/Applications`.
   `/Applications` och `/tmp` fungerar inte: JAIne vägrar använda Copilot CLI från en
   mapp som andra kan skriva till.
4. Dubbelklicka på **Starta JAIne.command** i den uppackade mappen. Ett terminalfönster
   öppnas och därefter webbläsaren. Stoppa JAIne med `Ctrl+C` eller stäng fönstret.

Paketet är inte signerat eller notariserat av Apple. En fil som hämtats med webbläsaren
kan därför stoppas av macOS. Kontrollera checksumman och att du litar på källan. Tillåt
sedan filen under **Systeminställningar → Integritet och säkerhet**, eller ta bort
karantänmärkningen med `xattr -dr com.apple.quarantine ~/Applications/jaine-macos-arm64`.
Det stänger av macOS kontroll för mappen. Installationen är inte provad på en ny Mac.

**Uppdatera:** stoppa JAIne, ta bort den gamla mappen och packa upp den nya.
Inställningar och data ligger kvar i `~/Library/Application Support/JAIne`.
**Avinstallera:** ta bort mappen och, om data inte ska sparas, katalogen ovan.
Uppgifter i nyckelringen tas bort separat i appen Nyckelhanterare.

## Felsökning

| Symptom | Åtgärd |
|---|---|
| ”Medföljande Copilot CLI kunde inte verifieras” | Flytta mappen till exempelvis `~/Applications`. Packa upp på nytt om filen har ändrats. |
| ”Kunde inte förbereda Copilot-katalogen” | Katalogen i meddelandet ska ägas av dig, ha behörigheten `700` och inte vara en symbolisk länk. |
| ”modelM8 kunde inte starta” | Starta om JAIne och kontrollera 2c8-adressen. Den ska använda HTTPS, eller `http://127.0.0.1` lokalt. |
| ”Inga repon hittades” eller repon kan inte hämtas | Öppna inställningarna (⚙), ändra adress eller nyckel och välj **Spara för nästa start**, och starta sedan om JAIne. Anslutningen kan inte bytas under körning. **Glöm sparade inställningar** tar bort dem. |
| Ändringar utförs inte | Skrivrutan måste vara ikryssad vid anslutningen. Låskrav och spärrlistor i modelM8 gäller även då. |
| ”Ollama HTTP-fel: tidsgränsen överskreds” | Modellen svarade inte inom 120 sekunder. Prova igen när den är laddad, eller välj en mindre modell. |
| Inga Ollama-modeller visas | Kontrollera att Ollama körs och att `ollama list` visar minst en modell. |
| Chatten avvisas efter en paus eller omstart | Sessionen har förfallit. Starta en ny chatt, eller öppna den under **Sparade chattar** om den sparades. |

## Prova Copilot och 2c8 i webben

Dubbelklicka på **Starta JAIne.command**, eller kör `bin/jaine-agent web` i en
terminal. Webbläsaren öppnas med en enkel testvy;
om den inte öppnas, använd länken som skrivs i terminalen.
Välj provider och logga in om den kräver det. Ange 2c8-backendens adress
och API-nyckel, välj ett repo och en tillgänglig modell i listorna och
starta chatten. Ingen repo-UUID eller agenttoken
behöver matas in. Adressen, nyckeln och valet att tillåta ändringar sparas på datorn
och används när JAIne startar nästa gång, så att anslutningen sker av sig själv.
Nyckeln sparas krypterad i `web-2c8.json`, med krypteringsnyckeln i en separat privat fil
(`web-2c8.key`, bara ägaren kan läsa den) i användarens datakatalog. Det skyddar mot en
kopierad enskild fil, en säkerhetskopia eller en logg, men inte mot ett program som körs
som samma användare och kan läsa båda filerna. Under körning skriver webbläget också
`agent.json` (adress och agenttoken, privat fil) så att pluginet hittar agenten; filen tas
bort när JAIne avslutas. Behandla den som en hemlighet. Ändrad adress, nyckel eller
skrivval sparas för nästa start. Lämnar du nyckeln tom behålls den sparade, men bara för
samma adress. **Glöm sparade inställningar** tar bort både inställningarna och nyckeln. Ändringar och radering är avstängda från start. De kan
aktiveras i vyn före anslutning till 2c8. Varje anrop som kan ändra något visas
då i chatten med sina argument och utförs först när du godkänner det. **Godkänn**
gäller det visade anropet. **Godkänn alla ändringar i sessionen** gör att vanliga
ändringar därefter körs utan fråga, tills du väljer **Fråga om varje ändring
igen**, lämnar sessionen eller startar om JAIne. Borttagningar, upplåsningar,
byte av symbol eller flytt av objekt på ritytan, simbaneinställningar,
modellversioner, godkännande av utkast, egna relationsskript och nya repon frågar
JAIne alltid om. Utan svar inom tio
minuter nekas ett anrop. Använd ändå en testmiljö: ett godkänt anrop kan
inte ångras i JAIne, och vissa verktyg gör flera ändringar i ett anrop. Besluten
sparas i `~/Library/Application Support/JAIne/Data/approvals.jsonl`, se
agentens README för innehållet.
För modeller som anger resonemangsnivåer visas **Resonemangsnivå** vid
meddelanderutan; en lägre nivå svarar oftast snabbare men tänker mindre.
Medan ett svar tas fram visar chatten vilket steg som pågår, hur länge och vilka
verktyg som redan körts. Med Ollama visas dessutom svarstexten medan modellen
skriver den.
Modellen som en chatt startas med förväljs nästa gång för samma provider, även
efter omstart. Valet sparas av JAIne i användarens datakatalog
(`web-model-choice.json`). Finns modellen inte längre förväljs den första i
listan.
Den valda modellens tillgängliga metadata från Copilot SDK visas under
modellvalet, inklusive eventuell faktureringsinformation.

Kryssa i **Spara chattar på den här datorn** för att behålla chattar efter omstart.
Sparandet är avstängt från start. Frågor och svar sparas i klartext, en fil per chatt
i `web-chats` i användarens datakatalog. Verktygsresultat sparas inte, men uppgifter
från 2c8 som står i frågor och svar gör det. En chatt sparas från att den startas,
eller från att du kryssar i rutan under pågående chatt; då sparas högst de 16
senaste meddelandena bakåt. Det som sägs medan rutan är urkryssad läggs
inte till i en redan sparad chatt. Högst 50 chattar med 256 meddelanden var behålls, de
äldsta tas bort först. Kända nycklar byts ut mot en markering.

**Öppna** fortsätter en sparad chatt i en ny session. Listan visar chattar för det
valda repot och samma 2c8-adress, och en chatt öppnas bara med den provider den
fördes med, i den modell som är vald. Modellen får de 16 senaste meddelandena.
Godkännanden av ändringar följer inte med. JAIne kan inte avgöra om innehållet bakom
adressen har bytts. **Ta bort** raderar filen. Urkryssad ruta stoppar sparandet men
behåller det som redan sparats.

För Ollama används `http://127.0.0.1:11434`. `web`-läget läser ingen `.env`, men
miljövariablerna `OLLAMA_BASE_URL`, `OLLAMA_MODEL` och operatörens
`TWO_C8_WRITE_*`-inställningar gäller om de är satta vid start. En ändrad
Ollama-adress tar emot frågor och verktygsresultat.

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
på Linux x86_64. Låsfilen anger modelM8 `v2.0.5` för macOS ARM64 och Linux x86_64.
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
Ett separat prov skriver genom den medföljande modelM8 mot en syntetisk backend:
skrivning kräver ikryssad ruta och användarens bekräftelse, och stoppas av
operatörens spärrlista.
Det verifierar inte Copilot-inloggning, modellåtkomst eller det paketerade
Copilot-2c8-flödet. Ett separat isolerat CLI-prov använder enbart syntetisk
modell och syntetisk modelM8; se `tests/copilot-byok-inherited.md` i källträdet.
Hämta inte ett bygge från en pågående eller misslyckad körning.

- `Starta JAIne.command` — startar webbläget med dubbelklick, endast macOS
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
användning kan inte uteslutas. CLI:n är inte OS-sandboxad. I webbläget kan en chattsessions
CLI-process, med dess token, leva i upp till fem minuter efter senaste anropet. Efter krasch kan
privata runtime-data bli kvar; stoppa alla agent- och CLI-processer innan
state-katalogens innehåll raderas manuellt. Riktig GitHub-autentisering och
Copilot-modellåtkomst har inte verifierats. Textläget använder inga
2c8-verktyg och kräver inte Ollama. Linux Copilot stöds inte ännu.

För det separata **experimentella 2c8-läget** i den avancerade vyn krävs dessutom
`JAINE_COPILOT_2C8=true` och uttryckligt val av läget när en ny Copilot-session
skapas. Läget följer samma verktygspolicy som Ollama: med `SOURCE_GROUNDED=true`
(standard) den källstyrda vägen, annars agentens läsverktyg. Copilot föreslår anrop
i text utan egna verktyg eller MCP-servrar, och JAIne kör verktygsloopen. Frågor,
scheman, repo-ID och verktygsresultat skickas till GitHub. Inmatning av 2c8-nyckel
i den avancerade vyn ger inte tillgång till skrivande verktyg.

**Skrivning och radering finns bara i `jaine-agent web`.** Där upptäcker JAIne hela
modelM8-katalogen. Skrivrutan är avstängd från start; när den är ikryssad vid
anslutningen kan ändringar och radering utföras, men först när du godkänt det
enskilda anropet.
Operatörens `TWO_C8_WRITE_REQUIRE_LOCK`, upplåsningsinställningar och spärrlistor
(`TWO_C8_WRITE_DENY_REPOSITORY_IDS` och `_NAMES`) gäller även där. Använd endast ett
isolerat testrepo. Syntetisk verifiering bevisar inte säker användning av riktiga
credentials, 2c8-data eller produktionsdata. Se README för konfiguration och gränser.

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
om inte `USE_LLM=false`. Detta är ett preliminärt katalogbaserat paket, inte en
signerad macOS `.app` eller en komplett JAIne-installation.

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
diagnostikdeklaration utan att anropa verktyg eller 2c8. Den låsta medföljande
modelM8 2.0.5 har resursen; servrar äldre än 2.0.3 saknar den och ger `FAIL`.
HTTP kan betjäna olika instanser och STDIO startar en separat process med syntetisk backend
och platshållarnyckel; ingen konfigurerad hemlighet skickas vidare. Processen är
inte sandboxad och launchern måste vara betrodd. En giltig deklaration bevisar
varken identitet eller beteende och aktiverar inte 2c8-kontrollen. Se
[diagnostik](README.md#diagnostik) för begränsningar och detaljer.
Transporten begränsar enskilda STDIO-rader, HTTP-JSON-svar och SSE-händelser till
64 KiB före JSON-tolkning, men inte den totala trafikvolymen eller processens resurser.
