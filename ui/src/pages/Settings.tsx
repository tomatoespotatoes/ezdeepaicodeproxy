/**
 * Settings: the four values that change behaviour, and the way out.
 *
 * Nothing here is applied optimistically. The listener change is the only one
 * that can fail in a way you would notice — the old socket keeps serving until
 * the new bind succeeds, and the toast says which happened.
 */

import { useEffect, useState } from "react";
import { api, type Settings, type Status } from "../api";
import { Card, Field, KV, Pill } from "../components";
import { formatInt } from "../format";
import { useResource } from "../hooks";
import { invokeDesktop, isDesktop } from "../desktop";

type Props = {
  status: Status | null;
  push: (text: string, tone?: "ok" | "error") => void;
  after: (label: string, action: () => Promise<unknown>, tone?: "ok" | "error") => Promise<void>;
};

/**
 * Walk this window to the socket that now answers.
 *
 * The page was served from the old port, so the gateway cannot redirect it: by
 * the time the redirect would be sent, the old listener is gone. The new socket
 * is already accepting when the move returns, so one navigation is enough.
 */
function follow(baseUrl: string) {
  const target = new URL(baseUrl);
  // 0.0.0.0 means every interface; a local window reaches it as loopback.
  if (target.hostname === "0.0.0.0" || target.hostname === "[::]" || target.hostname === "::") {
    target.hostname = "127.0.0.1";
  }
  window.setTimeout(() => window.location.replace(`${target.origin}/`), 300);
}

export function SettingsPage({ status, push, after }: Props) {
  const settings = useResource<Settings>(() => api.settings(), 15000);
  const [host, setHost] = useState("");
  const [port, setPort] = useState("");
  const [contextCap, setContextCap] = useState("");
  const [outputCap, setOutputCap] = useState("");
  const [memoryTurns, setMemoryTurns] = useState("");
  const [memorySessions, setMemorySessions] = useState("");
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    if (!status || !settings.data || loaded) return;
    const [hostPart, portPart] = status.base_url.replace(/^http:\/\//, "").split(":");
    setHost(hostPart ?? "");
    setPort(portPart ?? "");
    setContextCap(String(status.caps.context));
    setOutputCap(String(status.caps.output));
    setMemoryTurns(String(status.guard.memory_turns));
    setMemorySessions(String(status.guard.memory_sessions));
    setLoaded(true);
  }, [status, settings.data, loaded]);

  useEffect(() => {
    if (!isDesktop) return;
    void invokeDesktop<boolean>("autostart_get").then((value) => {
      if (typeof value === "boolean") setAutostart(value);
    });
  }, []);

  const digits = (value: string) => value.replace(/[^0-9]/g, "");

  const saveGuard = () => {
    const context = contextCap.trim() === "" ? null : Number(contextCap);
    const output = outputCap.trim() === "" ? null : Number(outputCap);
    const turns = memoryTurns.trim() === "" ? null : Number(memoryTurns);
    const sessions = memorySessions.trim() === "" ? null : Number(memorySessions);

    if (context === null || !Number.isInteger(context) || (context !== 0 && context < 2048)) {
      push("Context cap must be 0 (off) or at least 2 048 tokens", "error");
      return;
    }
    if (output === null || !Number.isInteger(output) || (output !== 0 && output < 256)) {
      push("Output cap must be 0 (off) or at least 256 tokens", "error");
      return;
    }
    if (turns === null || !Number.isInteger(turns) || turns < 8) {
      push("Memory turns must be at least 8", "error");
      return;
    }
    if (sessions === null || !Number.isInteger(sessions) || sessions < 1) {
      push("Memory sessions must be at least 1", "error");
      return;
    }

    void after("Guard settings saved", () =>
      api.patchSettings({
        context_cap: context,
        output_cap: output,
        memory_turns: turns,
        memory_sessions: sessions,
      }),
    );
  };

  const live = status?.base_url.replace(/^https?:\/\//, "") ?? "";
  const requested = `${host.trim()}:${port}`;
  const sameAddress = live !== "" && requested === live;

  const applyListener = () => {
    const parsed = Number(port);
    if (!host.trim() || !Number.isInteger(parsed) || parsed < 1 || parsed > 65535) {
      push("Host must be non-empty and port must be 1-65535", "error");
      return;
    }
    if (sameAddress) {
      push(`Already listening on ${live}`, "ok");
      return;
    }
    // Not routed through `after`: that reloads five resources on the socket
    // this page is about to leave, which only produces connection errors.
    void (async () => {
      try {
        const moved = await api.moveServer(host.trim(), parsed);
        push(`Moving the listener to ${host.trim()}:${parsed}`, "ok");
        follow(moved.base_url);
      } catch (cause) {
        push(cause instanceof Error ? cause.message : String(cause), "error");
      }
    })();
  };

  return (
    <div className="settings-grid">
      <div className="settings-col">
        <Card title="Listening address">
          <div className="field-row">
            <Field label="Host" value={host} onChange={setHost} width={160} />
            <Field label="Port" value={port} onChange={(value) => setPort(digits(value))} width={110} inputMode="numeric" />
            <button className="btn btn-primary" onClick={applyListener}>
              Apply
            </button>
          </div>
          <KV
            rows={[
              ["Live socket", <span className="mono">{status?.base_url ?? "not listening"}</span>],
              [
                "Gateway token",
                settings.data?.config.gateway_token_set ? (
                  <Pill tone="warn">required</Pill>
                ) : (
                  <span>not required (local only)</span>
                ),
              ],
              ["Catalog TTL", <span className="figure">{settings.data?.config.catalog_ttl_secs ?? "—"} s</span>],
            ]}
          />
          <p className="label muted" style={{ margin: 0 }}>
            A change is refused if the port is taken, so the gateway is never left down. The window
            keeps working because it talks to the same process.
          </p>
        </Card>

        <Card title="Background">
          <label className="check">
            <input
              type="checkbox"
              checked={autostart ?? false}
              disabled={!isDesktop || autostart === null}
              onChange={(event) => {
                const next = event.target.checked;
                const previous = autostart ?? false;
                setAutostart(next);
                void invokeDesktop<boolean>("autostart_set", { enabled: next }).then((value) => {
                  if (typeof value === "boolean") {
                    setAutostart(value);
                    push(value ? "Autostart enabled" : "Autostart disabled", "ok");
                  } else {
                    // The registry write never happened: put the box back where
                    // it was instead of showing a setting that is not in effect.
                    setAutostart(previous);
                    push("Could not change autostart — the Run entry was not written", "error");
                  }
                });
              }}
            />
            Start EzDeepAI Proxy with Windows
          </label>
          <p className="label muted" style={{ margin: 0 }}>
            {isDesktop
              ? "Starts hidden in the tray at sign-in. Closing the window hides it; the gateway keeps serving. Reopen it from the tray icon, or quit for real from there."
              : "This build runs as the EzDeepAICodeProxy Windows service, so it already starts with Windows and keeps serving with no window open. Manage it with services.msc, `Restart-Service EzDeepAICodeProxy`, or release\\uninstall.ps1."}
          </p>
        </Card>
      </div>

      <div className="settings-col">
        <Card title="Context guard">
          <div className="field-grid">
            <Field label="Context cap" value={contextCap} onChange={(v) => setContextCap(digits(v))} inputMode="numeric" />
            <Field label="Output cap" value={outputCap} onChange={(v) => setOutputCap(digits(v))} inputMode="numeric" />
            <Field label="Memory turns" value={memoryTurns} onChange={(v) => setMemoryTurns(digits(v))} inputMode="numeric" />
            <Field label="Memory sessions" value={memorySessions} onChange={(v) => setMemorySessions(digits(v))} inputMode="numeric" />
          </div>
          <div className="row" style={{ gap: 12 }}>
            <button className="btn btn-primary" onClick={saveGuard}>
              Save
            </button>
            <span className="label muted">
              config file: <span className="figure">{formatInt(status?.caps.config_context)}</span> /{" "}
              <span className="figure">{formatInt(status?.caps.config_output)}</span>
            </span>
          </div>
          <p className="label muted" style={{ margin: 0 }}>
            0 disables the cap. A change is written to the store and outlives a restart. Minimums are
            2 048 for context, 256 for output, 8 turns and 1 session.
          </p>
        </Card>

        <Card title="Data and control">
          <KV
            rows={[
              ["Store", <span className="mono wrap">{settings.data?.config.data_dir ?? "—"}</span>],
              ["Version", <span className="figure">{status?.version ?? "—"}</span>],
              ["Lane", <span className="mono">{status?.origin ?? "—"}</span>],
              [
                "Trimmed",
                <span className="figure">
                  {formatInt(status?.stats.trimmed)} tokens · {formatInt(status?.stats.stored_messages)} stored messages
                </span>,
              ],
            ]}
          />
          <div className="row">
            <button
              className="btn"
              onClick={() => {
                if (!isDesktop) {
                  push("Open the desktop app to reach the data folder", "error");
                  return;
                }
                void invokeDesktop<boolean>("open_data_dir").then((value) => {
                  if (value === true) push("Opened the data folder", "ok");
                  else push("Could not open the data folder", "error");
                });
              }}
            >
              Open data folder
            </button>
            <button
              className="btn btn-danger"
              onClick={() => {
                if (!isDesktop) {
                  push("Quit is only available in the desktop app", "error");
                  return;
                }
                void invokeDesktop<boolean>("quit_app").then((value) => {
                  // The process normally exits before this resolves; a null
                  // means the bridge refused the call.
                  if (value !== true) push("Could not quit — use Quit in the tray menu", "error");
                });
              }}
            >
              Quit EzDeepAI Proxy
            </button>
          </div>
        </Card>
      </div>
    </div>
  );
}
