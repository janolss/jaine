import express from "express";
import { config } from "./config.js";
import { ChatRequestSchema, handleChat } from "./chat.js";
import { listOllamaModels } from "./ollama.js";

const app = express();
app.use(express.json({ limit: "32kb" }));

function requireBearer(
  req: express.Request,
  res: express.Response,
  next: express.NextFunction,
): void {
  const header = req.header("authorization") ?? "";
  if (header !== `Bearer ${config.agentToken}`) {
    res.status(401).json({ error: "Unauthorized" });
    return;
  }
  next();
}

app.get("/health", async (_req, res) => {
  let ollama: { ok: boolean; model: string; models?: string[]; error?: string } = {
    ok: false,
    model: config.ollamaModel,
  };
  try {
    const models = await listOllamaModels();
    ollama = {
      ok: models.includes(config.ollamaModel),
      model: config.ollamaModel,
      models,
    };
  } catch (err) {
    ollama = {
      ok: false,
      model: config.ollamaModel,
      error: err instanceof Error ? err.message : String(err),
    };
  }
  res.json({
    ok: true,
    useLlm: config.useLlm,
    modelm8: config.modelm8Url,
    ollama,
  });
});

app.post("/v1/chat", requireBearer, async (req, res) => {
  const parsed = ChatRequestSchema.safeParse(req.body);
  if (!parsed.success) {
    res.status(400).json({
      sessionId: typeof req.body?.sessionId === "string" ? req.body.sessionId : "",
      reply: "",
      toolsUsed: [],
      error: parsed.error.issues.map((i) => `${i.path.join(".")}: ${i.message}`).join("; "),
    });
    return;
  }

  const result = await handleChat(parsed.data);
  if (result.error) {
    res.status(503).json(result);
    return;
  }
  res.json(result);
});

const server = app.listen(config.port, "127.0.0.1", () => {
  console.error(`JAIne agent on http://127.0.0.1:${config.port}`);
  console.error(`modelM8 → ${config.modelm8Url}`);
  console.error(`ollama → ${config.ollamaBaseUrl} model=${config.ollamaModel} useLlm=${config.useLlm}`);
});
server.on("error", (err) => {
  console.error("Listen failed:", err);
  process.exit(1);
});
