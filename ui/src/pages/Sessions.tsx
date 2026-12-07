/**
 * Sessions: transcripts the gateway replays when a client sends only a tail.
 *
 * The list takes the full width until something is picked, then splits. The
 * previous two-column layout held an empty pane over half the screen.
 */

import { useEffect, useState } from "react";
import { api, type ConversationSummary, type Turn } from "../api";
import { Card, Empty, Pill, Skeleton } from "../components";
import { formatAge, formatClock, formatInt, plural, shortId } from "../format";

type Props = {
  rows: ConversationSummary[] | null;
  loading: boolean;
  after: (label: string, action: () => Promise<unknown>, tone?: "ok" | "error") => Promise<void>;
};

export function SessionsPage({ rows, loading, after }: Props) {
  const [selected, setSelected] = useState<string | null>(null);
  const [turns, setTurns] = useState<Turn[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!selected) {
      setTurns(null);
      return;
    }
    let cancelled = false;
    setTurns(null);
    setError(null);
    api
      .conversation(selected)
      .then((payload) => {
        if (!cancelled) setTurns(payload.turns);
      })
      .catch((cause: unknown) => {
        if (!cancelled) setError(cause instanceof Error ? cause.message : String(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [selected]);

  const totalTurns = rows?.reduce((sum, row) => sum + row.turns, 0) ?? 0;
  const now = Date.now() / 1000;
  const current = rows?.find((row) => row.id === selected) ?? null;

  return (
    <>
      <Card
        title="Transcripts"
        actions={
          rows && rows.length > 0 ? (
            <button
              className="btn btn-danger btn-sm"
              onClick={() => {
                setSelected(null);
                void after("All conversations cleared", () => api.clearConversations());
              }}
            >
              Clear all
            </button>
          ) : null
        }
      >
        <p className="label muted" style={{ margin: 0 }}>
          {rows ? (
            <>
              <span className="figure">{formatInt(rows.length)}</span>{" "}
              {rows.length === 1 ? "conversation" : "conversations"} ·{" "}
              <span className="figure">{formatInt(totalTurns)}</span>{" "}
              {totalTurns === 1 ? "turn" : "turns"} on disk
            </>
          ) : (
            "loading"
          )}{" "}
          · replayed server-side when a client sends only a tail, so a restart does not forget.
        </p>
      </Card>

      {rows === null && loading ? (
        <Card>
          <Skeleton rows={5} />
        </Card>
      ) : rows && rows.length === 0 ? (
        <Empty
          title="Nothing stored yet"
          hint="The first request with a conversation id creates a transcript here."
        />
      ) : (
        <div className="sessions-grid" data-solo={selected === null}>
          <div className="stack-sm">
            {rows?.map((row) => {
              const active = row.id === selected;
              return (
                <button
                  key={row.id}
                  className="session-item"
                  aria-pressed={active}
                  onClick={() => setSelected(active ? null : row.id)}
                >
                  <div className="row-between">
                    <span className="mono" style={{ color: "var(--text)" }}>
                      {shortId(row.id, 30)}
                    </span>
                    <span className="label muted">
                      <span className="figure">{formatAge(now - row.updated_at)}</span>
                    </span>
                  </div>
                  <div className="row" style={{ gap: 10 }}>
                    <span className="label">{row.model ?? "—"}</span>
                    <Pill tone="idle">
                      <span className="figure">{plural(row.turns, "turn")}</span>
                    </Pill>
                    <span className="figure muted" style={{ fontSize: 11 }}>
                      ~{formatInt(row.est_tokens)} tok
                    </span>
                    <span className="figure muted" style={{ fontSize: 11 }}>
                      ×{row.ratio.toFixed(2)}
                    </span>
                  </div>
                </button>
              );
            })}
          </div>

          {selected ? (
            <Card
              title="Replay"
              note={
                current ? (
                  <>
                    <span className="figure">{current.turns}</span>{" "}
                    {current.turns === 1 ? "turn" : "turns"} · created{" "}
                    <span className="figure">{formatClock(current.created_at)}</span>
                  </>
                ) : undefined
              }
              actions={
                <div className="row">
                  <button className="btn btn-sm" onClick={() => setSelected(null)}>
                    Close
                  </button>
                  <button
                    className="btn btn-danger btn-sm"
                    onClick={() => {
                      const id = selected;
                      setSelected(null);
                      void after("Conversation removed", () => api.deleteConversation(id));
                    }}
                  >
                    Delete
                  </button>
                </div>
              }
            >
              <span className="mono muted" style={{ fontSize: 11.5 }}>
                {selected}
              </span>
              {error ? (
                <p className="label wrap" style={{ margin: 0, color: "var(--danger)" }}>
                  {error}
                </p>
              ) : turns === null ? (
                <Skeleton rows={5} />
              ) : turns.length === 0 ? (
                <p className="label muted" style={{ margin: 0 }}>
                  No turns stored for this conversation.
                </p>
              ) : (
                <ul className="list-reset stack-sm" style={{ maxHeight: 560, overflow: "auto" }}>
                  {turns.map((turn) => (
                    <li
                      key={turn.seq}
                      style={{
                        padding: "10px 12px",
                        border: "1px solid var(--border)",
                        borderRadius: "var(--r-sm)",
                        background: "var(--panel-2)",
                        display: "grid",
                        gap: 6,
                      }}
                    >
                      <div className="row-between">
                        <div className="row" style={{ gap: 8 }}>
                          <span className="mono muted" style={{ fontSize: 11 }}>
                            #{String(turn.seq).padStart(2, "0")}
                          </span>
                          <strong style={{ fontWeight: 500 }}>{turn.role}</strong>
                          {turn.has_tool_calls ? <Pill tone="accent">tool call</Pill> : null}
                        </div>
                        <span className="figure muted" style={{ fontSize: 11 }}>
                          {turn.tokens} tok · {turn.chars} ch
                        </span>
                      </div>
                      {turn.preview ? (
                        <span className="label wrap" style={{ color: "var(--text-dim)" }}>
                          {turn.preview}
                        </span>
                      ) : null}
                    </li>
                  ))}
                </ul>
              )}
            </Card>
          ) : null}
        </div>
      )}
    </>
  );
}
