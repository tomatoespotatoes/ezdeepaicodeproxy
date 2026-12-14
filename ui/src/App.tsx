/**
 * Window shell: navigation, page header, status bar, and the polling that
 * feeds all six pages. Pages read the same two resources, so nothing can
 * disagree about what the gateway is doing.
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import { api, subscribeEvents, type GatewayEvent, type Status } from "./api";
import { LiveDot, Pill, Toasts } from "./components";
import { SECTION_ICON } from "./icons";
import { useResource, useToasts } from "./hooks";
import { formatBalance, formatCompact, formatInt, formatUptime } from "./format";
import { isDesktop, invokeDesktop } from "./desktop";
import { Overview } from "./pages/Overview";
import { ChatPage } from "./pages/Chat";
import { ModelsPage } from "./pages/Models";
import { KeysPage } from "./pages/Keys";
import { TrafficPage } from "./pages/Traffic";
import { SessionsPage } from "./pages/Sessions";
import { SettingsPage } from "./pages/Settings";

export type Tab = "overview" | "chat" | "models" | "keys" | "traffic" | "sessions" | "settings";

const TABS: { id: Tab; title: string; hint: string }[] = [
  { id: "overview", title: "Overview", hint: "Lane, accounts, and what just happened" },
  { id: "chat", title: "Chat", hint: "Talk to a served model from this window" },
  { id: "models", title: "Models", hint: "What this gateway is willing to serve" },
  { id: "keys", title: "Keys", hint: "Credentials and Theos balance" },
  { id: "traffic", title: "Traffic", hint: "Every request, with the guard's decision" },
  { id: "sessions", title: "Sessions", hint: "Transcripts the gateway replays" },
  { id: "settings", title: "Settings", hint: "Port, ceilings, background behaviour" },
];

export function App() {
  const [tab, setTab] = useState<Tab>("overview");
  const { toasts, push, dismiss } = useToasts();

  const status = useResource<Status>(() => api.status(), 2000);
  const requests = useResource(() => api.requests(200, 0), 4000);
  const keys = useResource(() => api.keys(), 8000);
  const models = useResource(() => api.models(), 15000);
  const conversations = useResource(() => api.conversations(), 10000);

  const [events, setEvents] = useState<GatewayEvent[]>([]);
  useEffect(() => {
    const stop = subscribeEvents((event) =>
      setEvents((list) => [event, ...list].slice(0, 40)),
    );
    return stop;
  }, []);

  // Any mutation lands here: reload everything, then report one line.
  const after = useCallback(
    async (label: string, action: () => Promise<unknown>, tone: "ok" | "error" = "ok") => {
      try {
        await action();
        push(label, tone);
      } catch (cause) {
        push(cause instanceof Error ? cause.message : String(cause), "error");
      }
      status.reload();
      requests.reload();
      keys.reload();
      models.reload();
      conversations.reload();
    },
    [push, status, requests, keys, models, conversations],
  );

  const refreshAll = useCallback(() => {
    void after("Refreshed", async () => {
      await api.refreshCatalog();
    });
  }, [after]);

  // Chat writes through the same lane as any client. These reloads are silent:
  // they update Traffic and Sessions behind the page, not a toast per turn.
  const onActivity = useCallback(() => {
    status.reload();
    requests.reload();
    conversations.reload();
  }, [status, requests, conversations]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const index = Number(event.key);
      if (index >= 1 && index <= TABS.length) setTab(TABS[index - 1].id);
      if (event.key === "r") refreshAll();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [refreshAll]);

  const data = status.data;
  const served = models.data ? models.data.rows.filter((row) => row.exposed).length : null;
  const hidden = models.data ? models.data.rows.length - (served ?? 0) : null;
  const active = TABS.find((entry) => entry.id === tab) ?? TABS[0];
  const balance = data?.keys.find((key) => key.balance)?.balance ?? null;
  // Two failed polls in a row is four seconds of silence at this cadence: a
  // lost gateway, not a blip. The numbers on screen are then the last ones it
  // sent, and the window says so instead of showing frozen figures as current.
  const offline = status.failures >= 2;

  const body = useMemo(() => {
    switch (tab) {
      case "overview":
        return (
          <Overview
            status={data}
            loading={status.loading}
            requests={requests.data?.rows ?? null}
            keys={keys.data?.rows ?? null}
            events={events}
            onNavigate={setTab}
            onRefresh={refreshAll}
            after={after}
          />
        );
      case "chat":
        return (
          <ChatPage
            models={models.data?.rows ?? null}
            loading={models.loading}
            offline={offline}
            onOpenModels={() => setTab("models")}
            push={push}
            onActivity={onActivity}
          />
        );
      case "models":
        return (
          <ModelsPage
            rows={models.data?.rows ?? null}
            error={models.data?.error ?? null}
            fetchedAt={models.data?.fetched_at ?? null}
            loading={models.loading}
            after={after}
          />
        );
      case "keys":
        return (
          <KeysPage
            rows={keys.data?.rows ?? null}
            loading={keys.loading}
            totals={data?.stats ?? null}
            after={after}
          />
        );
      case "traffic":
        return (
          <TrafficPage
            rows={requests.data?.rows ?? null}
            stats={data?.stats ?? null}
            loading={requests.loading}
          />
        );
      case "sessions":
        return (
          <SessionsPage
            rows={conversations.data?.rows ?? null}
            loading={conversations.loading}
            after={after}
          />
        );
      case "settings":
        return (
          <SettingsPage status={data} push={push} after={after} />
        );
    }
  }, [tab, data, served, hidden, status.loading, requests, keys, models, conversations, events, refreshAll, after, push, offline, onActivity]);

  return (
    <div className="app">
      <nav className="nav" aria-label="Sections">
        <div className="brand">
          <BrandMark />
          <div>
            <div className="brand-name">EzDeepAI Proxy</div>
            <div className="brand-version">v{data?.version ?? "0.1.0"}</div>
          </div>
        </div>

        {TABS.map((entry) => (
          <button
            key={entry.id}
            className="nav-item"
            aria-current={tab === entry.id ? "page" : undefined}
            onClick={() => setTab(entry.id)}
          >
            <span className="nav-glyph" aria-hidden="true">
              <SectionIcon id={entry.id} />
            </span>
            <span>{entry.title}</span>
            {entry.id === "models" && served !== null ? (
              <span className="nav-count">{served}</span>
            ) : null}
            {entry.id === "traffic" && data ? (
              <span className="nav-count">{formatCompact(data.stats.requests)}</span>
            ) : null}
          </button>
        ))}

        <div className="nav-sep" />

        <div className="nav-fact">
          <span className="caps">Serving</span>
          <div className="row" style={{ alignItems: "baseline", gap: 6, justifyContent: "flex-start" }}>
            <span className="metric" style={{ fontSize: 22 }}>
              {served ?? "—"}
            </span>
            <span className="label muted">
              of <span className="figure">{data?.catalog.models ?? "—"}</span>
            </span>
          </div>
          <span className="label muted">
            {hidden ? (
              <>
                <span className="figure">{hidden}</span> disabled
              </>
            ) : (
              "every model is on"
            )}
          </span>
        </div>

        <div className="nav-fact">
          <span className="caps">Endpoint</span>
          <div className="live-line">
            <LiveDot on={Boolean(data) && !offline} />
            <span className="mono" style={{ fontSize: 12 }}>
              {data?.base_url?.replace("http://", "") ?? "not listening"}
            </span>
          </div>
          {data ? (
            <button
              className="btn btn-ghost btn-sm"
              onClick={() => {
                void navigator.clipboard?.writeText(`${data.base_url}/v1`);
                push("Base URL copied", "ok");
              }}
            >
              Copy base URL
            </button>
          ) : null}
        </div>

        <div className="nav-foot">
          {isDesktop ? "Closing hides this window" : "Serves the UI and the gateway"}
        </div>
      </nav>

      <main className="main">
        <header className="topbar">
          <div className="topbar-titles">
            <h1>{active.title}</h1>
            <span className="topbar-sub">{active.hint}</span>
          </div>
          <div className="topbar-right">
            {data &&
            (data.caps.context !== data.caps.config_context ||
              data.caps.output !== data.caps.config_output) ? (
              <button
                className="pill pill-warn topbar-override"
                title="The running limits differ from the config file. Review them in Settings."
                onClick={() => setTab("settings")}
              >
                custom caps
              </button>
            ) : null}
            <button className="btn" onClick={refreshAll} title="Refresh the catalog and every page">
              <span aria-hidden="true">↻</span>
              <span>Refresh</span>
            </button>
            <BalanceChip balance={balance} />
            <div className="live-line">
              <LiveDot on={!offline} tone={offline ? "danger" : "ok"} />
              <span className="muted live-word">{offline ? "offline" : "serving"}</span>
            </div>
          </div>
        </header>

        {offline ? (
          <div style={{ padding: "12px 32px 0" }}>
            <Pill tone="danger" dot>
              {status.error ?? "the gateway is not answering"} — everything below is the last
              thing it sent
            </Pill>
          </div>
        ) : null}

        <div className={`page page-${tab}`} key={tab}>
          <div className="page-enter">{body}</div>
        </div>
      </main>

      <footer className="statusbar">
        <span className="status-caps">
          Context <span className="figure">{formatInt(data?.caps.context)}</span> tokens · Output{" "}
          <span className="figure">{formatInt(data?.caps.output)}</span> · Memory{" "}
          <span className="figure">{data?.guard.memory_turns ?? "—"}</span> turns /{" "}
          <span className="figure">{data?.guard.memory_sessions ?? "—"}</span> sessions · Estimates{" "}
          {data?.guard.estimator ?? "—"}
        </span>
        <span>
          <span className="figure">{formatInt(data?.stats.trimmed)}</span> tokens trimmed ·{" "}
          <span className="figure">{formatInt(data?.stats.requests ?? 0)}</span>{" "}
          {(data?.stats.requests ?? 0) === 1 ? "request" : "requests"} · up{" "}
          <span className="figure">{formatUptime(data?.uptime_secs)}</span>
        </span>
      </footer>

      <Toasts toasts={toasts} dismiss={dismiss} />
    </div>
  );
}

function BalanceChip({ balance }: { balance: string | null }) {
  return (
    <div className="balance-chip" title="Theos balance">
      <span className="balance-line">
        <span className="balance-label">Theos</span>
        <span className="balance-value">{formatBalance(balance)}</span>
      </span>
    </div>
  );
}

function SectionIcon({ id }: { id: Tab }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width="18"
      height="18"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {SECTION_ICON[id]?.map((path) => (
        <path key={path} d={path} />
      ))}
    </svg>
  );
}

function BrandMark() {
  // One fixed dark palette, so only the white artwork is used. Both variants
  // are pre-scaled to 64px so the shell never loads the 440 KB source SVG for
  // a 30px mark.
  return (
    <span className="brand-mark" aria-hidden="true">
      <img className="brand-on-dark" src="/brand/brand-white-64.png" alt="" width={30} height={30} />
      <img className="brand-on-light" src="/brand/brand-black-64.png" alt="" width={30} height={30} />
    </span>
  );
}

export { invokeDesktop };
