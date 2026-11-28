import type { OllamaTool } from "./ollama.js";

/**
 * Consume-only tools for JAIne PoC (must match modelM8 MCP names).
 *
 * Use-case map:
 * - Lista repon → list_repositories
 * - Lista processer/modeller → find_models
 * - Lista symboler (roll/aktivitet/applikation/…) → search_symbols (objectType)
 * - Dokumentlänkar i repo → search_documents (query "-" listar brett via UUID)
 * - Dokument på symbol/modell → get_object_documents
 * - “Vad är rollen X ansvarig för?” → describe_role (titleQuery) eller find_symbol_usage
 * - RACI i en modell → get_roles_and_responsibilities
 * - Beskriv process → describe_process
 * - Granska processmodell → review_process_model
 */
export const CONSUME_TOOL_NAMES = [
  "list_repositories",
  "find_models",
  "search_symbols",
  "describe_process",
  "review_process_model",
  "describe_role",
  "find_symbol_usage",
  "get_roles_and_responsibilities",
  "search_documents",
  "get_object_documents",
  "list_document_roots",
  "list_document_types",
  "list_document_sources",
  "get_write_scope",
] as const;

export type ConsumeToolName = (typeof CONSUME_TOOL_NAMES)[number];

export function isConsumeTool(name: string): name is ConsumeToolName {
  return (CONSUME_TOOL_NAMES as readonly string[]).includes(name);
}

export const CONSUME_TOOLS: OllamaTool[] = [
  {
    type: "function",
    function: {
      name: "list_repositories",
      description: "List all repositories the API key can see",
      parameters: {
        type: "object",
        properties: {
          maxResults: { type: "string" },
          projection: { type: "string", enum: ["DEFAULT", "ALL", "SIMPLE"] },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "find_models",
      description: "List/find process or swimlane models in a repository (optional title filter)",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          query: { type: "string", description: "Title substring" },
          modelType: { type: "string", description: "process | swimlane" },
          maxResults: { type: "string" },
        },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "search_symbols",
      description:
        "Search symbols in one repository. Filter with objectType: activity, role, application, businessObject, process, position, organisation, or|vägval. Optional query = title substring.",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          query: { type: "string" },
          title: { type: "string", description: "Alias for query" },
          objectType: {
            type: "string",
            description: "activity | role | application | businessObject | process | position | organisation | or",
          },
          modelId: { type: "string" },
          maxResults: { type: "string" },
        },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "describe_process",
      description: "Describe a process model: activities, I/O, RACI. Requires modelId (from find_models).",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          modelId: { type: "string" },
        },
        required: ["repositoryId", "modelId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "review_process_model",
      description:
        "Review a process model for methodology and layout findings. Requires modelId; optionally include detailModelIds for process-map scope checks.",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          modelId: { type: "string" },
          detailModelIds: { type: "array", items: { type: "string" } },
          layoutMode: {
            type: "string",
            enum: ["linear", "parallelTracks", "peerRows", "threeBand", "auto"],
          },
        },
        required: ["repositoryId", "modelId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "describe_role",
      description:
        "What is this role responsible for? Pass titleQuery (e.g. Kundansvarig) or symbolId. Returns processes, activities, IT-stöd, controlling docs + summaryText.",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          titleQuery: { type: "string", description: "Role title, e.g. Handläggare" },
          symbolId: { type: "string" },
        },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "find_symbol_usage",
      description:
        "Where is a role/object used? Lists models and RACI-responsible activities. Prefer for “vilka aktiviteter har roll X?”",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          titleQuery: { type: "string" },
          symbolId: { type: "string" },
          enrich: { type: "string", enum: ["basic", "full"] },
        },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "get_roles_and_responsibilities",
      description: "RACI for one model: performers + activities with responsible/applications",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          modelId: { type: "string" },
        },
        required: ["repositoryId", "modelId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "search_documents",
      description:
        "Search MT documents in a repository. For a broad list use query '-'. Filter with a title substring when possible.",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          query: { type: "string" },
          maxResults: { type: "number" },
        },
        required: ["repositoryId", "query"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "get_object_documents",
      description: "Document links attached to a symbol and/or model",
      parameters: {
        type: "object",
        properties: {
          repositoryId: { type: "string" },
          symbolId: { type: "string" },
          modelId: { type: "string" },
        },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "list_document_roots",
      description: "List document roots (base folders/URLs) in a repository",
      parameters: {
        type: "object",
        properties: { repositoryId: { type: "string" } },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "list_document_types",
      description: "List document types in a repository",
      parameters: {
        type: "object",
        properties: { repositoryId: { type: "string" } },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "list_document_sources",
      description: "List document sources in a repository",
      parameters: {
        type: "object",
        properties: { repositoryId: { type: "string" } },
        required: ["repositoryId"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "get_write_scope",
      description:
        "Show modelM8 write-scope lock. If search_documents fails with Write blocked, call this — document POST-reads require the locked repositoryId while writes are enabled.",
      parameters: { type: "object", properties: {} },
    },
  },
];
