# DeepAI-Proxy

A local gateway that speaks the OpenAI and Anthropic wire formats, plus a native
window that shows exactly what it is doing. One process, one port, one store.

```
client ──▶ /v1/chat/completions ──┐
client ──▶ /v1/messages ──────────┼─▶ context guard ─▶ DeepAI Code lane
window ──▶ /api/* (same origin) ──┘        │
                                           └─▶ SQLite (keys, transcripts, requests)
```

## Shape of the repository

| Path | What it is | Built with |
| --- | --- | --- |
| `src/` | the gateway library and a gateway-only binary | Rust 2021 |
| `src-tauri/` | the desktop shell: window, tray, autostart | Tauri 2 |
| `ui/` | the control room | React 19 + Vite + TypeScript |
| `ui/tools/` | screenshot, layout audit, adjacency audit, page timing | Puppeteer |

The window is a WebView pointed at the gateway's own origin, so the UI and the
API share an address: no CORS, no IPC serialisation layer, and the same UI opens
in a browser if you visit `http://127.0.0.1:8788/`.

The old egui window is still in `src/ui/` behind the default Cargo feature
`egui-ui`. It is not used by the desktop shell, which depends on the gateway
with `default-features = false`.

## Build

```cmd
cd ui && npm install && npm run build        :: produces ui/dist
build.cmd build --release                     :: deeplane.exe (gateway + egui, optional)
cd src-tauri && ..\build.cmd build --release  :: DeepAI-Proxy.exe (shipping app)
```

`build.cmd` is a wrapper, not a build system: this machine has no MSVC, so Rust
runs on the GNU target and the wrapper puts a mingw-w64 binutils on `PATH` for
`dlltool`/`as` and for the C compiler `rusqlite` needs.

The UI is embedded into the binary with `rust-embed`, so the shipped executable
serves its own control room. A `ui/dist` directory on disk wins when present,
which is what makes `npm run dev` work against a running gateway.

## Run

```cmd
DeepAI-Proxy.exe              :: window + gateway
DeepAI-Proxy.exe --minimized  :: start hidden in the tray (what autostart uses)
```

The gateway-only binary is `deeplane` from the root crate; it takes `--headless`
and the other CLI flags. The desktop shell does not: it always owns a window,
and `--minimized` is the only flag it reads.

Closing the window hides it; the gateway keeps serving. The tray icon reopens
the window, copies the OpenAI base URL, refreshes the catalog, or quits for real.
Start-with-Windows is a per-user `HKCU\...\Run` value, written from Settings.

The store lives in `%LOCALAPPDATA%\DeepAI-Proxy\deepai-proxy.sqlite3`, not next
to the executable, so a shortcut, the Start menu and autostart all find the same
database. `DEEPLANE_DATA_DIR` and a `deeplane.toml` both override it.

## Endpoints

| Path | Purpose |
| --- | --- |
| `POST /v1/chat/completions` | OpenAI chat, streaming and not |
| `POST /v1/messages` | Anthropic messages |
| `POST /v1/messages/count_tokens` | Anthropic token accounting |
| `GET /v1/models`, `/v1/models/{id}` | served models only — disabled means unreachable by name |
| `GET /healthz` | liveness plus the live caps |
| `GET /api/*` | the same data the window shows |
| `GET /api/events` | server-sent events for the Live panel |
| `*  /deepai_code/{*rest}` | verbatim passthrough to the lane |
| `GET /icons.html` | the 110-icon gallery, with numbers, for remapping |

## Appearance

One fixed design: the Midnight palette and Bricolage Grotesque, bundled locally
in `ui/public/fonts/` so the window works offline. Page titles are bold,
card titles are the same family at normal weight, and body text is the same
face one step smaller. Figures, ids and masks stay on Cascadia Mono.

| Role | Face | Weight |
| --- | --- | --- |
| Page titles (`h1`) | Bricolage Grotesque | 700 |
| Card + section titles (`h2`, `.card-heading`) | Bricolage Grotesque | 500 |
| Body, labels, controls | Bricolage Grotesque | 400 |
| Numbers, ids, masks | Cascadia Mono | 400 |

Tokens live in `ui/src/styles/tokens.css`; a component may only use them.

Colour carries meaning: one accent for interaction, five state hues, and a
neutral ramp tinted toward the theme's world. Body text stays neutral in every
theme, and the accent is only used on things you can act on or read as a figure.

## Icons

Section marks are inline SVG paths in `ui/src/icons.ts`. They inherit the rail's
text colour, so each section gets one coherent stroke icon instead of a picture
chosen by dominant colour. `ui/public/icons/px/` and `/icons.html` still hold the
old 110-item pixel set for reference; the app no longer loads them.

## Verification

```cmd
cd ui && npm run shot  -- http://127.0.0.1:8788/ out.png midnight blue 1440 900
cd ui && node tools/audit.mjs  http://127.0.0.1:8788/   :: overlaps, clipping, errors
cd ui && node tools/gaps.mjs   http://127.0.0.1:8788/   :: siblings closer than 6 px
cd ui && node tools/perf.mjs   http://127.0.0.1:8788/   :: navigation timing
```

`shoot.mjs` fails with a non-zero exit when the page logs an error or a request
fails, so a pretty screenshot cannot pass as a working UI.
