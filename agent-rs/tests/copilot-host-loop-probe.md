# Syntetiskt värdstyrt textplansprov

Detta är **endast en testfixture**, inte en provider, ett webbflöde eller en
implementering av ADR-012. `copilot::tests::host_loop_probe::synthetic_sdk_text_plan_uses_existing_host_tool_gate`
körs i ordinarie Rust-CI på Unix. Den använder SDK 2.0.4 med en simulerad
CLI-process och en syntetisk lokal MCP-server; ingen faktisk modell, Copilot,
modelM8 eller 2c8 anropas.

Fixturen undersöker en möjlig alternativ väg efter #75 och #77: en verktygsfri
SDK-texttur kan hypotetiskt returnera ett JSON-kodat verktygsförslag. Testets
adapter tolkar förslaget som ett JAIne-meddelande, varefter den befintliga
JAIne-loopen och `run_tool` utför tillåtna MCP-anrop och skickar resultatet
till nästa simulerade modelltur. Loopen ägs i provet av JAIne, inte SDK:n.
Den simulerade CLI:n återger dock förutbestämda svar och validerar inte att
en verklig modell följer detta kontrakt.

Provet kontrollerar ett syntetiskt läsanrop och uppföljning, att `delete_model`
inte når MCP, att annat repository avvisas, att ogiltig JSON avbryter och att
SDK-sessionens verktygslista är tom. Det verifierar inte faktiskt CLI-beteende
eller att verktyg är blockerade av en verklig CLI; det ser enbart inställningen
i mockens wire-begäran. En okänd verktygsbegäran rapporteras som använd av
befintliga `tools_used`, trots att den inte utfördes.

För en användbar integration återstår bland annat: faktisk hashverifierad CLI
och isolerad syntetisk modell med flera värdstyrda steg, strikt och begränsad
JSON-validering och felsäkert stopp, sessioner och webbens uttryckliga opt-in,
bevarande av källstyrt standardläge, modelM8:s start-/credentialspärrar,
samtliga verktygs- och repo-/godkännandegränser, fel/avbrott och sekretess för
promptar och verktygsresultat. Textbaserade instruktioner ersätter inte dessa
kontroller. Autentisering, modellåtkomst, överföring av 2c8-data till en
extern modell och verkliga credentials är inte verifierade eller godkända av
provet. En SDK-styrd loop är inte implementerad.

Kör endast ordinarie CI eller, i en isolerad testmiljö med beroenden installerade,
`cargo test --locked synthetic_sdk_text_plan_uses_existing_host_tool_gate`.
Testet startar den lokala Python-mocken, inte Copilot CLI.
