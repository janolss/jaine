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

Ett avskilt chat-only-läge är tekniskt tänkbart, men ännu inte säkert inkopplat:
modellvalet och kontrollen av modellistan är i dag specifika för Ollama,
`source_grounded` kan starta modelM8 och sessionsval kan ändras även under aktiv
chatt. Innan en extern provider kan användas behöver agenten bland annat
uttryckligt opt-in, atomiskt sessionsbyte och en policy som hindrar att tidigare
historik eller projektkontext skickas till molnet utan avsiktligt medgivande.
SDK:ns timeout på `send_and_wait` avbryter inte i sig arbetet; abort, processtopp,
hemligheter, lokal runtime-lagring och rensning måste hanteras. En tom verktygslista
och ett lyckat syntetiskt svar ensamma bevisar inte dessa egenskaper.

SDK:ns [manuella verktygsexempel](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/examples/manual_tool_resume.rs)
låter värden svara på ett väntande verktygsanrop, men runtimen fortsätter
agentarbetet. [Terminalverktyg](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/src/types.rs)
stoppar efter ett lyckat anrop; misslyckanden kan fortsätta loopen.
`maxToolTurns` begränsar modellrundor, men är inte ett bevis för att SDK:n
överlämnar kontrollen före verktygsfasen. Detta blockerar fortfarande
Copilot i JAIne:s befintliga verktygsloop, separat från möjligheten att senare
införa ett uttryckligt chat-only-läge.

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
