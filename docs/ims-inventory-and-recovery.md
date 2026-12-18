# Plan för källinventering och verktygsloopar

## 1. Låt JAIne styra läsningen

- Läs källtext i sammanhängande delar med högst 24 000 tecken åt gången. Sammanför högst fyra delar per verktygssvar, upp till 96 000 byte för den JSON-kodade texten. Anpassa mängden efter återstående kontext och behåll utrymme för svar och verktyg. Vid fullt fönster får en liten del plats genom den vanliga historikreduceringen.
- Låt agenten välja relevanta dokument. Efter första läsningen ska JAIne fortsätta från rätt position utan en modellrunda för varje sida. Behåll källhänvisningar, avbrott och kontrollen av att inga sidor saknas.
- Kontrollera att en sökträff mitt i texten aldrig räknas som hela dokumentet. Växla kontext mellan dokument som tidigare.

## 2. Redovisa varje källa

- Utgå från det versionsbundna manifestet, läspositioner och sparade inventeringar. Skilj på dokument med flöden, utan flöden, motiverade undantag, oläsbara, påbörjade och övriga.
- Mappnamn ger förslag. Kräv uttrycklig motivering för undantag och låt senare läsning eller inventering återta dem. Kontrollera täckning innan förberedelser kan godkännas. Ett dokument som registret hänvisar till ska vara inventerat.
- Visa samma beräknade siffror i källunderlag, beslutsunderlag, slutrapport och statistik. Testa bl.a. 248 inventerade och fem undantag av 253 samt gamla körningar och återupptagning.

## 3. Bryt upprepade aktiveringar

- Räkna bara nya verktyg som aktiverade. Starta om kontexten efter tre rundor med upprepade aktiveringar eller sex administrativa rundor utan framsteg. Tillåt sex rundor för att återuppta arbetet.
- Återskapa en kort kontext från sparat läge, behåll mandat och arbetsobjekt, visa vilket verktyg som ska anropas direkt och höj för ett enda försök från projektets aktuella fasval, generella val eller modellens bekräftade standard till nästa stödda nivå. Av kan bli på. Vid maxnivå, okänd skala eller saknat stöd behålls inställningen. Projektet ändras aldrig. Begränsa antalet försök och stoppa med en konkret orsak om loopen återkommer.
- Prova upprepade aktiveringar av propose_model_from_text, blandade anrop, normal aktivering och oförändrade skrivspärrar.

## 4. Verifiering

Kör automatiska tester för agent och webb samt formateringskontroll. En senare jämförelse med samma 253 källor bör mäta modellanrop, tid, feltal och vilka av de 88 tidigare flödena som återfinns. En sådan körning kräver separat testmiljö eller en ny användarstartad körning.
