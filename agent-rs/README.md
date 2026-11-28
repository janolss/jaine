# jaine-agent (Rust)

Rust-port av JAIne-agenten. Fas 1 — grundstruktur: `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`), sessions, config. LLM-path och MCP-klient mot modelM8 är i Fas 2/3.

## Bygg och start

Rust 1.98.1 eller senare krävs.

```bash
cd agent-rs
cp -n .env.example .env
cargo build
cargo run
```

## Kontrakt

- `GET /health` → `{"ok": true, ...}`
- `POST /v1/chat` (Bearer `AGENT_TOKEN`) → `{"sessionId","reply","toolsUsed","error"}`; 503 vid fel, 400 vid ogiltig request, 401 utan token

## Status

Se `PLAN-RUST-PORT.md` i reproten. Fas 1 är påbörjad; rule-based-flöde är implementerat, LLM-path är inte det ännu.
