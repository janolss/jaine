# jaine-agent (Rust)

Rust-port av JAIne-agenten. Stöder `/health`, `/v1/chat`, rule-based-flöde (`USE_LLM=false`) och Ollama med verktygsanrop till modelM8.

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
- Med `USE_LLM=true` krävs Ollama och den konfigurerade modellen. `/health` visar tillgängliga modeller eller ett anslutningsfel.
- Ogiltiga verktygsargument från Ollama ger ett tydligt fel i stället för att köras med tomma argument.

## Status

Fas 1 och 2 är implementerade. MCP-klienten använder tills vidare den handskrivna transporten; SDK-val och ytterligare integrationsprov hör till fas 3. Se `PLAN-RUST-PORT.md` i reproten.
