import { config as loadEnv } from "dotenv";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const agentRoot = resolve(fileURLToPath(new URL(".", import.meta.url)), "..");
loadEnv({ path: resolve(agentRoot, ".env") });

function required(name: string, fallback?: string): string {
  const v = process.env[name] ?? fallback;
  if (!v) {
    throw new Error(`Missing env ${name}`);
  }
  return v;
}

export const config = {
  port: Number(process.env.PORT ?? "8787"),
  agentToken: required("AGENT_TOKEN", "dev-change-me"),
  modelm8Url: required("MODELM8_URL", "http://127.0.0.1:3028/mcp"),
  mcpTimeoutMs: Number(process.env.MODELM8_TIMEOUT_MS ?? "60000"),
  /** LLM backend — local Ollama */
  ollamaBaseUrl: (process.env.OLLAMA_BASE_URL ?? "http://localhost:11434").replace(/\/$/, ""),
  ollamaModel: process.env.OLLAMA_MODEL ?? "gemma4:12b-mlx",
  ollamaTimeoutMs: Number(process.env.OLLAMA_TIMEOUT_MS ?? "120000"),
  /** false = Fas A rule path (always list_repositories, no LLM) */
  useLlm: (process.env.USE_LLM ?? "true").toLowerCase() !== "false",
  maxToolRounds: Number(process.env.MAX_TOOL_ROUNDS ?? "6"),
} as const;
