/** Desktop bridge. Absent when the same UI is opened in a browser. */

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke: Invoke };
  }
}

export const isDesktop = typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);

export async function invokeDesktop<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  const bridge = window.__TAURI_INTERNALS__;
  if (!bridge) return null;
  try {
    return (await bridge.invoke(cmd, args)) as T;
  } catch (cause) {
    console.warn(`desktop command ${cmd} failed:`, cause);
    return null;
  }
}
