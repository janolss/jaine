# JAIne

**JAIne** = 2c8 Modeling Tool-plugin + tunn agent-host. Enkel Swing-chattflik i MT som pratar HTTP med en AI-agent; agenten använder **modelM8** mot 2c8 Open API.

| | |
|---|---|
| **Plugin** | `plugin/` — Extension Framework (Java/OSGi), flik **JAIne** |
| **Agent** | `agent-rs/` — Rust-agent med HTTP `POST /v1/chat` + MCP-klient mot modelM8 |
| **Docs** | `docs/skiss.md`, `docs/POC-PLAN.md`, `docs/consume-tools.md` |
| **Git** | [janolss/jaine](https://github.com/janolss/jaine) |

## Läsordning

1. [docs/skiss.md](docs/skiss.md) — målbild och arkitektur  
2. [docs/POC-PLAN.md](docs/POC-PLAN.md) — minimal PoC, steg och definition of done  

## Relation till modelM8

- modelM8 finns i ett [eget repo](https://github.com/janolss/modelM8).
- En agentdistribution innehåller den versionslåsta modelM8-releasen och dess Node.js-runtime. Aktivera den medföljande processen med `MODELM8_TRANSPORT=bundled`; separat installation av modelM8 behövs då inte. JAIne kan även ansluta till en separat HTTP-server eller starta en separat STDIO-process. Se [agentens konfiguration](agent-rs/README.md#lokal-modelm8-process).
- Plugin skriver inte modeller via Extension Framework `store` i PoC — all modell-I/O via modelM8.

## Status

Rust-agenten är JAIne:s agent. Se [agent-rs/README.md](agent-rs/README.md) för konfiguration.
En lokalt byggd agentdistribution kan valfritt innehålla den egenbyggda plugin-JAR:en;
se [agent-rs/README.md](agent-rs/README.md#valfritt-med-egenbyggt-plugin). Det är inte
automatisk installation, och CI-distributionen innehåller inte pluginet.

### Startordning för utveckling med separat HTTP-server (PoC)

1. modelM8 på `http://127.0.0.1:3028/mcp`  
2. Ollama på `http://localhost:11434`  
3. Agent: `cd agent-rs && cargo run --release`
4. Starta Modeling Tool och **öppna det repo** du vill arbeta i  
5. Kopiera plugin-jar till `ext/` (se nedan) — **efter** steg 4  

Rust 1.98.1 eller senare krävs. Se [agent-rs/README.md](agent-rs/README.md) för konfiguration och sökordning för `.env`. Kontrollera att agentens `AGENT_TOKEN` matchar pluginens token. Kör bara en agent på port 8787 åt gången.

### Plugin (MT) — PoC-install mot remote-repo

På server-repo (t.ex. `https://406olsson.2c8.com`) synkar MT `ext/` mot serverns **active plugins**. Egna jar-filer som inte finns i den listan **raderas** när repot öppnas. Därför:

1. Bygg: `cd plugin && ./scripts/build.sh` (Maven kör testerna och paketerar pluginet).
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

### Pluginets gränssnitt i 0.5.0

Pluginet är förenklat till det som behövs för att chatta och göra ändringar. Längst ner finns två listor,
**provider** och **modell**, en kryssruta **Tillåt ändringar** och inmatningsrutan med **Skicka**.
Raderna för repo, modell och projekt ovanför chatten och modellens metadata i chatten visas inte längre, och texten är ett steg större.
Knapparna för projekt, källor, artefakter, sessionshistorik, sparade chattar, webbvyn och **Anslut agent** visas inte
i pluginet; avsnitten nedan om dem beskriver funktioner som finns kvar i koden och i agentens API, men som pluginet inte
har någon knapp för. Agentens adress och token hittas via `agent.json` (se nedan) eller systemproperties.

- **Provider och modell.** Listorna visar en grå text (*Välj provider*, *Välj modell*) tills något är valt.
  Providern `copilot-2c8-grounded` visas som **GitHub Copilot**. Senast använda provider och modell sparas per användare
  (Javas användarinställningar) och fylls i nästa gång pluginet visas; modellen fylls bara i om providern redan är
  inloggad, och en inloggning startas aldrig av sig själv. Att välja en modell startar en ny chatt med den och
  rensar den tidigare. Är en modell vald men ingen chatt startad (till exempel efter ett repobyte) skapas chatten när
  första meddelandet skickas.
- **Aktiv modell som sammanhang.** Den modell som är öppen i den aktiva fliken skickas med frågan (`context.modelId` och
  `modelTitle`, modellens UUID och titel), så att "granska den här modellen" kan svara direkt. En rad över listorna visar
  vilken modell som skickas med, eller att ingen är öppen. Det är bara provat mot Modeling Tool 5.0 BETA 6.
- **Ändringar och godkännanden.** Pluginet skickar `interactiveApproval`. Vill agenten göra en ändring visas den under
  chatten som ett kort med anropets argument och knapparna **Godkänn**, **Godkänn alla i sessionen** (bara när anropet
  tillåter det) och **Neka**, och beslutet skrivs som en rad i chatten. Utan svar inom tio minuter nekas anropet. Kryssrutan
  **Tillåt ändringar** godkänner vanliga ändringar i chatten utan att fråga (samma som *Godkänn alla i sessionen*);
  borttagningar, upplåsningar och övriga anrop som alltid frågas var för sig frågar ändå. Rutan rensas, och godkännandet
  återkallas i agenten, när chatten lämnas. Skrivningar måste dessutom vara tillåtna i agenten (rutan vid anslutningen
  till 2c8 i webbvyn). Pluginet kan inte stoppa ett pågående svar och visar inget förlopp.
- **Uppdatering av modellen.** Efter ett svar där en ändring godkänts uppdaterar pluginet den aktiva modellfliken från
  databasen genom att trycka på flikens egen knapp *Uppdatera från databasen* (hittas via dess tooltip), så att ändringen
  syns. Zoom och position behålls då. Hittas inte knappen stängs och öppnas modellen i stället, och zoomnivån och
  positionen återställs. Detta använder Modeling Tools interna klasser (`DefaultModelingView`) via reflektion, inte
  Extension Frameworks API, och kan sluta fungera i en ny version av Modeling Tool. Har fliken osparade ändringar rörs
  den inte. Detta är bara provat mot Modeling Tool 5.0 BETA 6 (klient 2026.1.12).

Pluginet hämtar aktivt repos namn och UUID från 2c8, och stoppar förfrågan om inget giltigt repo är öppet. Vid repo- eller workspacebyte startas en ny chattsession och både tidigare chatttext och oskickat utkast rensas ur panelen. Upptäcks ett repobyte mot en tidigare sessions repo först vid sändning avbryts sändningen och utkastet behöver skrivas på nytt. Upptäckt av workspacebyte och repobyte före första sessionen förutsätter motsvarande 2c8-event. Knappen **Ny session** inom samma kontext behåller däremot utkastet. Försenade svar från den gamla kontexten visas inte, men en redan skickad begäran kan slutföras och tidigare historik kan finnas kvar i agentens lagring. `jaine.properties` / system properties `jaine.agent.*` används för agentadress och token, inte för repoval. modelM8 måste vara ansluten till en server där samma repo finns; aktivt workspace innebär inte nödvändigtvis att osparade ändringar syns i modelM8.

Med **Sessionshistorik** listas det aktiva repots kanoniska sessions-UUID från
agentens autentiserade `/v1/session/repository-sessions`, upp till 100 per sida
och 5 000 per bläddring. Välj ett ID för separat läsning: ingen session
återöppnas och inga turer läggs till i chatten. Listan omfattar inte obundna
äldre sessioner eller icke-kanoniska ID. Det går också att ange ID manuellt;
aktuell sessions ID föreslås. Om första listan ger 404 meddelas att agenten
saknar upptäckt och manuell inmatning erbjuds. Andra fel, även senare sidors
404, visas som fel utan råa servermeddelanden. Historik hämtas via
`/v1/session/repository-history-pages` och visas en sida i taget, äldst först.
**Nästa historiksida** hämtar uttryckligen nästa sida; inget skickas till modellen.
Bara om första sidan ger 404 försöker pluginet det äldre repoverifierade
`/v1/session/repository-history`, som visar högst de senaste 16 turerna.
Senare 400/404 kräver en ny läsning, aldrig fallback. Agenter utan repoverifierat
API och obundna sessioner avvisas, även med manuellt ID. Det oskyddade äldre
historik-API:et används aldrig som fallback.

Listans sidor är inte en gemensam ögonblicksbild; sessioner kan tillkomma,
förfalla eller ändras mellan anrop och ett val kan därför misslyckas vid
historikläsning. Starta om bläddringen för en ny genomgång. List- och
historiksvar begränsas till 128 KiB respektive 1 MiB; historiken innehåller
högst 16 sparade turer per sida och 256 totalt, med eventuellt avkortad text.
Sidorna är inte en gemensam ögonblicksbild; historiken kan ändras eller förfalla
mellan anrop. Börja om för en ny genomgång. Normalt bevaras endast de senaste
16 turerna; mer kräver uttryckligt opt-in för beständig utökad retention på
agenten, med ytterligare integritets- och nedgraderingskonsekvenser som beskrivs
i [agentens README](agent-rs/README.md). Försenade svar kastas vid
repo-/workspacebyte eller ändrad agentkonfiguration. Öppna list-, inmatnings-
och historikdialoger stängs och rensas vid kontextbyte eller panelens dispose.
Agentadress, token och tysta repobyten kontrolleras även var 100:e ms på
Swing-tråden medan dialogen är öppen; ändringar som återställs mellan
kontrollerna kan missas, en blockerad Swing-tråd fördröjer stängningen och
workspacebyten kräver händelser från värden. Samma adress och token bevisar
inte samma agent eller lagring, och stabila repo-UUID förutsätts. Delad token
och UUID ger ingen fleranvändarisolering: alla med token kan lista andra repon.
Endast syntetiska tester är gjorda, inte verklig Modeling Tool-installation.
Full återöppning, äldre sessioner och säker identifiering av agent/lagring
behöver separat design; återöppna inte automatiskt utifrån ID.
Uppföljning: [issue #40](https://github.com/janolss/jaine/issues/40).

Efter första chattmeddelandet visar pluginet agentens faktiska sessionsmodell. Med **Välj modell** kan en tillgänglig modell från sessionens provider väljas; listan och valet hämtas via agentens autentiserade API. Providerbyte kräver en ny session. Inget modellval görs automatiskt och ingen session skapas av modellväljaren. Vid inaktiv eller otillgänglig provider kan inget val göras. Vid avvisat val eller osäker utgång läses sessionen på nytt; om läsningen misslyckas visas modellen som okänd. Ny session, repo- eller workspacebyte återställer visningen. Modellvalet kräver en agent med `/v1/providers` och GET/POST `/v1/session/model`.

Med **Välj provider och modell** skapas i stället en ny session via agentens
gemensamma provider-API. Välj provider, logga in om den kräver det och välj en
modell. Den tidigare chatten lämnas efter bekräftelse. Både agentens adress och
token måste vara konfigurerade i pluginet; de är samma som för webbklienten.
En agent som startats med `jaine-agent web` skriver sin adress och token till
`agent.json` i användarens datakatalog (privat fil, bara ägaren kan läsa den; den tas bort när
agenten avslutas). Pluginet läser filen vid varje anrop, eftersom port och token slumpas vid varje
start, och litar bara på den om filen är privat, adressen är HTTPS eller `http://127.0.0.1` och
processen fortfarande lever. Ordningen är: det som angetts med **Anslut agent**, därefter
systemproperties (`jaine.agent.baseUrl`, `jaine.agent.token`), därefter `agent.json` och sist de
paketerade standardvärdena. **Anslut agent** behövs alltså bara för en agent på en annan dator eller
när filen inte kan läsas: ange då adressen och token från länken som agenten skriver ut
(adressen är delen före `/simple/`, token är delen efter `#`). Token sparas bara i processens minne.
Behandla hela länken och `agent.json` som hemligheter.

Pluginet har ingen egen inställningsdialog för 2c8-adress, API-nyckel eller Copilot-inloggning:
agenten äger dem och sparar dem krypterat, och webbvyn är där de anges. Statusraden visar om agenten
är nåbar och om den är ansluten till 2c8 (`GET /v1/settings`, som aldrig innehåller nyckeln), och
**Inställningar (webb)** öppnar webbvyn. Med **Sparade chattar** listas de chattar som agenten sparat
för det aktiva repot på den anslutna 2c8-adressen (`GET /v1/chats`, samma som webbvyn visar). Den valda
chatten fortsätter i en ny session med samma provider och modell, och dess tidigare meddelanden visas
(`POST /v1/chats/{id}/open`). Funktionen kräver en agent med dessa anrop, alltså webbläget; en äldre
agent ger ett felmeddelande. Förloppsvisning och stoppknapp ingår inte i pluginet; godkännanden av ändringar beskrivs under *Pluginets gränssnitt i 0.5.0*.

Med **Välj projekt** listas lokala JAIne-projekt via agentens autentiserade `GET /v1/projects`, och en befintlig chattsession kan kopplas via GET/POST `/v1/session/project`. Väljaren skapar varken session eller projekt. En befintlig koppling kan inte bytas; starta i så fall en ny session. Efter varje försök återläses kopplingen även vid fel eller okänt POST-utfall; misslyckas återläsningen visas den som okänd. Repo- eller workspacebyte återställer sessionsvisningen; en redan skickad begäran kan ändå slutföras för den tidigare sessionen, men dess svar visas inte i den nya kontexten. Kopplingen ändrar inte chatten, projektpolicy, 2c8-repot eller modelM8 och ger ingen ytterligare behörhetsisolering. Projekten delas av klienter med samma agenttoken. Funktionen är testad mot en syntetisk lokal agent, inte i en verklig Modeling Tool-installation.

Med **Artefakter** kan en session med projektkoppling bläddra bland projektets artefakter, 50 per sida, och läsa valfri bevarad textrevision, nyast först och 50 revisioner per sida. Listan visar revisionen som var aktuell vid sidans läsning; nya revisioner kan tillkomma därefter. Visningen är endast läsning: ingen artefakt skrivs och innehållet läggs inte till i chatten. Projektkopplingen återläses före varje sid- och revisionshämtning. Vid ändrad session, repo, workspace, agentadress eller token kastas försenade svar och öppna val- och innehållsdialoger stängs och rensas; detsamma sker när panelen stängs. Agentadress, token och tysta repobyten kontrolleras var 100:e ms på Swing-tråden medan en dialog är öppen. Kortvariga ändringar mellan kontrollerna kan missas, och en blockerad Swing-tråd fördröjer stängningen; workspacebyten kräver händelser från värden. Ändringar av projektkopplingen på agenten upptäcks vid nästa hämtning, inte under en öppen dialog. Alla med samma agenttoken kan läsa projektets innehåll; innehållet kan vara känsligt. Samma adress och token bevisar inte att agentens lagring är oförändrad mellan anrop.

Klienten begränsar varje svar till 128 KiB, varje artefaktsida till 50 namn, historikbläddring till 5 000 revisioner och varje text till 4 096 UTF-8-byte. Med sid-API finns ingen fast totalgräns för antal artefakter. Om första sidans nya endpoint ger HTTP 404 försöker klienten i stället det äldre list-API:t, som i JAIne 0.3.2: där gäller den tidigare visningsgränsen 512 namn och 128 KiB. Hela svaret avvisas vid överskriden gräns; listan kapas inte. Panelen anger när den äldre listningen används. Andra fel ger ingen fallback, och 404 för ett saknat projekt eller andra fel från den äldre endpointen visas som fel, inte som en tom lista. Även efterföljande sidors fel visas utan fallback. Ogiltiga svar och lagringsfel visas utan råa serverfel. Sidorna är inte en ögonblicksbild: namn som tillkommer före aktuell markör kan missas, namn efter den kan visas och revisioner kan ändras. Starta om bläddringen för en ny genomgång. Listning och historik är separata anrop. Projektkopplingen är fortfarande endast metadata, inte projektpolicy eller användarisolering. Funktionen är testad mot en syntetisk lokal agent, inte i Modeling Tool.

Tidsgräns och anslutningsfel vid artefaktläsning visas separat från den äldre
listans storleks- eller formatfel, utan råa transport- eller svarsdetaljer.

Med **Källor** kan en session med verifierad projektkoppling lista och läsa
projektets sparade UTF-8-källor via agentens autentiserade, skrivskyddade
`GET /v1/projects/{id}/sources` och `GET /v1/projects/{id}/sources/{source_id}`.
Pluginet anropar inte modelM8 direkt. Listan visar källornas UUID:er (inte
filnamn), högst 100 per sida och 5 000 per bläddring; varje sida och innehåll
hämtas först efter att sessionens projektkoppling kontrollerats på nytt.
Innehåll läggs inte till i chatten och funktionen erbjuder varken uppladdning
eller skrivning. Källtexten begränsas till 1 MiB UTF-8; klienten begränsar
källlistesvar till 16 KiB och innehållssvar till 6 MiB + 1 KiB för att även
rymma JSON-escaping av en maximal källa. Identitet, UTF-8 och SHA-256 kontrolleras
innan texten visas. Fel visar inte råa agent- eller svarsdetaljer.

Äldre agenter som saknar käll-API kan ge 404 och har ingen fallback. Sidorna är
inte en ögonblicksbild: källor kan tillkomma eller försvinna under bläddringen,
och ett senare innehållsanrop kan därför misslyckas. Pluginet visar högst 5 000
källor och högst 1 MiB text i en dialog; list- och innehållsdialoger stängs och
rensas vid repo-/workspacebyte och när panelen stängs. Adress och token
kontrolleras medan en dialog är öppen, men kortvariga konfigurationsändringar
kan missas mellan kontrollerna. Samma adress och token bevisar inte samma
agent eller lagringsidentitet mellan anrop. Token är delad och ger ingen
fleranvändarisolering: alla med token kan läsa källor i andra projekt.
Funktionen och storleksgränserna är endast testade syntetiskt; ingen verklig
2c8, agentlagring eller LLM används i testerna.

Med **Välj källa för nästa tur** väljs en listad källa i sessionens kopplade
projekt och en separat varning måste bekräftas. Knappen kan därefter rensa
valet. Vid sändning förbrukas valet även vid fel; inget val innebär oförändrad
chatt. Källturen är en separat verktygsfri tur med den valda providern även i
det källstyrda standardläget: svaret är inte verifierat mot modelM8.
Källtexten kan lämna datorn, exempelvis till GitHub Copilot. Lagringen läser hela
källan (högst 1 MiB); högst 16 KiB läggs till i modellbegäran. Endast detta
tillägg gäller en tur: assistentens svar kan återge källan och sparas i
historiken. Det kan ingå i senare modellkontext och påverka senare
verktygsförfrågningar.

Pluginet skickar bara projekt- och käll-ID och kontrollerar agentens
`selectedProjectSourceChat`-kapabilitet och projektkopplingen före sändning;
äldre agenter utan kapabiliteten får ingen källtursbegäran och ingen fallback
görs. Repo, session, projektgeneration, adress och token kontrolleras; vid
ändrad kontext skickas inte meddelandet eller kastas det försenade svaret.
Kontroller och nätverksanrop är inte atomiska: en redan skickad begäran kan
slutföras och agenten eller lagringen kan bytas efter kontrollen även med samma
adress och token. Kontrollera agentversion och lagring innan användning. Delad
token ger ingen fleranvändarisolering. Funktionen är endast syntetiskt testad,
inte i Modeling Tool eller mot verkliga källor.

**Importera källa** läser endast en vanlig lokal fil, högst 1 MiB, med strikt
UTF-8-avkodning; användaren måste bekräfta innehållsbyteantal och projekt före
överföringen. Storlek, filidentitet och ändringstid jämförs före och efter
läsningen. En samtidig omskrivning med samma längd kan ändå undgå upptäckt på
filsystem med grov tidsupplösning eller utan filidentitet; ändra inte filen
under importen. Pluginet skickar de avlästa UTF-8-byten med agentens autentiserade,
immutabla `PUT /v1/projects/{id}/sources/{source_id}`-API. Försöket får ett
slumpmässigt UUID och behåller exakt samma UUID och text vid **Återuppta
import**; en möjlig konflikt ger 409 och kan inte skriva över befintligt
innehåll. Återuppta kräver en ny bekräftelse och varnar att deduplicering är
säker endast mot samma agent och lagring. Samma adress och token räcker inte
för att verifiera identiteten. Den sista repo-, session- och konfigurationskontrollen
görs på Swing-tråden precis före PUT, men en ändring kan fortfarande ske efter
kontrollen och innan nätverksanropet når agenten. Efter okänt utfall (till
exempel nätverksfel eller serverfel) bör lagringen verifieras innan återupptagning. **Överge
försök** raderar inte en källa som redan sparats; ett nytt försök kan därför
skapa en dubblett. Försökets text och UUID finns bara i panelens minne:
kontextbyte behåller försöket men blockerar överföring till ny kontext, medan
stängning av panelen förlorar retry-informationen. Importen påverkar inte
modell-/2c8-innehåll och gör ingen automatisk överföring.

Med **Skapa projekt** kan användaren uttryckligen ange ett namn och skapa ett lokalt JAIne-projekt via autentiserad `POST /v1/projects`. Det skapas ingen session, projektkoppling, 2c8-ändring eller policy. Före första POST och varje retry kontrolleras autentiserat `GET /v1/capabilities`; endast ett giltigt versions-1-svar som uttryckligen annonserar `projectCreation.idempotencyKey: true` tillåter POST. Äldre agenter, ogiltiga svar och misslyckade kontroller avvisas utan POST. Efter okänt utfall (inklusive nätverksfel, serverfel eller ogiltigt svar) behålls samma namn och slumpmässiga `Idempotency-Key` i panelen; **Återuppta projekt** skickar samma försök igen, aldrig ett nytt namn. En definitiv avvisning visas separat, men löser inte ett tidigare okänt utfall. **Överge försök** kräver uttrycklig bekräftelse och varnar för dubbletter vid ett nytt försök. En begäran som redan skickats kan slutföras efter repo- eller workspacebyte, men svaret visas inte i den nya kontexten; återuppta där för att bekräfta utfallet. Inget skickas automatiskt.

**Viktig begränsning:** Kapabilitetskontrollen och POST är separata anrop; säkerheten kräver att båda når en kompatibel agent och samma intakta projektlagring. Samma adress och token bevisar inte samma lagring efter omstart, proxybyte eller återställning; återuppta inte om detta är osäkert. Ändrad agentadress eller token blockerar återupptag tills konfigurationen återställts. Nyckeln finns endast i den öppna panelens minne och går förlorad när panelen stängs eller programmet startas om. Vid okänt utfall ska panelen därför hållas öppen och försöket återupptas; efter stängning måste användaren kontrollera projektlistan manuellt innan ett nytt försök. Namn är inte unika och en lista kan inte alltid bevisa vilket försök som lyckades. Funktionen är endast testad syntetiskt; verklig installation i Modeling Tool är inte verifierad.

Bygget kräver Java 21+, Maven och ett behörigt Extension Framework 2026.1.1. Normalt hämtas framework från den lokala Maven-repon, men `EF_JAR=/sökväg/till/ExtensionFrameworkMaven-2026.1.1.jar ./plugin/scripts/build.sh` använder den angivna filen direkt utan att installera eller kopiera den till Maven-cachen. Skriptet respekterar `JAVA_HOME` och söker annars lokalt efter Java som tidigare. Maven paketerar och relokerar Jackson 2.18.4, men inte Extension Framework; Apache 2.0-licens och Jacksons samt FastDoubleParsers notices och licenser ingår under `META-INF/`. Standardtoken `dev-change-me` är en offentlig utvecklingsdefault, inte en hemlighet; ange produktionsinställningar vid körning och lägg dem inte i byggda JAR-filer.

Pluginets tester använder endast en syntetisk lokal agent. Kör från reproten:

```bash
mvn -f plugin/pom.xml test
mvn -f plugin/pom.xml clean package
```

### Agent-smoke

```bash
curl -s http://127.0.0.1:8787/health
curl -s -H "Authorization: Bearer dev-change-me" -H "Content-Type: application/json" \
  -d '{"message":"lista repon","context":{"repositoryId":"46771adc-9ad0-4732-bad5-168514e2a53b"}}' \
  http://127.0.0.1:8787/v1/chat
```
