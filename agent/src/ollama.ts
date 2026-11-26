import { config } from "./config.js";

export type OllamaMessage = {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
  thinking?: string;
  tool_calls?: OllamaToolCall[];
  tool_name?: string;
};

export type OllamaToolCall = {
  type?: string;
  function: {
    name: string;
    arguments: Record<string, unknown> | string;
  };
};

export type OllamaTool = {
  type: "function";
  function: {
    name: string;
    description: string;
    parameters: Record<string, unknown>;
  };
};

export type OllamaChatResponse = {
  model: string;
  message: OllamaMessage;
  done: boolean;
};

export async function listOllamaModels(): Promise<string[]> {
  const res = await fetch(`${config.ollamaBaseUrl}/api/tags`, {
    signal: AbortSignal.timeout(config.ollamaTimeoutMs),
  });
  if (!res.ok) {
    throw new Error(`Ollama /api/tags HTTP ${res.status}`);
  }
  const body = (await res.json()) as { models?: Array<{ name?: string }> };
  return (body.models ?? []).map((m) => m.name).filter((n): n is string => Boolean(n));
}

export async function ollamaChat(input: {
  messages: OllamaMessage[];
  tools?: OllamaTool[];
}): Promise<OllamaMessage> {
  const res = await fetch(`${config.ollamaBaseUrl}/api/chat`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    signal: AbortSignal.timeout(config.ollamaTimeoutMs),
    body: JSON.stringify({
      model: config.ollamaModel,
      stream: false,
      messages: input.messages,
      tools: input.tools,
    }),
  });
  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new Error(`Ollama /api/chat HTTP ${res.status}: ${text.slice(0, 200)}`);
  }
  const body = (await res.json()) as OllamaChatResponse;
  return body.message;
}

export function toolCallArgs(call: OllamaToolCall): Record<string, unknown> {
  const raw = call.function.arguments;
  if (typeof raw === "string") {
    try {
      return JSON.parse(raw) as Record<string, unknown>;
    } catch {
      return {};
    }
  }
  return raw ?? {};
}
