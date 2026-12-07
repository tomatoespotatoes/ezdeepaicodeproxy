/**
 * Chat: the lane, without leaving the window.
 *
 * The page talks to `/api/chat`, which runs the same handler as the public
 * OpenAI route: the context guard, key failover, traffic record and transcript
 * are the same ones a client sees. What is different is only the door — the v1
 * routes may be gated by a gateway token this window does not have.
 *
 * Attachments are limited to what the lane really accepts: images as data URLs
 * (only when the chosen model lists image input) and text files inlined as a
 * fenced block. Anything else is refused with the reason, because a silent drop
 * would make a model answer a question about a file it never received.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { streamChat, type Part, type WireMessage } from "../chat";
import type { ModelRow } from "../api";
import { Empty, Pill } from "../components";
import { ProviderIcon } from "../ProviderIcon";
import { providerFor } from "../providers";

type Attachment = {
  id: string;
  name: string;
  size: number;
  kind: "image" | "text";
  dataUrl?: string;
  body?: string;
};

type Msg = {
  id: string;
  role: "user" | "assistant";
  text: string;
  reasoning: string;
  attachments: Attachment[];
  error?: string | null;
  stopped?: boolean;
  usage?: { prompt?: number; completion?: number };
};

type ChatSession = {
  convId: string;
  model: string;
  messages: Msg[];
};

const MAX_ATTACHMENTS = 6;
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_TEXT_BYTES = 512 * 1024;
const MODEL_KEY = "deeplane.chat.model";
const TEXT_EXT = /\.(txt|md|markdown|json|jsonl|js|mjs|cjs|ts|tsx|jsx|py|rs|c|h|cpp|hpp|cc|cs|java|kt|go|rb|php|swift|sh|bash|ps1|css|scss|html|htm|xml|yml|yaml|toml|ini|cfg|conf|log|sql|lua|gd|csv|env|gitignore)$/i;

let seq = 0;
const nextId = () => `m${Date.now().toString(36)}-${++seq}`;

function newConversationId(): string {
  const uuid =
    typeof crypto !== "undefined" && "randomUUID" in crypto
      ? crypto.randomUUID()
      : Math.random().toString(36).slice(2) + Date.now().toString(36);
  return `chat-${uuid}`;
}

/** Module scope keeps the thread alive while another tab is open. */
let saved: ChatSession | null = null;

function session(model: string): ChatSession {
  if (!saved) saved = { convId: newConversationId(), model, messages: [] };
  return saved;
}

function bytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${Math.round(size / 1024)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

function readFile(file: File): Promise<Attachment | string> {
  const id = `a${Date.now().toString(36)}-${++seq}`;
  const isImage = file.type.startsWith("image/");
  const isText = file.type.startsWith("text/") || TEXT_EXT.test(file.name);
  if (!isImage && !isText) {
    return Promise.resolve(`"${file.name}" is not an image or a text file.`);
  }
  if (isImage && file.size > MAX_IMAGE_BYTES) {
    return Promise.resolve(`"${file.name}" is larger than 8 MB.`);
  }
  if (!isImage && file.size > MAX_TEXT_BYTES) {
    return Promise.resolve(`"${file.name}" is larger than 512 KB.`);
  }
  return new Promise((resolve) => {
    const reader = new FileReader();
    reader.onerror = () => resolve(`"${file.name}" could not be read.`);
    if (isImage) {
      reader.onload = () =>
        resolve({
          id,
          name: file.name,
          size: file.size,
          kind: "image",
          dataUrl: String(reader.result ?? ""),
        });
      reader.readAsDataURL(file);
    } else {
      reader.onload = () =>
        resolve({
          id,
          name: file.name,
          size: file.size,
          kind: "text",
          body: String(reader.result ?? ""),
        });
      reader.readAsText(file);
    }
  });
}

function wireText(message: Msg): string {
  const files = message.attachments.filter((item) => item.kind === "text");
  if (files.length === 0) return message.text;
  const blocks = files
    .map((item) => `--- ${item.name} ---\n${item.body ?? ""}`)
    .join("\n\n");
  return message.text ? `${message.text}\n\n${blocks}` : blocks;
}

function toWire(messages: Msg[]): WireMessage[] {
  return messages
    .filter((message) =>
      message.role === "assistant"
        ? Boolean(message.text.trim())
        : Boolean(message.text.trim() || message.attachments.length),
    )
    .map((message): WireMessage => {
      if (message.role === "assistant") return { role: "assistant", content: message.text };
      const images = message.attachments.filter((item) => item.kind === "image");
      if (images.length === 0) return { role: "user", content: wireText(message) };
      const parts: Part[] = [];
      const text = wireText(message);
      if (text.trim()) parts.push({ type: "text", text });
      for (const image of images) {
        if (image.dataUrl) parts.push({ type: "image_url", image_url: { url: image.dataUrl } });
      }
      return { role: "user", content: parts };
    });
}

function splitFences(text: string): { code: boolean; lang: string; body: string }[] {
  const out: { code: boolean; lang: string; body: string }[] = [];
  const pattern = /```([^\n`]*)\n([\s\S]*?)```/g;
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(text))) {
    if (match.index > last) out.push({ code: false, lang: "", body: text.slice(last, match.index) });
    out.push({ code: true, lang: match[1].trim(), body: match[2] });
    last = pattern.lastIndex;
  }
  if (last < text.length) out.push({ code: false, lang: "", body: text.slice(last) });
  return out.length ? out : [{ code: false, lang: "", body: text }];
}

function MessageBody({ text }: { text: string }) {
  const segments = useMemo(() => splitFences(text), [text]);
  return (
    <div className="msg-body">
      {segments.map((segment, index) =>
        segment.code ? (
          <pre key={index} className="msg-code">
            <code>{segment.body.replace(/\n$/, "")}</code>
          </pre>
        ) : (
          <p key={index} className="msg-text">
            {segment.body.replace(/^\n+|\n+$/g, "")}
          </p>
        ),
      )}
    </div>
  );
}

type Props = {
  models: ModelRow[] | null;
  loading: boolean;
  offline: boolean;
  onOpenModels: () => void;
  push: (text: string, tone?: "ok" | "error") => void;
  onActivity: () => void;
};

export function ChatPage({ models, loading, offline, onOpenModels, push, onActivity }: Props) {
  const served = useMemo(
    () => (models ?? []).filter((row) => row.exposed),
    [models],
  );

  const initialModel = (() => {
    const remembered = typeof localStorage !== "undefined" ? localStorage.getItem(MODEL_KEY) : null;
    const found = served.find((row) => row.id === remembered);
    return found?.id ?? served[0]?.id ?? "";
  })();

  const store = session(initialModel);
  const [convId, setConvId] = useState(store.convId);
  const [model, setModel] = useState(store.model || initialModel);
  const [messages, setMessages] = useState<Msg[]>(store.messages);
  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [picker, setPicker] = useState(false);
  const [search, setSearch] = useState("");
  const [streaming, setStreaming] = useState(false);
  const [openReasoning, setOpenReasoning] = useState<Record<string, boolean>>({});

  const abort = useRef<AbortController | null>(null);
  const scroller = useRef<HTMLDivElement | null>(null);
  const composer = useRef<HTMLTextAreaElement | null>(null);
  const pickerWrap = useRef<HTMLDivElement | null>(null);
  const fileInput = useRef<HTMLInputElement | null>(null);

  const selected = served.find((row) => row.id === model) ?? null;
  const vision = Boolean(selected?.input?.includes("image"));

  useEffect(() => {
    saved = { convId, model, messages };
  }, [convId, model, messages]);

  // A model list that arrives after mount replaces an empty first choice; an
  // explicit choice the catalog still serves is left alone.
  useEffect(() => {
    if (served.length === 0) return;
    if (!served.some((row) => row.id === model)) setModel(served[0].id);
  }, [served, model]);

  useEffect(() => {
    if (model) localStorage.setItem(MODEL_KEY, model);
  }, [model]);

  useEffect(() => {
    const node = scroller.current;
    if (!node) return;
    node.scrollTop = node.scrollHeight;
  }, [messages]);

  useEffect(() => {
    if (!picker) return;
    const onDown = (event: MouseEvent) => {
      if (!pickerWrap.current) return;
      if (!pickerWrap.current.contains(event.target as Node)) setPicker(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPicker(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [picker]);

  useEffect(() => {
    return () => {
      abort.current?.abort();
      abort.current = null;
    };
  }, []);

  const patch = useCallback((id: string, change: (message: Msg) => Msg) => {
    setMessages((list) => list.map((message) => (message.id === id ? change(message) : message)));
  }, []);

  const addFiles = useCallback(
    async (files: FileList | File[]) => {
      const list = Array.from(files);
      if (!list.length) return;
      if (attachments.length + list.length > MAX_ATTACHMENTS) {
        push(`Up to ${MAX_ATTACHMENTS} attachments per message.`, "error");
        return;
      }
      const added: Attachment[] = [];
      for (const file of list) {
        const result = await readFile(file);
        if (typeof result === "string") {
          push(result, "error");
          continue;
        }
        if (result.kind === "image" && !vision) {
          push(
            selected
              ? `${selected.id} does not list image input; pick a vision model first.`
              : "Pick a model before attaching an image.",
            "error",
          );
          continue;
        }
        added.push(result);
      }
      if (added.length) setAttachments((current) => [...current, ...added]);
    },
    [attachments.length, push, selected, vision],
  );

  const send = useCallback(async () => {
    if (streaming) return;
    const text = draft.trim();
    if (!text && attachments.length === 0) return;
    if (!model) {
      push("No model is served right now; open Models to check the allowlist.", "error");
      return;
    }
    if (!vision && attachments.some((item) => item.kind === "image")) {
      push("This model does not list image input.", "error");
      return;
    }

    const user: Msg = {
      id: nextId(),
      role: "user",
      text: draft,
      reasoning: "",
      attachments,
    };
    const assistant: Msg = {
      id: nextId(),
      role: "assistant",
      text: "",
      reasoning: "",
      attachments: [],
    };
    const history = [...messages, user];
    setMessages([...history, assistant]);
    setDraft("");
    setAttachments([]);
    if (composer.current) composer.current.style.height = "auto";
    setStreaming(true);

    const controller = new AbortController();
    abort.current = controller;
    try {
      const result = await streamChat({
        model,
        messages: toWire(history),
        conversationId: convId,
        signal: controller.signal,
        handlers: {
          onDelta: (delta) =>
            patch(assistant.id, (message) => ({ ...message, text: message.text + delta })),
          onReasoning: (delta) =>
            patch(assistant.id, (message) => ({
              ...message,
              reasoning: message.reasoning + delta,
            })),
          onUsage: (usage) =>
            patch(assistant.id, (message) => ({ ...message, usage })),
        },
      });
      if (result.finish && result.finish !== "stop") {
        patch(assistant.id, (message) => ({
          ...message,
          error:
            result.finish === "length"
              ? "The reply hit the output ceiling; ask for a shorter answer or raise the cap in Settings."
              : `The model ended the reply with "${result.finish}".`,
        }));
      }
    } catch (cause) {
      if (controller.signal.aborted) {
        patch(assistant.id, (message) => ({ ...message, stopped: true }));
      } else {
        const detail = cause instanceof Error ? cause.message : String(cause);
        patch(assistant.id, (message) => ({ ...message, error: detail }));
        push(detail, "error");
      }
    } finally {
      setStreaming(false);
      abort.current = null;
      onActivity();
    }
  }, [attachments, convId, draft, messages, model, onActivity, patch, push, streaming, vision]);

  const stop = useCallback(() => {
    abort.current?.abort();
  }, []);

  const newChat = useCallback(() => {
    abort.current?.abort();
    abort.current = null;
    const fresh = newConversationId();
    saved = { convId: fresh, model, messages: [] };
    setConvId(fresh);
    setMessages([]);
    setDraft("");
    setAttachments([]);
    setStreaming(false);
    setOpenReasoning({});
    composer.current?.focus();
  }, [model]);

  const copy = useCallback(
    (message: Msg) => {
      void navigator.clipboard?.writeText(message.text);
      push("Reply copied", "ok");
    },
    [push],
  );

  const filtered = useMemo(() => {
    const needle = search.trim().toLowerCase();
    if (!needle) return served;
    return served.filter(
      (row) => row.id.toLowerCase().includes(needle) || row.name.toLowerCase().includes(needle),
    );
  }, [served, search]);

  const pickModel = useCallback((id: string) => {
    setModel(id);
    setPicker(false);
    setSearch("");
    localStorage.setItem(MODEL_KEY, id);
  }, []);

  return (
    <section className="chat" aria-label="Chat">
      <header className="chat-head">
        <div className="chat-model-wrap" ref={pickerWrap}>
          <button
            type="button"
            className="chat-model"
            aria-haspopup="listbox"
            aria-expanded={picker}
            onClick={() => setPicker((open) => !open)}
            disabled={served.length === 0}
            title={selected ? providerFor(selected.id).label : "No model served"}
          >
            <ProviderIcon model={model || "model"} size={20} />
            <span className="chat-model-text">
              <span className="chat-model-id mono">{selected?.id ?? (loading ? "loading models" : "no model served")}</span>
              <span className="chat-model-sub">
                {selected ? providerFor(selected.id).label : "Open Models to enable one"}
              </span>
            </span>
            <svg
              className="chev"
              viewBox="0 0 12 12"
              width="12"
              height="12"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d="M2.5 4.5 6 8l3.5-3.5" />
            </svg>
          </button>

          {picker ? (
            <div className="chat-picker" role="dialog" aria-label="Choose a model">
              <div className="chat-picker-search">
                <input
                  type="text"
                  value={search}
                  autoFocus
                  placeholder="Filter models"
                  aria-label="Filter models"
                  onChange={(event) => setSearch(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && filtered[0]) pickModel(filtered[0].id);
                  }}
                />
              </div>
              <div className="chat-picker-list" role="listbox" aria-label="Served models">
                {filtered.length === 0 ? (
                  <div className="chat-picker-empty">
                    {served.length === 0 ? "The catalog has no served models." : "No model matches."}
                  </div>
                ) : (
                  filtered.map((row) => {
                    return (
                      <button
                        key={row.id}
                        type="button"
                        role="option"
                        aria-selected={row.id === model}
                        className="chat-option"
                        onClick={() => pickModel(row.id)}
                      >
                        <ProviderIcon model={row.id} size={18} />
                        <span className="chat-option-main">
                          <span className="mono">{row.id}</span>
                          <span className="chat-option-sub">
                            {row.name}
                            {row.free ? " · free" : ""}
                            {row.input?.includes("image") ? " · vision" : ""}
                          </span>
                        </span>
                        {row.id === model ? <span className="chat-option-check">✓</span> : null}
                      </button>
                    );
                  })
                )}
              </div>
              <div className="chat-picker-foot">
                <span className="label muted">{providerFor(model || "model").label}</span>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => {
                    setPicker(false);
                    onOpenModels();
                  }}
                >
                  Manage allowlist
                </button>
              </div>
            </div>
          ) : null}
        </div>

        <div className="chat-head-actions">
          {selected ? (
            <Pill tone={selected.free ? "ok" : "idle"}>{selected.free ? "free" : "theos"}</Pill>
          ) : null}
          {selected?.input?.includes("image") ? <Pill tone="idle">vision</Pill> : null}
          {offline ? <Pill tone="danger" dot>gateway offline</Pill> : null}
          <button type="button" className="btn btn-ghost btn-sm" onClick={newChat}>
            New chat
          </button>
        </div>
      </header>

      <div className="chat-scroll" ref={scroller}>
        {messages.length === 0 ? (
          <div className="chat-empty">
            {served.length === 0 && !loading ? (
              <Empty
                title="No model is being served"
                hint="The allowlist is empty or the catalog could not be fetched. Open Models to enable one and refresh."
                action={
                  <button type="button" className="btn" onClick={onOpenModels}>
                    Open Models
                  </button>
                }
              />
            ) : (
              <Empty
                title="Ask the lane anything"
                hint="Replies stream from the same handler your clients use: the guard, key failover and Traffic record all apply. Attach an image for a vision model, or a text file to paste it in."
              />
            )}
          </div>
        ) : (
          messages.map((message) => {
            const isUser = message.role === "user";
            return (
              <article key={message.id} className={`chat-msg ${isUser ? "from-user" : "from-assistant"}`}>
                <div className="chat-avatar" aria-hidden="true">
                  {isUser ? (
                    <span className="avatar-letter">you</span>
                  ) : (
                    <ProviderIcon model={model} size={18} />
                  )}
                </div>
                <div className="chat-bubble">
                  {message.attachments.length ? (
                    <div className="chat-attachments">
                      {message.attachments.map((item) =>
                        item.kind === "image" && item.dataUrl ? (
                          <img
                            key={item.id}
                            className="chat-thumb"
                            src={item.dataUrl}
                            alt={item.name}
                            title={item.name}
                          />
                        ) : (
                          <span key={item.id} className="chat-file" title={item.name}>
                            {item.name} <span className="muted">{bytes(item.size)}</span>
                          </span>
                        ),
                      )}
                    </div>
                  ) : null}

                  {message.reasoning ? (
                    <div className="chat-reasoning">
                      <button
                        type="button"
                        className="chat-reasoning-toggle"
                        aria-expanded={Boolean(openReasoning[message.id])}
                        onClick={() =>
                          setOpenReasoning((current) => ({
                            ...current,
                            [message.id]: !current[message.id],
                          }))
                        }
                      >
                        <span aria-hidden="true">{openReasoning[message.id] ? "▾" : "▸"}</span>
                        Reasoning
                      </button>
                      {openReasoning[message.id] ? (
                        <pre className="chat-reasoning-text">{message.reasoning}</pre>
                      ) : null}
                    </div>
                  ) : null}

                  {message.text ? <MessageBody text={message.text} /> : null}
                  {!message.text && !message.error && streaming && message === messages[messages.length - 1] ? (
                    <span className="chat-caret" aria-label="Waiting for the first token" />
                  ) : null}

                  {message.error ? <p className="chat-error">{message.error}</p> : null}
                  {message.stopped ? <p className="chat-stopped">Stopped.</p> : null}

                  {!isUser ? (
                    <div className="chat-meta">
                      {message.usage?.prompt !== undefined || message.usage?.completion !== undefined ? (
                        <span className="figure muted">
                          {message.usage.prompt ?? "—"} → {message.usage.completion ?? "—"} tokens
                        </span>
                      ) : null}
                      {message.text ? (
                        <button type="button" className="btn btn-ghost btn-sm" onClick={() => copy(message)}>
                          Copy
                        </button>
                      ) : null}
                    </div>
                  ) : null}
                </div>
              </article>
            );
          })
        )}
      </div>

      <div className="chat-composer">
        {attachments.length ? (
          <div className="chat-attachment-row">
            {attachments.map((item) => (
              <span key={item.id} className="chat-attachment">
                {item.kind === "image" ? (
                  item.dataUrl ? (
                    <img src={item.dataUrl} alt="" width={26} height={26} />
                  ) : null
                ) : (
                  <span className="chat-attachment-glyph" aria-hidden="true">
                    ▤
                  </span>
                )}
                <span className="chat-attachment-name">{item.name}</span>
                <span className="muted">{bytes(item.size)}</span>
                <button
                  type="button"
                  className="chat-attachment-x"
                  aria-label={`Remove ${item.name}`}
                  onClick={() => setAttachments((current) => current.filter((a) => a.id !== item.id))}
                >
                  ×
                </button>
              </span>
            ))}
          </div>
        ) : null}

        <div className="chat-input">
          <textarea
            ref={composer}
            rows={1}
            value={draft}
            placeholder="Message the model…"
            aria-label="Message"
            onChange={(event) => {
              setDraft(event.target.value);
              const node = event.currentTarget;
              node.style.height = "auto";
              node.style.height = `${Math.min(node.scrollHeight, 180)}px`;
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                void send();
              }
            }}
            onPaste={(event) => {
              const files = Array.from(event.clipboardData.files);
              if (files.length) {
                event.preventDefault();
                void addFiles(files);
              }
            }}
          />
          <div className="chat-input-actions">
            <input
              ref={fileInput}
              type="file"
              multiple
              hidden
              accept="image/*,text/*,.md,.json,.js,.ts,.tsx,.py,.rs,.c,.h,.cpp,.cs,.java,.go,.rb,.sh,.ps1,.css,.html,.yml,.yaml,.toml,.ini,.log,.sql,.lua,.csv"
              onChange={(event) => {
                if (event.target.files) void addFiles(event.target.files);
                event.target.value = "";
              }}
            />
            <button
              type="button"
              className="btn btn-ghost btn-sm chat-attach"
              onClick={() => fileInput.current?.click()}
              disabled={!model}
              title="Attach an image or a text file"
            >
              Attach
            </button>
            {streaming ? (
              <button type="button" className="btn btn-danger btn-sm" onClick={stop}>
                Stop
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() => void send()}
                disabled={!model || (!draft.trim() && attachments.length === 0)}
              >
                Send
              </button>
            )}
          </div>
        </div>

        <div className="chat-foot">
          <span className="label muted">
            Enter sends · Shift+Enter adds a line · images up to 8 MB, text up to 512 KB
          </span>
          <span className="label muted">
            {served.length ? (
              <>
                <span className="figure">{served.length}</span> models served
              </>
            ) : (
              "no models served"
            )}
          </span>
        </div>
      </div>
    </section>
  );
}
