<h1>EzDeepAI Code Proxy</h1>

A local gateway to the DeepAI Code lane that serves **free models only**, runs as a **Windows service** (no window to keep open), listens on **`127.0.0.1:6967`**, and ships with a **light-mode** web control room.

Fork of [better-deepai-code-proxy](https://github.com/wassupbeijingg/better-deepai-code-proxy), itself a fork of [deepai-code-reverse](https://github.com/wildechoes11-ops/deepai-code-reverse). Windows 10+ x64.

## Quick start (the whole setup)

```powershell
# PowerShell (it will ask for Administrator — that is to register the service)
powershell -ExecutionPolicy Bypass -File .\release\install.ps1
```

Then open <http://127.0.0.1:6967/> → **Keys**. Setup is automatic from there: the page first tries to import a DeepAI key already on the PC (environment, legacy keyring, or the DeepAI Code desktop account in any user profile — verified against the lane before storing, same at service boot); if none is found, just **paste your Api-Key** and it verifies and stores itself — no button press needed. That is the only manual step: free models cost 0 Theos, so after the key is stored the service serves them with nothing running on screen.

Point your tools at it:

```bash
# OpenAI-style clients
export OPENAI_BASE_URL=http://127.0.0.1:6967/v1
export OPENAI_API_KEY=anything        # the real key lives in the service

# Anthropic-style clients
export ANTHROPIC_BASE_URL=http://127.0.0.1:6967
```

Or install with the key in one go: `.\release\install.ps1 -ApiKey <your-key>`. Uninstall any time with `.\release\uninstall.ps1` (add `-RemoveData` to also delete your stored keys and transcripts).

## What "free only" means here

Enforced in the gateway, not just hidden in the UI:

- The live catalog decides which models are free (not premier, `theosPerRequest` = 0). **Paid models are never served** — not listed in `/v1/models`, not reachable by name in chat, and refused (403) on the native `/deepai_code/...` passthrough.
- Stored preferences and `--model` pins can only *narrow* the free set. Enabling a paid model via the Web UI, `POST /api/models/pref`, or `POST /api/models/tier` is rejected.
- A request naming a paid/unknown model is answered with the first free model instead of spending balance (the substitution is logged and shown in Traffic).

Everything else is upstream's design, unchanged: both wire formats translated, prompts measured with a BPE tokenizer and trimmed to a 40k context cap before sending, transcripts and request logs in SQLite, the same handler behind the Web UI Chat page and `/v1/chat/completions`.

## Install layout

| | |
| :--- | :--- |
| Service name | `EzDeepAICodeProxy` (Automatic start, LocalSystem, crash-restart recovery) |
| Install dir | `C:\ProgramData\EzDeepAICodeProxy` (`-InstallDir` to change) |
| Config | `deeplane.toml` next to the exe — port **6967**, `127.0.0.1` only |
| Data | `data\deeplane.sqlite3` (keys + transcripts; treat as a secret) |
| Log | `logs\deeplane-service.log` |
| Manage | `sc.exe stop/start EzDeepAICodeProxy` (Admin), `services.msc`, `.\release\uninstall.ps1` |

Re-running `install.ps1` upgrades in place and keeps your config and data. There is no firewall prompt: the service binds loopback only.

## Shipped layout (`release/`)

```
release\
  ezdeepaicodeproxy.exe   gateway + embedded light-mode Web UI (one file)
  install.ps1             install/update the Windows service and verify health
  uninstall.ps1           remove the service (optionally -RemoveData)
  deeplane.toml           shipped configuration (port 6967)
  README.txt              quick reference for whoever unzips the folder
  SHA256SUMS.txt          checksum of the exe
```

## Run without the service (for development)

```powershell
cd ui; npm install; npm run build; cd ..
.\build.cmd build --release --no-default-features --target x86_64-pc-windows-gnu
.\target\x86_64-pc-windows-gnu\release\deeplane.exe --headless   # http://127.0.0.1:6967/
```

Requires Rust 1.85+, Node 20+, and mingw-w64 on `PATH` (`winget install BrechtSanders.WinLibs.POSIX.UCRT`) — this build targets `x86_64-pc-windows-gnu`. `scripts\build-release.ps1` rebuilds the UI + exe and re-ships `release\` (including `SHA256SUMS.txt`) in one go. The desktop (Tauri/egui) builds from upstream still exist in `src-tauri\` and behind the default `egui-ui` feature, but they are not what `release\` ships: the service exe is gateway-only and answers SCM requests properly (`--service`), so it never needs a window open.

Useful flags: `--config <path>`, `--port 6967` (default), `--model <id>` (repeatable; free ids only take effect), `--reset-models`, `--probe` (print the catalog), `--print-config`, `--headless`, `--service`.

## How the desktop app talks upstream (and how this differs)

Reverse-engineered from the installed DeepAI Code desktop build (Electron `app.asar`/`server.asar`, `src/deepai/*`):

- **Same base shape as this proxy:** `https://api.deepai.org/deepai_code/...` with an `Api-Key` header (not Bearer), an `X-DeepAI-Code-Machine` header carrying `sha256(machine-id)` (SMBIOS UUID on Windows — exactly what this proxy derives), and a per-process `X-DeepAI-Code-Instance` id.
- **Newer lane + check-in (desktop only):** the current app bills under lane `X-DeepAI-Code-Theos: 9`, performs a `/theos` check-in that returns a nonce + beacon (`v=`, `up=`, `pi=`, `focus=`), and tags model calls with a proof (`X-DeepAI-Code-Proof`) produced by a native helper (`t3-resource-monitor.exe --attest`, "lane 8" proof) over the check-in nonce and a hash of the request body. The bundle marks this app-only under DeepAI ToS §4 — that attestation is an anti-clone measure, and this project deliberately does **not** copy or run that helper.
- **This proxy** uses the older API-key lane (`X-DeepAI-Code-Theos: 4`, configurable in `deeplane.toml`), which the server still accepts for key-authenticated catalog/chat calls — verified live against the current catalog (11 free models, chat completions and Anthropic messages both answering). If DeepAI ever retires that lane, free-model access from any non-desktop client ends with it; there is no proof to forge here, by design.
- **Measured lane limits (probed 2026-12, head/middle/tail canaries):** verbatim context holds to ~40k input tokens, then the lane compacts the middle away (head + tail survive, reported `prompt_tokens` drops to ~1.5k) — on every free model, including 1M-claimed `muse-ember`. Completion is hard-capped at **8,192 tokens** (requesting 32,768 returned exactly 8,192, `finish=length`). So `/v1/models` advertises those delivered caps as the usable limits (`context_length`, `max_output_tokens`) while proxying the catalog's actual amounts faithfully alongside (`contextWindow`, `maxTokens`, `claimed_*`, and a desktop-style `compaction` policy per model).
- **Reasoning:** lane 4 never emits `reasoning_content` (tested across free models and `thinking`/`reasoning_effort` params; the tokens are still counted). When a lane/model does emit it, this proxy now streams it properly instead of dropping it: Anthropic clients get real `thinking` blocks (streaming and non-streaming), Anthropic thinking history round-trips back as `reasoning_content`, Anthropic `thinking.budget_tokens` maps to `reasoning_effort`, and OpenAI streaming forwards `reasoning_content` deltas untouched.
- **Account store:** the desktop app seals its saved account (`secrets\deepai-account.bin`, `{apiKey, username, isPro, connect}`) as DAS1 — `DAS1 || iv[12] || tag[16] || ciphertext`, AES-256-GCM under `sha256("deepai-code saved secret v1")` (`secretSeal.ts`). That is the file the automatic key import reads (all user profiles, since the service runs as LocalSystem), verified via `/theos` before anything is stored. Newer DAS2 (Windows Credential Manager) seals are not readable from a SYSTEM service and are skipped.

## Security notes

- Binds `127.0.0.1:6967` only. With no gateway token set, anything that can reach loopback can use it — set `gateway_token` in `deeplane.toml` or the `DEEPLANE_GATEWAY_TOKEN` service environment variable if that matters on your machine.
- Your DeepAI key is stored in plaintext in the SQLite file under the install directory, protected by NTFS ACLs (install.ps1 grants the folders to SYSTEM/Administrators). Treat it as a secret.
- Outbound traffic goes only to `https://api.deepai.org`. The UI loads no external assets.

## Credits

- [better-deepai-code-proxy](https://github.com/wassupbeijingg/better-deepai-code-proxy) and [deepai-code-reverse](https://github.com/wildechoes11-ops/deepai-code-reverse) — the gateway this fork is built on
- [Bridge](https://github.com/Bonevane/Bridge#readme) layout, [Tauri](https://tauri.app), [Axum](https://github.com/tokio-rs/axum), [Tokio](https://tokio.rs), [rusqlite](https://github.com/rusqlite/rusqlite), [tiktoken-rs](https://github.com/zurawiki/tiktoken-rs), [windows-service](https://crates.io/crates/windows-service)
- Bricolage Grotesque (SIL OFL), Open Sans, LobeHub icons (MIT)

## Disclaimer

Unofficial, third-party project; not affiliated with or endorsed by DeepAI. Using it may go against DeepAI's terms of service and could get an account suspended. Use at your own risk.

## License

MIT. See [LICENSE](LICENSE).
