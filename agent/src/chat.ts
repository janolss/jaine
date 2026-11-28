import { randomUUID } from "node:crypto";
import { z } from "zod";
import { config } from "./config.js";
import { callModelM8Tool } from "./mcp.js";
import {
  listOllamaModels,
  ollamaChat,
  toolCallArgs,
  type OllamaMessage,
} from "./ollama.js";
import {
  appendSessionTurn,
  getSessionTurns,
  turnsToMessages,
} from "./sessions.js";
import { CONSUME_TOOLS, CONSUME_TOOL_NAMES, isConsumeTool } from "./tools.js";

const MAX_MESSAGE = 8_000;

export const ChatRequestSchema = z.object({
  sessionId: z.string().min(1).optional(),
  message: z.string().min(1).max(MAX_MESSAGE),
  context: z.object({
    repositoryId: z.string().min(1),
    repositoryName: z.string().optional(),
    modelId: z.string().optional(),
    modelTitle: z.string().optional(),
    languageId: z.string().optional(),
  }),
});

export type ChatRequest = z.infer<typeof ChatRequestSchema>;

export type ChatResponse = {
  sessionId: string;
  reply: string;
  toolsUsed: string[];
  error: string | null;
};

type RepoRow = { uuid?: string; id?: string; name?: string };

function extractRows(payload: unknown): RepoRow[] {
  if (payload == null) return [];
  if (typeof payload === "string") {
    try {
      return extractRows(JSON.parse(payload) as unknown);
    } catch {
      return [];
    }
  }
  if (Array.isArray(payload)) return payload as RepoRow[];
  if (typeof payload !== "object") return [];
  const obj = payload as { data?: unknown; repositories?: unknown };
  if (Array.isArray(obj.data)) return obj.data as RepoRow[];
  if (Array.isArray(obj.repositories)) return obj.repositories as RepoRow[];
  return [];
}

function formatRepoList(structured: unknown, rawText: string, contextRepoId: string): string {
  let rows = extractRows(structured);
  if (rows.length === 0) rows = extractRows(rawText);

  if (rows.length === 0) {
    return rawText || "(tom lista från list_repositories)";
  }

  const lines = rows.map((r) => {
    const id = r.uuid ?? r.id ?? "?";
    const name = r.name ?? "(utan namn)";
    const mark = id === contextRepoId ? " ← context" : "";
    return `- ${name} (${id})${mark}`;
  });

  return `Repositorier (${rows.length}):\n${lines.join("\n")}`;
}

function toolText(result: { text: string; structured: unknown }): string {
  if (result.text?.trim()) return result.text;
  if (result.structured != null) return JSON.stringify(result.structured, null, 2);
  return "(tomt tool-svar)";
}

async function handleChatRuleBased(req: ChatRequest, sessionId: string): Promise<ChatResponse> {
  const toolsUsed: string[] = [];
  const result = await callModelM8Tool("list_repositories", {
    maxResults: "50",
    projection: "SIMPLE",
  });
  toolsUsed.push("list_repositories");
  return {
    sessionId,
    reply: formatRepoList(result.structured, result.text, req.context.repositoryId),
    toolsUsed,
    error: null,
  };
}

/** Resolve known repo names → UUID for LLM convenience. */
async function resolveRepositoryId(nameOrId: string): Promise<string | null> {
  if (/^[0-9a-f-]{36}$/i.test(nameOrId)) return nameOrId;
  const result = await callModelM8Tool("list_repositories", {
    maxResults: "50",
    projection: "SIMPLE",
  });
  const rows = extractRows(result.structured);
  const rows2 = rows.length ? rows : extractRows(result.text);
  const needle = nameOrId.trim().toLowerCase();
  const hit = rows2.find((r) => (r.name ?? "").toLowerCase() === needle);
  return hit?.uuid ?? hit?.id ?? null;
}

async function runTool(
  name: string,
  args: Record<string, unknown>,
  defaultRepositoryId: string,
): Promise<string> {
  if (!isConsumeTool(name)) {
    return JSON.stringify({
      error: `Unknown tool: ${name}`,
      availableTools: CONSUME_TOOL_NAMES,
      hint: "Call one of the available tools. For documents use search_documents (not list_documents).",
    });
  }

  const callArgs: Record<string, unknown> = { ...args };

  if (name !== "list_repositories") {
    let repo = typeof callArgs.repositoryId === "string" ? callArgs.repositoryId : defaultRepositoryId;
    if (repo && !/^[0-9a-f-]{36}$/i.test(repo)) {
      const resolved = await resolveRepositoryId(repo);
      if (resolved) repo = resolved;
    }
    if (!repo) repo = defaultRepositoryId;
    callArgs.repositoryId = repo;
  }

  // Broad document list: modelM8 UUID-path matches "-" better than "."
  if (name === "search_documents") {
    const q = callArgs.query == null ? "" : String(callArgs.query).trim();
    if (q === "" || q === ".") callArgs.query = "-";
  }

  if (name === "list_repositories") {
    const result = await callModelM8Tool("list_repositories", {
      maxResults: String(callArgs.maxResults ?? "50"),
      projection: String(callArgs.projection ?? "SIMPLE"),
    });
    return formatRepoList(result.structured, result.text, defaultRepositoryId);
  }

  try {
    const result = await callModelM8Tool(name, callArgs);
    return toolText(result);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    if (/write blocked/i.test(message)) {
      return JSON.stringify({
        error: message,
        hint:
          "modelM8 write-scope is locked to another repository. Document/symbol POST-reads only work for the locked repoId (or unlock write-scope). Prefer context.repositoryId / get_write_scope.",
        repositoryIdUsed: callArgs.repositoryId ?? null,
      });
    }
    return JSON.stringify({ error: message, tool: name });
  }
}

async function handleChatWithLlm(req: ChatRequest, sessionId: string): Promise<ChatResponse> {
  const toolsUsed: string[] = [];
  const models = await listOllamaModels();
  if (!models.includes(config.ollamaModel)) {
    throw new Error(
      `Ollama-modell saknas: ${config.ollamaModel}. Tillgängliga: ${models.join(", ") || "(inga)"}`,
    );
  }

  const system: OllamaMessage = {
    role: "system",
    content: [
      "Du är JAIne, en assistent i 2c8 Modeling Tool.",
      "Använd ENDAST dessa tools (hitta inte på namn):",
      CONSUME_TOOL_NAMES.map((n) => `- ${n}`).join("\n"),
      "Routing:",
      "- Lista repon → list_repositories",
      "- Lista processer/modeller → find_models",
      "- Lista roller/aktiviteter/applikationer/BO → search_symbols med objectType (role|activity|application|businessObject|process)",
      "- Dokumentlista i repo → search_documents med query '-' (INTE list_documents/list_files)",
      "- Dokument på objekt → get_object_documents",
      "- Vad är rollen X ansvarig för? → describe_role med titleQuery=X (annars find_symbol_usage)",
      "- RACI i en modell → get_roles_and_responsibilities (kräver modelId)",
      "- Beskriv process → find_models sedan describe_process",
      "- Granska en processmodell → review_process_model med aktuell modelId eller en modell som hittats med find_models. Fråga användaren om modellen inte kan identifieras.",
      "- Vid modellgranskning: om review_process_model visar metodfel (findings med category methodology och severity error), säg exakt: 'Den ser ut sôm ett åkkôrspök'. Förklara sedan metodfelen och hur de kan åtgärdas.",
      "- Om modellen har få symboler eller bristande information men inga konstaterade metodfel, säg exakt: 'Den ä att uschlig men den dôger'. Förklara vad som saknas och att bedömningen är begränsad. Använd describe_process eller search_symbols med modelId som underlag vid behov.",
      "- Om både metodfel och få symboler eller bristande information förekommer, använd uttrycket för metodfel och beskriv även informationsbristerna. Påstå inte att modellen är godkänd enbart för att underlaget är tunt.",
      "- Använd inte uttrycken vid enbart layoutfel, för en felfri och tillräckligt beskriven modell eller när ett verktygsanrop misslyckats. Återge granskningsresultatet och osäkerheter sakligt.",
      "Om Write blocked: använd context-repo eller get_write_scope; byt inte till annat repo för search_documents.",
      "Reponamn (t.ex. Lättkrängt IMS) som repositoryId mappar systemet till UUID.",
      "Följdfrågor: använd tidigare meddelanden i sessionen. Pronomen som 'den'/'rollen' avser senast nämnda roll/objekt.",
      "Delat ansvar: jämför RACI via get_roles_and_responsibilities (per modell) eller describe_role för andra roller; hitta inte på.",
      `Aktuellt repositoryId (fallback): ${req.context.repositoryId}`,
      req.context.repositoryName ? `repositoryName: ${req.context.repositoryName}` : "",
      req.context.modelId ? `modelId: ${req.context.modelId}` : "",
      req.context.modelTitle ? `modelTitle: ${req.context.modelTitle}` : "",
      "Svara på svenska, kort och tydligt. Hitta inte på data.",
    ]
      .filter(Boolean)
      .join("\n"),
  };

  const prior = turnsToMessages(getSessionTurns(sessionId));
  appendSessionTurn(sessionId, "user", req.message);
  const messages: OllamaMessage[] = [
    system,
    ...prior,
    { role: "user", content: req.message },
  ];

  for (let round = 0; round < config.maxToolRounds; round++) {
    const assistant = await ollamaChat({ messages, tools: CONSUME_TOOLS });
    messages.push(assistant);

    const calls = assistant.tool_calls ?? [];
    if (calls.length === 0) {
      const reply = (assistant.content || "").trim();
      if (!reply) {
        throw new Error("Ollama returnerade tomt svar (inga tool_calls, ingen content)");
      }
      appendSessionTurn(sessionId, "assistant", reply);
      return { sessionId, reply, toolsUsed, error: null };
    }

    for (const call of calls) {
      const name = call.function.name;
      const args = toolCallArgs(call);
      toolsUsed.push(name);
      const toolResult = await runTool(name, args, req.context.repositoryId);
      messages.push({
        role: "tool",
        tool_name: name,
        content: toolResult,
      });
    }
  }

  throw new Error(`Max tool-rundor (${config.maxToolRounds}) nåddes utan slutligt svar`);
}

export async function handleChat(req: ChatRequest): Promise<ChatResponse> {
  const sessionId = req.sessionId ?? randomUUID();
  try {
    if (!config.useLlm) {
      return await handleChatRuleBased(req, sessionId);
    }
    return await handleChatWithLlm(req, sessionId);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    return { sessionId, reply: "", toolsUsed: [], error: message };
  }
}
