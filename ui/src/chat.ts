/**
 * Streaming chat against the gateway's own route.
 *
 * The window talks to `/api/chat`, not `/v1/chat/completions`: the v1 routes
 * are for outside clients and may be gated by a gateway token the window does
 * not have. Everything else is the same path — guard, key failover, log,
 * transcript — because the route calls the same handler.
 *
 * The response is SSE in OpenAI's chunk shape. A non-SSE body means the lane
 * refused before the first byte; that body is JSON and its message is the one
 * worth showing.
 */

export type TextPart = { type: "text"; text: string };
export type ImagePart = { type: "image_url"; image_url: { url: string } };
export type Part = TextPart | ImagePart;

export type WireMessage = {
  role: "user" | "assistant" | "system";
  content: string | Part[];
};

export type Usage = { prompt?: number; completion?: number };

export type StreamResult = { finish: string | null };

export type StreamHandlers = {
  onDelta: (text: string) => void;
  onReasoning?: (text: string) => void;
  onUsage?: (usage: Usage) => void;
};

function gatewayMessage(body: unknown): string {
  if (body && typeof body === "object") {
    const outer = body as Record<string, unknown>;
    const error = outer.error;
    if (error && typeof error === "object" && "message" in error) {
      return String((error as { message: unknown }).message);
    }
    if (typeof error === "string") return error;
    if (typeof outer.detail === "string" && outer.detail) return outer.detail;
  }
  return "the gateway refused the request";
}

export async function streamChat(options: {
  model: string;
  messages: WireMessage[];
  conversationId: string;
  signal: AbortSignal;
  handlers: StreamHandlers;
}): Promise<StreamResult> {
  const response = await fetch("/api/chat", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-conversation-id": options.conversationId,
      "x-client": "chat",
    },
    body: JSON.stringify({
      model: options.model,
      messages: options.messages,
      stream: true,
    }),
    signal: options.signal,
  });

  const type = response.headers.get("content-type") ?? "";
  if (!response.ok || !type.includes("text/event-stream")) {
    const text = await response.text();
    let parsed: unknown = null;
    try {
      parsed = text ? JSON.parse(text) : null;
    } catch {
      parsed = null;
    }
    const detail = parsed ? gatewayMessage(parsed) : text.slice(0, 400);
    throw new Error(detail || `the gateway answered ${response.status}`);
  }
  if (!response.body) throw new Error("the gateway sent no stream body");

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let finish: string | null = null;

  const consume = (event: string) => {
    const data = event
      .split("\n")
      .filter((line) => line.startsWith("data:"))
      .map((line) => line.slice(5).trimStart())
      .join("\n");
    if (!data || data === "[DONE]") return;
    let chunk: unknown;
    try {
      chunk = JSON.parse(data);
    } catch {
      return;
    }
    const record = chunk as {
      choices?: {
        delta?: { content?: unknown; reasoning_content?: unknown };
        finish_reason?: unknown;
      }[];
      usage?: { prompt_tokens?: unknown; completion_tokens?: unknown };
    };
    const choice = record.choices?.[0];
    if (choice?.delta) {
      if (typeof choice.delta.content === "string" && choice.delta.content) {
        options.handlers.onDelta(choice.delta.content);
      }
      if (
        typeof choice.delta.reasoning_content === "string" &&
        choice.delta.reasoning_content &&
        options.handlers.onReasoning
      ) {
        options.handlers.onReasoning(choice.delta.reasoning_content);
      }
    }
    if (typeof choice?.finish_reason === "string") finish = choice.finish_reason;
    if (record.usage && options.handlers.onUsage) {
      const prompt = Number(record.usage.prompt_tokens);
      const completion = Number(record.usage.completion_tokens);
      options.handlers.onUsage({
        prompt: Number.isFinite(prompt) ? prompt : undefined,
        completion: Number.isFinite(completion) ? completion : undefined,
      });
    }
  };

  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    // Events are separated by a blank line; keep the tail for the next chunk.
    let split = buffer.indexOf("\n\n");
    while (split !== -1) {
      consume(buffer.slice(0, split));
      buffer = buffer.slice(split + 2);
      split = buffer.indexOf("\n\n");
    }
  }
  buffer += decoder.decode();
  if (buffer.trim()) consume(buffer);
  return { finish };
}
