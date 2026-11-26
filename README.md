# JAIne

**JAIne** = 2c8 Modeling Tool-plugin + tunn agent-host. Enkel Swing-chattflik i MT som pratar HTTP med en AI-agent; agenten använder **modelM8** mot 2c8 Open API.

| | |
|---|---|
| **Plugin** | `plugin/` — Extension Framework (Java/OSGi), flik **JAIne** |
| **Agent** | `agent/` — HTTP `POST /v1/chat` + MCP-klient mot modelM8 |
| **Docs** | `docs/skiss.md`, `docs/POC-PLAN.md` |
| **Git** | Lokalt repo (ingen remote ännu) |

## Läsordning

1. [docs/skiss.md](docs/skiss.md) — målbild och arkitektur  
2. [docs/POC-PLAN.md](docs/POC-PLAN.md) — minimal PoC, steg och definition of done  

## Relation till modelM8

- modelM8 bor i eget repo (`2c8-mcp-server` / motsv.).  
- JAIne **beror på** en körande modelM8 (≥ 1.4.0 rekommenderat) men innehåller inte MCP-servern.  
- Plugin skriver inte modeller via Extension Framework `store` i PoC — all modell-I/O via modelM8.

## Status

Planering / PoC ej påbörjad (2026-11-26).
