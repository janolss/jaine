import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { config } from "./config.js";

export type McpTextResult = {
  text: string;
  structured: unknown;
};

function textFromContent(content: unknown): string {
  if (!Array.isArray(content)) {
    return typeof content === "string" ? content : JSON.stringify(content, null, 2);
  }
  const parts: string[] = [];
  for (const item of content) {
    if (item && typeof item === "object" && "type" in item && (item as { type: string }).type === "text") {
      parts.push(String((item as { text?: string }).text ?? ""));
    }
  }
  return parts.join("\n").trim() || JSON.stringify(content, null, 2);
}

/** One-shot MCP call over Streamable HTTP (modelM8 is stateless per POST). */
export async function callModelM8Tool(
  name: string,
  args: Record<string, unknown> = {},
): Promise<McpTextResult> {
  const client = new Client({ name: "jaine-agent", version: "0.1.0" });
  const transport = new StreamableHTTPClientTransport(new URL(config.modelm8Url));

  const timeout = AbortSignal.timeout(config.mcpTimeoutMs);
  try {
    await client.connect(transport);
    const result = await client.callTool({ name, arguments: args }, undefined, {
      timeout: config.mcpTimeoutMs,
      signal: timeout,
    });

    if (result.isError) {
      throw new Error(textFromContent(result.content) || `Tool ${name} returned isError`);
    }

    return {
      text: textFromContent(result.content),
      structured: result.structuredContent ?? null,
    };
  } finally {
    await client.close().catch(() => undefined);
    await transport.close().catch(() => undefined);
  }
}
