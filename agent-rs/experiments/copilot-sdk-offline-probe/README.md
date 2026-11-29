# Copilot SDK: offline verifieringsgrind

Detta är ett separat experiment, inte en provider och inte ett Agent API. Det
lägger inte till SDK:n i agentens beroenden. Den testade Rust-SDK-versionen är
den publicerade `2.0.4`; testresultatet gäller inte automatiskt andra versioner.
`default-features = false` innebär att SDK-bygget varken hämtar
eller startar en runtime. Inga 2c8-data, riktiga autentiseringsuppgifter eller
externa modellförfrågningar behövs.

## Resultat och begränsningar

- `transport` använder enbart minnesströmmar och en fabricerad runtime. Det
  verifierar bland annat `Empty` med tom verktygslista, ett syntetiskt textsvar,
  och att en deklaration utan handler inte automatiskt ger verktygsresultat.
  Den fabricerade runtimen fortsätter avsiktligt trots terminalflaggan; det
  visar vad testdubblen gör, inte vad en riktig runtime skulle göra.
- `runtime` är ett separat, ignorerat macOS ARM64-test med den verifierade
  Copilot CLI `1.0.117` och en lokal syntetisk OpenAI-kompatibel BYOK-server.
  Runtimen startas med tom miljö, isolerad hemkatalog och `sandbox-exec`: all
  nätverkstrafik nekas utom utgående localhost till testserverns specifika port;
  läsning under `/Users` utanför experimentkatalogen och skrivningar utanför
  den nekas (metadata för katalogens föräldrar tillåts).
  Testet kontrollerar att modellförfrågan saknar verktyg och ger ett syntetiskt
  textsvar. Den använder inte Copilot-autentisering eller Copilot-modeller.
  Ett lyckat test bevisar inte hur runtimen hanterar otillåtna eller illvilliga
  verktygsförslag, verklig autentisering, modellåtkomst eller produktionens
  isolering. Testet körs inte i vanlig CI.

Agentens senare avskilda chat-only-läge beskrivs i [agentens README](../../README.md).
Det använder separata sessioner och processer och är inte kopplat till JAIne:s
2c8-verktygsloop. SDK:ns timeout på `send_and_wait` avbryter inte i sig arbetet;
agenten måste själv stoppa processen och rensa lokal runtime-lagring. En tom
verktygslista och ett lyckat syntetiskt svar ensamma bevisar inte säkerhet,
verklig Copilot-inloggning eller modellåtkomst.

SDK:ns [manuella verktygsexempel](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/examples/manual_tool_resume.rs)
låter värden svara på ett väntande verktygsanrop, men runtimen fortsätter
agentarbetet. [Terminalverktyg](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/src/types.rs)
stoppar efter ett lyckat anrop; misslyckanden kan fortsätta loopen.
`maxToolTurns` begränsar modellrundor, men är inte ett bevis för att SDK:n
överlämnar kontrollen före verktygsfasen. Detta blockerar fortfarande
Copilot i JAIne:s befintliga verktygsloop, separat från möjligheten att senare
införa ett uttryckligt chat-only-läge.

## Manuell verktygsresume: experimentutkast

`tests/manual_tools.rs` är en separat, ignorerad fixture. Den ändrar inte
produktionschatten. Den använder CLI 1.0.117,
SDK 2.0.4 och en syntetisk lokal OpenAI-kompatibel modell, utan autentisering,
verkliga promptar eller modelM8-data.

Tre separata sessioner försöker:

1. Begära ett deklarerat verktyg utan SDK-handler, kontrollera att anropet
   förblir väntande och sedan lämna ett syntetiskt resultat manuellt.
2. Skicka ogiltiga argument till samma verktyg, så att värdens kontroll
   avvisar dem och lämnar ett sanerat fel.
3. Be modellen föreslå det oregistrerade verktyget `bash`. Verktygslistan får
   bara innehålla fixtureverktyget, och en syntetisk markörfil får inte skapas.
   Den lokala kontrollen avvisar också ett oväntat verktygsnamn.

Testet har 60 sekunders timeout per fall, högst två modellförfrågningar och
avvisar mer än ett externt verktygsanrop. CLI-barnet får en tom ärvd miljö
och en egen privat katalog. Det kan startas med en `sandbox-exec`-profil som
nekar nätverk utom den specifika loopbackporten och kontrollerar att en annan
lokal port är blockerad. Alternativt kan hela testprocessen och CLI:n ärva en
gemensam profil som tillåter loopback generellt och nekar övrigt nätverk.
Verktyget saknar handler; `skip_permission` används
**endast för detta syntetiska verktyg**, medan övriga behörigheter nekas.
Det är inte ett förslag om generell behörighet i produktion.

Köraren och den lokala modellservern måste **också** startas i en separat
OS-sandbox med tom/explicit miljö, externt nätverk nekat och endast loopback
tillåtet. Begränsa läsning till nödvändiga test-/verktygsfiler och skrivning
till testets `scratch`; exponera inte användarens hem, autentisering eller
andra tjänster. Använd en yttre tidsgräns och begränsade resurser. Bygg separat
offline i en byggsandbox med `CARGO_BUILD_JOBS=1`, befintlig Cargo-target och
lokala cachar. Använd bara en i förväg verifierad CLI på `scratch/copilot`
och en lokal SDK-källa enligt förberedelserna nedan.

Byggkommandot från experimentkatalogen är
`cargo test --locked --offline --test manual_tools --no-run --message-format=json`.
Välj **exakt** `executable` för testmålet `manual_tools` i Cargo-utdata och kör
den binären i körsandboxen från experimentkatalogen med argumenten
`--exact manual_tool_resume_with_synthetic_model --ignored --nocapture`.
Ett godkänt test väntas rapportera ett passerat test; fel, timeout eller utebliven
verktygshändelse är inte ett godkänt resultat.

Om macOS nekar nästlade profiler kan testet och CLI:n i stället ärva samma
profil. Ange den verifierade testbinärens absoluta sökväg i `TEST_BIN` och kör
följande från experimentkatalogen:

```sh
ulimit -t 120
ulimit -f 2097152
env -i HOME="$PWD/sandbox-home" TMPDIR="$PWD/scratch" PATH=/usr/bin:/bin \
  JAINE_PROBE_INHERITED_SANDBOX=1 /usr/bin/sandbox-exec -p \
  "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:*\"))(allow network-outbound (remote ip \"localhost:*\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/scratch\"))(allow file-write* (subpath \"$PWD/sandbox-home\"))(allow file-write* (literal \"/dev/null\"))" \
  "$TEST_BIN" --exact manual_tool_resume_with_synthetic_model --ignored --nocapture
```

Variabeln `JAINE_PROBE_INHERITED_SANDBOX` får endast sättas tillsammans med
en sådan ärvd profil. Testet kontrollerar att ett externt anslutningsförsök
nekas, men kan inte självt verifiera alla profilens filbegränsningar.

Testet passerade lokalt med CLI 1.0.117, `Empty`-läge och en syntetisk modell.
Det verifierade väntande anrop, manuellt resultat, avvisade argument och
fortsättning samt ett försök med oregistrerat verktyg. En gemensam ärvd
sandbox nekade externt nätverk och begränsade skrivningar till provkataloger;
alla lokala loopbackportar var tillåtna, inte bara modellserverns. Läsning i
`/Users` var begränsad till experimentkatalogen och den exakta testbinären,
förutom metadata. CPU- och filstorleksgränser användes, men ingen minnesgräns.
En utebliven markör visar endast
det enskilda syntetiska försöket, inte att alla otillåtna verktyg eller sätt att
lämna processgruppen är omöjliga. Försöket verifierar inte riktig
Copilot-autentisering, modellåtkomst, JAIne:s produktionsisolering eller
säker överföring av verkliga modelM8-resultat till GitHub.

## Provider-endpoint: syntetiskt enstegsprov

SDK 2.0.4:s experimentella `session.provider.getEndpoint` beskrivs som en
ögonblicksbild för direkta inferensanrop till sessionens provider
(`src/generated/rpc.rs`, `SessionRpcProvider`). Ett anrop använder
`sessionId`; den valfria `modelId` väljer modellens wireformat.
Källan bevisar inte att CLI 1.0.117 stöder metoden eller att Copilot-konton
får användas för direkta anrop.

Wiretypen `ProviderEndpoint` (`src/generated/api_domain_models.rs`) omfattar:

* `baseUrl` och obligatoriska `headers`; valfri `apiKey`.
* `type`: `openai`, `azure`, `anthropic` eller experimentella `google`.
* Valfri `transport`: `http` eller `websockets`; valfri `wireApi`:
  `completions` eller `responses`. Okända varianter är möjliga.
* Valfri `sessionToken`: `header`, `token`, eventuellt `model` och
  `expiresAt`. Den beskrivs som kortlivad och roterande; klienten behöver
  förnya via `getEndpoint`, även eventuellt efter 401/403
  (`src/generated/api_domain_shared.rs`, `ProviderSessionToken`).

Endpointen och samtliga fält ska behandlas som potentiella hemligheter.
SDK-typen har bland annat `Debug` och serialisering; skriv inte ut, logga,
snapshotta eller lagra hela objektet. Temporära/modellbundna uppgifter,
rotation, sessionsbindning, oavsiktlig vidarebefordran, kontoåtkomst och
Copilots villkor är **produktionsblockerare** tills de är separat granskade
och verifierade. Källan säger inte att alla endpoints har en sådan token;
den säger att token *kan* förekomma. Ingen verklig endpoint eller
autentisering har hämtats eller verifierats här.

`tests/provider_endpoint.rs` är en separat ignorerad fixture. Den isolerade,
offlinebyggda körningen som rapporterades 2026-11-29 passerade kontrollerna
för spärrad extern trafik och annan loopbackport, men stoppade efter 3,85 s
med `BLOCKED: endpoint RPC unsupported or rejected`. Inga endpointuppgifter
eller modellsteg verifierades. Den generiska feltexten fastställer inte om
RPC:n saknas, avvisades eller misslyckades på annat sätt.

En andra isolerad körning med sanerad felklassificering rapporterades ge
`rpc-internal-error` (JSON-RPC `-32603`) efter 2,61 s. Ingen modellrunda
utfördes. Även detta är en **blockerad verifieringsgrind**, inte bevis för
felorsaken, för att metoden saknas eller för fungerande Copilot-åtkomst.

### Syntetiskt kontrollprov för modellidentifierare

SDK 2.0.4 beskriver i `src/types.rs`, `ProviderModelConfig`, att `id` är
providerlokalt och att det valbara sessions-ID:t är `provider/id`; `wireModel`
är däremot namnet som skickas till modellservern, och `modelId` på själva
modellkonfigurationen är enligt SDK ett välkänt modell-ID för uppslag av
agentkonfiguration och standardgränser. Fixturens värde är syntetiskt, inte
bevisat känt för CLI:n. Det experimentella
`ProviderGetEndpointRequest.modelId` beskrivs separat som valfri avgränsning
för endpointens wireformat; den utelämnade varianten använder sessionens val
(`src/generated/api_domain_models.rs`; `src/generated/rpc.rs`,
`get_endpoint_with_params`). Källan bevisar inte vilken identifierare CLI
1.0.117 accepterar i endpoint-RPC:n eller att detta orsakade `-32603`;
någon implementeringskälla för den verifierade CLI:n har inte belagt det.

Fixturen har därför, utöver ursprungsfallet, fem separata tester. Alla
använder samma syntetiska provider `fixture`, samma
providerlokala ID och wiremodell `synthetic-model`, samma sandbox och en ny
session per fall:

* `byok_endpoint_one_host_owned_step`: sessionsval `synthetic-model`,
  utelämnad endpoint-`modelId` — tidigare blockerad baseline.
* `byok_bare_selection_bare_scope`: samma sessionsval, endpoint-`modelId`
  `synthetic-model`.
* `byok_bare_selection_explicit_scope`: samma sessionsval, endpoint-`modelId`
  `fixture/synthetic-model`.
* `byok_qualified_selection_implicit_scope`: sessionsval
  `fixture/synthetic-model`, utelämnad endpoint-`modelId`.
* `byok_qualified_selection_bare_scope`: kvalificerat sessionsval,
  endpoint-`modelId` `synthetic-model`.
* `byok_qualified_selection_explicit_scope`: kvalificerat sessionsval och
  samma explicita endpoint-`modelId`.

Användaren rapporterade en seriell körning av alla sex med verifierad CLI
1.0.117 och portbegränsad sandbox: samtliga nådde endpoint-RPC:n och gav
`rpc-internal-error` (JSON-RPC `-32603`), utan inferens. Den totala tiden var
14,86 s. Alla sex verifieringsgrindar är därmed blockerade; resultatet
fastställer varken felorsak eller metodstöd.

Jämförelsen isolerar dessa två skillnader i den syntetiska konfigurationen.
Om någon variant når en matchande, autentiseringsfri loopbackend kontrollerar
den samma enstegsgrind som baseline. Ett ändrat utfall identifierar inte
ensamt mekanismen och säger inget om en verklig Copilot-endpoint, villkor,
tokenrotation eller produktionsstöd. Ett fel eller en timeout är fortfarande
`BLOCKED`; ingen hemlighet, rå RPC-feltext eller okänd endpoint loggas.

Fixturen skapar en `Empty`-session med syntetisk lokal BYOK och anropar
enbart `getEndpoint`, inte `session.send`. Svaret avvisas innan
inferens om det innehåller API-nyckel, sessionstoken eller några headers,
inte exakt motsvarar testets `http://127.0.0.1:<port>/v1`, eller inte uttryckligen
har `openai`/`http`/`completions`. Kontrollera aldrig värdena genom att skriva
ut dem. Den uppdaterade fixturen klassificerar RPC-fel med fasta kategorier
från SDK:ns `ErrorKind` och kända JSON-RPC-felkoder, utan
att skriva felinnehåll eller endpointfält. En kategori är inte i sig bevis
för grundorsaken. Övriga avvikelser ger generiska `BLOCKED`-meddelanden.

Först efter dessa kontroller skickar **värden**, inte CLI:n, exakt en
syntetisk HTTP-request med verktygsschema till den redan bundna loopbackporten
och kontrollerar ett strukturerat `tool_calls`-förslag och syntetiska
argument. Anslutningen använder en hårdkodad loopbackadress och sökväg,
ingen DNS, endpointheader, proxy eller redirect. Modellen får endast svara
syntetiskt; fixturen exekverar inga verktyg och kräver en förfrågan, inga
verktygshändelser och ingen händelseförlust. Ett lyckat prov skulle visa en
hostägd **lokal BYOK**-modellrunda, inte att JAIne:s befintliga provider,
verktygsloop, autentisering, Copilot/CAPI eller produktionsisolering fungerar.
Det verifierar inte verktygsuppföljning, simultana sessioner eller rotation.

Efter samordning: förbered hashverifierad CLI och lokal SDK-källa enligt
avsnittet nedan, använd befintlig Cargo-target och bygg offline med ett jobb:

```sh
CARGO_BUILD_JOBS=1 cargo test --locked --offline --test provider_endpoint --no-run --message-format=json
```

Välj exakt `executable` för testmålet från Cargo-utdata och ange dess
absoluta sökväg i `TEST_BIN`. Välj en ledig hög loopbackport i `TEST_PORT`
(exempelvis `38765`). Kör från experimentkatalogen under ärvd nätverks- och
filisolering som enbart tillåter just den porten:

```sh
TEST_PORT=38765
ulimit -t 120
ulimit -f 2097152
env -i HOME="$PWD/sandbox-home" TMPDIR="$PWD/scratch" PATH=/usr/bin:/bin \
  JAINE_PROBE_INHERITED_SANDBOX=1 JAINE_MODEL_PORT="$TEST_PORT" /usr/bin/sandbox-exec -p \
  "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:$TEST_PORT\"))(allow network-outbound (remote ip \"localhost:$TEST_PORT\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/scratch\"))(allow file-write* (subpath \"$PWD/sandbox-home\"))(allow file-write* (literal \"/dev/null\"))" \
  "$TEST_BIN" --exact byok_endpoint_one_host_owned_step --ignored --nocapture
```

För att reproducera jämförelsen: använd samma profil och variabler men ersätt
testbinärens argument med `--ignored --nocapture --test-threads=1`. Kör
fallen seriellt eftersom de använder samma fasta port. Ett fall som
misslyckas fortsätter inte inom den sessionen; övriga testfall är separata.

Testet har 60 sekunders yttre testtimeout, avgränsar request och svar till
64 KiB och avbryter processgruppen samt raderar sin privata katalog vid
avslut. Kontrollera efteråt kvarvarande barn och provfiler; drop-skydd är
inte bevis mot processer som lämnar gruppen. Fixturen kräver uttryckliga
sandboxavslag för ett externt anslutningsförsök och en annan loopbackport;
den kontrollerar inte hela filprofilen. Om profilen inte fungerar, stoppa
utan att köra CLI oskyddat. Saknad RPC, okänt format, annan endpoint eller
uppgifter är en blockerare, inte ett godkänt prov eller en anledning att
skicka dem vidare.

## Undersökning: ett modellsteg eller uttrycklig paus

**Slutsats:** Det manuella provet visar att ett deklarerat externt
verktygsanrop kan vänta på värden, men **inte** att JAIne styr modellens
hela verktygscykel. Efter värdens svar producerade CLI:n ytterligare en
modellförfrågan. Det nuvarande
[`LlmProvider::send`](../../src/provider.rs) tar meddelanden och scheman och
returnerar ett `Message`; JAIne:s [loop](../../src/chat.rs) äger därefter
validering, körning och nästa modellsteg. Att ersätta det kontraktet med en
CLI-styrd agentloop vore en beteendeförändring, inte en vanlig provider.

Källkontrollen nedan avser SDK-arkivet `copilot-sdk-2.0.4.crate` med hashen
nedan. `sdk/rust/` är den lokalt extraherade källan; dess genererade protokoll
garanterar inte att varje RPC stöds av den paketerade CLI 1.0.117.

* `session.send` startar en sessionstur, och `send_and_wait` väntar på att
  agenten avslutar turen, inte på ett enskilt modellförslag
  (`sdk/rust/src/session.rs`, `send_and_wait`; `src/generated/rpc.rs`,
  `SessionRpc::send`). Timeout på väntan avbryter inte nödvändigtvis turen.
  `max_tool_turns` begränsar logiska modellrundor; det är inte ett överlämnande
  av loopen. Terminalverktyg avslutar efter lyckat verktygssvar, men fel kan
  fortsätta (`src/types.rs`, `Tool::is_terminal` och
  `SessionExecutionOptions`).
* `external_tool.requested` innehåller namn, argument, sessions-, verktygs-
  och begärande-ID. En deklaration utan handler besvaras inte automatiskt av
  SDK-dispatchern (`src/session.rs`, grenen `ExternalToolRequested`).
  Värden kan svara via experimentella `session.tools.handlePendingToolCall`
  och fråga efter väntande anrop med `listPendingRequests`
  (`src/generated/rpc.rs`, `SessionRpcTools`). Att svara återupptar dock
  CLI:ns tur; händelsen är inte ett verifierat fristående modellsteg.
* Kandidaten `session.mcp.executeSampling` beskrivs som MCP-sampling på
  uppdrag av en MCP-server (`src/generated/rpc.rs`, `SessionRpcMcp`).
  Inparametern är en rå `CreateMessageRequest` och resultatet beskrivs som
  ett `CreateMessageResult`, med möjlig verktygsutökning
  (`src/generated/api_domain_integrations.rs`, `McpExecuteSamplingParams`
  och `McpSamplingExecutionResult`). I det isolerade provet nedan nådde ett
  direkt RPC-anrop med syntetisk serveridentitet modellen och returnerade
  text. Verktygsschemat följde däremot inte med till modellen; stöd för
  verktygsresultat och ett JAIne-ägt modellsteg är inte verifierat.
* Det typade Rustfältet `McpExecuteSamplingRequest` är i 2.0.4 en tom
  serialiserbar struct, trots beskrivningen av ett opakt rått anrop. Den
  typade metoden kan därmed inte uttrycka de nödvändiga fälten.
  `Client::call` tar däremot en `serde_json::Value` och är en möjlig väg för
  ett isolerat protokollprov, inte en verifierad produktionsintegration
  (`src/lib.rs`, `Client::call`; `src/generated/api_domain_integrations.rs`,
  `McpExecuteSamplingRequest`). RPC:n är experimentell.
* `llmInference.*` registrerar en **transportcallback för förfrågningar som
  CLI:n själv initierar**, inte en klientmetod för ett nytt modellsteg
  (`src/copilot_request_handler.rs`; `src/generated/rpc.rs`,
  `ClientRpcLlmInference`). `session.completions.request` gäller
  editorkomplettering, inte modellens verktygsanrop. Den experimentella
  `session.provider.getEndpoint` beskriver ett alternativ för direkt
  provideråtkomst, men kan returnera API-nyckel, headers och roterande
  sessionstoken (`src/generated/rpc.rs`, `SessionRpcProvider`;
  `src/generated/api_domain_models.rs`, `ProviderEndpoint`). Den är inte
  verifierad för Copilot-kontoåtkomst och ska inte användas med riktiga
  uppgifter eller loggas i detta experiment. Ett senare separat BYOK-prov kan
  undersöka endpointens wireformat och rotation mot loopback; okänd endpoint,
  transport eller omdirigering ska avvisas innan några uppgifter skickas.
  Copilot-endpoint, villkor och verklig autentisering kräver separat
  verifiering och godkännande.

### Föreslaget nästa avgränsade prov

I en separat syntetisk fixture: starta verifierad CLI och lokal BYOK-modell
under samma nätverks-/filisolering som ovan. Skapa en `Empty`-session utan
verktyg och utan `session.send`. Anropa via `Client::call` den experimentella
`session.mcp.executeSampling` med syntetiska `sessionId`, `requestId`,
`mcpRequestId`, `serverName` och ett rått `request` med syntetiska MCP-
meddelanden och ett syntetiskt verktygsschema. Använd vid behov en lokal
syntetisk MCP-server, men kringgå inte eventuella behörighetskrav. Fånga endast
syntetiska värden.

Godkänn inte provet förrän det visar **exakt en** lokal modellförfrågan,
ett strukturerat verktygsförslag tillbaka till värden, inga automatiska
verktygshändelser, markör för dold exekvering eller ytterligare
modellförfrågningar, samt korrekt avbrott/rensning. Gör därefter en separat
begäran med värdens syntetiska
verktygsresultat och verifiera korrelation och slutsvar; testa även ogiltiga
argument, okända verktyg och timeout. Om metoden saknas, kräver ett genuint
väntande MCP-anrop, tappar verktygsfält eller fortsätter automatiskt är detta
en konkret blockerare, inte stöd för en provider.

Ett alternativt **uttryckligt pausat** kontrakt måste vara tillståndsfullt:
`start` ger sluttext eller en begränsad lista förslag med opaka anrops-ID;
JAIne validerar och exekverar, och en explicit `resume` med samma sessions- och
anropsbindning lämnar resultatet. Tillåt högst en aktiv tur per bunden session
och fastställ ett entydigt beteende för flera förslag innan de accepteras.
Nekade/förlorade/dubbla händelser och timeout ska stänga säkert utan
automatisk omkörning; en avbruten väntan är inte bevis på att CLI-arbetet
stannat. Återstart får inte återanvända osäkert väntande anrop eller resultat.
`session.abort` respektive samplingens `cancelSamplingExecution` behöver
separat verifieras för rätt livscykel (`src/generated/rpc.rs`). Detta kan
representera vem som får exekvera, men CLI:n äger fortfarande modellrundorna efter resume
och kontraktet skulle därför kräva ett separat uttryckligt läge, inte tyst
ersätta `LlmProvider::send`. Riktig autentisering är inte verifierad.

## Samplingkandidat: observerat resultat

Enligt den isolerade körning som rapporterades 2026-11-29 nådde den första
direkta `executeSampling`-förfrågan den syntetiska modellen, men modellens
request saknade `tools` trots att MCP-requesten innehöll verktygsschema.
När modellen svarade med syntetisk text hade resultatets `content` typen
`text`, inte `tool_use`. Provets verifieringsgrind **misslyckades**.
Detta visar inte att alla andra samplingvarianter saknar verktygsstöd och
verifierar inte följdanrop, avbokning eller verklig Copilot-åtkomst.

`tests/mcp_sampling.rs` är en separat ignorerad fixture. Den återanvänder
mönstret med hashverifierad CLI, privat
testkatalog, tom barnmiljö, `Empty`, deny-all och lokal syntetisk
OpenAI-kompatibel modell. Den gör ingen `session.send` och registrerar inga
sessionsverktyg. Enbart rå `Client::call` skickar ett syntetiskt
`session.mcp.executeSampling`-anrop med verktygsschema i MCP-requesten.
Fyra separata fall kräver:

1. Ett exakt modellanrop, ett strukturerat `tool_use` med känt namn,
   argument och ID, ingen automatisk verktygshändelse eller fortsättning;
   därefter ett **separat** samplinganrop som innehåller just det ID:t och
   värdens syntetiska resultat och ger ett slutsvar efter ett andra modellanrop.
2. Att ett förslag med ogiltiga argument returneras strukturerat och avvisas
   av värdens allowlist/argumentkontroll utan följdanrop.
3. Att ett oregistrerat `bash`-förslag returneras strukturerat och avvisas,
   utan markeringsfil eller följdanrop.
4. Att ett avsiktligt upphängt modellsvar når tidsgränsen, följt av
   `cancelSamplingExecution` med bekräftad signalering och ett avslutat
   samplinganrop med `action: cancelled`.

Testet begränsar modellservern till högst två anslutningar i första fallet
och en i varje övrigt fall; varje request begränsas till en megabyte.
Händelseförlust, RPC-avslag, uteblivet verktygsfält, extra modellsteg,
misslyckad avbokning eller timeout ger testfel med `BLOCKED`, inte success.
RPC-fel visar felkategori/kod men inte råa svar. Fixturen fabricerar ingen
väntande MCP-serverförfrågan och kringgår inte behörighetskrav.

### Wireform och capabilities: statisk källgranskning

* Det lokalt cachade MCP-Rust-SDK:t `rmcp` 3.12.0, som agentens
  `Cargo.lock` refererar till, modellerar SEP-1577 i
  [`src/model.rs`](https://docs.rs/crate/rmcp/3.12.0/source/src/model.rs):
  `CreateMessageRequestParams` har `messages`, `maxTokens`, valfria `tools`
  och valfria `toolChoice`; verktygets `inputSchema` finns i
  [`src/model/tool.rs`](https://docs.rs/crate/rmcp/3.12.0/source/src/model/tool.rs).
  Den första requestens fältnamn i fixturen stämmer med dessa typer.
  `toolChoice` är valfritt; `{"mode":"required"}` är en tänkbar separat
  syntetisk variant, inte ett belägg för att fältet krävs eller fungerar i
  CLI 1.0.117.
* Samma SDK modellerar `tool_use` och `tool_result`, där resultatet använder
  `toolUseId`; innehåll kan vara ett objekt eller en array. Dess validering
  kräver matchande verktygs-ID och rätt roller. Detta ger stöd för den
  **avsedda** separata följdrequestens form, men den har inte nått den
  verifieringsgrinden i det rapporterade provet. Dessa typer beskriver
  `rmcp` 3.12.0, inte den interna implementationen i CLI 1.0.117.
* I `rmcp` 3.12.0 anger MCP-klientens annonserade
  `capabilities.sampling.tools` stöd för `tools` och `toolChoice`
  ([`src/model/capabilities.rs`](https://docs.rs/crate/rmcp/3.12.0/source/src/model/capabilities.rs)).
  [`Peer::create_message`](https://docs.rs/crate/rmcp/3.12.0/source/src/service/server.rs)
  avvisar dessa fält om den capabilityn saknas. `sampling: {}` ensamt
  annonserar inte `sampling.tools`. Det är en möjlig viktig skillnad mot
  provets direkta RPC, som inte har någon genuin MCP-handshake. Källan är
  inte i sig bevis för vad CLI annonserar eller att denna capability påverkar
  `executeSampling`-RPC:ns mappning; handshakeutfallet beskrivs nedan.
* Copilot-SDK 2.0.4 dokumenterar `session.eventLog.registerInterest` för
  `sampling.requested`, vilket kan påverka om runtimen överlämnar en väntande
  begäran till konsumenten (`src/generated/api_domain_services.rs`,
  `RegisterEventInterestParams`). Det är en separat händelsegrind, inte MCP-
  handshake-capability eller bevis för verktygsstöd. `SessionEvent::data` är
  rå JSON, men den genererade `SamplingRequestedData` deklarerar bara
  servernamn, MCP-ID och begärande-ID, inte själva `request`; om råhändelsen
  innehåller mer måste kontrolleras i ett faktiskt syntetiskt prov.
* `rmcp` 3.12.0 är en senare implementation som markerar sampling som
  deprekerad av SEP-2577. Det ändrar inte vad CLI 1.0.117 gjorde och
  verifierar inte framtida kompatibilitet.

### Genuin MCP-handshake: observerad capability-blockerare

`tests/mcp_sampling_handshake.rs`, `src/bin/synthetic_mcp_sampling.rs` och
`src/synthetic_sampling.rs` är ett separat syntetiskt prov. Enligt den
isolerade körning som rapporterades 2026-11-29, med hashverifierad CLI
1.0.117 under ärvd nätverks- och filisolering, blev utfallet
`protocol=2025-11-25`, `sampling=true`, `sampling.tools=false`. Testet
stoppade före samplingförfrågan; inget modell- eller verktygsanrop begärdes.

Det blockerar den här verktygsvägen för just den verifierade CLI:n och
konfigurationen, men bevisar inte att alla andra integrationer saknar stöd.
Testet förblir avsiktligt **ignorerat** och misslyckas som verifieringsgrind
för aktuell runtime, i stället för att rapportera capability-blockeraren som
godkänt. Någon väntande samplinghändelse, verktygsförslag, timeout/avbokning,
följdanrop eller produktionsfunktion verifierades inte i denna körning.

Provet är utformat för att skilja handshake/händelsevägen från den redan
prövade direkta RPC-vägen:

1. Starta en minimal syntetisk stdio-MCP-server med samma fil- och
   nätverksskydd. Den rapporterar förhandlad `protocolVersion` och enbart
   vilka capabilities som är närvarande, aldrig råa headers eller hemligheter.
   Den exponerar inga modellverktyg och väntar på en lokal testsignal efter
   `initialize`/`notifications/initialized`, så värden hinner prenumerera.
   Ingen `session.send` eller automatisk verktygskörning används.
2. Registrera explicit intresse för `sampling.requested`; om sessionen
   materialiserar servern för tidigt kan en explicit serverkonfiguration
   efter registreringen undersökas (`session.mcp.list` kan enligt SDK starta
   servern). Misslyckad registrering, serverstart eller utebliven händelse
   är en blockerare, inte skäl att ändra behörigheter eller fabricera en
   väntande begäran.
3. Servern redovisar enbart förhandlad version och om `sampling` respektive
   `sampling.tools` är objekt i klientens `initialize`. Saknas den senare
   skickas **inget** MCP-samplinganrop med verktyg; testet rapporterar en
   capability-blockerare. Om capabilityn finns skickar servern en syntetisk
   `sampling/createMessage` med verktygsschema och håller anropet väntande.
4. För varje äkta `sampling.requested`: verifiera sessions-/serverbindning,
   MCP-ID och eventets request-ID. Använd serverns exakt kända syntetiska
   request och MCP-ID med `executeSampling` samt ett **eget unikt**
   exekverings-ID för eventuell `cancelSamplingExecution`; förväxla inte
   detta med eventets UI-request-ID. Om råhändelsen innehåller en request,
   kontrollera att den motsvarar serverns innan den används.
5. Jämför modellens syntetiska request: saknas `tools` också här är denna
   handshakevariant blockerad; finns den, kräv exakt ett modellsteg och ett
   strukturerat `tool_use` utan exekvering eller fortsättning. Efter
   värdvalidering levereras samplingresultatet till den väntande servern via
   `session.ui.handlePendingSampling`, korrelerat med eventets UI-request-ID;
   dess typade response är också en tom struct i SDK 2.0.4, så ett rått
   syntetiskt JSON-anrop behöver granskas separat. Servern ska verifiera
   sitt MCP-svars-ID. Servern erbjuder inga verktyg och testet avvisar
   verktygshändelser, dubbla samplinghändelser och extra modellanrop.

Även om en genuin request skulle lyckas återstår att visa att denna MCP-väg
kan användas inom JAIne:s providerkontrakt utan en konkurrerande agentloop.
Ingen sådan slutsats följer av textprovet eller av capabilityn ensam. Det nya
provet använder inte `toolChoice`, och testar inte separat uppföljning,
okända/ogiltiga verktygsförslag eller avbokning. Dessa kräver separata fall.
En tom eller modifierad `tools`-array till modellen ger testfel även om
runtimen returnerar text. `BLOCKED` betyder inte automatiskt att CLI saknar
funktionen: wireform, händelsestöd och serverstart måste också utredas.

Servern använder stdio-JSON-RPC med en JSON-rad per meddelande, svarar på
`initialize`, `tools/list` och `ping`, och sänder högst ett
`sampling/createMessage` först efter en privat testsignal. Den har inga
exekverbara MCP-verktyg, svarar fel på `tools/call` och lagrar endast
syntetisk status i den privata provkatalogen. Dess process startas av CLI:n
och ärver sandboxen; testet använder inga autentiseringsuppgifter.

Efter samordning: bygg offline med ett byggjobb och den befintliga
Cargo-targetkatalogen. Välj exakt `executable` för binärmålet respektive
testmålet i JSON-utdata:

```sh
CARGO_BUILD_JOBS=1 cargo build --locked --offline --bin synthetic_mcp_sampling --message-format=json
CARGO_BUILD_JOBS=1 cargo test --locked --offline --test mcp_sampling_handshake --no-run --message-format=json
```

Ange binärernas absoluta, kanoniska sökvägar i `SERVER_BIN` och `TEST_BIN`
och kör från experimentkatalogen under den ärvda profilen:

```sh
ulimit -t 120
ulimit -f 2097152
env -i HOME="$PWD/sandbox-home" TMPDIR="$PWD/scratch" PATH=/usr/bin:/bin \
  JAINE_PROBE_INHERITED_SANDBOX=1 JAINE_MCP_SERVER_BIN="$SERVER_BIN" \
  /usr/bin/sandbox-exec -p \
  "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:*\"))(allow network-outbound (remote ip \"localhost:*\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(allow file-read* (literal \"$SERVER_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/scratch\"))(allow file-write* (subpath \"$PWD/sandbox-home\"))(allow file-write* (literal \"/dev/null\"))" \
  "$TEST_BIN" --exact genuine_mcp_sampling_handshake --ignored --nocapture
```

Provet har 75 sekunders yttre testtimeout, mindre RPC-gränser, högst ett
modellanrop och högst 128 MCP-ramar om 64 KiB vardera. Vid avsaknad av
`sampling.tools` väntas ett tydligt `BLOCKED` efter capabilityrapporten,
inte ett passerat test. Om capabilityn finns krävs korrelerad väntande
händelse, ett strukturerat giltigt verktygsförslag och korrekt MCP-svar för
godkänt. Kontrollera efteråt kvarvarande processer och provkataloger på samma
sätt som för föregående fixture. Profilen tillåter alla loopbackportar och
testet verifierar inte hela filprofilen eller produktionens isolering.

Använd samma förberedda, hashverifierade SDK och CLI som ovan. Bygg **först
efter samordning**, offline med ett byggjobb och befintlig target:

```sh
CARGO_BUILD_JOBS=1 cargo test --locked --offline --test mcp_sampling --no-run --message-format=json
```

Välj exakt `executable` för målet `mcp_sampling` från Cargo-utdata. Kör
därefter från experimentkatalogen med dess absoluta sökväg i `TEST_BIN`;
följande är en ärvd sandbox för både modellserver och CLI:

```sh
ulimit -t 120
ulimit -f 2097152
env -i HOME="$PWD/sandbox-home" TMPDIR="$PWD/scratch" PATH=/usr/bin:/bin \
  JAINE_PROBE_INHERITED_SANDBOX=1 /usr/bin/sandbox-exec -p \
  "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:*\"))(allow network-outbound (remote ip \"localhost:*\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/scratch\"))(allow file-write* (subpath \"$PWD/sandbox-home\"))(allow file-write* (literal \"/dev/null\"))" \
  "$TEST_BIN" --ignored --nocapture --test-threads=1
```

Fyra godkända testfall är förväntat utfall om kandidaten stöds fullt ut;
ett eller flera `BLOCKED` är ett misslyckat prov, inte ett godkännande.
Varje fall har högst 60 sekunders yttre testtimeout, med kortare tidsgränser
för RPC och avbokning. Vid fel försöker fixturens drop-skydd döda CLI:ns
processgrupp, avbryta servern och radera sin privata testkatalog. Granska
efteråt att inga barnprocesser eller `scratch/sampling-*` från körningen
finns kvar; drop-skydd är inte bevis mot processer som lämnar gruppen.
Profilen tillåter **alla loopbackportar**, så den isolerar inte från andra
lokala tjänster; säkerställ att inga känsliga lokala tjänster exponeras.
Testet kontrollerar endast att ett externt anslutningsförsök nekas, inte hela
filprofilen. Ingen minnesgräns sätts. Varken verklig Copilot-autentisering,
produktionens isolering eller alla möjliga verktygsexekveringar verifieras.

## Förbereda lokalt

Förbered två redan hämtade arkiv i experimentkatalogen. Inga arkiv eller SDK-filer
ska checkas in. Den första är källarkivet för den publicerade SDK-versionen:

- `sdk.crate`: `copilot-sdk-2.0.4.crate`, SHA-256
  `c2f10f1fad9eb75f0c70428777eb536f12197863584c517b5b8df7b1424d0943`
- `runtime.tar.gz`: officiella `copilot-darwin-arm64.tar.gz` för CLI
  `1.0.117`, SHA-256
  `081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`

Arkiven kan hämtas från [crates.io](https://static.crates.io/crates/copilot-sdk/copilot-sdk-2.0.4.crate)
respektive [CLI-releasen](https://github.com/github/copilot-cli/releases/tag/v1.0.117).
Verifiera före extraktion:

```sh
echo 'c2f10f1fad9eb75f0c70428777eb536f12197863584c517b5b8df7b1424d0943  sdk.crate' | shasum -a 256 -c
echo '081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc  runtime.tar.gz' | shasum -a 256 -c
mkdir -p sdk/rust scratch sandbox-home
tar -xzf sdk.crate -C sdk/rust --strip-components=1
tar -xzf runtime.tar.gz -C scratch copilot
```

Testet verifierar även själva runtimefilens SHA-256. Förbered Cargo-beroendena
separat; dessa kommandon använder endast lokal cache och laddar inte ned något:

```sh
cargo test --locked --offline --test transport
cargo test --locked --offline --test runtime -- --ignored
```

För `transport` användes dessutom macOS-profilen
`(version 1) (allow default) (deny network*)`. Runtime-testets barnprocess har
sin egen begränsade profil; dess lokala server måste få lyssna på loopback.
Radera arkiv och katalogerna `sdk`, `scratch` och `sandbox-home` efteråt.
