# Syntetiskt värdstyrt textplansprov

Detta avsnitt beskriver **endast testfixturen**, inte i sig bevis för en
fungerande provider eller en implementering av ADR-012. `copilot::tests::host_loop_probe::synthetic_sdk_text_plan_uses_existing_host_tool_gate`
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

Ett separat experimentellt källgrundat webbflöde har därefter lagts till, se
agentens README. Detta använder en textplan för JAIne:s befintliga källgrundade
flöde, inte provets generella flerturnsadapter. Den andra syntetiska fixturen
`experimental_grounded_web_flow_uses_modelm8_and_fails_closed` använder
webb-API:t och mockar både CLI och MCP-server. Autentisering, modellåtkomst
och verkliga credentials är inte verifierade. Textbaserade instruktioner
ersätter inte säkerhetskontroller. En SDK-styrd loop är inte implementerad.

Kör endast ordinarie CI eller, i en isolerad testmiljö med beroenden installerade,
`cargo test --locked synthetic_sdk_text_plan_uses_existing_host_tool_gate`.
Testet startar den lokala Python-mocken, inte Copilot CLI.
