<h1><img src="docs/DeepAIProxyWhite.png" width="44" height="44" align="absmiddle" alt="" />&nbsp; DeepAI-Proxy</h1>

A local gateway that lets OpenAI-style and Anthropic-style clients talk to the DeepAI Code lane, and records what it did to each request on the way.

It listens on `127.0.0.1:8788`, translates both wire formats, trims prompts to a context cap before sending, stores transcripts in SQLite, and ships with a desktop window (Tauri 2) for looking at all of it.

Fork of [deepai-code-reverse](https://github.com/wildechoes11-ops/deepai-code-reverse). Windows 10+ x64 only.

![Overview page](docs/screenshots/overview.png)

## Why it exists

Three things get in the way when you point an SDK at this backend:

- **The backend speaks neither OpenAI nor Anthropic.** Something has to translate, and you shouldn't have to choose one client family.
- **The advertised context is not the usable context.** The catalog lists 320,000 tokens, but the lane starts dropping the front of a prompt at roughly 43,500. Without a number telling you so, you notice it as a worse answer.
- **There is no record.** Which key paid, what the prompt actually cost, and whether a stream finished or died halfway are gone once the process exits.

DeepAI-Proxy handles the first, makes the second visible, and keeps the third in a local database.

## What it does

![Request path: clients, gateway, lane](docs/architecture.svg)

1. **Translates.** `/v1/chat/completions` and `/v1/messages` go through the same router, streaming or not. Anthropic's `count_tokens` call is answered locally and never reaches the lane.
2. **Gates models.** The catalog is fetched from the lane and refreshed on demand. A model you've disabled is unknown by name, so a client can't reach it by guessing.
3. **Guards context.** Prompts are measured with a BPE tokenizer and trimmed to the cap (40,000 tokens by default) before they leave your machine. Every trim is counted and shown.
4. **Sends and accounts.** The trimmed prompt goes to the lane. The reply is translated back to the caller's format. Each request is logged with model, estimated vs. actual tokens, guard action and latency.
5. **Remembers.** Transcripts live in SQLite. If a client sends only the tail of a conversation, the gateway matches it by fingerprint and replays the stored turns, so a stateless client can talk to a stateful model.

## The window

The desktop app is a Tauri 2 shell around a React UI served by the gateway itself. While the app runs, the same UI is available in a browser at the address shown in the sidebar. Closing the window hides it to the tray; the gateway keeps serving.

| Page | Shows |
| :--- | :--- |
| Overview | Request, token and trim counts; lane health; live event feed |
| Chat | Talk to a served model: model picker with provider marks, streaming replies, image and text uploads |
| Models | The lane's catalog, which models this gateway serves, per-model switches |
| Keys | Stored key, whether the lane accepts it, remaining balance |
| Traffic | Every request: route, model, estimated → actual tokens, guard action, latency |
| Sessions | Stored conversations and their turns; replay and delete |
| Settings | Listen address, context and output caps, memory limits, autostart |

Chat is not a second client with its own rules. It posts to `/api/chat`, which runs the same handler as `/v1/chat/completions`, so the context guard, key failover, Traffic row and Sessions transcript are the ones every other client gets. Images are sent as data URLs only to models whose catalog entry lists image input; text files are inlined with their filename; anything else is refused with the reason instead of being dropped.

![Chat page](docs/screenshots/chat.png)

![Traffic page](docs/screenshots/traffic.png)

Start-with-Windows is a per-user `HKCU\...\Run` value written from Settings. It launches hidden in the tray.

## Install

1. Download `DeepAI-Proxy-0.1.0-win64.zip` from the [v0.1.0 release](../../releases/tag/v0.1.0) and unzip it anywhere. The same archive is at the repository root. `SHA256SUMS.txt` inside holds the executable's checksum.
2. Run it. The exe is unsigned, so SmartScreen will warn once: choose **More info → Run anyway**. There's no installer, no service, and no admin rights needed.
3. Open **Keys** and add a DeepAI API key. It's checked against the lane before it's stored, so a key that was added is a key that works.
4. Point your client at the address in the sidebar:

```bash
# OpenAI-style clients
export OPENAI_BASE_URL=http://127.0.0.1:8788/v1
export OPENAI_API_KEY=anything   # the real key lives in the app

# Anthropic-style clients
export ANTHROPIC_BASE_URL=http://127.0.0.1:8788
```

The window needs the Microsoft Edge WebView2 runtime. Windows 11 includes it; Windows 10 usually has it via Edge.

## Security

| | |
| :--- | :--- |
| **Binding** | `127.0.0.1:8788` only. If that port is taken, it tries the next free one. |
| **Token** | Off by default. Set `DEEPLANE_GATEWAY_TOKEN` and every `/v1` call, and every `/api` call except `/api/chat`, must present it, as `Authorization: Bearer`, `x-api-key`, `api-key`, `x-gateway-token`, or an `api_key` query parameter. Comparison is constant-time. `/api/chat` is the window's own loopback route and stays open so the Chat page works without a token it cannot hold. |
| **No token set** | Anything that can reach the port can use it. CORS is permissive so the window and a browser tab share an origin, which also means a web page that can reach localhost isn't blocked by the browser. If that's a concern on your machine, set a token. |
| **Your API key** | Stored in plaintext in the SQLite file under your user profile, protected only by NTFS permissions. The app doesn't encrypt it. Treat the file as a secret. |
| **Transcripts** | Stored in the same database. Delete sessions from the window, or delete the file to remove everything. |
| **Outbound traffic** | Only to the configured lane, `https://api.deepai.org`. The UI loads no external assets; fonts and icons are bundled. |
| **Passthrough** | `/deepai_code/{*rest}` forwards requests verbatim using the stored key, for endpoints the translator doesn't cover. It's behind the same token check. |

## Build from source

Requires Rust 1.85+, Node 20+, and the GNU toolchain. This build targets `x86_64-pc-windows-gnu` and needs mingw-w64 on `PATH` for the assembler, `dlltool`, and the C compiler that `rusqlite` uses.

```cmd
:: if mingw-w64 is missing
winget install BrechtSanders.WinLibs.POSIX.UCRT

:: the UI is embedded in the binary, so build it first
cd ui && npm install && npm run build
cd ..

:: desktop app (window + gateway)
cd src-tauri && ..\build.cmd build --release

:: optional: gateway-only binary with the older egui window
build.cmd build --release
```

`build.cmd` is a thin wrapper: it locates WinLibs, adds its `bin` to `PATH`, and calls `cargo`. The output is `src-tauri\target\release\deepai-proxy.exe`, which serves its own UI and needs no files beside it.

The gateway-only `deeplane` binary from the root crate accepts `--headless` and the other CLI flags. The desktop shell always opens a window and only reads `--minimized`.

### UI checks

Run these against a live gateway:

```cmd
cd ui
npm run shot -- http://127.0.0.1:8788/ overview.png   :: screenshot; fails on console errors
node tools/audit.mjs http://127.0.0.1:8788/           :: overlaps, clipping, console errors
node tools/gaps.mjs  http://127.0.0.1:8788/           :: sibling elements closer than 6 px
node tools/perf.mjs  http://127.0.0.1:8788/           :: navigation timing
```

## Stack

No protocol libraries: both wire formats, the guard, the tokenizer glue and the store are written in this repo.

- **Gateway:** Rust, Axum on Tokio. SSE relay, request log, SSE event stream for the UI.
- **Desktop shell:** Tauri 2. One WebView on the gateway origin, tray menu, hide-on-close, autostart.
- **UI:** React 19, TypeScript, Vite, plain CSS. Bricolage Grotesque for interface text, Open Sans for figures and Cascadia Mono for identifiers, all bundled.
- **Storage:** SQLite via `rusqlite` (bundled) for keys, conversations, messages, requests and model stats.

## Status

Working. Both dialects (streaming and not), context guard, model catalog, key verification, transcripts and the live feed are implemented.

Not done:

- Installer and code signing. The release is a bare unsigned exe.
- Auto-update, checked against published checksums.
- Per-key routing. The store keeps a priority and cooldown per key, but the UI can't set either.
- Gateway token and the window. The `/api` pages enforce the token, but the bundled window does not present one, so with `DEEPLANE_GATEWAY_TOKEN` set the pages report offline. The Chat route is the exception described under Security.
- Linux and macOS. The shell, tray and autostart code are Windows-specific.

## Credits

- [deepai-code-reverse](https://github.com/wildechoes11-ops/deepai-code-reverse), which this is forked from
- [Bridge](https://github.com/Bonevane/Bridge#readme), whose README layout this one started from
- [Tauri](https://tauri.app), [Axum](https://github.com/tokio-rs/axum), [Tokio](https://tokio.rs), [rusqlite](https://github.com/rusqlite/rusqlite), [tiktoken-rs](https://github.com/zurawiki/tiktoken-rs)
- [Bricolage Grotesque](https://github.com/ateliertriay/bricolage), under the SIL Open Font License
- [Open Sans](https://github.com/googlefonts/opensans), under the SIL Open Font License
- [LobeHub icons](https://github.com/lobehub/lobe-icons), MIT, for the provider marks in Chat

## Disclaimer

This is an unofficial, third-party project. It is not affiliated with or endorsed by DeepAI.

Using it may go against DeepAI's terms of service, and DeepAI could suspend or ban an account that uses it. The author is not responsible for banned or suspended accounts, lost balance, or any legal or other consequences of using this software. You use it at your own risk.

## License

MIT. See [LICENSE](LICENSE).
