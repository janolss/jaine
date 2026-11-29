# JAIne consume — verktyg per fråga

Alla anrop går via modelM8 MCP. JAIne exponerar endast consume-tools (se `agent-rs/src/tools.rs`).

Rust-agentens källstyrda läge är standard och stöder bland annat användarinitierad granskning av en processmodell med metodik- och layoutfynd. Se agentens README för avgränsningar; detaljmodellernas omfattning och källtrohet kontrolleras inte. Tabellen nedan beskriver verktygen i den tidigare LLM-loopen; dokumentfrågor kräver tills vidare `SOURCE_GROUNDED=false`, vilket inte garanterar källstyrda svar.

| Användarfråga | Primära tools |
|---|---|
| Lista repon | `list_repositories` |
| Lista processer / modeller | `find_models` |
| Lista roller / aktiviteter / applikationer / BO | `search_symbols` (`objectType`: `role`, `activity`, `application`, `businessObject`, …) |
| Dokument i repo | `search_documents` (bred lista: `query: "-"`) |
| Dokumentlänkar på objekt | `get_object_documents` |
| Vad är rollen X ansvarig för? | `describe_role` (`titleQuery`) eller `find_symbol_usage` |
| RACI i en specifik process | `get_roles_and_responsibilities` + `modelId` från `find_models` |
| Beskriv processen Y | `find_models` → `describe_process` |
| Granska en processmodell | `review_process_model` med `modelId`; vid behov `describe_process` eller `search_symbols` för modellens innehåll |

Vid konstaterade metodfel använder agenten uttrycket ”Den ser ut sôm ett åkkôrspök” och förklarar felen. Om modellen har få symboler eller bristande information, men inga konstaterade metodfel, använder den ”Den ä att uschlig men den dôger” och förklarar begränsningarna. Vid båda situationerna går metodfelen först.

## Write-scope (viktigt)

modelM8 är ofta **write-låst** till ett repo (t.ex. `loop4_TechSeed-IMS`). Vissa “läs”-anrop (t.ex. `search_documents`) går som **HTTP POST** mot 2c8 och blockeras då för **andra** repo-UUID.

- Fråga om dokument/symboler i **samma repo som write-scope / plugin-context** (aktivt repo i 2c8).
- Cross-repo: `list_repositories` och vissa GET-tools funkar; POST-baserade document-sökningar kräver rätt lock (eller unlock i modelM8).

Kontroll: `get_write_scope`.

## Smoke (loop4_TechSeed-IMS)

Verifierat manuellt via MCP:

- `find_models` → processer  
- `describe_role` / `find_symbol_usage` titleQuery `Kundansvarig`  
- `get_roles_and_responsibilities` på en processmodell  
- `search_documents` query `-` → dokumentlista  
- `get_object_documents` på process-symbol  
