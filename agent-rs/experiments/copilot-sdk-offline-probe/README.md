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
  och `McpSamplingExecutionResult`). Det är **inte verifierat** att CLI
  1.0.117 accepterar RPC:n, en syntetisk serveridentitet, verktygsscheman,
  verktygsresultat eller att den utför exakt ett modellanrop.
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
separat verifieras för rätt livscykel (`src/generated/rpc.rs`). Detta kan representera
vem som får exekvera, men CLI:n äger fortfarande modellrundorna efter resume
och kontraktet skulle därför kräva ett separat uttryckligt läge, inte tyst
ersätta `LlmProvider::send`. Resultat från detta prov eller riktig autentisering
är ännu inte verifierade.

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
