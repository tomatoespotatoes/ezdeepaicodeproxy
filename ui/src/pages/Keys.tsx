/**
 * Keys: credentials, their balance, and the one place a secret is typed.
 *
 * The key is verified against the lane before it is stored, so "added" means
 * "accepted by the lane", not "written to the database".
 */

import { useState } from "react";
import { api, type KeyRecord, type Stats } from "../api";
import { Card, Dialog, Empty, Field, LiveDot, Pill, Skeleton } from "../components";
import { formatAge, formatBalance, formatClock, stateTone } from "../format";

type Props = {
  rows: KeyRecord[] | null;
  loading: boolean;
  totals: Stats | null;
  after: (label: string, action: () => Promise<unknown>, tone?: "ok" | "error") => Promise<void>;
};

export function KeysPage({ rows, loading, totals, after }: Props) {
  const [label, setLabel] = useState("");
  const [secret, setSecret] = useState("");
  const [pendingDelete, setPendingDelete] = useState<KeyRecord | null>(null);
  const now = Date.now() / 1000;

  const add = () => {
    const trimmed = secret.trim();
    if (trimmed.length < 8) {
      void after("Paste the full Api-Key first", async () => {
        throw new Error("A key shorter than 8 characters is not a key.");
      }, "error");
      return;
    }
    const name = label.trim() || "default";
    void after(`Key '${name}' verified and stored`, () => api.addKey(name, trimmed)).then(() => {
      setSecret("");
      setLabel("");
    });
  };

  return (
    <>
      <Card
        title="Credentials"
        actions={
          <span className="label muted">
            {rows ? (
              <>
                <span className="figure">{rows.length}</span> stored
              </>
            ) : (
              "loading"
            )}
            {totals ? (
              <>
                {" "}· <span className="figure">{totals.conversations}</span>{" "}
                {totals.conversations === 1 ? "transcript" : "transcripts"}
              </>
            ) : null}
          </span>
        }
      >
        <p className="label muted" style={{ margin: 0 }}>
          Quota is account-scoped: a second key on the same account does not clear a daily cap.
          Failover walks this list in order of priority.
        </p>

        {rows === null && loading ? (
          <Skeleton rows={2} />
        ) : rows && rows.length === 0 ? (
          <Empty title="No key stored yet" hint="Add one below; it is checked against the lane first." />
        ) : (
          <div className="stack-sm">
            {rows?.map((key) => (
              <div
                key={key.label}
                style={{
                  display: "grid",
                  gap: 10,
                  padding: 12,
                  border: "1px solid var(--border)",
                  borderRadius: "var(--r-sm)",
                  background: "var(--bg)",
                }}
              >
                <div className="row-between" style={{ flexWrap: "wrap" }}>
                  <div className="row">
                    <LiveDot on={key.state === "ok"} tone={stateTone(key.state)} />
                    <strong style={{ fontWeight: 560 }}>{key.label}</strong>
                    <Pill tone={stateTone(key.state)}>{key.state}</Pill>
                    {key.is_pro ? <Pill tone="accent">pro</Pill> : null}
                    {key.cooling_down ? <Pill tone="warn">cooling down</Pill> : null}
                  </div>
                  <div className="row">
                    <button
                      className="btn btn-sm"
                      onClick={() =>
                        void after(`Checked ${key.label}`, () => api.verifyKey(key.label))
                      }
                    >
                      Verify
                    </button>
                    <button className="btn btn-danger btn-sm" onClick={() => setPendingDelete(key)}>
                      Remove
                    </button>
                  </div>
                </div>

                <div className="grid-3">
                  <div className="stack-sm" style={{ gap: 3 }}>
                    <span className="caps">Api-Key</span>
                    <span className="mono dim">{key.mask}</span>
                  </div>
                  <div className="stack-sm" style={{ gap: 3 }}>
                    <span className="caps">Theos balance</span>
                    <span className="figure" style={{ fontSize: 18, color: "var(--text)" }}>
                      {formatBalance(key.balance)}
                    </span>
                  </div>
                  <div className="stack-sm" style={{ gap: 3 }}>
                    <span className="caps">Account</span>
                    <span>{key.username ?? "—"}</span>
                  </div>
                </div>

                <div className="meta-row">
                  <span>
                    <span className="figure">{key.ok_count}</span> ok ·{" "}
                    <span className="figure">{key.fail_count}</span> failed
                  </span>
                  <span>
                    checked <span className="figure">{formatAge(now - (key.checked_at ?? now))}</span>
                  </span>
                  <span>
                    added <span className="figure">{formatClock(key.added)}</span>
                  </span>
                  {key.last_status ? (
                    <Pill tone={key.last_status === 200 ? "ok" : "warn"}>
                      <span className="figure">last {key.last_status}</span>
                    </Pill>
                  ) : null}
                </div>

                {key.state !== "ok" && key.last_error ? (
                  <p className="label wrap" style={{ margin: 0, color: "var(--danger)" }}>
                    {key.last_error.slice(0, 240)}
                  </p>
                ) : null}
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card title="Add a key">
        <div className="field-row">
          <Field label="Label" value={label} onChange={setLabel} placeholder="work" width={170} />
          <Field
            label="Api-Key"
            value={secret}
            onChange={setSecret}
            placeholder="paste the Api-Key"
            width={380}
            password
            onEnter={add}
          />
          <button className="btn btn-primary" onClick={add}>
            Verify and store
          </button>
        </div>
        <p className="label muted" style={{ margin: 0 }}>
          Checked by a GET to <span className="mono">/theos</span> before it is stored. The secret
          goes into the local SQLite file and is never echoed back; this page only shows a mask.
        </p>
      </Card>

      {pendingDelete ? (
        <Dialog
          title={`Remove '${pendingDelete.label}'?`}
          onClose={() => setPendingDelete(null)}
          actions={
            <>
              <button className="btn" onClick={() => setPendingDelete(null)}>
                Keep it
              </button>
              <button
                className="btn btn-primary"
                style={{ background: "var(--danger)", borderColor: "var(--danger)", color: "var(--danger-ink)" }}
                onClick={() => {
                  const label = pendingDelete.label;
                  setPendingDelete(null);
                  void after(`Key '${label}' removed`, () => api.deleteKey(label));
                }}
              >
                Remove
              </button>
            </>
          }
        >
          <p className="label" style={{ margin: 0 }}>
            The gateway stops using it immediately. Requests already in flight finish on the old
            key; nothing else changes.
          </p>
        </Dialog>
      ) : null}
    </>
  );
}
