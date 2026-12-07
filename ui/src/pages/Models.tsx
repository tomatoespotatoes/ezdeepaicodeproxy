/**
 * Models: the allowlist.
 *
 * A disabled model is unreachable by name, so this page is a permission
 * surface, not a preference. The header states that in one line and the table
 * shows claimed versus delivered context, because the gap is the whole reason
 * the guard exists.
 */

import { useMemo, useState } from "react";
import { api, type ModelRow } from "../api";
import { Card, Empty, Field, Pill, Segmented, Skeleton } from "../components";
import { formatAge, formatInt } from "../format";

type Filter = "all" | "free" | "theos";

type Props = {
  rows: ModelRow[] | null;
  error: string | null;
  fetchedAt: number | null;
  loading: boolean;
  after: (label: string, action: () => Promise<unknown>, tone?: "ok" | "error") => Promise<void>;
};

export function ModelsPage({ rows, error, fetchedAt, loading, after }: Props) {
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<Filter>("all");

  const visible = useMemo(() => {
    if (!rows) return [];
    const needle = search.trim().toLowerCase();
    return rows.filter((row) => {
      if (filter === "free" && !row.free) return false;
      if (filter === "theos" && row.free) return false;
      if (!needle) return true;
      return row.id.toLowerCase().includes(needle) || row.name.toLowerCase().includes(needle);
    });
  }, [rows, search, filter]);

  const served = rows?.filter((row) => row.exposed).length ?? 0;
  const now = Date.now() / 1000;

  return (
    <>
      <Card>
        <div className="row-between" style={{ flexWrap: "wrap" }}>
          <div className="row" style={{ gap: 12, flexWrap: "wrap" }}>
            <Field
              value={search}
              onChange={setSearch}
              placeholder="filter by id or name"
              width={240}
              ariaLabel="Search models"
            />
            <Segmented
              ariaLabel="Tier filter"
              value={filter}
              onChange={setFilter}
              options={[
                { value: "all", label: "All" },
                { value: "free", label: "Free" },
                { value: "theos", label: "Theos" },
              ]}
            />
            <span className="label muted">
              {rows ? `${served} of ${rows.length} enabled` : "loading"}
              {fetchedAt ? ` · catalog ${formatAge(now - fetchedAt)}` : ""}
            </span>
          </div>
          <div className="row">
            <button
              className="btn btn-sm"
              onClick={() => void after("Enabled all free models", () => api.setTier("free", true))}
            >
              Enable all free
            </button>
            <button
              className="btn btn-sm"
              onClick={() => void after("Disabled all theos models", () => api.setTier("theos", false))}
            >
              Disable all theos
            </button>
          </div>
        </div>
        <p className="label muted" style={{ margin: 0 }}>
          A disabled model is unreachable, even by name. Enabling a theos model spends the account
          balance shown in the top bar.
        </p>
      </Card>

      {error ? (
        <Card title="Catalog error">
          <p className="label wrap" style={{ color: "var(--danger)", margin: 0 }}>
            {error}
          </p>
        </Card>
      ) : null}

      {rows === null && loading ? (
        <Card>
          <Skeleton rows={6} />
        </Card>
      ) : visible.length === 0 ? (
        <Empty title="No model matches" hint="Clear the filter, or refresh the catalog." />
      ) : (
        <div className="table-wrap">
          <table className="data">
            <thead>
              <tr>
                <th scope="col" aria-label="Enabled" />
                <th scope="col">Model</th>
                <th scope="col">Tier</th>
                <th scope="col" className="right">Context claimed → served</th>
                <th scope="col" className="right col-output">Output claimed → served</th>
                <th scope="col" className="col-optional">Input</th>
                <th scope="col" className="col-optional">Flags</th>
                <th scope="col" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {visible.map((row) => (
                <tr key={row.id}>
                  <td>
                    <label className="check" title="Enable or disable this model">
                      <input
                        type="checkbox"
                        checked={row.exposed}
                        onChange={(event) =>
                          void after(
                            `${row.id} ${event.target.checked ? "enabled" : "disabled"}`,
                            () => api.setModel(row.id, event.target.checked),
                          )
                        }
                      />
                      <span className="sr-only">Enable {row.id}</span>
                    </label>
                  </td>
                  <td>
                    <div className="model-cell">
                      <span className="mono" style={{ color: "var(--text)" }}>
                        {row.id}
                      </span>
                      <span className="model-name">{row.name}</span>
                    </div>
                  </td>
                  <td>
                    {row.free ? <Pill tone="ok">free</Pill> : <Pill tone="warn">theos</Pill>}
                  </td>
                  <td className="right figure">
                    <span className="muted">{formatInt(row.claimed_context)}</span>
                    <span className="muted"> → </span>
                    <span style={{ color: "var(--text)" }}>{formatInt(row.delivered_context)}</span>
                  </td>
                  <td className="right figure col-output">
                    <span className="muted">{formatInt(row.claimed_output)}</span>
                    <span className="muted"> → </span>
                    <span style={{ color: "var(--text)" }}>{formatInt(row.delivered_output)}</span>
                  </td>
                  <td className="mono muted col-optional">{row.input.join(", ")}</td>
                  <td className="col-optional">
                    <div className="row" style={{ gap: 8 }}>
                      {row.reasoning ? <span className="flag">reasoning</span> : null}
                      {row.premier ? <span className="flag">premier</span> : null}
                    </div>
                  </td>
                  <td>
                    <button
                      className="btn btn-ghost btn-sm row-action"
                      title="Return this model to its tier default"
                      onClick={() =>
                        void after(`${row.id} back to tier default`, () => api.setModel(row.id, null))
                      }
                    >
                      reset
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
