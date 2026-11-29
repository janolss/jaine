# Syntetiskt BYOK-prov med ärvd sandbox

`copilot_byok_inherited.rs` är en separat, ignorerad testfixture för macOS
ARM64. Den startar ingen extra sandbox: hela testprocessen, modellservern
och den verifierade CLI:n måste ärva **en** förberedd OS-sandbox. Inga
produktionsinställningar ändras.

Fixturen skapar två skilda JAIne-sessioner och interfolierar två turer per
session (A1, B1, A2, B2). Varje prompt och svar är unikt och syntetiskt.
En färsk CLI-process startas per tur och skickar endast till en syntetisk
modell på en bestämd loopbackport. Modellservern kräver aktuell prompt och
tidigare egna turer med rätt roller och ordning, avvisar alla andra syntetiska
turmarkörer och repository-ID i hela förfrågan och accepterar inga verktyg.
Den returnerar turens eget syntetiska svar. Efter varje tur och vid avslut
kontrolleras sparad historik. Provet är utformat för att pröva historikimport
och isolering mellan interfolierade sessioner.

Providerkonfigurationen är testendast lokal BYOK; ingen PAT eller annan
autentisering används. Ett lyckat prov visar **inte** Copilot-inloggning,
konto-/modellåtkomst, JAIne:s verktygsägda providerloop, verktygsexekvering,
verktygsuppföljning eller produktionssäkerhet. Det anropar den interna
textchattvägen direkt, inte webb- eller HTTP-API:t.

Ordinarie CI kör inte denna ignorerade CLI-fixture. Dess separat filtrerade
prov av paketerad modelM8 påverkar inte denna fixture.

## Experimentellt källgrundat webbflöde

Den separata ignorerade fixturen
`copilot::tests::byok_inherited::real_byok_grounded_web_inherited_sandbox`
kräver samma ärvda sandbox och hashverifierade CLI. En enda lokal port serverar
JAIne:s webb-API, en syntetisk OpenAI-kompatibel BYOK-modell och en syntetisk
modelM8/MCP-server. Den skapar en uttryckligt vald Copilot–2c8-session, skickar
en syntetisk fråga via `/v1/chat`, och kräver en JSON-plan, JAIne:s
`list_repositories`-anrop och ett källgrundat svar. Modellservern kräver att
förfrågan saknar verktyg, repo-ID, syntetiska credentials och MCP-resultat.
Fixturen kontrollerar en observerad CLI-processgrupp och tom runtimekatalog.

Använd samma förberedelse och sandbox som nedan men byt det exakta testnamnet
i körkommandot. Den vanliga tvåsessionsfixturen ersätts inte av detta prov.
[Separat GitHub-macOS-körning 46291217405](https://github.com/janolss/jaine/actions/runs/46291217405)
passerade med fixture-head `c333f2a7f17caad5bc53641e5ed923cbedff009d`
och runner-head `35c53be`. Den låsta CLI-binärens SHA-256 var
`154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a`,
och arkivets `081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`.
En exakt fixture passerade på 8,98 sekunder. Preflight bekräftade tillåten
fil- och loopbacktrafik, nekad filläsning/-skrivning samt `EPERM` för annan
loopbackport, annan loopbackadress och TEST-NET-1. Observerad processgrupp
och runtimekatalog var städade; runnern rapporterade att dess egna filer
tagits bort. Det bevisar inte säker radering, processer som lämnat gruppen,
alla fil-/nätverksoperationer eller isolering mot andra lokala processer.

Provet använder inga faktiska Copilot-konton, externa modeller, credentials,
modelM8 eller 2c8-data och bevisar inte autentisering, verklig modellkvalitet
eller allmän sandboxsäkerhet.

## Verifierat interfolierat syntetiskt runnerprov

[GitHub Actions-run 46278155116](https://github.com/janolss/jaine/actions/runs/46278155116)
passerade på en separat GitHub-hostad macOS ARM64-VM. Runnerjobbet byggde och
körde exakt fixture-head `9878eed909269b3d736c1ed6e1b6c6646b9f975f`, inte
den senare dokumentationscommiten. Runner-head var
`aab111be15422a94694284f7954f392c4f46f215`; enda ändringen från den tidigare
granskade runnern `21cae049c905c54a860345c935505d397540347d` var fixturpinnen.

- CLI-arkiv och binär hashverifierades. Lokal syntetisk BYOK användes utan
  PAT eller annan autentisering; preflight och fixture ärvde samma testsandbox.
- Före CLI-start lyckades tillåten filläsning/-skrivning och loopbacktrafik
  till `127.0.0.1:38765`. Otillåten filläsning och -skrivning nekades.
  Anslutning till `127.0.0.1:38766`, `127.0.0.2:38765` och `192.0.2.1:443`
  gav var och en `EPERM`.
- Exakt den ignorerade fixturen passerade: `1 passed`, `0 failed` på
  33,69 sekunder. Den körde fyra interfolierade syntetiska turer, A1, B1,
  A2, B2, i två sessioner. Modellservern kontrollerade egen historik med
  rätt roller och ordning, frånvaro av övriga turmarkörer och repository-ID
  samt inga verktyg; sparad historik kontrollerades också.
- Fixturen kontrollerade observerade processgrupper och tomt state samt
  städade sessioner och sin unika katalog. Runnerns saneringssteg lyckades
  och rapporterade borttagning av käll-, bygg-, CLI- och testfiler. Det
  bevisar inte säker radering eller avslut av processer som lämnat grupperna.

Preflight bevisar endast de testade operationerna och destinationerna, inte
generell fil- eller nätverksisolering. Begränsningarna för sandbox, processer
och städning nedan gäller även detta prov. Det bevisar inte riktig Copilot-
autentisering, konto-/modellåtkomst, webb-API eller JAIne-ägd providerloop.

## Tidigare verifierat syntetiskt runnerprov

[GitHub Actions-run 46273602785](https://github.com/janolss/jaine/actions/runs/46273602785)
passerade på en separat GitHub-hostad macOS ARM64-VM. Runnerjobbet byggde och
körde exakt fixture-head `938dd9e3cb75e8244617f88d94d80175c647137a`;
runnerworkflow och förberedelse kom från separat head
`21cae049c905c54a860345c935505d397540347d`. Provets källkod var alltså
inte samma commit som den senare utökade fixturen. Den utökade fixturen
har inte verifierats av detta prov.

- CLI-arkiv och binär hashverifierades enligt grinden ovan. Provet använde
  en syntetisk lokal BYOK-modell, utan PAT eller annan auth, med avskalad
  testmiljö och CLI-barnets `env_clear()`. Preflight och fixture ärvde en
  gemensam testsandbox; byggsandboxen var separat.
- Före CLI-start lyckades tillåten filläsning/-skrivning och loopbacktrafik
  till `127.0.0.1:38765`. Otillåten filläsning och -skrivning nekades.
  Anslutning till `127.0.0.1:38766`, `127.0.0.2:38765` och den externa
  dokumentationsadressen `192.0.2.1:443` gav var och en `EPERM`.
- Exakt den ignorerade fixturen kördes: `1 passed`, `0 failed` på 13,52 s.
  Den kontrollerade två separata sessioners första syntetiska turer, inklusive
  avvisande av den andra sessionens prompt och repository-ID i modellens
  meddelanden, samt att modellförfrågningarna saknade verktyg.
- Vid normalt avslut kontrollerade fixturen de observerade CLI-grupperna och
  tomt state, och städade sina sessioner och sin unika katalog. Runnerns
  saneringssteg lyckades och rapporterade borttagning av käll-, bygg-, CLI-
  och testfiler. Det bevisar inte säker radering eller att processer som
  lämnat sina grupper har avslutats.

Preflight omfattar endast de angivna operationerna och destinationerna; den
bevisar inte allmän nätverks- eller filisolering. En trasig sandbox skulle
kunna låta den externa sonden skicka ett SYN innan den stoppas. Policyn
tillåter metadata generellt och läsningar utanför `/Users`; `localhost`-filtrets
fulla innebörd, inklusive IPv6, testades inte. Samma-användarprocesser och
lokala klienter isoleras inte fullständigt. Det tidigare provet bevisar inte Copilot-
autentisering, konto-/modellåtkomst, fortsatt historik, webb-API,
JAIne-ägd provider-/verktygsloop eller produktionssäkerhet. Se även
städningsbegränsningarna nedan. Fixturen förblir ignorerad i ordinarie CI.

## Förberedelse efter samordning

Kör inga andra ignorerade tester. Använd en ren separat arbetskopia utan
privata filer och avsätt en egen `runtime-test-scratch` med högst `0700`,
utan utökad ACL eller symlänkar i sökvägen. Föräldrakatalogerna måste uppfylla
produktionsgrinden `private_directory`/`verified_cli`. Placera CLI 1.0.117 i
`runtime-test-scratch/copilot/bin/copilot`. Verifiera det officiella
`copilot-darwin-arm64.tar.gz` med SHA-256
`081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`
och den uppackade binären med SHA-256
`154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a`.
Fixturen kontrollerar binärhash och betrodd sökväg igen före användning och
för varje tur. Ingen hämtning eller autentisering sker under provet.

Bygg efter samordning från `agent-rs`, offline och högst ett jobb, med den
överenskomna befintliga delade targeten och utan samtidiga byggen. Kontrollera
först diskutrymme och byggcache. `--offline` hindrar Cargos nätverksåtkomst
men spärrar inte nödvändigtvis build scripts; använd även OS-nätverksförbud
under själva bygget. Exempel:

```sh
CARGO_TARGET_DIR=/Users/jan/github_repo/2c8_ai_tools/jaine/agent-rs/target \
  CARGO_BUILD_JOBS=1 /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network*)' \
  cargo test --locked --offline --bin jaine-agent --no-run --message-format=json
```

Välj **exakt** `executable` för testmålet `jaine-agent` (`profile.test=true`)
från den aktuella Cargo-utdatan och sätt `TEST_BIN` till dess absoluta,
kanoniska sökväg. Använd inte en gammal binär. Vid återanvänd target över
arbetskopior: säkerställ att aktuell källkod verkligen byggs, vid behov genom
att ändra tidsstämpeln på `src/main.rs` i denna separata arbetskopia före
bygget. Sökvägarna till arbetskopia och testbinär får inte innehålla
citattecken, backslash eller radbrytning.

Välj en ledig hög port, exempelvis 38765. Från den kanoniska `agent-rs`-katalogen:

```sh
TEST_PORT=38765
PARENTS=
PARENT="$PWD"
while [ "$PARENT" != / ]; do
  case "$PARENT" in
    /Users|/Users/*) PARENTS="$PARENTS(allow file-read* (literal \"$PARENT\"))" ;;
  esac
  PARENT="$(dirname "$PARENT")"
done
(
  set -e
  ulimit -c 0
  ulimit -t 120
  ulimit -f 2097152
  env -i HOME="$PWD/runtime-test-scratch" TMPDIR="$PWD/runtime-test-scratch" \
    PATH=/usr/bin:/bin JAINE_BYOK_INHERITED_SANDBOX=1 \
    JAINE_BYOK_MODEL_PORT="$TEST_PORT" /usr/bin/sandbox-exec -p \
    "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:$TEST_PORT\"))(allow network-outbound (remote ip \"localhost:$TEST_PORT\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/runtime-test-scratch\"))(allow file-write* (literal \"/dev/null\"))$PARENTS" \
    "$TEST_BIN" --exact copilot::tests::byok_inherited::real_byok_two_sessions_inherited_sandbox --ignored --nocapture
)
```

Kontrollera att shellens CPU- och filstorleksgränser verkligen gäller och
rapportera faktiska enheter/värden. Ingen minnesgräns förutsätts. `ulimit -t`
är CPU-tid per process, inte väggklockstid. En extern övervakare bör begränsa
hela provets väggklockstid och följa dess processer; vid påtvingat avbrott
krävs manuell, exakt process- och katalogkontroll enligt nedan.

Sandboxtestet kräver `EPERM` vid anslutning till en annan port på
`127.0.0.1` och till `127.0.0.2` på den valda porten; lyckad modellrunda
visar att den valda porten fungerar. Fixturens egna spärrsonder försöker inte
nå en extern adress, inte ens om sandboxen saknas. Dessa två lokala avslag
bevisar inte själva att externa destinationer nekas eller att hela policyn
gäller: granska även profilen. Om CLI:n startas utan korrekt full policy kan
den trots spärrsonderna försöka kommunicera externt.
Miljömarkören är en avsiktskontroll, inte bevis för att sandboxen är aktiv.
Fixturen kontrollerar inte filpolicyn eller varje möjlig nätverksadress. Om
systemets tolkning av `localhost` ger ett annat resultat ska provet stoppas.
Sandboxen nekar alla nätverksoperationer utom in-/utgående trafik på den
angivna lokala porten. Läsningar under `/Users` tillåts endast för
arbetskopian, testbinären och explicita föräldrakataloger; metadata tillåts
generellt och läsningar utanför `/Users` begränsas inte av profilen. Skrivning
tillåts endast inom testets scratch och `/dev/null`. Inget känsligt får finnas
i arbetskopian eller scratch. Om sandboxen, avslagstesterna eller filpolicyn
inte fungerar, **stoppa**; kör inte oskyddat och kringgå inte grinden.

## Timeout och städning

Fixturen har 120 sekunders övergripande asynkron timeout, 45 sekunder per
CLI-tur och högst 64 KiB per modellrequest. På normalt avslut kontrolleras
att varje skapad CLI-processgrupp inte längre finns och att state är tom;
sessionerna och den unika `byok-inherited-<UUID>`-katalogen tas bort.
Vid panic/timeout försöker guard-städningen avbryta modellservern, signalera
endast de skapade processgrupperna med samma engångsmarkering som runtimens
testguard, rensa sessionerna och radera den unika katalogen. Signaler eller
filsystemfel rapporteras generiskt utan att visa innehåll.

Drop-städning är best effort: den inväntar inte hela processgruppen och körs
inte vid tvångsavslut eller krasch. Processer som lämnar gruppen hanteras inte.
Vid avbrott kan katalogen tas bort medan en signalerad process fortfarande
håller filer öppna; signalering och borttagning bevisar inte att samtliga
efterföljare har terminerat eller att filinnehållet säkert raderats.
Gruppen identifieras med ett numeriskt PID/PGID, inte ett stabilt
processhandtag; återanvändning efter oväntat processavslut är en kvarstående
begränsning. Engångsmarkeringen förhindrar dock en senare andra signal från
testguard och runtimeguard för samma observerade grupp.
Även kontrollen att en numerisk grupp saknas bevisar inte att processer som
lämnat gruppen är avslutade.
Efteråt, särskilt vid timeout eller varning, kontrollera och stoppa endast
provets identifierade kvarvarande processer och radera endast dess egen
`byok-inherited-<UUID>`-katalog. Ta inte bort delad target, andra provfiler
eller CLI:n utan uttryckligt beslut. Testet bevisar inte säker radering,
fullständig processisolering eller hantering av fel i operativsystemet.
Den lokala modellporten autentiserar inte anslutande processer; andra lokala
processer kan störa provet. Kör det på en betrodd värd utan samtidiga klienter.
