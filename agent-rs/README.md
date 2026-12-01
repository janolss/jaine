# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

För den paketerade macOS-testversionen startar `bin/jaine-agent web` en
förenklad vy med GitHub-inloggning, 2c8-inställningar, repoval och chatt.
Se [distributionens anvisningar](DISTRIBUTION.md#prova-copilot-och-2c8-i-webben).

## Bygg och start

Rust 1.98.1 eller senare krävs.

Miljövariabler som redan är satta har företräde. Agenten läser endast den första `.env` som
finns: i arbetskatalogen, bredvid binären, i `agent-rs/` för binärer byggda där, eller sist i
användarens konfigurationskatalog nedan. Filerna slås inte ihop. En oläsbar eller ogiltig fil
stoppar starten; agenten faller inte vidare till nästa.

## Webbläsare och CORS

Agenten innehåller en första chattvy på `http://127.0.0.1:8787/ui/` (använd
det konfigurerade `PORT` om det skiljer sig). Vyn levereras av samma agentbinär
och kräver ingen separat tjänst. Ange agenttoken och repository-UUID manuellt.
För säkerhet avvisas sidan när agenten använder den offentliga
utvecklingstoken `dev-change-me`; konfigurera först en unik hemlig token.
Använd exakt `127.0.0.1`, inte ett värdnamn eller en proxyadress.

Vyn sparar inte token eller konversation i webbläsarens beständiga lagring.
Byte av token eller repo och knappen Ny session rensar visad chatt och oskickat
utkast samt avbryter väntan på svar; en begäran som redan skickats kan ändå
slutföras och finnas i agentens sessionshistorik. Ett nätverksfel kan innebära
okänt utfall. Efter att en session startats kan användaren hämta tillgängliga
modeller för sessionens provider och uttryckligen välja en modell. Modellen läses
om även efter avvisat val eller okänt POST-utfall; misslyckas läsningen visas
modellen som okänd. Liksom pluginet kan webbklienten läsa sessionens modellval
oberoende av modellistan: använd **Läs sessionens modellval** efter ett lyckat
chattmeddelande. Det är en autentiserad lokal sessionsläsning, inte en kontroll
av att providern eller modellen är tillgänglig. Ett tomt val betyder inget sparat
sessionsval, inte att en modell nödvändigtvis saknas i agentens konfiguration.

I den enkla vyn kan **Öppna projekt och källor i denna session** öppna den
avancerade vyn med samma session och provider. Agenttoken och sessionsuppgifter
överförs i URL-fragmentet och tas omedelbart bort ur adressen; de skickas inte i
HTTP-URL:en eller sparas i webbläsarens lagring. Den avancerade vyn kontrollerar
sessionens provider och repobindning mot agenten innan den återanvänds. Tidigare
meddelanden kan visas separat med sessionshistoriken.
Misslyckanden visas som okänt.
Svaret är en ögonblicksbild och kan bli inaktuellt. Agentens sessionsmodell-API
kontrollerar agenttoken men inte repo i samma anrop; delad token ger inte
fleranvändarisolering. Vid byte av token, repo eller session kastas sena svar.
Modellistan är begränsad till 1 000 namn och API-svar till
1 MiB. Byte av repo eller token rensar listan och sessionen. Agentadress och
token bevisar inte samma agent eller lagring efter omstart.

Liksom pluginet visar webbchatten de verktygsnamn som agenten rapporterar för
ett lyckat svar, i ordning och utan extra API-anrop. Namnen är inte bevis på
att varje anrop lyckades eller en fullständig revisionslogg; argument och resultat
visas inte. Fel- och äldre svar utan `toolsUsed` ger ingen verktygslista.
Ogiltiga listor visas inte: högst 100 namn, vart och ett högst 128 ASCII-tecken
(`a-z`, `A-Z`, siffror, `_`, `-`, `.`); namn som innehåller aktuell token eller
sessions-PAT utelämnas inte enskilt utan gör hela listan ogiltig. Listan
rensas med chatten och sparas inte i webbläsaren; sessionshistorik innehåller
inte verktygsmeddelanden. Copilot-textchatt har inga 2c8-verktyg.

Efter att en session startats kan användaren lista lokala projekt, tio per sida
och högst 5 000 per bläddring, och uttryckligen koppla ett till sessionen.
Sidorna är inte ögonblicksbilder. Kopplingen läses om efter varje försök, även
vid okänt utfall. En befintlig koppling kan inte bytas; starta en ny session.
Kopplingen är endast metadata och tillämpar inte projektpolicy, ändrar inte
chatten och ger inte fleranvändarisolering. Visningen kräver det sidindelade
projekt-API:et; äldre agenter ger fel i stället för en obegränsad fallback.

Ett lokalt projekt kan också skapas uttryckligen med ett namn (högst 256
UTF-8-byte), utan att först skapa en session. Det kopplas inte automatiskt till
sessionen eller 2c8 och fungerar oberoende av chattens provider. Före varje
försök kontrolleras att agenten annonserar idempotent projektskapande. Vid
okänt utfall kan användaren återuppta samma försök med samma nyckel; det sker
aldrig automatiskt. Efter token-, repo- eller sessionsbyte spärras återupptagning
och försöket måste överges uttryckligen innan ett nytt skapas. Ett övergivet
försök kan redan ha skapat ett projekt och ett nytt kan skapa en dubblett.
Nyckeln finns bara i sidans minne och går förlorad när sidan stängs eller
laddas om; kontrollera projektlistan innan ett nytt försök. Samma adress och
token garanterar inte samma agent eller lagring efter en omstart.

Efter att projektkopplingen lästs kan användaren lista dess artefakter, 50 per
sida och högst 5 000 per bläddring, och läsa den revision som listades.
För vald artefakt kan användaren också uttryckligen hämta historik, 50 revisioner
per sida och högst 5 000 per bläddring, och välja en listad revision att läsa.
Historiken börjar med den senaste vid hämtningen, som kan skilja sig från
artefaktlistans revision. Byte av artefakt rensar historiken och innehållet.
Äldre sidor och revisioner kan ta längre tid att läsa eftersom API:et följer
revisionskedjan från aktuell revision; en full genomgång kan ta kvadratisk tid.
Projektkopplingen verifieras på nytt före varje hämtning; den kan ändå ändras
efter kontrollen och en extern ändring upptäcks först vid nästa hämtning.
Innehållet visas separat, högst 4 096 UTF-8-byte,
och läggs inte till i chatten. Sidorna är inte
ögonblicksbilder. Försenade svar kastas vid byte av token, repo, session eller
artefakt-/revisionsval. Delad agenttoken ger inte fleranvändarisolering.

En aktiv session med läst projektkoppling kan även redigera lokala
textartefakter. Välj en listad artefakt eller ange ett giltigt namn och öppna
det **aktuella huvudet**; den listade eller en historisk revision används inte
som redigeringsgrund. Alternativt kan ett nytt tomt utkast startas med ett
giltigt namn. Utkastet är högst 4 096 giltiga UTF-8-byte. Ett uttryckligt,
bekräftat sparande kontrollerar först sessionens projekt och skickar därefter
en enda PUT med huvudets revision, respektive `new` för ett nytt namn.
`new` kan inte skriva över en befintlig artefakt. Lyckat svar kontrolleras
mot projekt, namn, text och ny revision. Äldre agenter utan API:t ger fel.
Webbläsarens textruta kan normalisera CR/CRLF-radslut till LF; gränssnittet
varnar vid öppning och sparbekräftelse om den öppnade texten ändrats så.

Vid revisionskonflikt eller okänt utfall efter påbörjad PUT behålls utkastet
och sparande spärras. Användaren kan läsa aktuellt huvud bredvid utkastet,
jämföra och uttryckligen bekräfta avstämningen; därefter kräver ett nytt
sparande en separat bekräftelse. Ingen automatisk upprepning eller
sammanslagning sker. `404` vid avstämning kan betyda att projektet **eller**
artefakten saknas; efter uttrycklig avstämning kan `new` användas, men en
befintlig artefakt kan fortfarande ge konflikt. Att samma text finns i huvudet
bevisar inte vilket försök som skrev den. En avbruten PUT kan fortfarande
genomföras; revisionskontrollen avvisar en konkurrerande inaktuell skrivning.
Historiken kan användas för ytterligare manuell undersökning.

Vid token-, repo-, sessions- eller projektbyte spärras och döljs utkastet;
det kan på användarens uttryckliga begäran visas enbart för kopiering, inte
sparas i den nya kontexten. Det måste överges innan ett annat utkast öppnas.
En påbörjad skrivning kan ändå ha genomförts i det tidigare projektet.
Utkastet finns bara i sidans minne och försvinner vid sidstängning eller
omladdning; kopiera det först om det behövs. Projektkontroll och PUT är inte
atomiska, och adress/token bevisar inte samma agent eller lagring efter omstart.
Den lokala skrivningen lägger inte text i modellkontext eller chatt, beviljar
inte 2c8-skrivningar och ger ingen fleranvändarisolering.

Projektets befintliga källor kan uttryckligen listas, 100 ID:n per sida och
högst 5 000 per bläddring, och en listad källa kan läsas separat. Ingen
överföring till chatten sker. Källans projekt-ID, käll-ID,
UTF-8-storlek (högst 1 MiB) och SHA-256 kontrolleras innan texten visas;
checksumma är inte autentisering. Projektkopplingen kontrolleras före varje
hämtning men kan ändras därefter; externa ändringar upptäcks vid nästa hämtning.
Sidorna är inte ögonblicksbilder. Försenade svar kastas vid byte av token,
repo, session, projekt eller källval. Äldre agenter utan käll-API ger fel utan
fallback. API:ets lagringsläsning kan återhämta avbrutna lokala filer och
källistning läser igenom alla projektets källor under lås, även utanför sidan.
Delad agenttoken ger inte fleranvändarisolering.

En lokal källa kan uttryckligen väljas för nästa meddelande till den valda
providern. Källtexten kan lämna datorn, exempelvis när GitHub Copilot används. Endast
projektets och källans UUID skickas från webbläsaren; agenten verifierar
sessionens projekt- och repokoppling. Lagringen läser hela den valda källan
(högst 1 MiB); högst 16 KiB skickas till modellen som engångstillägg för
aktuell tur. Källtexten sparas inte direkt i sessionshistoriken, men assistentens
svar kan återge den och sparas där. Sådana svar kan ingå i senare modellkontext
och därigenom påverka senare verktygsförfrågningar. Begränsningen till en tur
gäller själva källtexttillägget, inte innehåll som assistenten återger.
Utan den separata kryssrutan ändras inte standardbeteendet;
byte av källa eller session rensar samtycket. Den valda turen går separat och
verktygsfritt till den valda modellen även när `SOURCE_GROUNDED=true` är standard: svaret
verifieras inte mot modelM8. Projektartefakter skickas inte med. Detta är inte en säkerhetsgräns mot betrodda lokala
användare eller delade agenttoken.

I en aktiv session med läst projektkoppling kan användaren välja en lokal
fil och uttryckligen bekräfta import. Endast giltig UTF-8 på högst 1 MiB
godtas; även tom fil och UTF-8-BOM bevaras. Projektkopplingen läses om före
PUT och svarets projekt-ID, nya käll-ID, innehåll och SHA-256 verifieras.
Det är en lokal oföränderlig ögonblicksbild, inte en överföring till modell,
chatt eller 2c8. Filnamnet skickas inte. Projektkopplingen kan ändras efter
kontrollen; kontroll och PUT är inte atomiska.

Vid avbrott, fel eller ogiltigt svar efter påbörjad PUT kan källan redan finnas.
Återuppta uttryckligen med samma ID och byte, eller kontrollera käll-ID och
överge försöket. Vid token-, repo-, sessions-, projekt- eller filbyte spärras
återupptagning; övergivande raderar ingen källa och en ny import skapar ett nytt
ID. Försök och innehåll finns endast i sidans minne och försvinner vid omladdning
eller stängning: notera käll-ID och kontrollera lagringen först. Samma adress
och token garanterar inte samma agent eller lagring efter omstart.

Ett känt kanoniskt käll-ID kan också läsas direkt utan att bläddra i källistan,
exempelvis för att kontrollera en osäker import. Sessionens projektkoppling
kontrolleras före läsningen och innehållets identitet och SHA-256 verifieras.
Ett lyckat lässvar visar aktuell lokal lagring, men bevisar inte vilket försök
som skapade källan. Kontroll och läsning är inte atomiska; delad agenttoken ger
inte projektisolering. Innehållet läggs inte till i modellens kontext.

När en ny chatt startas rensas tidigare projekt-, artefakt- och källvisning.
Lokalt projektskapande är separat och kopplar inte projektet till chatten.
Det äldre Copilot-läget `copilot-chat-only` saknar projektstöd.

Sessionshistorik kan listas för det angivna repot, 100 sessioner per sida och
högst 5 000 per bläddring, eller hämtas med ett manuellt sessions-ID. Agenten
kontrollerar repobindningen; äldre obundna sessioner kan inte läsas. Historiken
hämtas först när användaren väljer **Visa historik**. Därefter hämtar **Nästa
historiksida** uttryckligen en sida i taget, äldst först, högst 16 turer per sida
och 256 totalt. Utökad lagring kräver det separata serveropt-inet nedan; annars
finns högst de senaste 16 turerna. Historiken visas separat, återöppnar inte
sessionen och läggs inte till i chatten eller skickas automatiskt till modellen.

Varje sida kontrolleras mot valt sessions-ID och repo. Markören måste ha giltig
generation och framåtgående position; ogiltiga svar avvisas helt. Om den nya
sidändpunkten ger `404` på första sidan försöker webben den äldre
**repoverifierade** historikändpunkten, som visar högst 16 turer. En sådan `404`
kan också betyda saknad eller förfallen session; om även den äldre läsningen
misslyckas visas felet. Andra fel eller senare sidors `404` ger ingen fallback.
Det äldre historik-API:et utan repokontroll används aldrig. Felaktig eller
föråldrad markör och förfall kräver ny uttrycklig läsning.

Sidorna och sessionslistan är inte gemensamma ögonblicksbilder: turer kan
tillkomma mellan sidorna, och efter sista sidan kan nya turer missas. En session
kan förfalla eller ersättas; starta om läsningen för en ny genomgång. Svaret
begränsas till 1 MiB per sida, varje tur till 6 000 UTF-16-enheter plus eventuell
avkortningsmarkör. Byte av token, repo, aktiv session eller historikval rensar
visningen och försenade svar avvisas. Skyddet bygger på webbläsarens händelser;
en agent eller lagring som byts bakom samma adress och token kan inte verifieras.
Delad agenttoken ger inte fleranvändarisolering.

Interaktiv Copilot-inloggning finns i den enkla webbvyn och pluginet, men inte i
den äldre avancerade vyn.
Inga modelländringar tillåts utöver agentens befintliga verktygspolicy.

### Tillfällig 2c8-nyckel via webben

Detta är ett uttryckligt tillval för en lokal enanvändarinstallation. Ange i
agentens privata konfiguration före start:

```dotenv
MODELM8_TRANSPORT=bundled
JAINE_WEB_MODELM8_KEY=true
JAINE_PERSIST_SESSIONS=false
TWO_C8_BASE_URL=https://example.com/mt-backend
AGENT_TOKEN=replace-with-a-unique-secret
```

Endast medföljande modelM8 stöds, inte extern STDIO eller HTTP. Backend måste vara
HTTPS utan inloggningsuppgifter, query eller fragment; HTTP till en numerisk
loopback-adress är tillåtet för lokala installationer. Agenttoken måste vara
unik och hemlig. Sessionspersistens måste vara avstängd, så äldre snapshots
läses inte in i detta läge; de tas inte bort. Miljövariabler och konfigurationsfil
följer agentens vanliga prioritet. En eventuell `TWO_C8_API_KEY` i agentens miljö
åsidosätts för den webbstyrda processen.

Agenten startar utan modelM8 och avvisar Ollama- och andra 2c8-chattar tills användaren via
`http://127.0.0.1` och agenttoken uttryckligen bekräftar **Starta med 2c8-nyckel**.
En redan uttryckligt skapad, serververifierad Copilot-textsession kan däremot
användas fristående medan modelM8 väntar på nyckel eller har misslyckats/stoppats.
Den använder inga 2c8-verktyg men skickar meddelanden till GitHub. Saknade,
felaktigt bundna eller rensade sessioner kan inte förbigå spärren genom att ange
`expectedProvider`. Agenten kontrollerar även hela autentiseringsbindningen: en
PAT-session kräver samma PAT vid varje tur och kan inte använda serverns token,
och en serverbunden session kan inte använda en PAT.
Den lokala webben kontrollerar först agentens kapabilitet; den skickar sedan
nyckeln i en autentiserad POST-body, aldrig i URL. API:t
`POST /v1/modelm8/api-key` accepterar enbart `{"apiKey":"..."}` med 1–4096
synliga ASCII-tecken utan blanksteg. Svar är `no-store` och innehåller inte
nyckeln. `202` betyder att starten begärts, inte att 2c8-autentisering lyckats.
`/health` visar `awaiting_key`, `starting`, `running` eller `failed`; en lyckad
MCP-handshake verifierar inte nyckeln eller åtkomst till 2c8.

Nyckeln hålls i webbläsarens och agentens minne samt skickas i processmiljön till
modelM8 och vidare till den förkonfigurerade 2c8-servern. Den sparas inte av
detta flöde i webbläsarlagring, konfigurationsfil eller sessionssnapshots och
visas inte i svar eller loggas av agenten. Inmatningsfältet töms direkt. Minnet,
processmiljön, OS-kraschdumpar och åtkomst av lokala processer med samma
användarbehörighet är inte isolerade eller krypterade; skydda datorn och backend.
Ange aldrig nyckeln i chatten. Extern server och lyckade verktygssvar kan ha
egna loggar eller innehåll som agenten inte kontrollerar.

Alla med agenttoken delar konfigurationen och kan initiera eller stoppa den.
Två samtidiga startförsök konkurrerar; högst ett godtas. Den aktiva processen
kan inte få en annan nyckel via detta API. Om starten misslyckas tillåts inget
nytt försök i samma agentprocess; kontrollera status och starta om agenten.
Vid automatisk återstart används samma nyckel och avbrutna anrop upprepas inte.
Ett förlorat svar kan innebära att start ändå har påbörjats. Efter agentstopp
måste nyckeln anges igen. För byte, stoppa agenten, kontrollera att processen
har avslutats och starta en ny agent; använd nya sessioner vid miljöbyte.

Webben erbjuder ett uttryckligt stopp av den lokalt hanterade modelM8-processen,
med bekräftelse och agenttoken. Alla som har agenttoken har global behörighet
och delar samma 2c8-konfiguration; det finns ingen isolering per användare eller
repository. Stoppet gäller alla sessioner. Nya verktygsanrop nekas omedelbart
och automatisk återstart spärras. Redan påbörjade anrop kan avslutas eller
avbrytas med okänt utfall på 2c8-servern; de upprepas inte automatiskt. Ett
frånkopplat webbsvar kan innebära att stoppet ändå påbörjats.

API:t `POST /v1/modelm8/stop` kräver en icke-standardiserad agenttoken och tom
body; `202` betyder att stopp har begärts, inte att processen avslutats. Upprepade
begäranden är ofarliga. `/health` visar `stopping`, `stopped` eller `failed`;
`stopped` betyder att den direkt hanterade processen har avslutats, inte att
eventuella externa tjänster, barnprocesser till en extern launcher eller redan
skickade 2c8-förfrågningar är avslutade. Vid `failed` eller okänt utfall måste
operatören kontrollera processen innan arbetet fortsätter. För att återansluta
krävs agentomstart. Stoppet ändrar inte någon nyckel. En separat HTTP-server kan inte
stoppas eller konfigureras av funktionen och påverkas inte; dess loggar, lagring,
autentisering och pågående anrop styrs av serverns egen konfiguration.

Webbläsare kan som standard inte läsa agentsvar från andra origins; begäranden
som kräver CORS-förkontroll kan inte heller skickas utan ett tillåtet origin.
Vanliga HTTP-klienter, inklusive pluginet, påverkas inte. För en betrodd separat
webbklient kan `JAINE_CORS_ORIGIN` sättas till dess exakta, kanoniska HTTP(S)-origin,
exempelvis `https://client.example` eller `http://127.0.0.1:3000`. Endast ett
origin stöds; `*`, `null`, sökvägar, inloggningsuppgifter och icke-kanoniska
värden avvisas vid start. Ta bort inställningen för att stänga åtkomsten igen.
Detta är en beteendeförändring för befintliga klienter över olika origins.

CORS är ett webbläsarskydd, inte autentisering eller fleranvändarisolering.
Befintliga autentiseringskrav gäller fortfarande; `/health` är exempelvis
offentlig. Använd alltid en unik, hemlig agenttoken: standardvärdet är offentligt.
Ett betrott origin får
tillgång till samma API-behörigheter som token ger; tillåt inte en klient som
kan köra opålitlig kod. Att agenten lyssnar på loopback är inte i sig ett skydd
mot lokala klienter, stulen token eller DNS-omdirigering.
Kontrollen av `Host` gäller bara webbgränssnittets resurser och är inte ett
generellt DNS-rebinding-skydd för äldre API-klienter. Skydda därför agenttoken
och använd inte den offentliga utvecklingstoken.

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
Utan uttryckligt tillval skapar agenten inga användarkataloger vid start och sessioner
ligger bara i minnet. Inga filer migreras eller kopieras automatiskt.

## Lokal projektdefinition

På Unix finns en liten lokal grund, separat från sessionerna. Ett autentiserat
`POST /v1/projects` med `Authorization: Bearer <AGENT_TOKEN>` och exempelvis
`{"name":"Exempel","description":"Beskrivning"}` skapar en definition. `description`
är valfri; `name` måste innehålla något annat än blanktecken och är högst 256 byte,
beskrivningen högst 8192 byte. Okända fält avvisas. Svaret är `201` med
`{"version":1,"id":"<uuid>","definition":{...}}`. Spara id:t; ett autentiserat
`GET /v1/projects/<uuid>` hämtar samma definition även efter omstart. Autentiserat
`GET /v1/projects` returnerar `200` med `{"projects":[{"version":1,"id":"<uuid>","definition":{"name":"Exempel","description":"Beskrivning"}}]}`.
Listan innehåller alla lokalt lagrade definitioner, sorterade stigande efter kanoniskt
UUID som ASCII-text; en tom lista är `{"projects":[]}`. Listningen är en komplett
ögonblicksbild under lagringslåset, utan paginering. Bara kanoniska
UUID:er accepteras. Projekt saknas ger `404`, ogiltig inmatning `400`,
korrupt projekt eller lagringsfel `503`. Projektdata och fel skickas med `no-store`.

`GET /v1/project-pages` ger autentiserad sidindelad upptäckt med samma
projektformat. `limit` är 1–100 (standard 50) och `after` är föregående sidas
kanoniska `nextCursor`. Svaret är `{"projects":[...],"nextCursor":null}`;
en icke-null markör anger att fler projekt fanns vid läsningen. Sidorna är inte
en gemensam ögonblicksbild. Varje anrop genomsöker projektkatalogen, men håller
bara en sida med ID:n i minnet och läser bara projektfilerna på sidan. Ogiltiga
filnamn eller korrupta projekt på sidan ger `503`; korrupta projekt på andra
sidor upptäcks inte förrän de läses. Lagringens ordinarie återställning körs
även vid listning. Den äldre, osidindelade `/v1/projects` ändras inte.
Alla klienter med samma agenttoken kan lista projekten; detta är inte
fleranvändarisolering.

Autentiserat `GET /v1/capabilities` returnerar `200`, `Cache-Control: no-store` och
bland annat `{"version":1,"projectCreation":{"idempotencyKey":true}}`. Svaret annonserar API-stöd,
inte att lagringen är tillgänglig eller identisk med en tidigare agentinstans;
på andra plattformar än Unix är värdet `false`.
Utan giltig bearer-token returneras `401`. Klienter som behöver säker återupprepning
ska kontrollera kapabiliteten före varje POST och avstå om svaret saknas eller är okänt.
Kontrollen och POST är separata anrop: användaren måste säkerställa att båda når en
kompatibel agent och samma intakta projektlagring, även vid omstart eller proxybyte.
`selectedProjectSourceChat: true` annonserar stöd för det separata verktygsfria
källvalet i `/v1/chat`, inte att Ollama eller projektlagringen är tillgänglig.
Klienter ska kontrollera stödet före varje sådan tur och inte falla tillbaka till
vanlig chatt om det saknas; kontroll och chattanrop är inte atomiska.

För säker återupprepning kan klienten skicka en enda `Idempotency-Key`-header.
Välj en unik, slumpmässig nyckel per avsiktligt nytt projekt och spara den före
första anropet. Nyckeln ska innehålla 1–128 ASCII-tecken ur `A–Z`, `a–z`,
`0–9`, `-._~`; tomma, upprepade eller ogiltiga headers ger `400`. Samma nyckel
och definition ger samma projekt och `201`, även efter omstart eller okänt
utfall. Definitionen jämförs efter parsning: utelämnad `description` är samma
som en tom sträng; texten normaliseras inte. Samma nyckel med annan definition
ger `409` utan att skapa något. Olika nycklar skapar separata projekt även med
samma definition. Utan header skapas ett nytt projekt vid varje anrop som tidigare.
Nycklar är globala för den lokala projektlagringen och lagras i klartext i samma
privata projektfil som definitionen, men returneras inte i API:t och används inte
som filnamn. De är inte autentiseringsuppgifter; skydda ändå nycklar och säkerhetskopior.
Garantin gäller när alla skrivande agentprocesser använder denna version och
samma intakta datakatalog. Äldre agenter förstår inte nyckeln och ska inte
användas för skapande efter återställning/nedgradering. Att återställa en äldre
säkerhetskopia kan också förlora redan publicerade nycklar och projekt.

Lagring skapas först vid ett autentiserat projektanrop, i `Data/projects/` enligt
OS-datakatalogen ovan. Varje projekt har en egen privat fil; namn och beskrivning
är endast text och blir aldrig sökvägar. En genererad UUID ger identitet, inte
behörighet. En session kan valfritt kopplas till ett projekt enligt API:et nedan;
kopplingen ändrar inte chatten och kopplar inte projektet till 2c8, repository
eller modelM8. Projektdefinitioner kan ännu inte ändras eller raderas.

Lokala data lagras i klartext. Samma befintliga agenttoken ger åtkomst till alla
projekt: detta är **inte** användar-, organisations- eller fleranvändarisolering.
Ingen 2c8-behörighet eller skrivomfattning härleds från en definition. Skydda
token, disk, säkerhetskopior och betrodda överordnade kataloger. Ingen extern
kommunikation sker i projektanropen. På Windows ger projektanrop `503`; annan
funktionalitet påverkas inte.

Kataloger och filer kräver samma ägarskap, privata behörigheter, skydd mot
symboliska länkar och macOS-ACL-kontroller som sessionslagringen. Filsystemet
måste stödja hårda länkar och katalogsynkronisering. En låsfil serialiserar
lagringsanrop mellan processer; samtidiga anrop väntar på låset. Nya projekt publiceras atomärt utan att skriva
över befintliga filer och data synkroniseras före lyckat svar. Nyckel och definition
publiceras atomärt i samma fil, utan separat index; nycklade anrop läser alla
projekt under låset och ger `503` om en post inte säkert kan läsas. Om ett skapande
ger `503` eller svaret försvinner kan resultatet vara okänt: upprepa med samma
nyckel och definition. Utan nyckel ska man inte upprepa blint, eftersom ett nytt id då
kan skapas. Listan kan hjälpa att hitta en möjlig definition, men identiska
definitioner kan förekomma och bevisar inte vilket anrop som skapade dem. Om
listningen misslyckas eller utfallet fortfarande är oklart krävs manuell
avstämning. Vid nästa lagringsanrop städas avbrutna, privata `.new`-filer under
lås. Namnformen `.<uuid>.new` är reserverad för projektlagringens tillfälliga
filer; lägg inte egna filer där. En fil med två länkar städas bara om den andra länken är den giltiga
projektfil som innehållet anger; katalogen synkroniseras. Osäkra filer, länkar
eller inkonsekventa data raderas inte utan ger lagringsfel; stoppa agenten och
undersök dem manuellt. Vid korruption
returneras fel utan att data skrivs över; en enskild hämtning av ett annat projekt
kan fortfarande fungera. Listning ger `503` utan dellista om en projektfil är
korrupt, oläsbar eller osäker, eller om katalogen innehåller andra poster än låset
och kanoniska `<uuid>.json`-filer (efter återhämtning). Fel innehåller varken
sökvägar eller filinnehåll. Åtgärda problemet manuellt med agenten stoppad.
Kontroll av
format och id är inte kryptografiskt integritetsskydd och skyddar inte mot en
betrodd lokal användare som medvetet ändrar data.

## Oföränderliga lokala textkällor

På Unix kan en klient lagra en UTF-8-ögonblicksbild på högst **1 048 576 byte**
via `PUT /v1/projects/<projekt-uuid>/sources/<käll-uuid>`. HTTP-kroppen är
textens exakta UTF-8-byte, inte JSON. Tom text är tillåten. Klienten genererar
och sparar ett nytt kanoniskt UUID för varje ny version. Båda anropen kräver
agenttoken och ett befintligt projekt; ingen provider, modell eller 2c8 anropas.
`GET` på samma adress läser tillbaka den. PUT och GET returnerar `200` med
`{"version":1,"project_id":"<uuid>","source_id":"<uuid>","sha256":"<hex>","text":"..."}`.
SHA-256 beräknas över de exakta UTF-8-bytena och kontrolleras vid varje läsning.
Den upptäcker oavsiktlig korruption, men är inte en signatur, MAC, kryptering
eller skydd mot någon som kan ändra både fil och checksumma.

Käll-ID:t är en oföränderlig revisionsidentitet, inte ett uppdaterbart namn:
en PUT med samma ID och exakt samma byte är idempotent; olika byte ger `409`.
Nya versioner kräver nytt ID. Det finns ingen automatisk versionskedja,
senaste-version-pekare eller konfliktsammanslagning; klienten måste själv
behålla eventuell relation mellan versioner. Projektlåset serialiserar
kontrollen och publiceringen även mellan samverkande agentprocesser. Vid
timeout eller `503` är utfallet okänt: gör GET eller upprepa samma PUT med
samma ID och byte, inte ett annat innehåll. En lyckad PUT synkroniserar filen
och katalogen. Föräldrakatalogerna synkroniseras även om de redan finns, så
ett återförsök efter ett tidigare synkroniseringsfel inte tyst accepterar en
osäker katalog. Vid avbrott kan källan saknas eller vara komplett.

Ogiltigt UUID eller ogiltig UTF-8 ger `400`, för stor kropp `413`, saknat projekt
eller källa `404`, konflikt `409`, och osäker, korrupt eller otillgänglig lagring
`503`. Fel innehåller inte innehåll eller lokala sökvägar. Svar cachas inte.
Filer ligger privat i en separat katalog under projektets genererade UUID:n;
reserverade privata temporära filer återhämtas under låset. Osäkra länkar och
filer ger fel. Äldre artefakt-API och lagring är oförändrade. Äldre agenter
saknar käll-API:t; UUID är inte en åtkomstkontroll och delad agenttoken ger inte
fleranvändarisolering. Ändringar utanför agenternas lås kan inte garanteras.

`GET /v1/projects/<projekt-uuid>/sources?limit=50&after=<käll-uuid>`
listar endast käll-ID:n: `{"sources":["<uuid>"],"next_cursor":"<uuid>"}`.
Anropet kräver agenttoken och returnerar inget innehåll, checksumma eller lokal
sökväg. `limit` är 1–100, standard 50; utelämna `after` på första sidan och
använd sedan `next_cursor` som `after`. `null` betyder slut. Markören kan vara
vilket kanoniskt UUID som helst och behöver inte finnas i projektet. Ogiltig
fråga eller projekt-ID ger `400`, saknat projekt `404`, och osäker, korrupt eller
otillgänglig lagring `503` utan dellista. Svar cachas inte.

ID:n sorteras i kanonisk lexikal ordning. Varje sida läses under projektlåset,
men sidorna tillsammans är **inte en ögonblicksbild**. Nya källor före eller
vid markören kan missas, och nya källor efter den kan tillkomma. Börja om för
en ny genomgång. Listningen verifierar varje källfil i projektet, även utanför
sidan, inklusive dess checksumma och privata filskydd; en enda korrupt eller
osäker fil ger fel. Minnet begränsas av sidstorleken och en källpost åt gången,
men varje sida läser igenom samtliga källor under låset, så tidsåtgång och
I/O växer med projektet. Privata kvarlämnade `.new`-filer ignoreras efter
säkerhetskontroll utan att listas eller raderas; normal projektlagrings-
återhämtning kan fortfarande utföras under låset.

Pluginet kan lista och läsa källor och på användarens begäran importera en
lokal UTF-8-textfil som en ny källa. Importen lagrar textens byte, inte
filnamn eller annan filmetadata. Pluginets källfunktioner är syntetiskt testade
men ännu inte verifierade i Modeling Tool.

Detta är en begränsad lokal lagringsgrund, inte full dokumenthantering: det
finns ingen radering, retention, kvot, metadata, generell filuppladdning,
binärformat, extraktion, indexering eller sökning. Antal och total lagring
är inte begränsade; bevaka diskutrymme. En katalog med många källor innebär en
kataloggenomsökning under projektlåset. Innehållet skickas och returneras helt
i minnet vid PUT och enskild GET. Listan identifierar inte versioners relation,
ursprung eller relevans; ingen automatisk rensning eller retention finns.

## Lokala textartefakter

På Unix kan en klient med samma agenttoken läsa och skriva små textartefakter
för ett existerande projekt via `GET` respektive `PUT
/v1/projects/<uuid>/artifacts/<namn>`. Namnet är 1–64 ASCII-tecken, börjar
med `A–Z`, `a–z` eller `0–9` och innehåller därefter endast ASCII-bokstäver,
siffror, `.`, `-` och `_`. Det är ett enskilt namn, inte en filsökväg.
Exempel är `CATALOG.md`, `SOURCE-MAP.md`, `STATE.md` och `GAPS.md`.
Texten är UTF-8 och högst **4096 byte per artefakt**, räknat i byte och inte
tecken. Gränsen avser denna lilla lokala grund och innebär att större texter
inte kan lagras som textartefakter. Begärans JSON är begränsad till 32 KiB och okända fält
avvisas.

Skapa med `{"revision":"new","text":"exempel"}`. Svaret är `200` med
`{"version":1,"project_id":"<uuid>","name":"state","revision":"<uuid>","text":"exempel"}`.
Spara revisionen och ange den vid nästa PUT. Varje lyckad PUT ger en ny revision,
även om texten är oförändrad. Skapande med `new` avvisas om artefakten redan
finns; ändring med inaktuell revision avvisas med `409`. Under det gemensamma
projektlåset jämförs revisionen och filen publiceras atomärt: samtidiga klienter
och agentprocesser kan inte tyst skriva över varandra. Vid `409`, läs igen och
avgör själv hur ändringarna ska förenas. Vid förlorat svar eller `503` kan
utfallet vara okänt; läs först och stäm av i stället för att skriva över blint.
`GET` ger `404` om projekt eller artefakt saknas; ogiltiga värden ger `400`,
osäker eller korrupt lagring `503`. API:ets JSON-svar har `Cache-Control: no-store`.
En för stor HTTP-body avvisas av servern med `413` innan anropet behandlas.

`GET /v1/projects/<uuid>/artifacts` listar enbart namn och aktuell revision,
sorterade efter namn: `{"artifacts":[{"name":"state","revision":"<uuid>"}]}`.
Listan är tom för ett projekt utan artefakter; saknat projekt ger `404`, ogiltigt
id `400` och korrupta, oväntade eller osäkra katalogposter `503` utan dellista.
Listningen kontrollerar varje aktuellt huvud och dess närmaste föregångare under
projektlåset, utan att returnera text eller lokala sökvägar. Det finns ingen paginering eller gräns
för antalet artefakter: tidsåtgång, minne och låstid ökar med antalet, så
funktionen är avsedd för små lokala projekt. Revisionen kan ändras efter svaret;
PUT kontrollerar alltid revisionen på nytt.

`GET /v1/projects/<uuid>/artifact-pages?limit=50&after=<namn>` är ett separat,
autentiserat sid-API; det äldre list-API:ets svar och beteende är oförändrade.
Svaret är `{"artifacts":[{"name":"state","revision":"<uuid>"}],"next_cursor":null}`.
`limit` är 1–100 (standard 50). Utelämna `after` för första sidan och använd
därefter `next_cursor` som `after`; null betyder slut. Markören är det sista
namnet, inte en hemlighet eller ett ögonblicksbild-ID: alla giltiga artefaktnamn
kan användas, även om namnet saknas eller kommer från ett annat projekt.
Ogiltiga parametrar ger 400, saknat projekt 404, lagringsfel 503. Agenttoken
krävs och svaret cachas inte.

Varje sida är sorterad i ASCII-ordning och läses under projektlåset. Den lagrar
ett antal namn proportionellt mot `limit` och kontrollerar aktuellt huvud för returnerade namn;
ogiltiga katalognamn avvisas även utanför sidan, men korrupta huvuden utanför
sidan upptäcks först när de läses. Varje sida söker igenom hela katalogen under
låset; tidsåtgång och låstid ökar därför med antalet artefakter. Mellan sidor
kan ändringar ske: nya namn efter markören kan synas, nya namn vid eller före
markören missas, och revisioner är aktuella vid respektive sidas läsning.
En borttagen post kan saknas och en uppdaterad post kan ha en ny revision.
För en ny fullständig genomgång, börja om från första sidan. Det är ingen
transaktionell ögonblicksbild, och externa ändringar utanför agentens lås kan
inte garanteras vara konsistenta.

`GET /v1/projects/<uuid>/artifacts/<namn>/revisions` ger en sida
`{"revisions":["<uuid>",...],"next_cursor":"<uuid>"}` med nyaste revisionen
först. `next_cursor` är `null` vid slutet; hämta nästa sida med
`?before=<next_cursor>&limit=50`. `limit` är 1–100, standard 50. En skrivning
mellan sidor påverkar inte vilka äldre revisioner som följer efter markören.
En enskild revision läses med `GET .../revisions/<uuid>` och har samma svar som
vanlig artefaktläsning. Båda kräver agenttoken; saknad artefakt, revision,
markör eller projekt ger `404`, ogiltiga värden `400` och korrupt eller osäker
lagring `503`. Svar innehåller inte lokala sökvägar.

Varje sida har begränsat minne, men markören och revisionsuppslag valideras
genom att följa kedjan från aktuellt huvud: äldre uppslag tar linjär tid och
håller projektlåset längre. En full genomgång med många sidor kan därför ta
kvadratisk tid. PUT skriver däremot inte om hela historiken. Aktuellt
huvud och närmaste föregångare valideras vid läsning och PUT; äldre länkar
kontrolleras när de traverseras och fel ger `503`, aldrig en tyst avkortad sida.
Formatets 64-bitars sekvensnummer har en teoretisk övre gräns på 2⁶⁴−1
revisioner; lagringsutrymme och filsystemets gränser nås långt tidigare.
Det finns ingen praktisk 64-skrivningarsgräns, automatisk beskärning eller
radering. Faktiska lagrings- och synkroniseringsfel ger `503`, inte framgång;
svaret kan ändå vara okänt efter publicering.

En äldre version-1-fil kan läsas utan ändring och dess aktuella revision blir
historikens första post vid nästa lyckade skrivning; äldre revisioner som aldrig
lagrades kan inte återskapas. Vid migrering skapas privata, oföränderliga
revisionsposter före atomisk
publicering av version-3-huvudet. Varje post och dess katalog synkroniseras före
publicering; huvudet och dess katalog synkroniseras före framgångsrikt svar.
Äldre agenter avvisar version-3-huvudet: nedgradera inte för att skriva.
Vid avbrott kan gammalt eller nytt huvud synas; efter förlorat svar eller `503`
kontrollera historiken innan nytt försök. Filsystemet måste faktiskt respektera
synkronisering och atomisk rename.

Avbrutna skrivningar kan lämna privata, oåtkomliga revisionsposter, även
ofullständiga. De tas inte automatiskt bort och kan förbruka diskutrymme; de
returneras aldrig som historik och återanvänds inte. Ingen automatisk säker
skräpstädning finns: stoppa agenten och bevara data vid manuell undersökning.
Alla revisionstexter och eventuella mellanresultat sparas i klartext i privata
`Data/workspace-history/<uuid>/`; aktuella huvuden finns i `Data/workspace/<uuid>/`.
De överlever
omstart. De använder samma lås och krav på betrodda överordnade kataloger som
projektlagringen. Filsystemet måste stödja atomisk rename och katalogsynkronisering.
Avbrutna privata temporärfiler `.<uuid>.new` städas under låset; osäkra
filer följs eller raderas inte. Stoppa agenten och undersök lagringsfel manuellt.
Revisioner är inte kryptografiskt integritetsskydd. Alla med agenttoken kommer åt
alla projekt; projektisolering skiljer endast lagringsnycklar, inte användare.
Namnets versaler och gemener skiljs åt även på skiftlägesokänsliga filsystem:
namnens ASCII-byte kodas som gemen hexadecimal text i lagringsfilnamnen.
Ingen artefakttext loggas. Detta är inte dokumentuppladdning, central lagring
eller radering, och ingen projektmotor eller
2c8-operation ingår.

## Beständiga sessioner (tillval)

Den enkla webbvyn (`jaine-agent web`) använder inte sessionslagringen nedan. Där kan
användaren i stället välja att spara chattar, se avsnittet om webbläget i
[DISTRIBUTION.md](DISTRIBUTION.md). Agentens API för det finns bara i webbläget och
kräver agenttoken: `GET` och `DELETE /simple/chats`, `POST /simple/chats/saving`,
`POST /simple/chats/track`, `GET /simple/chats/{id}`, `POST /simple/chats/{id}/open` och
`DELETE /simple/chats/{id}`. Samma anrop finns även under `/v1/chats`, så att pluginet
delar de sparade chattarna med webbvyn. `GET /v1/repositories` motsvarar
`/simple/repositories`.

### Delade inställningar för webbvyn och pluginet

I webbläget äger agenten inställningarna. Alla anrop kräver agenttoken och ingen
returnerar 2c8-nyckeln.

- `GET /v1/settings` visar 2c8-anslutningen (`baseUrl`, `connected`, `state`, `hasKey`,
  `allowWrites`, `saved`), varje provider med `requiresLogin` och inloggningsstatus
  (`login`: `not_started`, `pending`, `ready` eller `failed`) samt om chattar sparas.
  En Copilot-inloggning som gjordes före starten visas som `ready`.
- `PUT /v1/settings/2c8` med `{"baseUrl":"…","apiKey":"…","allowWrites":false}` sparar
  inställningarna. Utelämnas `apiKey` behålls den sparade nyckeln, men bara om `baseUrl` är samma adress som den sparades för; annars svarar agenten 400, så att nyckeln aldrig skickas till en annan adress. Väntar modelM8
  fortfarande på nyckeln startas den (`202 starting`); annars gäller ändringen från
  nästa start (`202`, `appliesAfterRestart`).
- `DELETE /v1/settings` glömmer de sparade inställningarna. Pågående anslutning berörs inte. Går de inte att ta bort (eller, för `PUT`, inte att spara) svarar agenten 500 i stället för att låtsas att det lyckades.

Adressen och nyckeln sparas i datakatalogen (`web-2c8.json`) och används för att ansluta
automatiskt vid nästa start. Nyckeln är krypterad (ChaCha20-Poly1305) med en slumpad
nyckel i en separat privat fil (`web-2c8.key`, läge 0600). Det skyddar mot att nyckeln
läcker via en säkerhetskopia, en logg eller en enskild kopierad fil, men inte mot en
process som körs som samma användare och kan läsa båda filerna. Saknas den privata
filen eller går det inte att dekryptera den gäller inställningarna som osparade.

Webbläget skriver `agent.json` i datakatalogen (`baseUrl`, `token`, `pid`, läge 0600) när
det startat och tar bort filen vid avslut, men bara om den fortfarande är dess egen. Port och token slumpas vid varje start, så
pluginet läser dem därifrån i stället för att användaren skriver in dem. Filen innehåller
agenttoken och ska behandlas som en hemlighet.

`GET /v1/session/history?sessionId=<id>` returnerar den befintliga sessionens
bevarade turer i ordning som `{"sessionId":"...","turns":[{"role":"user",
"content":"..."}]}`; rollerna är `user` och `assistant`. Anropet kräver agenttoken,
returnerar `Cache-Control: no-store` och skapar eller förlänger inte en session.
En saknad eller förfallen session ger `404`, ogiltig fråga `400` och otillgänglig
lagring `503`. Historiken är begränsad till de senaste 16 turerna och långa turer
kan vara avkortade. Den är en ögonblicksbild och kan innehålla en obesvarad
användartur medan chatten pågår eller efter ett fel. Historiken innehåller inte
verktygsmeddelanden. Alla klienter med den delade agenttoken kan läsa den; detta
ger inte fleranvändarisolering.

`GET /v1/session/repository-history?sessionId=<id>&repositoryId=<uuid>` är ett
separat autentiserat läs-API för klienter som kräver repokontroll. Agenten
normaliserar UUID och kontrollerar bindningen och kopierar turerna under samma
sessionslås; `200` innehåller `sessionId`, kanoniskt `repositoryId` och `turns`.
Okänt, förfallet, obundet/äldre eller felbundet sessions-ID ger samma `404` utan
historik; ogiltig fråga ger `400`, lagringsfel `503`. Svaret har `no-store`,
skapar ingen session och förlänger inte TTL. Gränserna och ögonblicksbildens
begränsningar ovan gäller även här. Den äldre `/v1/session/history` behåller
avsiktligt sitt kontrakt och gör **inte** denna repokontroll. Ingen av
ändpunkterna ger användarisolering: en klient med delad token kan själv ange
ett annat repo eller använda det äldre API:et.

`GET /v1/session/repository-history-pages?sessionId=<id>&repositoryId=<uuid>&after=<cursor>`
läser i stället upp till 16 sparade turer per sida, från äldst till nyast.
Utan utökad retention finns endast de senaste 16 turerna tillgängliga.
Utelämna `after` på första sidan och använd sedan svarets `nextCursor` tills den
är `null`. Svaret har `sessionId`, normaliserat `repositoryId`, `turns` och
`nextCursor`; autentisering, repokontroll, `no-store`, TTL och fel för saknad
session fungerar som för `/v1/session/repository-history`. En ogiltig eller
föråldrad cursor ger `400`. Cursor gäller bara den aktuella sessionsgenerationen
och ogiltigförklaras vid omstart eller om sessionen ersätts. Bindning och
sidkopiering sker under samma lås. Sidorna är inte en gemensam ögonblicksbild:
nya turer kan tillkomma, och efter ett `null` måste läsningen startas om för att
upptäcka senare tillägg. API:et återöppnar inte sessionen och ger inte
fleranvändarisolering. Webbgränssnittet och pluginet kan uttryckligen läsa
sidorna; äldre klienter som använder de äldre API:erna visar högst de senaste
16 turerna.

`GET /v1/session/repository-sessions?repositoryId=<uuid>&after=<cursor>` är
en begränsad upptäcktsgrund, inte återöppning. Med agenttoken returneras
`{"repositoryId":"...","sessionIds":[...],"nextCursor":...}` med högst 100
kanoniska sessions-UUID:n i lexikografisk ordning. `after` utelämnas på första
sidan och är därefter föregående sidas `nextCursor`; `null` betyder sista sidan.
Endast oförfallna sessioner med exakt repobindning och kanoniskt UUID som
sessions-ID ingår. Äldre, obundna och övriga ID-format visas inte, även om de
fortfarande kan läsas via äldre API. Inga turer eller annan metadata returneras.
Varje sida är en separat ögonblicksbild under sessionslåset; samtidiga ändringar
och utgång kan göra att en genomgång missar poster. Listning skapar, rensar eller
förlänger inte sessioner och har `no-store`; ogiltig fråga ger `400`, saknad
token `401` och lagringsfel `503`. Den fungerar även med enbart minneslagring.
Ett listat ID är inte en rättighet, ett bevis på oförändrad session eller en
garanti för att den fortfarande finns. Automatisk återöppning ingår inte. Den
delade token ger tillgång till alla repon; använd separata
agenter och lagring för olika användare. Repobindningen bygger på stabila UUID:n,
inte verifierad identitet för agent, lagring eller 2c8-server; vid miljöbyte eller
återanvänt repo-UUID är listan inte säker grund för återöppning.

Varje chattsession binds atomärt till `context.repositoryId` vid första giltiga
chattförfrågan, även om efterföljande provideranrop misslyckas. Fältet måste nu
vara ett UUID, inte ett reponamn; olika UUID-format normaliseras. Ett annat repo
med samma sessions-ID avvisas med `409`, utan att använda tidigare turer eller
källor; starta en ny session vid repobyte. Samtidiga förfrågningar kan inte binda
samma ID till olika repon, och en pågående chatt hindrar att sessionen förfaller
och återanvänds tills alla dess chattanrop har avslutats. En LLM-verktygsbegäran
om ett annat repo avvisas också; repolistan är fortsatt tillgänglig. Detta är
en avsiktlig kompatibilitetsändring för klienter som återanvänt ID vid repobyte
eller skickat reponamn. Modellval före första chatten bevaras och binds vid chatten.

Äldre sparade sessioner saknar en tillförlitlig repokoppling: även en sparad källa
bevisar inte att tidigare turer tillhör samma repo. De får därför inte fortsätta
chatta (`409`); använd ett nytt sessions-ID. De raderas inte av denna kontroll och
kan fortfarande läsas via befintliga autentiserade sessions-API:er tills de förfaller.
Nyare snapshots innehåller nya fält som äldre agenter inte kan läsa; säkerhetskopiera
innan uppgradering och återställ inte ett äldre program mot det nya lagret.

Bindningen förutsätter att repo-UUID:n identifierar samma repo i den konfigurerade
modelM8/2c8-miljön under sessionens livstid. Serverbyte, återställning eller klon med
återanvänt UUID kan inte upptäckas av agenten; använd nya sessioner då. Detta är
ingen auktorisationsgräns: alla klienter med samma agenttoken kan läsa sessioner
och välja godtyckliga repo-UUID:n. Använd separata agenter, tokens och lagring för
separata användare.

Sätt `JAINE_PERSIST_SESSIONS=true` i den valda `.env`-filen eller miljön och starta om
agenten. Endast `true` eller `false` accepteras; standard är `false`. På Unix lagras
sessioner i användardatakatalogens `sessions/sessions.json`, inte i installationen.
Windows stöds inte för detta tillval och ger startfel. Sessionstext, vald modell, vald källa och
väntande följdfråga sparas i klartext: slå bara på funktionen om lokal lagring och
eventuell säkerhetskopiering är acceptabel. Lagringen skickar inte data över nätverket;
agentens befintliga anrop till den konfigurerade Ollama/modelM8 påverkas inte.

Nya kataloger och filer skapas med högst `0700` respektive `0600`. Befintliga
datakataloger och filer måste ägas av användaren och vara privata; symboliska länkar
avvisas. På macOS avvisas även utökade ACL:er, och filsystemet måste kunna kontrollera
dem. Skydda överordnade kataloger och välj en betrodd lokal disk. En process åt
gången får använda samma datakatalog. Den andra stoppas, inte blandas ihop. Skrivning
sker atomärt med synkronisering; lagringsfel ger fel i anropet och kräver omstart.
Korrupt, oläsbar, osäker eller alltför stor data (över 64 MiB) stoppar starten utan
tyst återställning. Åtgärda orsaken eller flytta/radera lagret manuellt när agenten är
stoppad; exportera inte innehållet till felsökningsloggar.

Som standard sparas endast de senaste 16 turerna, även med beständig lagring;
äldre turer faller bort som tidigare och chatten stoppas inte vid 256 turer.
För **uttryckligen utökad retention** sätt både `JAINE_PERSIST_SESSIONS=true`
och `JAINE_EXTENDED_SESSION_HISTORY=true` före start. Båda inställningarna
accepterar bara `true` eller `false`; utökad retention är avstängd som standard
och kräver beständig lagring. Den ökar mängden potentiellt känslig text i minne,
klartextlagring och säkerhetskopior. Överväg lokal policy innan tillvalet aktiveras.

Med tillvalet sparas högst 256 turer per session. Modellkontexten
och de äldre historik-API:erna är fortfarande begränsade till de senaste 16;
det nya sid-API:et krävs för äldre turer. Både webbgränssnittet och pluginet
stöder uttrycklig sidvisning.
Turer över 6 000 UTF-16-enheter avkortas fortfarande. När det inte finns plats
för två turer avvisas en ny chatt med fel innan modell eller verktyg anropas;
för samtidiga chattar reserveras utrymme konservativt. Den globala gränsen på
64 MiB kan nås tidigare och är inte reserverad för pågående svar: lagringsfel
rapporteras, men ett modell- eller verktygsanrop kan redan ha utförts och en
användartur kan sakna svar. Skrivning ersätter hela snapshoten, kräver tillfälligt
utrymme för både gammal och ny fil och kan ge ökad minnes- och diskbelastning.
Inga äldre turer kastas för att frigöra plats.

Snapshots från tidigare versioner kan läsas; turer som tidigare kastats kan inte
återskapas. Det utökade lagret markeras även om det ännu har högst 16 turer.
Om beständig lagring är på men utökad retention stängs av avvisas start **före**
rensning eller omskrivning av ett markerat lager, även om sessionerna förfallit.
Återaktivera inställningen för att läsa lagret eller stoppa agenten och flytta
hela katalogen till en skyddad plats innan ett nytt lager skapas; detta återställer
inte historiken i det nya lagret. Om beständig lagring stängs av helt läses eller
ändras inte det äldre lagret, men det kan fortfarande finnas på disk.

En äldre agent kan inte läsa ett markerat lager. Gör inte nedgradering mot det
lagret: stoppa agenten och använd en separat, verifierad backup- och
återställningsplan utan att kasta historik. Omärkt experimentdata med arkiverade
turer avvisas också när tillvalet är avstängt. En tidigare experimentversion som
ännu inte arkiverat någon tur lämnade däremot ingen markör och kan inte skiljas
från ett äldre normalt snapshot; det innehåller högst 16 turer.
Sessioner går ut efter en timmes inaktivitet, dock inte medan en chatt pågår. Utgångna poster rensas vid nästa
start eller sessionstillgång, inte av en bakgrundsprocess; medan agenten är stoppad
kan de därför fortfarande finnas på disk. Ett avbrott kan lämna en privat tillfällig
fil som städas vid nästa start. Tillvalet avstängt läser eller raderar inte äldre data.
För att ta bort dem, stoppa agenten och radera `sessions` under datakatalogen, även
eventuella säkerhetskopior enligt lokal policy. Filsystemskydd är inte kryptering.

## Första konfigurationen

I den uppackade macOS-distributionen, kör `bin/jaine-agent setup` i en betrodd terminal.
Ingen Node.js, Python eller Rust behövs. Välj medföljande modelM8 eller en befintlig
HTTP-server. För paketläget anges 2c8-backendens URL och API-nyckel; nyckeln skrivs
inte ut under inmatning. Ange Ollama-modell eller acceptera standardvärdet. Flödet
genererar en ny agenttoken och skapar `.env` i användarens konfigurationskatalog.
Sätt samma `AGENT_TOKEN` i klienten/pluginet genom att läsa den privata filen. Starta
sedan `bin/jaine-agent` utan argument. Ollama och vald modell måste finnas separat.

Setup körs bara på uttrycklig begäran och kräver en interaktiv terminal. Det ändrar
aldrig en befintlig fil, inte heller en symbolisk länk, och kontrollerar inte
anslutningar eller inloggning. På Unix skapas nya kataloger med högst `0700` och
filen med högst `0600`; befintliga katalogers behörigheter ändras inte. Kontrollera
att befintliga överordnade kataloger är betrodda. På Windows stöds setup ännu inte;
skapa där konfigurationen manuellt med privata behörigheter. Befintliga manuella
konfigurationer och vanlig uppstart fungerar som tidigare. Lägg aldrig en ifylld
`.env` i distributionen eller dela den.

Setup varnar om en befintlig fil har högre prioritet. Miljövariabler har också
företräde och filer slås inte ihop. Om fel konfiguration används, kontrollera dessa
platser och startens arbetskatalog; setup skriver inte över eller migrerar dem.

## Diagnostik

Kör `bin/jaine-agent doctor` i samma arbetskatalog och miljö som vid start. Kommandot
läser konfigurationen med samma fil- och miljöprioritet som agenten, men ändrar inga
filer och skriver inte ut konfigurationsvärden eller hemligheter. Det kontrollerar
bland annat agentinställningar, en icke-standardiserad agenttoken, URL-format,
vald launcher och, för medföljande modelM8, manifestkompatibilitet, Node-filen och
att backend-URL och API-nyckel är satta. I webbnyckelläget krävs i stället att
nyckeln anges efter start; doctor verifierar den inte. URL-kontrollerna är medvetet striktare
än startens parser: HTTP(S) utan inloggningsuppgifter, query eller fragment krävs.
På Unix varnas för grupp-/världsläsbar `.env` och symbolisk länk; behörigheter,
ägare och föräldrakataloger säkerhetsgranskas inte fullständigt.
Doctor kontrollerar även att `JAINE_PERSIST_SESSIONS` har ett värde som agenten
accepterar. Om lagring är aktiverad varnar den uttryckligen för att öppning av lagret
och dess behörigheter inte verifieras; den skapar eller ändrar inga sessionsdata.

Doctor använder även startens lokala Copilot-konfigurationskontroller. Är Copilot
avstängt anges att dess förutsättningar inte kontrollerades. Är det aktiverat
kontrolleras inställningarna, CLI-filens betrodda sökväg och fastställda hash samt
state-katalogens behörigheter enligt startens regler. Vid fel visas bara
inställningens namn och en allmän åtgärd; kontrollen avbryts vid första
konfigurationsfelet, även om andra fel återstår. En accepterad servertoken är
bara icke-tom; token kan också utelämnas för PAT per session. Kontrollen läser
konfigurationen och CLI-filen men skriver inte ut deras innehåll, startar inte CLI:n
och testar varken autentisering, kontobehörighet eller modellåtkomst.

`FAIL` ger exitkod 1, varningar ensamma ger 0 och felaktig CLI-användning ger 2.
Ett godkänt resultat garanterar inte att installationen fungerar eller är säker:
inga processer startas, ingen nätverksanslutning görs och autentisering, tjänster,
Ollama-modell, faktisk körbarhet, allmän innehållsintegritet och modelM8:s
kunskapspaket verifieras inte. Copilot-CLI-filens hash kontrolleras enligt ovan.
Extern STDIO-launchers egen konfiguration och beroenden granskas inte.
Backend-kontrollerna för paketläget avser bara miljön agenten skickar vidare,
inte eventuella separata `.env`-filer som en launcher själv läser.

Med det uttryckliga valet `bin/jaine-agent doctor --ollama` görs dessutom en
HTTP(S)-förfrågan till konfigurerade Ollamas `/api/tags`, endast om alla lokala
kontroller lyckats och LLM är aktiverat. Med `USE_LLM=false` hoppas förfrågan över.
Timeout är lägsta av `OLLAMA_TIMEOUT_MS` och fem sekunder; värdet måste vara större
än noll. Proxy och omdirigeringar används inte. Svaret måste vara en giltig modellista
som innehåller `OLLAMA_MODEL` med exakt namn. Otillgänglig server, timeout, ogiltigt
svar och saknad modell ger `FAIL`, utan att skriva URL, modellnamn, svar eller
felinformation som kan innehålla hemligheter. URL med inloggningsuppgifter, query
eller fragment avvisas innan anslutning. Kontrollen testar inte modellkörning eller
autentisering och startar eller kontaktar inte MCP, modelM8 eller 2c8.

`bin/jaine-agent doctor --modelm8` är ett separat, uttryckligt tillval. När de
lokala kontrollerna lyckas initierar det MCP och läser enbart resursen
`modelm8://diagnostics/capabilities`; inga verktyg eller 2c8-kontroller anropas.
Det kontrollerar schema 1, deklarerad diagnostik och redirect-policy, samt att
resursens namn och numeriska paketversion överensstämmer med MCP-handshake.
Äldre servrar utan resursen, okänt schema, avvikande värden, timeout och transportfel
ger `FAIL` utan råa svar. Den medföljande låsta modelM8 2.0.5 tillhandahåller
resursen; en versionssträng ensam bevisar inte att en annan server gör det. Ingen
automatisk fallback sker.

Resultatet är **serverns deklaration**, inte verifierad identitet, filintegritet,
faktisk redirect-policy eller backendautentisering. HTTP-kontrollen använder varken
proxy eller omdirigeringar och kan nå olika instanser mellan handshake och läsning
eller senare anrop. STDIO-kontrollen startar en separat process, inte agentens
befintliga process; en omstart kan ge ett annat resultat. Den vidarebefordrar inga
konfigurerade hemligheter utan använder en syntetisk loopback-backend, platshållarnyckel
och avstängda skrivflaggor. Launchern måste ändå vara betrodd: JAIne sandboxar den
inte, kan inte hindra egna nätverksanrop eller skrivningar och kan inte garantera
städning av processens eventuella barn. Anpassad launcher-konfiguration och
`KNOWLEDGE_DIR` vidarebefordras inte. HTTP-servern kan likaså utföra egna handlingar.
Timeout är högst fem sekunder eller ett lägre positivt `MODELM8_TIMEOUT_MS`. Inga
credentials skickas till HTTP-servern; servrar som kräver separat MCP-autentisering
kan därför inte kontrolleras. Kontrollens resultat låser inte upp JAIne:s spärrade
2c8-diagnostik och visar inte att backend eller nyckel fungerar.

Den använda rmcp-transporten begränsar före JSON-tolkning varje STDIO-rad, varje
HTTP-JSON-svar och varje SSE-händelse till 64 KiB; HTTP-feltext som inte behandlas
som JSON begränsas till 4 KiB. Därefter begränsar doctor själva deklarationstexten
till 16 KiB. Stora men annars giltiga handshakes och svar kan därför avvisas.
STDIO slänger för stora rader och kan sedan ge timeout; gränserna gäller per meddelande
eller händelse, inte sammanlagd trafik eller processens minnesanvändning. Timeout
begränsar kontrollens längd, men är inte en sandbox eller en total resurskvot.
HTTP återinitierar inte en utgången session och återansluter inte SSE för denna kontroll.

En äldre `.env` i en katalog med högre prioritet fortsätter att användas även om
användarkonfigurationen finns. Se till att startens arbetskatalog är betrodd eftersom dess
`.env` har högst filprioritet. Hantering av cache, loggar och
installationsprogram ingår inte ännu. Distributionen stöds för närvarande bara på macOS ARM64;
katalogkonventionerna i sig innebär inte att kompletta paket för andra OS finns.

```bash
cd agent-rs
cargo run --release
```

Manuell konfiguration från `.env.example` är fortfarande möjlig.

Vid start visas lyssningsadress, modelM8 och Ollama-konfiguration. Loggnivån är `info` som standard och kan ändras med `RUST_LOG`, till exempel `RUST_LOG=warn`.

För att se var tiden går i en chattur loggar
`RUST_LOG=info,jaine_agent::timing=debug` tiden för varje modellsvar och
modelM8-anrop och verktygskatalogens storlek. För varje Ollama-anrop loggas
modellen, om svaret innehöll thinking samt de tider och tokenantal Ollama
rapporterar, och vald thinking-inställning (`model default` när ingen valts).
För ett strömmat svar anger `first_answer_ms` när den första svarstexten kom. För varje Copilot-anrop loggas modellen, vald
reasoning-nivå och när runtime kontrollerats, anslutits, fått frågan, svarat och
stängts (millisekunder efter anropets start, samt vilka slags händelser runtime
rapporterat), liksom providerns siffror för anropet (`Copilot usage`: token in,
ur cache och ut, tid till första token och kostnad, när de rapporteras). Loggen
innehåller bara namn och tal.

När en Ollama-chatt startas i `/simple/`, och när resonemangsnivån ändras,
förvärms modellen i bakgrunden (`POST /v1/chat/warmup`): två anrop med
instruktionerna och verktygskatalogen som bara genererar en token. Det andra får
Ollama att spara sitt arbete just där frågorna börjar. Med `gemma4:12b-mlx` tog
det cirka 40 sekunder, varefter prompten för en fråga lästes in på under en
sekund. En fråga med samma modell och nivå som ställs under tiden väntar ut det
pågående anropet, och det andra hoppas då över. Ställs den strax efter
förvärmningens start kan svaret dröja några sekunder längre än utan den, medan
nästa fråga går fortare. En fråga till en annan lokal
modell, med annan nivå eller med en vald projektkälla avbryter förvärmningen.
En förvärmning som begärs medan en lokal modell svarar startar när svaret är
klart. Copilot och det källgrundade läget förvärms inte. Efter att Ollama laddat
ur modellen får nästa fråga vänta som förut.
Webbvyn kommer ihåg vald nivå per modell tills sidan laddas om.

modelM8:s indragna JSON skickas till modellen utan blanksteg mellan JSON-tecknen.
Innehållet är oförändrat. I ett exempel tog verktygssvaret 26 procent färre tokens.

I verktygsloopen hålls instruktionerna och verktygskatalogen oförändrade mellan
frågorna så länge katalogen är densamma, så att Ollama kan återanvända sitt
arbete med dem. Det som gäller en viss tur (repository, vald modell och
skrivläge) skickas tillsammans med frågan. En lång `prompt_ms` i verktygsloopen
efter de första frågorna tyder på att återanvändningen inte fungerat, till
exempel för att Ollama laddat ur modellen. Det källgrundade läget och frågor med
en vald projektkälla har annat upplägg.

För att felsöka Copilot, till exempel `planner_invalid`, loggar
`RUST_LOG=info,jaine_agent::copilot=debug` varje svar från Copilot i de
experimentella 2c8-lägena. Svaret skrivs på en rad med styrtecken kodade och
kortas efter 64 KiB. Ett svar där någon av agentens kända nycklar hittas, även
skriven med JSON-escapes, loggas inte. Svaret kan i övrigt innehålla modellinnehåll, projektkällor och annan
känslig text: slå på loggningen bara vid felsökning och granska utdraget innan du
delar det. Håll nivån riktad mot `jaine_agent::copilot`; ett generellt
`RUST_LOG=debug` tar även med andra biblioteks loggar.

Får verktygsloopen ett svar utan vare sig text eller verktygsanrop, vilket har
setts med en lokal modell som bara returnerat sitt resonemang, ställs samma
fråga till modellen en gång till innan turen avbryts, om det tomma svaret kom
inom 60 sekunder. Händelsen loggas som varning. `RUST_LOG=info,jaine_agent::ollama=debug` tar även med slutet av
resonemanget (högst 4000 tecken, inte om någon av agentens kända nycklar finns i
det); det kan innehålla modellinnehåll och annan känslig text.

### modelM8-fel och känslig information

Den låsta modelM8 `v2.0.5` utelämnar 2c8:s råa felkropp ur klientfel.
Som ett extra skydd lämnar JAIne inte vidare innehåll eller strukturerade data från modelM8:s
`isError` till API, provider eller logg. I stället visas verktygsnamn, en begränsad
felklass och, när det kända 2c8-felformatet matchar, en **rapporterad** HTTP-status.
Status och felklass kommer från en opålitlig server och är inte verifierade.
Write-scope-fel får ett generellt råd; andra detaljer, inklusive sökvägar,
valideringsmeddelanden och ”model not found”, går förlorade. Detta är en medveten
begränsning: fri feltext kan inte säkert skiljas från hemligheter.

MCP-protokoll- och transportfel från modelM8 lämnar inte heller vidare råa
detaljer. För att undvika att MCP-biblioteket loggar opålitliga meddelanden är
dess `rmcp`-loggning avstängd även med `RUST_LOG=trace`, inklusive för andra
MCP-processer. Den lokalt startade modelM8-processens stderr kastas; status och
omstarter rapporteras av JAIne. Andra MCP-processers resultatkontrakt och stderr
ändras inte. En separat HTTP-server kan fortfarande själv logga sina egna fel.
Skyddet omfattar inte lyckade verktygssvar, användartext, provider- eller
serverloggar utanför JAIne; sådant innehåll måste hanteras som potentiellt känsligt.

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

Internt kan STDIO-hanteraren återanvändas med en separat process- och verktygspolicy.
modelM8:s miljöbegränsning, läspolicy och krav på `list_repositories` gäller även vid
återstart. Detta inför ingen konfiguration eller något stöd för ytterligare servrar.

Processen får en begränsad miljö: `PATH`, `NODE_ENV`, `TWO_C8_BASE_URL`, `TWO_C8_API_KEY`,
`KNOWLEDGE_DIR` och modelM8:s `TWO_C8_ALLOW_*`/`TWO_C8_WRITE_*`-inställningar. Andra
agenthemligheter skickas inte vidare. Processens arbetskatalog är launcherns katalog, som därför
måste vara betrodd; en extern launcher kan själv läsa en `.env` där, men den medföljande
modelM8-launchern gör det inte. Fel vid start eller handshake stoppar
agenten. `/health` visar `modelm8ProcessConnected` och `modelm8Process` för STDIO. Den senare
innehåller `state`, `restartAttempts` och senaste process- eller återstartsfelkod i `lastError`, utan
autentiseringsuppgifter. Felkoden finns kvar även efter en lyckad återstart. Tillstånden är
`awaiting_key`, `starting`, `running`, `disconnected`, `restarting`, `stopping`, `failed` och `stopped`.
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
anges före användning. Manifestets exakta JAIne-version och testrevision kontrolleras också
enligt samma regler som vid agentstart. Version, tagg och plattform jämförs med låsfilen.
Saknade eller felaktiga uppgifter avbryter bygget. CI kör även
integrationstestet nedan mot paketet. Checksumman är tillitsankaret; den verifierar inte en
signatur. Det ursprungliga formatet för `macos-arm64`-låset och äldre låsfiler fungerar.
`platforms.linux-x64` låser det publicerade Linux-arkivet från samma release. Ubuntu-jobbet
bygger och testar en Linux-distribution med syntetiska tjänster; kontrollera aktuellt CI-resultat.
Detta innebär inte Linux-support eller en publicerad Linux-release.
Releasejobbet publicerar fortfarande endast macOS.

Innan en ny agentversion kan låsas måste ett modelM8-paket deklarera den. modelM8:s CI
prövar då den deklarerade revisionen med
`python3 scripts/verify_modelm8_pair.py /sökväg/till/katalog`, där katalogen bara innehåller
`bin/jaine-agent` och `modelm8/`. Provet täcker kompatibilitetsspärren, en chattur genom
paketet mot en syntetisk backend och `doctor --modelm8`. Låsfil, Copilot CLI och webbläge
kontrolleras av `verify_distribution.py` på en hel distribution.

Lokalt kan samma paket hämtas till en ny katalog med Python 3 och `tar`:

```bash
python3 scripts/fetch_modelm8.py /absolute/path/to/new-modelm8-directory
```

Kommandot skriver ut sökvägen till launchern och skriver inte över en befintlig katalog.
För Linux välj `--target linux-x64`; standard är fortsatt `macos-arm64`. Vid ändring av
Linux-låset måste ett faktiskt släppt paket för samma låsta version granskas och dess exakta
`asset` och verifierade `sha256` anges i `platforms.linux-x64`. Manifest och kompatibilitet
måste motsvara agenten; versioner eller taggar ska inte ändras utan samordnad release.
Vid uppdatering ska version, releasetagg, filnamn och granskad SHA-256 i låsfilen ändras
tillsammans och integrationstestet köras igen. Den låsta releasen är `v2.0.5`.
De publicerade manifesten för båda plattformarna anger JAIne `=0.5.0` och den
testade kandidatrevisionen `dd3f356441e1be0d8573be41ec544e88e4135409`; den
slutliga distributionens revision blir en senare commit.

## Bygg en agentdistribution

På macOS ARM64 eller Linux x86_64, med Rust 1.98.1 eller senare, Python 3 och `tar`,
byggs en ny katalog med:

```bash
python3 scripts/build_distribution.py /absolute/path/to/new-jaine-directory
```

Bygget hämtar och verifierar den låsta modelM8-releasen och innehåller agenten, modelM8 och dess
Node-runtime. HTTP är fortfarande standard; se katalogens `README.md` för konfiguration av
STDIO. Inga hemligheter eller lokala `.env`-filer kopieras med.
På Linux x86_64 väljs `x86_64-unknown-linux-gnu` automatiskt. Övriga plattformar avvisas;
cross-compilation stöds inte.
Den paketerade modelM8 `v2.0.5` läser inte arbetskatalogens `.env`; konfigurera
JAIne enligt nedan så att agenten förmedlar inställningarna till processen.

CI arkiverar katalogen, packar upp den på en annan plats och testar den faktiska agentbinären
mot modelM8 och en simulerad 2c8-server. Därefter laddas arkivet och dess SHA-256-checksumma
upp som en CI-artefakt.
`python3 scripts/verify_grounded_review.py /sökväg/till/uppackad-distribution` testar även
autentiserad `/v1/chat` i källstyrt läge med den medföljande modelM8-processen. En
syntetisk Ollama väljer aktuell modell för granskning och en syntetisk 2c8-backend ger
modell och canvas. Testet kontrollerar faktiska metodikfynd, en 503 från canvas vid
granskningen och lyckad återhämtning; bara specificerade läsoperationer tillåts. Det
prövar varken en riktig modells verktygsval, verkliga 2c8-kontrakt, data eller behörigheter,
eller skrivningar, plugin och detaljmodellers omfattning. Testet kontrollerar att syntetiska hemligheter,
felkropp och backendens sökväg inte når API-svar, providerförfrågningar eller agentlogg,
även med spårningsloggning. Det verifierar inte sekretess för verkliga data eller externa loggar.
Det är ännu inte en komplett JAIne-installation: Ollama och installationsflöde saknas.

### Valfritt: med egenbyggt plugin

ExtensionFramework är en externt tillhandahållen byggdependency, inte en del av detta paket.
Pluginets `pom.xml` anger version 2026.1.1 som `provided` i standardläget och som
extern system-JAR vid explicit `EF_JAR`; bygget kräver Java 21 och en
lokalt tillgänglig, behörigt tillhandahållen ExtensionFramework-JAR. GitHub CI antas inte
ha tillgång till den. Bygg lokalt från reproten och inkludera enbart JAIne-JAR:en:

```bash
./plugin/scripts/build.sh
python3 agent-rs/scripts/build_distribution.py /absolute/path/to/new-jaine-directory \
  --plugin-jar plugin/target/jaine-0.1.0-SNAPSHOT.jar
```

Standardbygget använder Maven-repons framework. Alternativt anger man en befintlig fil med
`EF_JAR=/path/to/ExtensionFrameworkMaven-2026.1.1.jar ./plugin/scripts/build.sh`;
den används direkt utan installation eller kopiering till Maven-cachen.

Byggsteget kopierar varken ExtensionFramework eller annan 2c8-installationskod. Inmatningen
måste vara en betrodd JAR byggd av detta repos `plugin/scripts/build.sh` med
standardkonfiguration med relokerad Jackson. Kontroll av tillåtna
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
felaktiga poster avvisas. Den låsta releasen beskrivs under
[Låst modelM8-release i CI](#låst-modelm8-release-i-ci).
Manifestets JAIne-revisioner identifierar källrevisioner som modelM8 testades mot;
de jämförs inte med agentens aktuella revision. JAIne:s CI testar i stället den aktuella
agenten tillsammans med det låsta paketet. En matchande version ensam bevisar inte att andra
utvecklingsrevisioner fungerar. Externa STDIO-kommandon och HTTP påverkas inte av kontrollen.

## Källstyrda svar

`SOURCE_GROUNDED=true` är standard. Den valda modellen väljer fråga och objekt, men faktasvaret byggs av agenten från modelM8-resultat och visar repo och objekt. Första versionen stöder roller, processbeskrivningar, modellistor, roller i en modell och repolistor. Vid saknat eller tvetydigt underlag ber agenten om förtydligande; verktygsfel rapporteras i stället för att ersättas med ett LLM-svar. Rollsökning och genomsökning av modeller kan vara ofullständiga. Om modelM8 inte anger sökningens omfattning visas den som okänd.

### Experimentellt Copilot–2c8-läge

Utöver `JAINE_COPILOT_CHAT=true` kräver detta läge uttryckligen
`JAINE_COPILOT_2C8=true` vid agentstart. Välj sedan **Experimentellt 2c8**
vid skapande av en ny Copilot-session i webbgränssnittet; standardvalet är
fortfarande separat verktygsfri textchatt. Ett avstängt läge eller en felaktig
sessionsbindning ger fel, aldrig fallback till Ollama eller textchatt.

Ollama och Copilot använder samma agentstyrda arbetsflöde och verktygspolicy.
Med `SOURCE_GROUNDED=true` används den källstyrda vägen; med `false` används
agentens befintliga läsverktyg. Endast i testläget `jaine-agent web`
upptäcker JAIne hela modelM8-katalogen, och skrivning och radering
kan tillåtas där. JAIne kör sin egen verktygsloop. SDK:n får inga inbyggda verktyg eller
MCP-servrar: Copilot får i stället scheman, meddelanden och verktygsresultat
som JSON-text och föreslår nästa verktyg eller slutsvar. JAIne validerar
verktygsnamn mot den aktuella policyn och kör anropet. Felaktiga svar
stoppas; modellen kan välja fel och faktisk Copilot-modellföljsamhet är inte
verifierad. `MAX_TOOL_ROUNDS` begränsar loopen.

Frågan, scheman, repo-ID, tidigare sessionstext och modelM8-resultat skickas
till GitHub/Copilot, även efter skrivning. Kända agent-, Copilot-
och lokalt konfigurerade 2c8-nycklar spärras vid förekomst i förfrågan.
Detta är inte generell identifiering av hemligheter eller garantier mot
läckage. Skicka inte konfidentiell information utan separat godkännande.
ModelM8:s start-/nyckelspärrar gäller fortfarande. För verktyg med
`repositoryId` binds argumentet till sessionens repo; vissa globala verktyg
saknar detta argument och omfattas av modelM8:s egen policy. Lokala
projektkällor kan uttryckligen skickas i en verktygsfri tur. I testläge kräver
varje anrop som kan ändra något användarens bekräftelse, se
[bekräftelse av ändringar](#bekräftelse-av-ändringar); välj ändå ett isolerat testrepo.
Faktisk Copilot-autentisering, modellbehörighet, villkor och skydd för
produktionsdata är ännu inte verifierade. Detta är inte produktionsklart: börja
med ett begränsat testrepo och data du har rätt att använda, och gör en egen
riskbedömning innan känsliga uppgifter används. Skydda PAT och 2c8-nyckeln och
ange dem aldrig i chatten.

Skrivande och raderande verktyg finns bara när agenten startats med
`bin/jaine-agent web` i den paketerade distributionen, se
[distributionens anvisningar](DISTRIBUTION.md#prova-copilot-och-2c8-i-webben).
Skrivrutan i den vyn är avstängd från start. När den är ikryssad vid anslutningen
startas modelM8 med skrivning och radering i läget `direct`. Låskrav och spärrlistor
i agentens miljö gäller fortfarande; använd `lock_write_repository` på testrepot
enligt modelM8:s write-scope och låspolicy. Flaggor och lås kringgår inte serverns
behörighetskontroller. Nyckelinmatning i den avancerade vyn och en extern HTTP-server
ger inte agenten tillgång till den fullständiga katalogen.

#### Avbryta ett svar

Båda webbvyerna har **Avbryt svaret**. `POST /v1/chat/stop` (Bearer `AGENT_TOKEN`)
med `{"sessionId":"..."}` avbryter sessionens pågående turer som startats med
`interactiveApproval`; svaret är `202`, eller `404` om inget pågår som kan
avbrytas. Den äldre `copilot-chat-only` och det regelstyrda läget utan modell kan
inte avbrytas. Det väntande
modellanropet överges, en öppen bekräftelse nekas och inga fler verktyg startas.
Ett anrop som redan skickats till 2c8 får slutföras, så att journalen får utfallet.
Den avbrutna turen svarar `Svaret avbröts.`, med en uppmaning att kontrollera 2c8
om något godkänts. Samma text sparas i sessionens historik. Pluginet (som saknar
stoppknapp) och klienter utan `interactiveApproval` kan inte avbryta. Att en provider slutar debitera eller
räkna direkt kan inte garanteras.

Medan en tur körs visar webbvyerna förloppet: om agenten väntar på modellen eller
kör ett verktyg, hur länge, och vilka verktyg som körts. API-klienter läser det
med `GET /v1/chat/progress?sessionId=…` (agenttoken). Svaret har `running` och,
för en pågående tur med `interactiveApproval`, `phase` (`model`, `tool`,
`approval` eller `null`), `tool`, `seconds` i fasen, `count` (antal anrop som har
returnerat) och `steps` (högst de 20 senaste, som `{"tool":…}` med
`"failed":true` för ett misslyckat anrop). Av verktygsanropen lämnas bara namnen
ut, aldrig argument eller resultat.

**Svaret medan det skrivs.** För en Ollama-tur i verktygsloopen (webblägets
testläge, `SOURCE_GROUNDED=false` eller en vald projektkälla) med
`interactiveApproval` begär agenten ett strömmat svar. Det källgrundade läget
strömmar inte. Så länge modellen bara resonerar har förloppet
`"thinking":true`; resonemanget lämnas inte ut. När svarstexten börjar komma
finns den hittills skrivna texten i `draft` (för ett långt svar de senaste 20 000
byten efter `…`), och
webbvyerna visar den tills det färdiga svaret ersätter den. De frågar om
förloppet var 400:e millisekund. Utkastet är modellens text innan turen är klar:
modellen kan följa upp den med ett verktygsanrop, och då försvinner utkastet.
Texten visas inte om den innehåller någon av agentens kända nycklar, och en
avslutning som kan vara början på en nyckel hålls tillbaka. Ett strömmat svar
som innehåller ett fel eller slutar utan Ollamas sista rad godtas inte. Copilot,
pluginet och klienter utan `interactiveApproval` får svaret först när det är
klart.

#### Bekräftelse av ändringar

Agenten har en egen lista över modelM8-verktyg som endast läser. Alla andra anrop,
även okända verktyg, `execute_relation` och ändring av skrivlåset, kräver att
användaren godkänner dem, var för sig eller för sessionen enligt nedan. Webbvyerna visar verktygsnamn och de argument som kommer
att användas. Ett nekat anrop utförs inte och frågas inte om på nytt med samma
argument i samma tur. Utan svar inom tio minuter nekas anropet och turens följande
ändringar. Att lämna chatten eller stänga sidan avbryter svaret och nekar den öppna
frågan; når begäran inte fram gäller tidsgränsen. Varje godkännande ger turen en extra verktygsrunda
utöver `MAX_TOOL_ROUNDS`, högst 32. Misslyckas turen efter ett godkännande varnar
webbvyerna för att 2c8 redan kan vara ändrad. En klient som bryter anropet innan
något godkänts avbryter turen; efter ett godkännande slutförs den, om klienten
inte begär avbrott, men inga fler ändringar startar. Webbvyerna begär avbrott när
chatten lämnas, även efter ett godkännande.

För API-klienter gäller:

- `POST /v1/chat` med `"interactiveApproval":true` kräver `sessionId`. När en
  bekräftelse behövs svarar agenten `200` med `approval`: `id`, `tool`,
  `arguments`, `destructive`, `sessionApprovable` och `expiresInSeconds`. `reply`
  är då tom.
- Svara med `POST /v1/approvals/{id}` och `{"sessionId":"...","approve":true}`
  (eller `false`). Svaret är nästa `approval` eller turens vanliga chattsvar.
  Ett svar efter tidsgränsen godkänner inget men ger turens slutsvar i ytterligare
  tio minuter. `404` betyder att frågan redan besvarats, tillhör en annan session
  eller inte längre finns kvar.
- Slutsvaret anger besluten i `approvals`: `tool` och `decision` (`approved`,
  `denied`, `timedOut`, `unavailable` eller `notRecorded`), samt
  `bySession: true` för anrop som godkändes för sessionen utan fråga.
  `forSession` för ett anrop utan `sessionApprovable` ger `400` och frågan står
  kvar.
- Utan `interactiveApproval` nekas alla sådana anrop. Det gäller i dag även
  Modeling Tool-pluginet, som inte visar bekräftelser.

Varje beslut sparas i `approvals.jsonl` i användarens datakatalog (på macOS
`~/Library/Application Support/JAIne/Data/`), en JSON-post per rad i en fil med
rättigheten `0600`. En beslutspost (`event: decision`) har `time` (Unix-sekunder),
`approvalId`, `sessionId`, `repositoryId`, `tool`, `decision`, `asked`,
`argumentsSha256` och `targets`. `asked: false` betyder att ingen fråga visades,
till exempel för ett redan nekat anrop eller efter en utgången fråga. `targets`
listar per argumentnamn de UUID:n som finns under `...Id`, `...Ids` och
`reuseHints`, även nästlat men inte inuti `body`. Övrigt argumentinnehåll sparas
inte. `argumentsSha256` beräknas på argumenten som kompakt JSON med sorterade
nycklar. Efter ett godkänt anrop följer en resultatpost (`event: result`) med
`outcome`:

- `ok`: modelM8 rapporterade att anropet lyckades.
- `notExecuted`: anropet stoppades innan något kunde ändras, till exempel av
  skrivlåset eller för att modelM8 inte var igång.
- `unknown`: anropet misslyckades på annat sätt och kan ha ändrat något, helt
  eller delvis. Kontrollera 2c8.

Godkännandet kan också gälla **resten av sessionen**: valet *Godkänn alla
ändringar i sessionen* i webben, eller `forSession: true` tillsammans med
`approve: true` i svaret på en fråga med `sessionApprovable: true`. Därefter
körs sessionens vanliga ändringar i samma repository utan fråga, även i senare
turer; även `lock_write_repository` hör dit. Alltid var för sig frågas
borttagningar och upplåsningar, `retarget_vertex_symbol` och
`move_canvas_vertices` (de kan ta bort och återskapa objekt på ritytan),
`accept_draft_model` (arkiverar utkastet och skriver till ett annat repository),
`update_swimlane_settings` (ersätter inställningarna), `create_model_version` och
`update_model_version` (kan sätta valfri arbetsflödesstatus),
`execute_relation`, `create_repository` och verktyg som JAIne inte känner till. Ett anrop som
nekats tidigare i turen förblir nekat. Webben visar när detta är påslaget och
har knappen *Fråga om varje ändring igen*
(`POST /v1/session/approval/revoke` med `sessionId`; läget läses med
`GET /v1/session/approval?sessionId=…`, och chattsvar med
`interactiveApproval` anger `sessionApproval`). Godkännandet finns bara i
agentens minne och upphör vid omstart, när sessionen lämnas i webben eller när
det återkallas. Går klienten ifrån en pågående tur startar inga fler ändringar.
Journalen anger `sessionApproval: "granted"` för beslutet som slog på läget och
`"used"` för varje anrop som sedan körs utan fråga (`asked: false`), och
återkallelsen sparas som händelsen `sessionApprovalRevoked`. Stoppas eller
lämnas turen, eller återkallas läget, innan det hunnit slås på sparas
`sessionApprovalCancelled`. Återkallas det medan ett anrop utan fråga skrivs till
journalen utförs anropet inte (`outcome: notExecuted`), och det kan frågas om på
nytt.

Godkännandet skrivs till disk **före** anropet. Kan det inte sparas blir beslutet
`notRecorded`, anropet utförs inte och turens följande ändringar nekas utan ny
fråga. En rad som inte kunde säkras på disk tas bort igen om filsystemet tillåter
det. Saknas en resultatpost efter ett godkännande är utfallet okänt: kontrollera
2c8. Filen roteras eller raderas inte automatiskt,
är inte signerad och kan ändras av den som kan skriva som samma användare. Anrop
som nekas för att klienten saknar bekräftelsestöd sparas inte. Frågor som väntar
finns bara i minnet.
Bekräftelsen gäller agentens verktygsanrop och ersätter inte modelM8:s lås,
spärrlistor eller 2c8:s behörigheter. Ett sammansatt verktyg, till exempel
`apply_model_proposal`, kan göra flera ändringar efter en bekräftelse.

Copilot ombeds göra högst ett verktygsanrop per svar, eftersom flera anrop i
samma svar har gett ogiltig JSON. Anropen begärs som
`{"name":…,"arguments":{…}}`, ett nästlingsled mindre än JAIne:s interna form,
och dialog och verktygskatalog visas för Copilot på samma sätt; den nästlade
formen godtas fortfarande. Extra fält bredvid ett komplett anrop ignoreras och
`parameters` godtas i stället för `arguments`; okända fält i ett svar utan anrop
i `tool_calls` avvisas. Verktygsläget för Copilot får därför dubbelt så
många rundor som `MAX_TOOL_ROUNDS` anger; i webbläget 24, mot 12 för Ollama.

I webbvyn `/simple/` kan resonemangsnivån väljas per meddelande när modellens
metadata anger `supportedReasoningEfforts`; utan val gäller modellens standard.
För Ollama hämtas valen från modellens `thinking`-värden (`/api/show`, kräver en
Ollama-version som anger dem), för till exempel `gemma4` av eller på.
API-klienter skickar `reasoningEffort` (högst 16 gemener) i `/v1/chat`; för
Ollama skickas `off` och `on` som `think: false` och `true`, andra värden som de
är. Copilot-runtime respektive Ollama avgör om värdet stöds. Projektvyn `/ui/`
använder modellens standard. En lägre nivå kan ge snabbare men sämre svar. Ett
byte mellan av och på ändrar början av Ollamas prompt, så första svaret efter
bytet kan ta lika lång tid som efter att modellen laddats.

Runtime ombeds att inte ladda sina inbyggda MCP-servrar, både med
`--disable-builtin-mcps` och per session: JAIne ger den inga verktyg, och att
ladda dem tog omkring 1,5 sekunder per anrop. Tidloggen anger vilka MCP-servrar
som ändå rapporterar status efter att frågan skickats.
En chattsession behåller sin Copilot-runtime mellan modellanropen, se
[runtimens livslängd](#runtimens-livslängd). Varje anrop får ändå en ny
runtime-session och skickar hela dialogen och verktygskatalogen på nytt, så en tur
med flera verktygsanrop tar tid i varje runda. Katalogen skickas utan `$schema` och utan det långa mönster som
upprepar `format: uuid`.

I Copilots verktygsläge skrivs varje verktyg dessutom som en signatur,
`namn(argument: typ «beskrivning», valfritt?: typ) — beskrivning`, i stället för
JSON-schema. Namn, typer, obligatoriska argument, val, standardvärden och
beskrivningar behålls; gränser som `minLength` och `maximum` utelämnas, och
modelM8 kontrollerar dem. Ett verktyg vars schema inte kan skrivas så visar
JSON-schemat. Protokollet och katalogen skickas som sessionens
systemmeddelande (`mode: replace`), som ersätter runtimens eget. Delen är lika
mellan anropen så att providern kan cacha den; om det sker syns i `Copilot usage`.
Dialogen skickas i användarmeddelandet. I testläget läser agenten dessutom skrivlåset när turen
börjar och anger det för modellen med en fast mening, så att den inte behöver en
egen runda för att fråga.

I testläget kan ett Copilot-svar som inte följer verktygsformatet rättas en
gång: agenten ber om ett nytt svar innan något verktyg i det svaret har körts.
Ett kodblock runt hela JSON-objektet samt utelämnad eller `null` i `content` och
`tool_calls` godtas direkt. Varje avvisat svar loggas i agentens terminal med en
fast orsakstext, aldrig med svarets innehåll. Även det andra svaret avvisat ger
`planner_invalid`; ändringar från tidigare rundor i samma tur kan då redan vara
utförda.

Vid fel i den experimentella `/v1/chat`-turen ger HTTP 503 en säker, fast
`error`-text och, för klassificerade fel, `errorCode`: `session_storage`,
`modelm8`, `planner_unavailable`, `planner_failed`, `planner_timeout`,
`planner_quota` (kontots månadskvot är slut), `planner_invalid`,
`safety_blocked`, `runtime_cleanup` eller `internal`.
`planner_failed` kan bero på exempelvis runtime, autentisering eller
modellåtkomst; ingen specifik orsak har därmed verifierats. Server- och SDK-fel
återges inte. Lagrings- och interna fel kan ha okänt utfall: kontrollera
historiken innan ett nytt försök. Befintliga validerings- och sessionsspärrar
ger fortsatt sina vanliga HTTP-statuskoder.

### Källstyrt läge

Följdfrågor om ett verifierat objekt hämtar underlaget igen. Frågor om vad en tidigare roll gör i en process besvaras med rollens RACI-ansvar i den valda modellen. En enda matchande delträff kan väljas automatiskt; vid flera möjliga träffar efterfrågas UUID. Vid byte av repo krävs en ny session. För frågor om roller och processer krävs `USE_LLM=true`; med `USE_LLM=false` stöds bara enkla repolistor i källstyrt läge.

En namngiven rolls förekomst i en namngiven processmodell jämförs med exakta rollnamn i modellens returnerade underlag. En utebliven träff bevisar inte att rollen saknas i andra versioner eller i data som inte returnerats.

En uttrycklig begäran som ”Granska Ärendeprocess” granskar en entydigt identifierad processmodell. ”Granska den här modellen” använder aktuell modell i kontexten, annars en tidigare verifierad modell i samma session och repo. Agenten hämtar modellen på nytt och presenterar modelM8:s strukturerade metodik- och layoutfynd, inklusive eventuella förslag och objektreferenser. Verktygsfel och ofullständiga eller motsägelsefulla resultat rapporteras som fel; inga fynd betyder inte att modellen är godkänd eller källtroheten verifierad.

Webbens **Granska en processmodell** använder i stället en separat, uttrycklig
skrivskyddad väg utan LLM-planerare: starta först en vanlig session, ange
processmodellens UUID och välj **Granska vald modell**. Det aktuella repositoryt
och den valda modellen skickas endast till agenten, oavsett provider. Resultatet
rensas om token, repository, session eller valt
modell-ID ändras; ett avbrutet anrop kan ändå fortsätta som en läsning på servern.

API: `POST /v1/process-model/review` med agenttoken och JSON
`{"sessionId":"…","repositoryId":"…","modelId":"…"}`. Alla tre värden måste
vara UUID. Sessionen måste redan finnas, vara bunden till repositoryt och inte
vara upptagen. Agenten hämtar exakt denna modell via
`describe_process`, kontrollerar identitet och typ och kör därefter
`review_process_model` med samma ID. Svaret har `sessionId`, `repositoryId`,
`modelId`, `reply` och `toolsUsed`; fel ger inget granskningsresultat. Svaret är
`no-store`. Varken chatt, LLM, modellfallback eller verktyg för ändringar används.
Läget är oberoende av `USE_LLM` och `SOURCE_GROUNDED`, men spärras när
webbnyckelstyrd modelM8 väntar, har stoppats eller misslyckats. En separat
konfigurerad HTTP-server påverkas inte av denna processpärr.

Fyndens valfria fält kan utelämnas enligt modelM8-kontraktet, men `null` eller fel typ avvisas. En granskning med okänd modelltyp, eller motstridig modelltyp mellan hämtning och granskning, rapporteras som ofullständig i stället för som ett lyckat resultat.

Chattens källstyrda granskningsstöd kräver `USE_LLM=true`. Båda vägarna hanterar
en modell åt gången och anger inte `detailModelIds` eller särskilt `layoutMode`.
Chattens granskningsavsikt kontrolleras även med ett begränsat ordval och nekas
vid negation; om frågan inte känns igen, använd formuleringen ”Granska …”.
Omfattningskontroller mot detaljmodeller för processkartor ingår inte. Automatiska
projektgranskningar, korrigeringar och dokumentation i projektets STATE ingår inte.
Dokumentfrågor stöds ännu inte i källstyrt läge. `SOURCE_GROUNDED=false`
aktiverar den tidigare verktygsloopen men **garanterar inte** att svaren är
baserade på 2c8.

## Copilot: separat textchatt (opt-in)

> PAT-flödet är experimentellt och inte produktionsklart. Faktisk autentisering
> och CLI:ns statehantering har inte verifierats med riktiga uppgifter. Använd en
> betrodd dator, skydda PAT och börja med ett begränsat test och godkända data.

Detta experimentella läge skickar användarens text och denna Copilot-sessions egna tidigare
meddelanden till GitHub. Det har inga 2c8-verktyg, källor eller projektsammanhang och kan inte
besvara frågor utifrån 2c8-data. Ange ett modellnamn och välj **Ny Copilot-chatt (opt-in)**
i den inbyggda vyn; en ny session skapas och den gamla konversationen samt projekt-,
artefakt- och källvisningen rensas. Ingen projektkoppling eller källvisning är tillgänglig
i denna äldre textsession. En tillgänglig modell kan bytas inom samma provider;
providerbyte kräver en ny session. För Ollama, välj **Ny session**.
Även i Copilot-läget kräver nuvarande API ett repository-UUID för lokal sessionsbindning.
Sessionsskapandet kontrollerar bara lokal konfiguration och bindning: det startar
inte CLI:n och bekräftar inte autentisering, kontoåtkomst eller modellåtkomst.
En chattur startar CLI:n och kan fortfarande misslyckas. Detta gäller båda
Copilot-lägena.

Serveroperatören måste uttryckligen konfigurera alla följande värden:

* `JAINE_COPILOT_CHAT=true` (standard är av).
* `JAINE_COPILOT_CLI`: valfri absolut sökväg till betrodd Copilot CLI 1.0.117.
  macOS ARM64-distributionen innehåller den oförändrade CLI-binären med dess licens
  under `copilot/`; utan variabeln används denna automatiskt. Grinden accepterar
  bara den offline-verifierade macOS arm64-binären med SHA-256
  `154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a`.
  Arkivet och den uppackade filen kontrolleras vid paketering, och filen kontrolleras
  igen vid start och varje användning. Andra plattformar/versioner avvisas.
* `JAINE_COPILOT_STATE`: absolut sökväg till befintlig privat katalog, ägd av samma
  användare, med behörighet högst 0700 och utan utökad ACL. Överordnade kataloger
  måste ägas av root eller agentanvändaren, sakna grupp-/världsskrivning och ACL-bidrag;
  endast nekande ACL-poster tillåts. Symlänkar i sökvägen avvisas. Den måste ha
  tillräckligt diskutrymme.
* `JAINE_COPILOT_MODEL`: modellnamn som kontot har rätt att använda.
* `JAINE_COPILOT_TOKEN`: en uttryckligt tillhandahållen GitHub-token med Copilot-åtkomst
  för valet **Serverns token**. Den kan utelämnas när varje användare väljer egen PAT.
  Använd säker miljöhantering, inte en token i källkod.
* `JAINE_COPILOT_TIMEOUT_MS`: valfri tidsgräns, 1000–300000 ms, standard 120000.

Webben erbjuder ett uttryckligt PAT-val men ingen interaktiv kontoinloggning. Den paketerade
[CLI-versionen dokumenterar](https://github.com/github/copilot-cli/blob/v1.0.117/README.md#authenticate-with-a-personal-access-token-pat)
fine-grained PAT med rättigheten `Copilot Requests`. Ett separat offlineexperiment med
CLI 1.0.117 och syntetisk token visade att `--auth-token-env` accepteras och att
den angivna variabeln läses: vid sessionsskapande försökte CLI validera token mot
GitHub, vilket sandboxens nätverksförbud stoppade. Ingen exakt syntetisk token
hittades i de undersökta temporära filerna; detta utesluter inte annan kodning,
kortvarig lagring eller minneskopior. Experimentet körde inte JAIne-flödet och
verifierade inte JAIne:s städning. Verklig autentisering, kontoåtkomst och
modellrättigheter är inte verifierade; CLI körs med `--no-auto-login`. Att en token anges innebär inte att den
fungerar. Välj **Egen PAT** och ange en PAT endast i den lokala vyn på `127.0.0.1`;
ange aldrig agenttoken som PAT. PAT skickas till den lokala agenten vid skapande och varje
tur, endast för denna session, och används aldrig som reserv för en annan session.
Agenten behåller en processlokal kontrollsumma men inte PAT mellan turer; varken PAT eller
kontrollsumman ingår i sessionssnapshots. Fliken behåller PAT i arbetsminnet tills
sessionen avslutas, kontexten ändras eller sidan lämnas (`pagehide`). Rensning återkallar inte
PAT hos GitHub. Webbläsartillägg, utvecklarverktyg, lösenordshanterare och processer med
samma användarrättigheter kan exponera den; använd inte lösenordshanterarens lagring.
JavaScript och operativsystemet kan behålla kopior i minnet och kan inte garantera
säker överskrivning. Serverns token delas av alla som kan använda agenttoken; denna är inte
fleranvändarisolering. Dela inte agenttoken mellan användare som inte litar på varandra.

**Avsluta Copilot-session** spärrar vidare turer i den aktuella sessionen, men återkallar
inte token, rensar inte tidigare sessionshistorik och avbryter inte en pågående tur.
Spärren misslyckas medan en tur körs; vänta och försök igen. Ett vanligt sessionsbyte eller
stängd flik rensar flikens PAT men spärrar inte den gamla sessionen. En sessions konfigurationsbindning finns
bara i agentprocessens minne, aldrig i snapshots. Efter omstart kan en gammal Copilot-session
inte använda en ny eller ändrad serverkonfiguration; starta en ny session. För att avlägsna
serverns token måste operatören stoppa agenten, rensa den säkra miljökonfigurationen och vid
behov återkalla token hos GitHub. Befintlig chatt kan finnas kvar i sessionshistoriken.

##### Runtimens livslängd

En CLI-process startas med tom ärvd miljö, isolerad hem-, cache- och
tempkatalog, explicit token, ingen autoinloggning eller automatisk uppdatering. I
webbläget behålls den för **samma chattsession, inloggning och runtime** tills nästa
modellanrop: varje anrop får en ny runtime-session, som kopplas från efter
svaret. Processen delas aldrig mellan chattsessioner eller inloggningar; en
bytt token stoppar sessionens tidigare process. Den stoppas efter fem minuters
inaktivitet, när sessionens Copilot-konfiguration rensas, vid en ny inloggning i
webben, när agenten avslutas och
efter fel, timeout, avbrott eller en runtime-session som inte kunde stängas. De
fem minuterna räknas i klocktid, så en process som legat kvar medan datorn sov
används inte. En återanvänd process som inte tagit emot frågan inom tio sekunder
ersätts. Högst
fyra vilande processer behålls. En process som avslutats under tiden ersätts, och
misslyckas ett anrop mot en återanvänd process innan frågan skickats görs ett nytt
försök med en ny process. **Så länge processen lever finns token kvar i dess miljö
och minne**, även mellan turerna. Modellistan och inloggningskontrollen använder
alltid en egen engångsprocess. En inloggning som görs utanför JAIne slår igenom
först när den vilande processen har stoppats. Med miljökonfigurationen (utanför
webbläget) får varje anrop en egen process, som tidigare.
SDK:n 2.0.4 används med `ClientMode::Empty`, tom verktygslista, nekade behörigheter,
avstängd konfigurationsupptäckt och telemetri. Endast sessionens egna tidigare turer
importeras. När processen stoppas skickas en stoppsignal till processgruppen,
direktprocessen inväntas i högst fem sekunder och katalogen tas bort. Signal- eller städfel ger ett
generiskt fel. Om själva chattuppgiften avbryts försöker drop-skydd stoppa samma
processgrupp och radera katalogen; misslyckanden ger en generell varning. Det är
best effort: skyddet kan inte invänta alla hjälpprocesser vid avbrott, hanterar
inte processer som lämnat gruppen och garanterar inte borttagning vid exempelvis
behörighetsfel. Om serverprocessen tvångsavslutas eller datorn kraschar körs inte
skyddet alls. Stoppa då alla agent- och CLI-processer och radera innehållet i den
privata state-katalogen; kontrollera även detta efter en städvarning.
Isoleringen är **inte en OS-sandbox**: CLI-binären körs med agentanvändarens rättigheter.
Sökvägar kontrolleras via katalogdeskriptorer och CLI-filen hashas före varje
processtart, men används sedan via sökväg. Ett samtidigt byte av fil/katalog mellan kontroll och användning
är därför fortfarande möjligt för samma användare eller en privilegierad angripare.
Skydda binär, state-katalog och överordnade kataloger medan agenten körs.
Vanlig sessionshistorik kan dessutom sparas enligt `JAINE_PERSIST_SESSIONS`.

Lokal syntetisk runtime testar API, sessionsisolering, timeout och rensning utan riktiga
tokens. Ett fokuserat offlineprov kontrollerar avbruten chattuppgift och normalt
avslut med en syntetisk PAT-markör och hjälpprocess i den skapade processgruppen:
`cargo test --locked --offline --bin jaine-agent runtime_worker_abort_and_normal_completion_clean_group_and_state`.
Panikkanten har ett separat prov:
`cargo test --locked --offline --bin jaine-agent panicking_fixture_and_cancelled_worker_signal_group_only_once`.
Testens säkerhetsstädning och runtime-skyddet delar en testlokal engångsmarkering,
så högst ett av dem skickar signalen även om ett test panikar. Ett misslyckat
signalförsök görs inte om automatiskt; då krävs manuell kontroll. Proven använder
bara den syntetiska CLI-fixturen, inte verklig autentisering; kör dem efter
byggsamordning. Ett separat ignorerat test kör dessutom denna chattväg med CLI 1.0.117,
lokal syntetisk BYOK-modell och macOS-sandbox som nekar annan nätverkstrafik.
Testet använder ett testendast provider-val och ingen autentisering, alltså inte
produktionslägets GitHub-anslutning. För reproduktion: ladda ner det officiella
`copilot-darwin-arm64.tar.gz` från
[`v1.0.117`](https://github.com/github/copilot-cli/releases/tag/v1.0.117), verifiera
arkivets SHA-256 `081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`,
packa upp `copilot` till `agent-rs/runtime-test-scratch/copilot/bin/copilot` och kör från `agent-rs`:
`cargo test real_runtime_uses_local_model_without_tools_or_cross_session_history -- --ignored`.
Testet verifierar även binärens hash; ta bort testkatalogen efteråt.
GitHub-inloggning, kontoåtkomst och riktiga Copilot-modeller har inte testats; läget
garanterar inte att ett visst konto eller modell fungerar.

Ett separat ignorerat test, `copilot::tests::real_runtime_pat_offline_fails_safely`,
är avsett att prova JAIne:s API- och PAT-sessionsflöde med samma verifierade CLI
och en inbyggd syntetisk PAT. Det startar en testprocess i macOS `sandbox-exec`
med allt nätverk nekat, tom ärvd miljö och skrivning begränsad till en unik
testkatalog. Testet kräver fel vid CLI:ns sessionsskapande, ett sanerat API-svar,
tom sessionshistorik, borttagen state samt avslutad direkt process och processgrupp.
Det verifierar inte orsaken till CLI-felet, autentisering, kodade tokenkopior,
processer som lämnat gruppen eller städning efter en krasch. Testet passerade
lokalt på macOS ARM64 med CLI 1.0.117 och en syntetisk PAT. Sandboxen nekade
allt nätverk och skrivning utanför testkatalogen; läsning av användarfiler var
begränsad till arbetskopian, testbinären och arbetskatalogens överordnade
kataloger. Körningen hade CPU- och filstorleksgränser, men ingen minnesgräns.
Bygg först testbinären offline, exempelvis med
`cargo test --locked --offline --bin jaine-agent --no-run`, och kör därefter den
exakta byggda testbinären från `agent-rs` med
`--exact copilot::tests::real_runtime_pat_offline_fails_safely --ignored --nocapture`.
Förbered den verifierade binären på samma plats som ovan och en privat
`runtime-test-scratch`; kör inga andra ignorerade tester. Sätt inte de interna
`JAINE_OFFLINE_PAT_*`-variablerna. En redan aktiverad macOS-sandbox kan neka
den nästlade sandboxen; då måste testet köras i en miljö som kan ge motsvarande
isolering och resursgränser utan att nätverksförbudet kringgås.

## Kontrakt

- Ett internt, tunt LLM-providerkontrakt används för modellista och fullständiga svar.
  Ollama och Copilot använder kontraktet i både den generella och den källstyrda
  vägen. JAIne äger historik,
  verktygspolicy och exekvering i dessa vägar.
  Ollama skickar hela meddelandelistan med `stream: false`; streaming, ytterligare verktygsproviders
  och ett komplett gemensamt fel- eller avbrottskontrakt är inte implementerade. Timeout använder
  befintlig Ollama-inställning; genereringsparametrar skickas inte.
- Providerkontraktets interna felklassificering skiljer timeout, anslutningsfel, ogiltigt svar,
  autentiseringsfel, nekad behörighet, hastighetsbegränsning, otillgänglig tjänst och övriga
  fel. Ollama klassificerar HTTP 401, 403, 429 och 502–504 efter status, utan att läsa
  felkroppen; avkodningsfel och strikt ogiltig modellista är ogiltiga svar. Doctor använder
  klassificeringen med oförändrade meddelanden. De generella providerkategorierna
  exponeras inte i Agent API; det experimentella Copilot–2c8-läget har separata
  säkra felkoder enligt ovan. Ingen automatisk retry görs. Kontraktet är inte komplett.
  Ollama-transportfel i chat och health innehåller inte URL:en. För HTTP-fel
  visas status men inte serverns svarskropp. Startloggen visar inte
  Ollama-URL:en; andra konfigurationsvärden och loggar kan fortfarande innehålla känslig information.
- Copilot finns som separat opt-in textchatt och som ett ytterligare explicit
  experimentellt 2c8-läge. I textläget används inga 2c8-verktyg eller
  projektkällor. 2c8-läget följer agentens verktygspolicy; endast `jaine-agent web`
  med påslagen skrivning ger skrivande och raderande verktyg. Dialog och
  verktygsresultat skickas till GitHub.
  Ingetdera läget skickar Ollama-historik.
  [SDK:ns agentloop](https://github.com/microsoft/copilot-sdk/blob/9f61dd5086c4a5886b29ce71d3bf6c51278bb32d/docs/features/agent-loop.md)
  ersätter inte JAIne:s verktygsloop. Se konfigurationen ovan och det
  [separata offlineexperimentet](experiments/copilot-sdk-offline-probe/README.md).
- `GET /health` → `{"ok": true, ...}`
- `GET /v1/providers` kräver Bearer `AGENT_TOKEN` och returnerar `Cache-Control: no-store`.
  Svaret innehåller Ollama och, om konfigurerat, Copilot. Varje post anger
  `id`, `enabled`, `status` och om `requiresLogin` behövs. Ollama innehåller
  även `configuredModel`, `models` och `configuredModelPresent`.
  `enabled` återspeglar `USE_LLM`. När det är aktiverat hämtas modellistan vid varje anrop
  från konfigurerade `OLLAMA_BASE_URL` med `OLLAMA_TIMEOUT_MS`. `reachable` betyder att
  modellistan kunde läsas, inte att modellen har provkörts. `configuredModelPresent` är en
  exakt namnmatchning mot listan. Vid fel är `status` `unavailable` och både `models` och
  `configuredModelPresent` är `null`; vid `USE_LLM=false` görs inget anrop och status är
  `not_checked` med samma nullvärden. URL, autentiseringsuppgifter och feldetaljer returneras
  inte. Anslutningsfel ger fortfarande HTTP 200 med status i svaret; fel token ger 401.
  Översikten gäller hela agentprocessen, inte en session. Streaming ingår inte.
- `POST /v1/providers/{id}/login` startar eventuell interaktiv inloggning;
  `GET` på samma adress visar `pending`, `ready`, `failed` eller `not_started`.
  `GET /v1/providers/{id}/models` hämtar modell-ID, namn och metadata från
  providern. För en webbaserad PAT-session kan samma endpoint anropas med POST
  och PAT-header under samma lokala Host-/Origin-krav som sessionsskapande.
  Serverkonfigurerad Copilot-token kräver inte interaktiv inloggning.
- `POST /v1/sessions` med `repositoryId`, `provider`, `model` och valfritt
  `authMode` skapar en repo- och providerbunden session och returnerar
  `sessionId`, `provider` och `model`. Skicka sedan samma `sessionId`,
  `repositoryId` och `expectedProvider` till `/v1/chat`. De äldre
  Copilot-endpointsen finns kvar för kompatibilitet.
- `GET /v1/capabilities` har separat `providers.copilotChatOnly` för den experimentella
  Copilot-textchatten, separat från översikten i `/v1/providers` och utan påverkan på äldre
  modellväljare. `enabled` visar om konfigurationen aktiverades vid agentstart;
  `serverTokenConfigured` är enbart en boolean för förekomst av server-token och är
  `null` när Copilot inte är aktiverat. `experimental` är `true` och `verification`
  är `not_checked`: inget konto, modellåtkomst, runtime i nuläget eller GitHub-anslutning
  kontrolleras av detta anrop. Ingen modell, sökväg, token eller PAT returneras.
  Aktiverad men ogiltig konfiguration hindrar agentens start; den visas inte som
  avstängd. Webben har en uttrycklig knapp för att läsa status; ett gammalt eller
  ogiltigt svar visas som okänt och leder inte till providerbyte eller fallback.
- `POST /v1/copilot/sessions` (Bearer `AGENT_TOKEN`) med `{"repositoryId":"uuid","model":"modellnamn"}` skapar
  en ny separat Copilot-session och returnerar 201 samt `sessionId`, `provider` och `model`.
  Den kan inte byta provider och samtidiga chattar i den avvisas. Den vanliga `/v1/chat`
  används därefter med samma repository-ID; detta ID skickas inte till Copilot.
  `model` kan utelämnas för serverns standardmodell. `POST /v1/copilot/sessions/clear`
  med `sessionId` och `repositoryId` spärrar sessionen när ingen tur är aktiv.
  Skicka `"expectedProvider":"copilot-chat-only"` på `/v1/chat` för att avvisa en
  saknad eller utgången Copilot-session i stället för att falla tillbaka till vanlig chatt;
  webbgränssnittet gör detta automatiskt. Äldre API-klienter måste själva ange fältet.
  PAT-valet kräver `"authMode":"pat"` och headern `X-JAIne-Copilot-PAT` vid skapande
  samt vid varje chattanrop. Headern accepteras endast med exakt lokal Host och Origin,
  `application/json`, och `expectedProvider` på chattanrop. Utelämnad eller fel PAT kan
  inte ersättas med serverns token. Sänd aldrig headern via en proxy som loggar headers.
  Funktionen är avstängd utan explicit serverkonfiguration; fel ger 503.
- `POST /v1/chat` (Bearer `AGENT_TOKEN`) → `{"sessionId","reply","toolsUsed","error"}`; 409 vid repokonflikt eller äldre session med okänt repo, 503 vid fel, 400 vid ogiltig request, 401 utan token
- `POST /v1/approvals/{id}` (Bearer `AGENT_TOKEN`) besvarar en väntande bekräftelse, se
  [bekräftelse av ändringar](#bekräftelse-av-ändringar)
- `GET /v1/session/model?sessionId=...` (Bearer `AGENT_TOKEN`) läser en befintlig,
  ännu inte utgången sessions sparade val. HTTP 200 ger exempelvis
  `{"sessionId":"...","provider":"ollama","model":"modellnamn"}`. För en äldre session
  utan sparat val är både `provider` och `model` `null`; okänd eller utgången session ger
  404, inte globalt standardval. Saknat, tomt eller ogiltigt queryfält ger 400, fel token
  401 och ett tidigare lagringsfel 503. Alla svar har `Cache-Control: no-store`.
  Läsningen skapar inte en session, förlänger inte TTL, skriver inte till lagring och
  kontaktar varken Ollama eller modelM8. Ett sparat val kan därför returneras även när
  modellen inte längre är tillgänglig; svaret garanterar inte att den kan användas.
  Sessioner finns bara kvar över omstart om sessionsbeständighet är aktiverad. Skicka
  sessions-ID URL-kodat; querysträngen kan förekomma i HTTP-loggar. API:et returnerar
  inga provider-URL:er eller autentiseringsuppgifter.
- `POST /v1/session/model` (samma Bearer-token) med
  `{"sessionId":"...","provider":"ollama","model":"modellnamn"}` väljer en modell
  för sessionens befintliga provider. Svaret innehåller samma tre fält. Modell-ID måste
  exakt matcha providerns katalog; okänd provider eller modell ger 400, provider-
  eller lagringsfel 503 och felaktig agenttoken 401. Providerbyte, aktiv chatt eller
  felaktig sessionsautentisering ger 409; skapa en ny session för providerbyte.
  En PAT-bunden Copilot-session kräver samma PAT-header som vid chatt.
  Ett avvisat val ändrar inte sessionen.
  Vid lagringsfel krävs omstart och det senaste valet kan redan ha skrivits till disk.
  Välj med ett eget icke-tomt sessionId eller använd sessionId från ett chattsvar.
  Vid första LLM-anropet låses aktuell `OLLAMA_MODEL` som sessionens standardval; ett val påverkar nästa
  chattanrop. Historik och verktygspolicy ändras inte vid byte.
  Valet följer sessionens vanliga en timmes livslängd och sparas vid aktiverad
  sessionsbeständighet. Äldre snapshots utan modellval får standardval vid nästa LLM-anrop; äldre
  agentversioner kan däremot inte läsa snapshots som innehåller ett explicit val.
  Valet används inte när `USE_LLM=false`; `/health` visar fortfarande den globala standardmodellen.
- `GET /v1/session/project?sessionId=...` och `POST /v1/session/project` kräver
  Bearer `AGENT_TOKEN` och returnerar `Cache-Control: no-store`, även vid fel.
  GET ger `{"sessionId":"...","projectId":null}` för en befintlig session utan
  projekt, annars det sparade kanoniska UUID:t. Läsningen skapar ingenting, förlänger
  inte TTL och kontrollerar inte om projektet fortfarande finns eller är läsbart.
  URL-koda sessions-ID; querysträngen kan förekomma i loggar.
  POST med `{"sessionId":"...","projectId":"<kanoniskt-uuid>"}` kopplar en
  befintlig, ännu inte utgången session till en befintlig lokal projektdefinition.
  Projektet kontrolleras lokalt utan Ollama eller modelM8 och skapas aldrig av anropet.
  Samma val kan upprepas; ett annat giltigt val ger 409 och ändrar inte kopplingen.
  Det äldre `copilot-chat-only`-läget kan inte kopplas till projekt och ger 409.
  Byte och bortkoppling stöds inte. 400 betyder ogiltigt fält/UUID, 401 fel token,
  404 okänd/utgången session eller okänt projekt, 413 för stor body och 503
  otillgänglig eller korrupt lagring. Okänd session kontrolleras före projektuppslag.
  Vid sessionslagringsfel kan utfallet vara okänt; starta om och läs valet igen.
  En ny koppling förlänger sessionens vanliga en timmes inaktivitetstid; GET och
  upprepning av samma val förlänger den inte. Projektdefinitioner har ingen TTL.
  Projektkontrollen och sessionsskrivningen är separata operationer utan gemensam
  transaktion: definitionerna saknar idag borttagnings-/ändrings-API, men externa
  filändringar kan göra en referens inaktuell. GET återger då fortfarande referensen.
  Beständighet kräver `JAINE_PERSIST_SESSIONS`; äldre snapshots utan `project_id`
  läses som okopplade, medan äldre agentversioner inte kan läsa det nya fältet.
  Kopplingen är endast metadata: den ändrar inte chatthistorik eller verktygspolicy.
  En session måste redan ha skapats i sessionslagret. Även en regelbaserad chatt
  skapar numera en repobunden sessionspost. Gemensam token ger ingen fleranvändarisolering.
- Med `USE_LLM=true` krävs Ollama och den konfigurerade modellen. `/health` visar tillgängliga modeller eller ett anslutningsfel.
- Ogiltiga verktygsargument från Ollama ger ett tydligt fel i stället för att köras med tomma argument.
- modelM8 anropas via `rmcp`. HTTP använder en separat MCP-anslutning per verktygsanrop; STDIO återanvänder en gemensam process. `MODELM8_TIMEOUT_MS` begränsar hela anropet.

## Tester

Den tidigare verktygsloopens interaktiva modellgranskning (`SOURCE_GROUNDED=false`)
kan testas separat med `cargo test interactive_review_`. Testerna använder syntetiska
HTTP-dubbler för både Ollama och MCP och kontrollerar att ett konkret fynd respektive
ett verktygsfel går genom Agent API och verktygscykeln. Providersvaren är skriptade:
testerna verifierar inte en riktig modells tolkning, verklig 2c8 eller granskning i
standardläget `SOURCE_GROUNDED=true`.

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo build
python3 scripts/integration_setup.py
```

Ett separat Ubuntu 24.04-jobb kör låsta Rust-tester och Clippy, bygger med det publicerade
modelM8-paketet och testar både STDIO och den uppackade distributionen mot syntetiska lokala
2c8- och Ollama-tjänster. Det laddar upp en CI-artefakt men verifierar inte installation på
ett rent system, verklig 2c8, plugin eller verklig modell. Faktisk Linux-verifiering
kräver att GitHub CI kör jobbet och visar ett godkänt resultat.

För ett integrationstest mot ett uppackat modelM8-paket och en simulerad lokal 2c8-server:

```bash
JAINE_TEST_MODELM8_COMMAND=/absolute/path/to/modelm8/bin/modelm8 \
  cargo test packaged_modelm8_stdio_with_mock_backend -- --ignored
```

För webbnyckelflödets start och återstart med syntetisk nyckel och lokal
2c8-dubbel, utan kontakt med en extern 2c8-tjänst:

```bash
JAINE_TEST_MODELM8_COMMAND=/absolute/path/to/modelm8/bin/modelm8 \
  cargo test packaged_web_key_start_with_local_backend -- --ignored
```

För ett läsprov av `find_models`, `describe_process` och `review_process_model` mot en startad, skrivskyddad modelM8 med åtkomst till minst en processmodell:

```bash
MODELM8_SMOKE_URL=http://127.0.0.1:3028/mcp cargo test live_modelm8_process_tools -- --ignored
```

## Status

Rust-agenten är standard. Se `PLAN-RUST-PORT.md` i reproten för den ursprungliga utvecklingsplanen.
