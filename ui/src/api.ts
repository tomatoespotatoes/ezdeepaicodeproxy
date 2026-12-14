/**
 * The gateway's JSON, typed from responses measured on a running build.
 *
 * Every field here was read off `GET /api/*` at 127.0.0.1:8899 on the build in
 * this repository, not guessed from the Rust structs. Optional fields are the
 * ones the server sends as null.
 */

export type Stats = {
  requests: number;
  requests_24h: number;
  prompt_tokens: number;
  completion_tokens: number;
  restored: number;
  trimmed: number;
  truncated: number;
  avg_upstream_ms: number;
  errors: number;
  conversations: number;
  stored_messages: number;
};

export type KeySummary = {
  label: string;
  mask: string;
  state: string;
  balance: string | null;
  username: string | null;
  ok_count: number;
  fail_count: number;
  cooling_down: boolean;
};

export type KeyRecord = KeySummary & {
  added: number;
  checked_at: number | null;
  cooldown_until: number | null;
  is_pro: boolean;
  last_error: string | null;
  last_status: number | null;
  priority: number;
};

export type Ratio = { model: string; samples: number; ratio: number };

export type Status = {
  base_url: string;
  caps: {
    config_context: number;
    config_output: number;
    context: number;
    output: number;
    overrides: {
      context_cap: number | null;
      output_cap: number | null;
      memory_turns: number | null;
      memory_sessions: number | null;
    };
  };
  catalog: { age_secs: number | null; error: string | null; free: number; models: number };
  guard: {
    calibrate: boolean;
    estimator: string;
    bpe_loaded: boolean;
    memory_sessions: number;
    memory_turns: number;
  };
  keys: KeySummary[];
  lane_version: string;
  machine_known: boolean;
  origin: string;
  ratios: Ratio[];
  stats: Stats;
  uptime_secs: number;
  version: string;
};

export type ModelRow = {
  id: string;
  name: string;
  free: boolean;
  premier: boolean;
  reasoning: boolean;
  exposed: boolean;
  claimed_context: number | null;
  claimed_output: number | null;
  delivered_context: number | null;
  delivered_output: number | null;
  input: string[];
  theos_per_request: string;
};

export type ModelsResponse = {
  rows: ModelRow[];
  fetched_at: number | null;
  error: string | null;
};

export type RequestRecord = {
  id: string;
  at: number;
  route: string;
  model: string | null;
  key_label: string | null;
  status: number;
  client: string | null;
  stream: boolean;
  est_tokens: number;
  prompt_tokens: number | null;
  completion_tokens: number | null;
  cap: number;
  ratio: number | null;
  restored: number;
  trimmed: number;
  truncated: number;
  finish_reason: string | null;
  conv_id: string | null;
  error: string | null;
  upstream_ms: number;
  total_ms: number;
};

export type ConversationSummary = {
  id: string;
  model: string | null;
  turns: number;
  est_tokens: number;
  ratio: number;
  created_at: number;
  updated_at: number;
};

export type Turn = {
  seq: number;
  role: string;
  tokens: number;
  chars: number;
  preview: string;
  has_tool_calls: boolean;
  tool_call_id: string | null;
};

export type Settings = {
  config: {
    calibrate: boolean;
    catalog_ttl_secs: number;
    context_cap: number;
    data_dir: string;
    estimator: string;
    gateway_token_set: boolean;
    memory_sessions: number;
    memory_turns: number;
    origin: string;
    output_cap: number;
    pinned_models: string[] | null;
  };
  context_cap: number;
  output_cap: number;
};

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, {
      ...init,
      headers: {
        "content-type": "application/json",
        ...(init?.headers ?? {}),
      },
    });
  } catch (cause) {
    // Chromium's text for this is "TypeError: Failed to fetch", which says
    // nothing to the person reading the toast. Keep it in the console and put
    // the one fact that matters on screen: nothing answered at this address.
    console.warn(`gateway request failed: ${path}`, cause);
    throw new ApiError("the gateway is not answering on this address", 0);
  }
  const text = await response.text();
  const body = text ? safeJson(text) : null;
  if (!response.ok) {
    const detail =
      body && typeof body === "object" && "error" in body
        ? String((body as { error: unknown }).error)
        : text.slice(0, 200) || response.statusText;
    throw new ApiError(detail, response.status);
  }
  return body as T;
}

function safeJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

const get = <T,>(path: string) => request<T>(path);
const post = <T,>(path: string, body?: unknown) =>
  request<T>(path, { method: "POST", body: body === undefined ? "{}" : JSON.stringify(body) });
const del = <T,>(path: string) => request<T>(path, { method: "DELETE" });
const patch = <T,>(path: string, body: unknown) =>
  request<T>(path, { method: "PATCH", body: JSON.stringify(body) });

export async function moveServer(host: string, port: number): Promise<{ base_url: string }> {
  try {
    return await post<{ base_url: string }>("/api/server", { host, port });
  } catch (cause) {
    // The raw Windows bind error is a paragraph of OS text; the toast gets one
    // line that says what actually happened.
    if (
      cause instanceof ApiError &&
      /cannot bind|10048|only one usage/i.test(cause.message)
    ) {
      throw new ApiError(
        `Port ${port} on ${host} is already in use — the gateway kept its current address`,
        cause.status,
      );
    }
    throw cause;
  }
}

export const api = {
  status: () => get<Status>("/api/status"),
  stats: () => get<Stats>("/api/stats"),
  models: () => get<ModelsResponse>("/api/models"),
  requests: (limit = 200, offset = 0) =>
    get<{ rows: RequestRecord[]; limit: number; offset: number }>(
      `/api/requests?limit=${limit}&offset=${offset}`,
    ),
  keys: () => get<{ rows: KeyRecord[] }>("/api/keys"),
  conversations: () => get<{ rows: ConversationSummary[] }>("/api/conversations"),
  conversation: (id: string) =>
    get<{ summary: ConversationSummary; turns: Turn[] }>(
      `/api/conversations/${encodeURIComponent(id)}`,
    ),
  settings: () => get<Settings>("/api/settings"),

  setModel: (id: string, enabled: boolean | null) =>
    post<{ ok: boolean }>("/api/models/pref", { id, enabled }),
  setTier: (tier: "free" | "theos", enabled: boolean) =>
    post<{ ok: boolean; changed: number }>("/api/models/tier", { tier, enabled }),
  addKey: (label: string, api_key: string) =>
    post<{ label: string; status: number; balance: string | null }>("/api/keys", { label, api_key }),
  importLocalKeys: () =>
    post<{ imported: number; already: boolean; labels: string[]; message?: string }>(
      "/api/keys/import-local",
    ),
  deleteKey: (label: string) => del<{ ok: boolean }>(`/api/keys/${encodeURIComponent(label)}`),
  verifyKey: (label: string) =>
    post<{ state: string; balance: string | null; detail: string }>(
      `/api/keys/${encodeURIComponent(label)}/verify`,
    ),
  refreshCatalog: () => post<{ models: number; free: number }>("/api/catalog/refresh"),
  moveServer,
  patchSettings: (body: {
    context_cap?: number;
    output_cap?: number;
    memory_turns?: number;
    memory_sessions?: number;
  }) => patch<Settings>("/api/settings", body),
  deleteConversation: (id: string) => del<{ ok: boolean }>(`/api/conversations/${encodeURIComponent(id)}`),
  clearConversations: () => del<{ ok: boolean }>("/api/conversations"),
};

export type GatewayEvent = { kind: string } & Record<string, unknown>;

/** Subscribe to `/api/events`. Returns an unsubscribe function. */
export function subscribeEvents(onEvent: (event: GatewayEvent) => void): () => void {
  const source = new EventSource("/api/events");
  source.onmessage = (message) => {
    const parsed = safeJson(message.data);
    if (parsed && typeof parsed === "object" && "kind" in parsed) {
      onEvent(parsed as GatewayEvent);
    }
  };
  // A dropped connection retries on its own; a closed one does not, and the
  // browser only closes for good on an explicit close, so nothing to do here.
  source.onerror = () => {};
  return () => source.close();
}
