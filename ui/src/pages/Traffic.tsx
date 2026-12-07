/**
 * Traffic: the ledger.
 *
 * Seven columns that fit a 1100px content area, and a detail row that opens in
 * place. The previous version ran twelve columns into a scrollbar, so the last
 * three — including when the request happened — were never visible.
 */

import { useMemo, useState } from "react";
import { type RequestRecord, type Stats } from "../api";
import { Card, Empty, Field, Pill, Segmented, Skeleton } from "../components";
import { formatAge, formatClock, formatInt, formatMillis, formatRatio, statusTone } from "../format";
import { useNow } from "../hooks";
import { GuardText } from "./Overview";

type StatusFilter = "all" | "ok" | "client" | "server";

type Props = { rows: RequestRecord[] | null; stats: Stats | null; loading: boolean };

export function TrafficPage({ rows, stats, loading }: Props) {
  const now = useNow(1000);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<StatusFilter>("all");
  const [open, setOpen] = useState<string | null>(null);

  const visible = useMemo(() => {
    if (!rows) return [];
    const needle = search.trim().toLowerCase();
    return rows.filter((row) => {
      if (filter === "ok" && !(row.status >= 200 && row.status < 300)) return false;
      if (filter === "client" && !(row.status >= 400 && row.status < 500)) return false;
      if (filter === "server" && row.status < 500) return false;
      if (!needle) return true;
      return (
        (row.model ?? "").toLowerCase().includes(needle) ||
        row.route.toLowerCase().includes(needle) ||
        (row.client ?? "").toLowerCase().includes(needle) ||
        (row.key_label ?? "").toLowerCase().includes(needle)
      );
    });
  }, [rows, search, filter]);

  return (
    <>
      <Card>
        <div className="row-between" style={{ flexWrap: "wrap" }}>
          <div className="row" style={{ flexWrap: "wrap", gap: 12 }}>
            <Field
              value={search}
              onChange={setSearch}
              placeholder="model, route, client, key"
              width={240}
              ariaLabel="Search traffic"
            />
            <Segmented
              ariaLabel="Status filter"
              value={filter}
              onChange={setFilter}
              options={[
                { value: "all", label: "All" },
                { value: "ok", label: "2xx" },
                { value: "client", label: "4xx" },
                { value: "server", label: "5xx" },
              ]}
            />
          </div>
          <span className="label muted">
            {stats ? (
              <>
                <span className="figure">{formatInt(stats.requests)}</span> requests ·{" "}
                <span className="figure">{formatInt(stats.errors)}</span> errors · avg{" "}
                <span className="figure">{formatMillis(stats.avg_upstream_ms)}</span> upstream
              </>
            ) : (
              "loading"
            )}
          </span>
        </div>
        <p className="label muted" style={{ margin: 0 }}>
          Click a row for the key, ratio, timing and any error text.
        </p>
      </Card>

      {rows === null && loading ? (
        <Card>
          <Skeleton rows={7} />
        </Card>
      ) : visible.length === 0 ? (
        <Empty
          title={rows && rows.length > 0 ? "Nothing matches this filter" : "No requests yet"}
          hint={
            rows && rows.length > 0
              ? "Widen the status filter or clear the search."
              : "Point an OpenAI or Anthropic client at this gateway and traffic appears here."
          }
        />
      ) : (
        <div className="table-wrap">
          <table className="data">
            <thead>
              <tr>
                <th scope="col" style={{ width: 76 }}>Status</th>
                <th scope="col">Route</th>
                <th scope="col">Model</th>
                <th scope="col" className="right">Est → actual</th>
                <th scope="col" className="right col-out">Out</th>
                <th scope="col">Guard</th>
                <th scope="col" className="right">Latency</th>
                <th scope="col" className="right col-when" style={{ width: 90 }}>
                  When
                </th>
              </tr>
            </thead>
            <tbody>
              {visible.map((record) => {
                const expanded = open === record.id;
                return [
                  <tr
                    key={record.id}
                    className="ledger-row"
                    aria-expanded={expanded}
                    aria-label={`${record.status} ${record.route} ${record.model ?? "unknown model"}`}
                    onClick={() => setOpen(expanded ? null : record.id)}
                    tabIndex={0}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        setOpen(expanded ? null : record.id);
                      }
                    }}
                  >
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
                    <td className="right figure col-out">{formatInt(record.completion_tokens)}</td>
                    <td>
                      <GuardText record={record} />
                    </td>
                    <td className="right figure">{formatMillis(record.upstream_ms)}</td>
                    <td className="right figure muted col-when">{formatAge(now - record.at)}</td>
                  </tr>,
                  expanded ? (
                    <tr key={`${record.id}-detail`} className="ledger-detail">
                      <td colSpan={8}>
                        <dl className="ledger-detail-inner">
                          <div>
                            <dt>When</dt>
                            <dd className="figure">{formatClock(record.at)}</dd>
                          </div>
                          <div>
                            <dt>Key</dt>
                            <dd>{record.key_label ?? "—"}</dd>
                          </div>
                          <div>
                            <dt>Ratio</dt>
                            <dd className="figure">{formatRatio(record.ratio)}</dd>
                          </div>
                          <div>
                            <dt>Cap</dt>
                            <dd className="figure">{formatInt(record.cap)}</dd>
                          </div>
                          <div>
                            <dt>Upstream</dt>
                            <dd className="figure">{formatMillis(record.upstream_ms)}</dd>
                          </div>
                          <div>
                            <dt>Total</dt>
                            <dd className="figure">{formatMillis(record.total_ms)}</dd>
                          </div>
                          <div>
                            <dt>Finish</dt>
                            <dd>{record.finish_reason ?? "—"}</dd>
                          </div>
                          <div>
                            <dt>Stream</dt>
                            <dd>{record.stream ? "yes" : "no"}</dd>
                          </div>
                          <div>
                            <dt>Client</dt>
                            <dd>{record.client ?? "—"}</dd>
                          </div>
                          <div>
                            <dt>Conversation</dt>
                            <dd>{record.conv_id ?? "—"}</dd>
                          </div>
                          <div>
                            <dt>Guard</dt>
                            <dd className="figure">
                              {record.restored} restored · {record.trimmed} trimmed ·{" "}
                              {record.truncated} truncated
                            </dd>
                          </div>
                          <div>
                            <dt>Request</dt>
                            <dd>{record.id.slice(0, 12)}</dd>
                          </div>
                          {record.error ? <dd className="ledger-error">{record.error}</dd> : null}
                        </dl>
                      </td>
                    </tr>
                  ) : null,
                ];
              })}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
