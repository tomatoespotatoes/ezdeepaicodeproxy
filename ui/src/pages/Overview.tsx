/**
 * Overview: the lane, the numbers, and what just happened.
 *
 * One moment on the page — the request chart. Everything else is quiet: a
 * strip of figures, two lists, and a guard summary. No equal-sized card grid.
 */

import {
  api,
  type GatewayEvent,
  type KeyRecord,
  type RequestRecord,
  type Status,
} from "../api";
import { Card, Empty, KV, LiveDot, Pill, Skeleton, Spark, Stat } from "../components";
import { useNow, useVolume } from "../hooks";
import {
  formatAge,
  formatBalance,
  formatInt,
  formatMillis,
  plural,
  stateTone,
  statusTone,
} from "../format";
import type { Tab } from "../App";

/** Measured ceiling of the lane: prompts past this lose their front silently. */
const LANE_CEILING = 43_500;

type Props = {
  status: Status | null;
  loading: boolean;
  requests: RequestRecord[] | null;
  keys: KeyRecord[] | null;
  events: GatewayEvent[];
  onNavigate: (tab: Tab) => void;
  onRefresh: () => void;
  after: (label: string, action: () => Promise<unknown>, tone?: "ok" | "error") => Promise<void>;
};

export function Overview({
  status,
  loading,
  requests,
  keys,
  events,
  onNavigate,
  onRefresh,
  after,
}: Props) {
  const now = useNow(1000);
  const volume = useVolume(requests, 24, 3600);
  const volumeTotal = volume.reduce((a, b) => a + b, 0);

  if (!status && loading) {
    return (
      <>
        <div className="stat-strip">
          {[0, 1, 2, 3].map((index) => (
            <div className="stat" key={index}>
              <Skeleton rows={2} />
            </div>
          ))}
        </div>
        <Card className="chart-card">
          <Skeleton rows={4} />
        </Card>
      </>
    );
  }

  if (!status) {
    return (
      <Empty
        title="The gateway is not answering"
        hint="Start it, then this page fills itself in. Nothing is cached on disk to fake."
        action={
          <button className="btn" onClick={onRefresh}>
            Try again
          </button>
        }
      />
    );
  }

  const averageRatio =
    status.ratios.length > 0
      ? status.ratios.reduce((sum, ratio) => sum + ratio.ratio, 0) / status.ratios.length
      : 1;
  const overCap = status.caps.context > LANE_CEILING;

  return (
    <>
      <div className="stat-strip">
        <Stat
          label="Requests 24h"
          value={formatInt(status.stats.requests_24h)}
          note={
            <>
              <span className="figure">{formatInt(status.stats.requests)}</span> all time
            </>
          }
        />
        <Stat
          label="Prompt tokens"
          value={formatInt(status.stats.prompt_tokens)}
          note={
            <>
              <span className="figure">{formatInt(status.stats.completion_tokens)}</span> generated
            </>
          }
        />
        <Stat
          label="Trimmed"
          value={formatInt(status.stats.trimmed)}
          note={
            status.stats.trimmed === 0
              ? "nothing over the cap"
              : "tokens removed from prompts"
          }
          tone={status.stats.trimmed > 0 ? "warn" : undefined}
        />
        <Stat
          label="Estimator"
          value={averageRatio.toFixed(2)}
          note={
            <>
              <span className="figure">{status.ratios.length}</span>{" "}
              {status.ratios.length === 1 ? "model" : "models"} calibrated
            </>
          }
          tone={Math.abs(averageRatio - 1) > 0.15 ? "warn" : undefined}
        />
      </div>

      <Card
        className="chart-card"
        title="Request volume"
        note="last 60 minutes"
        actions={
          <span className="label muted">
            <span className="figure">{plural(volumeTotal, "request")}</span> · peak{" "}
            <span className="figure">{Math.max(0, ...volume)}</span> per bucket
          </span>
        }
      >
        {volumeTotal === 0 ? (
          <div className="chart-empty">
            <strong>No requests in the last hour</strong>
            <span>Point a client at /v1 and this fills in within a minute</span>
          </div>
        ) : (
          <>
            <Spark values={volume} label="Requests per bucket over the last hour" />
            <div className="row-between label muted">
              <span>60 min ago</span>
              <span>24 buckets</span>
              <span>now</span>
            </div>
          </>
        )}
      </Card>

      <div className="overview-split">
        <>
          <Card
            title="Lane"
            actions={
              <button className="btn btn-sm" onClick={onRefresh}>
                Refresh catalog
              </button>
            }
          >
            <KV
              rows={[
                ["Origin", <span className="mono">{status.origin}</span>],
                ["Lane version", <span className="figure">{status.lane_version}</span>],
                [
                  "Machine",
                  status.machine_known ? (
                    <span>fingerprint known</span>
                  ) : (
                    <Pill tone="warn">not derived</Pill>
                  ),
                ],
                [
                  "Catalog",
                  <span>
                    <span className="figure">{status.catalog.models}</span> models ·{" "}
                    <span className="figure">{status.catalog.free}</span> free
                  </span>,
                ],
                [
                  "Fetched",
                  <span className="row">
                    <span className="figure">{formatAge(status.catalog.age_secs)}</span>
                    <Pill tone={status.catalog.error ? "warn" : "ok"} dot>
                      {status.catalog.error ? "degraded" : "healthy"}
                    </Pill>
                  </span>,
                ],
              ]}
            />
            {status.catalog.error ? (
              <p className="label wrap" style={{ color: "var(--danger)", margin: 0 }}>
                {status.catalog.error}
              </p>
            ) : (
              <p className="label muted" style={{ margin: 0 }}>
                The catalog advertises up to 320 000 tokens, but the lane starts dropping the front
                of a prompt past about {formatInt(LANE_CEILING)}.{" "}
                {status.caps.context === 0
                  ? "The guard is disabled, so nothing is trimmed before the lane drops it."
                  : overCap
                    ? `The guard is set to ${formatInt(status.caps.context)}, above that point, so it cannot protect a prompt.`
                    : `This gateway trims at ${formatInt(status.caps.context)} and reports every trim.`}
              </p>
            )}
            <button className="btn btn-ghost btn-sm" onClick={() => onNavigate("models")}>
              Inspect models →
            </button>
          </Card>

          <Card
            title="Guard"
            actions={
              <button className="btn btn-sm" onClick={() => onNavigate("settings")}>
                Settings
              </button>
            }
          >
            {overCap ? (
              <p className="label" style={{ margin: 0, color: "var(--warn)" }}>
                The cap sits above the {formatInt(LANE_CEILING)} tokens the lane actually delivers,
                so nothing is trimmed before it goes out. Lower it in Settings to protect prompts.
              </p>
            ) : null}
            <KV
              rows={[
                ["Context cap", <span className="figure">{formatInt(status.caps.context)}</span>],
                ["Output cap", <span className="figure">{formatInt(status.caps.output)}</span>],
                ["Estimator", <span className="mono">{status.guard.estimator}</span>],
                [
                  "Calibration",
                  status.guard.calibrate ? (
                    <span>from provider usage</span>
                  ) : (
                    <Pill tone="warn">off</Pill>
                  ),
                ],
                [
                  "Memory",
                  <span>
                    <span className="figure">{status.guard.memory_turns}</span> turns ·{" "}
                    <span className="figure">{status.guard.memory_sessions}</span> sessions
                  </span>,
                ],
                ["Transcripts", <span className="figure">{formatInt(status.stats.conversations)}</span>],
              ]}
            />
            <button className="btn btn-ghost btn-sm" onClick={() => onNavigate("traffic")}>
              Inspect traffic →
            </button>
          </Card>
        </>

        <div className="overview-col">
          <Card
            title="Accounts"
            actions={
              <button className="btn btn-sm" onClick={() => onNavigate("keys")}>
                Manage
              </button>
            }
          >
            {keys === null ? (
              <Skeleton rows={2} />
            ) : keys.length === 0 ? (
              <Empty
                title="No credential yet"
                hint="The gateway cannot reach the lane without one."
                action={
                  <button className="btn btn-sm" onClick={() => onNavigate("keys")}>
                    Add a key
                  </button>
                }
              />
            ) : (
              <div className="stack-sm">
                {keys.map((key) => (
                  <div key={key.label} className="stack-sm" style={{ gap: 8 }}>
                    <div className="row-between">
                      <div className="row">
                        <LiveDot on={key.state === "ok"} tone={stateTone(key.state)} />
                        <strong style={{ fontWeight: 500 }}>{key.label}</strong>
                        <Pill tone={stateTone(key.state)}>{key.state}</Pill>
                      </div>
                      <div className="row" style={{ gap: 6 }}>
                        <span className="label muted">Theos</span>
                        <span className="figure" style={{ color: "var(--text)" }}>
                          {formatBalance(key.balance)}
                        </span>
                      </div>
                    </div>
                    <div className="row-between">
                      <span className="mono dim" style={{ fontSize: 11.5 }}>
                        {key.mask}
                      </span>
                      <span className="label">
                        <span className="figure">{key.ok_count}</span> ok ·{" "}
                        <span className="figure">{key.fail_count}</span> failed
                      </span>
                    </div>
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() =>
                        void after(`Checked ${key.label}`, () => api.verifyKey(key.label), "ok")
                      }
                    >
                      Verify now
                    </button>
                  </div>
                ))}
              </div>
            )}
          </Card>

          <Card title="Live" actions={<LiveDot on />}>
            {events.length === 0 ? (
              <p className="label muted" style={{ margin: 0 }}>
                Waiting for the first event. Requests, key checks and model switches appear here as
                they happen.
              </p>
            ) : (
              <ul className="list-reset live-list">
                {events.slice(0, 4).map((event, index) => (
                  <li key={index} className="live-item">
                    <span className="live-kind">{String(event.kind ?? "event")}</span>
                    <span className="live-text">{describe(event)}</span>
                  </li>
                ))}
              </ul>
            )}
          </Card>
        </div>
      </div>

      <Card
        className="overview-recent"
        title="Recent traffic"
        actions={
          <button className="btn btn-sm" onClick={() => onNavigate("traffic")}>
            All requests
          </button>
        }
      >
        {requests === null ? (
          <Skeleton rows={4} />
        ) : requests.length === 0 ? (
          <Empty
            title="Nothing yet"
            hint="Point a client at /v1 and rows appear as requests land."
          />
        ) : (
          <div className="table-wrap">
            <table className="data">
              <thead>
                <tr>
                  <th scope="col">Status</th>
                  <th scope="col">Route</th>
                  <th scope="col">Model</th>
                  <th scope="col" className="right">Est → actual</th>
                  <th scope="col">Guard</th>
                  <th scope="col" className="right">Latency</th>
                  <th scope="col" className="right col-when">When</th>
                </tr>
              </thead>
              <tbody>
                {requests.slice(0, 6).map((record) => (
                  <tr key={record.id}>
                    <td>
                      <Pill tone={statusTone(record.status)}>
                        <span className="figure">{record.status}</span>
                      </Pill>
                    </td>
                    <td className="mono">{record.route.replace("/v1", "")}</td>
                    <td className="strong">{record.model ?? "—"}</td>
                    <td className="right figure">
                      {formatInt(record.est_tokens)} → {formatInt(record.prompt_tokens)}
                    </td>
                    <td>
                      <GuardText record={record} />
                    </td>
                    <td className="right figure">{formatMillis(record.upstream_ms)}</td>
                    <td className="right figure muted col-when">{formatAge(now - record.at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </>
  );
}

export function GuardText({ record }: { record: RequestRecord }) {
  const parts: string[] = [];
  if (record.restored > 0) parts.push(`+${record.restored}`);
  if (record.trimmed > 0) parts.push(`-${record.trimmed}`);
  if (record.truncated > 0) parts.push("cut");
  if (parts.length === 0) return <span className="label muted">clean</span>;
  const tone = record.truncated > 0 || record.trimmed > 0 ? "var(--warn)" : "var(--text)";
  return (
    <span className="figure" style={{ color: tone }}>
      {parts.join(" ")}
    </span>
  );
}

function describe(event: GatewayEvent): string {
  const payload =
    event.payload && typeof event.payload === "object"
      ? (event.payload as Record<string, unknown>)
      : event;
  const kind = String(event.kind ?? "event");
  const status = typeof payload.status === "number" ? payload.status : null;
  if (status !== null) {
    const route = String(payload.route ?? "request");
    const model = String(payload.model ?? "—");
    const est = Number(payload.est_tokens ?? 0);
    const actual = payload.prompt_tokens ?? "?";
    return `${status} · ${route} · ${model} · ${est}→${actual} tokens`;
  }
  if (typeof payload.id === "string" && typeof payload.enabled === "boolean") {
    return `${payload.id} ${payload.enabled ? "enabled" : "disabled"}`;
  }
  if (typeof payload.label === "string") {
    const state = String(payload.state ?? "changed");
    const balance = payload.balance ? ` · ${formatBalance(String(payload.balance))} theos` : "";
    return `key ${payload.label}: ${state}${balance}`;
  }
  if (typeof payload.models === "number") {
    return `catalog refreshed · ${payload.models} models · ${payload.free ?? 0} free`;
  }
  return `${kind} activity`;
}
