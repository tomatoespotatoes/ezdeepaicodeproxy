<p align="center">
  <img src="docs/banner.png" width="720" alt="DeepAI-Proxy" />
</p>

<p align="center">
<b># DeepAI Code Proxy</b>
</p>
<p align="center">
  <b>A local port that speaks both wire formats — and tells you what it did to your prompt</b>
</p>
<p align="center">
  OpenAI and Anthropic clients talk to <code>127.0.0.1:8788</code>. The gateway translates, guards the
  context, stores the transcript, and shows every request in a native window.
</p>

<div align="center">

  <img src="https://img.shields.io/badge/Status-Working-6AA5FF?style=for-the-badge&labelColor=0A1432" alt="Status" />
  <img src="https://img.shields.io/badge/Stack-Rust%20%7C%20Tauri%202%20%7C%20React%2019-6AA5FF?style=for-the-badge&labelColor=0A1432" alt="Stack" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2B%20x64-6AA5FF?style=for-the-badge&labelColor=0A1432" alt="Platform" />

</div>

<p align="center">
  <sub>A fork of <a href="https://github.com/wildechoes11-ops/deepai-code-reverse">deepai-code-reverse</a> · README layout forked from <a href="https://github.com/Bonevane/Bridge#readme">Bridge</a></sub>
</p>

<br>

## <img src="https://api.iconify.design/lucide/telescope.svg?color=%236AA5FF" width="20" height="20">&nbsp; The Problem

Pointing an SDK at a hosted model should be one line. In practice something in the middle always knows more than it says.

<table width="100%">
  <tr>
    <td width="33%" valign="top" align="center">
      <br>
      <h3 align="center"><img src="https://api.iconify.design/lucide/shuffle.svg?color=%236AA5FF" width="18" height="18">&nbsp; Two dialects</h3>
      <p align="center">Clients speak OpenAI or Anthropic. The backend speaks neither, so something has to translate — and most tools make you pick a side.</p>
      <br>
    </td>
    <td width="33%" valign="top" align="center">
      <br>
      <h3 align="center"><img src="https://api.iconify.design/lucide/scissors.svg?color=%236AA5FF" width="18" height="18">&nbsp; The cut you never see</h3>
      <p align="center">The catalog advertises 320 000 tokens, then the lane starts dropping the front of a prompt past about 43 500. You find out from a worse answer, not from a number.</p>
      <br>
    </td>
    <td width="33%" valign="top" align="center">
      <br>
      <h3 align="center"><img src="https://api.iconify.design/lucide/file-question.svg?color=%236AA5FF" width="18" height="18">&nbsp; No paper trail</h3>
      <p align="center">Which key paid, what the prompt really cost, whether it streamed or failed mid-flight — usually gone the moment the process exits.</p>
      <br>
    </td>
  </tr>
</table>

<br>

## <img src="https://api.iconify.design/lucide/cpu.svg?color=%236AA5FF" width="20" height="20">&nbsp; The Solution

DeepAI-Proxy treats it as a **translation and accounting problem**. One Rust process binds a loopback port, accepts both wire formats, applies a context guard before anything leaves the machine, and writes down what happened. The window is not a wrapper around a log file: it reads the same `/api` the gateway serves, so the UI and the API can never disagree.

### How it works
<p align="center">
  <img src="docs/architecture.svg" width="100%" alt="Request path: clients, gateway, lane" />
</p>

1. **Translate.** `/v1/chat/completions` and `/v1/messages` both land in the same router, streaming or not. `count_tokens` answers Anthropic's accounting call without touching the lane.
2. **Gate the model.** The catalog is pulled from the lane and refreshed on demand. A model you disabled is unknown by name, so a client cannot reach it by guessing.
3. **Guard the context.** The prompt is measured with a BPE tokenizer and trimmed to the context cap (40 000 by default) before it is sent. Every trim is counted and shown, which is the difference between a shorter answer and a mystery.
4. **Send and account.** The guarded prompt goes to the DeepAI Code lane; the response comes back as JSON or SSE, is translated to the caller's dialect, and the request row records model, estimated versus actual tokens, guard action and latency.
5. **Remember.** The transcript is stored in SQLite. When a client sends only the tail of a conversation, the gateway recognises it by fingerprint and replays the stored turns, so a stateless caller and a stateful model stay in step.

<br>

## <img src="https://api.iconify.design/lucide/layout-dashboard.svg?color=%236AA5FF" width="20" height="20">&nbsp; The Control Room

Six pages, one window, no hidden state. The same UI opens in a browser at the live address while the app is running.

| Page | What it answers |
| :--- | :--- |
| **Overview** | Requests, tokens and trims at a glance; lane health; the live event feed |
| **Models** | What the catalog offers, what this gateway will serve, and the per-model switches |
| **Keys** | Which key is stored, whether the lane accepts it, and the balance it still holds |
| **Traffic** | Every request: route, model, estimated → actual tokens, guard action, latency |
| **Sessions** | Stored conversations and their turns, replayable and deletable |
| **Settings** | Listening address, context and output caps, memory limits, autostart, the way out |

The window owns a tray icon and hides on close; the gateway keeps serving. Start-with-Windows is a per-user `HKCU\...\Run` value written from Settings, and it starts hidden in the tray.

<br>

## <img src="https://api.iconify.design/lucide/shield-check.svg?color=%236AA5FF" width="20" height="20">&nbsp; Security Model

| **When** | **What's reachable** |
| :--- | :--- |
| **By default** | Binds `127.0.0.1:8788` only. Nothing listens on another interface, and the port walks forward if the configured one is taken. |
| **Gateway token** | Off by default. Set `DEEPLANE_GATEWAY_TOKEN` and every `/v1` and `/api` call needs it — as `Authorization: Bearer`, `x-api-key`, `api-key`, `x-gateway-token`, or an `api_key` query parameter. Comparison is constant-time. |
| **Without a token** | Anything that can reach the port can use it. CORS is permissive by design so the window and a browser tab share one origin; that also means a web page able to reach localhost is not stopped by the browser. Set a token if that matters on your machine. |
| **Your API key** | Stored in the SQLite file in plaintext, under your user profile, protected by NTFS permissions — not encrypted by the app. Treat that file as a secret. |
| **Transcripts** | Stored locally in the same database. Sessions can be deleted from the window; deleting the file removes everything. |
| **Outbound** | Only to the configured lane (`https://api.deepai.org`). The window loads no external assets: fonts and icons are bundled. |
| **Passthrough** | `/deepai_code/{*rest}` forwards verbatim with the stored key. It is there for endpoints the translator does not cover, and it sees the same token gate. |

<br>

## <img src="https://api.iconify.design/lucide/layers.svg?color=%236AA5FF" width="20" height="20">&nbsp; Tech Stack

A Rust gateway with no protocol libraries: both wire formats, the tokenizer, the guard and the store are written here. The desktop shell is Tauri 2, and the control room is hand-written CSS on top of React.

| **Component** | **Technology** | **Description** |
| :--- | :--- | :--- |
| **Gateway** | <img src="https://skillicons.dev/icons?i=rust" valign="middle" /> | Axum on Tokio. Both wire formats, SSE relay, context guard, request log, SSE event stream. |
| **Desktop shell** | <img src="https://skillicons.dev/icons?i=rust,tauri" valign="middle" /> | Tauri 2: one WebView on the gateway origin, tray menu, hide-on-close, autostart, `--minimized`. |
| **Control room** | <img src="https://skillicons.dev/icons?i=react,typescript,vite" valign="middle" /> | React 19 and TypeScript, plain CSS tokens. No UI kit, no external fonts at runtime. |
| **Store** | <img src="https://skillicons.dev/icons?i=sqlite" valign="middle" /> | SQLite through `rusqlite` (bundled): keys, conversations, messages, requests, model stats. |
| **Type** | <img src="https://api.iconify.design/lucide/type.svg?color=%236AA5FF" width="30" valign="middle" /> | Bricolage Grotesque, bundled locally; Cascadia Mono for figures and ids. |

<br>

## <img src="https://api.iconify.design/lucide/images.svg?color=%236AA5FF" width="20" height="20">&nbsp; Visuals

| Overview | Models |
| :---: | :---: |
| <img src="docs/screenshots/overview.png" width="100%" /> | <img src="docs/screenshots/models.png" width="100%" /> |
| **Traffic** | **Settings** |
| <img src="docs/screenshots/traffic.png" width="100%" /> | <img src="docs/screenshots/settings.png" width="100%" /> |

<br>

## <img src="https://api.iconify.design/lucide/rocket.svg?color=%236AA5FF" width="20" height="20">&nbsp; Getting Started

### Run a release

1. Download `DeepAI-Proxy-0.1.0-win64.zip` from the [v0.1.0 release](../../releases/tag/v0.1.0) and unzip it anywhere. The same archive sits at the root of this repository. `SHA256SUMS.txt` inside it holds the checksum of the executable.
2. Run it. It is unsigned, so Windows SmartScreen will ask once: **More info → Run anyway**. No installer, no service, no admin rights.
3. Open **Keys** and add a DeepAI API key. It is checked against the lane before it is stored, so "added" means "accepted".
4. Point a client at the address shown in the sidebar:

```bash
# OpenAI-style
export OPENAI_BASE_URL=http://127.0.0.1:8788/v1
export OPENAI_API_KEY=anything        # keep your real key in the app, not here

# Anthropic-style
export ANTHROPIC_BASE_URL=http://127.0.0.1:8788
```

The gateway needs the Microsoft Edge WebView2 runtime to draw its window. Windows 11 ships it; Windows 10 usually has it through Edge.

### Build from source

Rust 1.85+, Node 20+, and the GNU toolchain: this build targets `x86_64-pc-windows-gnu` and needs mingw-w64 on `PATH` for assembler, `dlltool` and the C compiler `rusqlite` uses.

```cmd
:: once, if mingw-w64 is missing
winget install BrechtSanders.WinLibs.POSIX.UCRT

:: the UI is embedded into the binary, so build it first
cd ui && npm install && npm run build
cd ..

:: the shipping app (window + gateway)
cd src-tauri && ..\build.cmd build --release

:: optional: the gateway binary with the old egui window
build.cmd build --release
```

`build.cmd` is a wrapper, not a build system: it finds WinLibs, puts its `bin` on `PATH`, and calls `cargo`. The result is `src-tauri\target\release\deepai-proxy.exe`, which serves its own control room and needs no files next to it.

The gateway-only `deeplane` binary from the root crate takes `--headless` and the other CLI flags. The desktop shell does not: it always owns a window, and `--minimized` is the only flag it reads.

### Check it

```cmd
cd ui
npm run shot -- http://127.0.0.1:8788/ overview.png   :: screenshot, fails on console errors
node tools/audit.mjs http://127.0.0.1:8788/          :: overlaps, clipping, console errors
node tools/gaps.mjs  http://127.0.0.1:8788/          :: siblings closer than 6 px
node tools/perf.mjs  http://127.0.0.1:8788/          :: navigation timing
```

<br>

## <img src="https://api.iconify.design/lucide/map.svg?color=%236AA5FF" width="20" height="20">&nbsp; Roadmap

- [x] **Both dialects:** `/v1/chat/completions` and `/v1/messages`, streaming and not, plus `count_tokens`
- [x] **Context guard:** BPE measurement, trim to the cap, and a count of every token removed
- [x] **Honest accounting:** estimated versus actual tokens, calibrated from what the lane reports
- [x] **Model catalog:** pulled from the lane, per-model switches, tiers, and a disabled model that is unreachable by name
- [x] **Keys:** verified against the lane before storage, with balance and a periodic re-check
- [x] **Transcripts:** stored per conversation and replayed when a client sends only a tail
- [x] **Live feed:** requests, key checks and model switches stream to the window as they happen
- [x] **Native window:** tray, hide-on-close, start-with-Windows in the tray, and the same UI in a browser
- [x] **Port discipline:** loopback by default, next free port when the configured one is taken, bind changes that refuse rather than drop the gateway
- [ ] **Installer and signing** — the release is a bare unsigned exe today
- [ ] **Auto-update** — checked against published checksums
- [ ] **Per-key routing controls** — the store keeps a priority and a cooldown per key, and the window has no way to steer either
- [ ] **Linux and macOS shells** — not attempted; the shell, the tray and the autostart path are Windows-specific today
- [ ] **A licence file** — none is chosen yet, so the default copyright applies

<br>

## <img src="https://api.iconify.design/lucide/heart-handshake.svg?color=%236AA5FF" width="20" height="20">&nbsp; Acknowledgements

- [deepai-code-reverse](https://github.com/wildechoes11-ops/deepai-code-reverse): the project this is forked from
- [Bridge](https://github.com/Bonevane/Bridge#readme): the README layout this one was forked from
- [Tauri](https://tauri.app): a window that is a WebView, not a second UI stack
- [Axum](https://github.com/tokio-rs/axum) and [Tokio](https://tokio.rs): the HTTP surface and its runtime
- [rusqlite](https://github.com/rusqlite/rusqlite): bundled SQLite, so the exe needs no DLL
- [tiktoken-rs](https://github.com/zurawiki/tiktoken-rs): the BPE tables behind the token figures
- [Bricolage Grotesque](https://github.com/ateliertriay/bricolage): the interface typeface, under the SIL Open Font License
- [DeepAI](https://deepai.org): the Code lane this gateway speaks to

<br>

<div align="center">

  <sub>One port. Both dialects. No silent edits.</sub>

</div>
