# Fas 0 — Förutsättningar (checklista)

Se [POC-PLAN.md](POC-PLAN.md) §3 Fas 0.

## Status 2026-11-26

| # | Aktivitet | Status | Anteckning |
|---|---|---|---|
| 0.1 | MT-version + EF-deps | **OK** | MT **2026.1.12**, `se.conciliate:ExtensionFrameworkMaven:2026.1.1` i `~/.m2`. Hello-bundle kommer i Fas B. |
| 0.2 | modelM8 `list_repositories` | **OK** | MCP OK. Lokal HTTP: `http://127.0.0.1:3028/mcp` (`GET /health` → ok). |
| 0.3 | Sandbox `repositoryId` | **OK (föreslagen)** | Write-scope låst: **loop4_TechSeed-IMS** `46771adc-9ad0-4732-bad5-168514e2a53b`. Se `poc-notes.local.md`. |
| 0.4 | Port + token | **OK** | `PORT=8787`, `MODELM8_URL=http://127.0.0.1:3028/mcp`. |

## modelM8 (PoC)

- Transport: **HTTP** — `http://127.0.0.1:3028/mcp`
- Agent pratar **bara** MCP, inte 2c8 Open API direkt
- Health: `http://127.0.0.1:3028/health`

## 0.1 — EF i Maven

```bash
./plugin/scripts/install-ef-deps.sh
# eller workspace-lokal repo:
MAVEN_REPO_LOCAL="$PWD/.m2/repository" ./plugin/scripts/install-ef-deps.sh
```

Koordinater: `se.conciliate:ExtensionFrameworkMaven:2026.1.1`

## Nästa

Fas A: agenten i `agent-rs/` ansluter till modelM8 (`/health` + `/v1/chat` + `list_repositories`).
