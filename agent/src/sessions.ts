import type { OllamaMessage } from "./ollama.js";

/** In-memory chat turns for follow-up questions (user + final assistant text only). */
export type ChatTurn = {
  role: "user" | "assistant";
  content: string;
};

type SessionRecord = {
  turns: ChatTurn[];
  updatedAt: number;
};

const sessions = new Map<string, SessionRecord>();

const MAX_TURNS = 16; // 8 user/assistant pairs
const MAX_TURN_CHARS = 6_000;
const SESSION_TTL_MS = 60 * 60 * 1000;

function trimContent(text: string): string {
  if (text.length <= MAX_TURN_CHARS) return text;
  return text.slice(0, MAX_TURN_CHARS) + "\n…[truncated]";
}

function pruneExpired(now = Date.now()): void {
  for (const [id, rec] of sessions) {
    if (now - rec.updatedAt > SESSION_TTL_MS) sessions.delete(id);
  }
}

export function getSessionTurns(sessionId: string): ChatTurn[] {
  pruneExpired();
  return sessions.get(sessionId)?.turns ?? [];
}

export function appendSessionTurn(sessionId: string, role: ChatTurn["role"], content: string): void {
  pruneExpired();
  const rec = sessions.get(sessionId) ?? { turns: [], updatedAt: Date.now() };
  rec.turns.push({ role, content: trimContent(content) });
  if (rec.turns.length > MAX_TURNS) {
    rec.turns = rec.turns.slice(rec.turns.length - MAX_TURNS);
  }
  rec.updatedAt = Date.now();
  sessions.set(sessionId, rec);
}

export function clearSession(sessionId: string): void {
  sessions.delete(sessionId);
}

export function turnsToMessages(turns: ChatTurn[]): OllamaMessage[] {
  return turns.map((t) => ({ role: t.role, content: t.content }));
}
