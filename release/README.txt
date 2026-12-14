EzDeepAI Code Proxy — free models only, as a Windows service
=============================================================

WHAT THIS IS
  A local gateway to the DeepAI Code lane serving ONLY free (0-Theos)
  models, in both OpenAI and Anthropic wire formats, with a light-mode
  web control room. It installs as a proper Windows service: starts with
  Windows, runs with no window open, restarts itself if it crashes.

QUICK START (2 minutes, Administrator PowerShell)
  powershell -ExecutionPolicy Bypass -File .\install.ps1

  Then open http://127.0.0.1:6967/ -> Keys. It auto-imports a DeepAI key
  found on this PC; otherwise paste your Api-Key and it stores itself.
  (Or install with it: .\install.ps1 -ApiKey <your-key>)

USE IT
  OpenAI-style clients:     OPENAI_BASE_URL=http://127.0.0.1:6967/v1
                            OPENAI_API_KEY=anything  (the real key lives
                            in the service; set DEEPLANE_GATEWAY_TOKEN in
                            deeplane.toml if you want a local token too)
  Anthropic-style clients:  ANTHROPIC_BASE_URL=http://127.0.0.1:6967
  List free models:         GET http://127.0.0.1:6967/v1/models

  Paid/premier models are never served — not listed, not reachable by
  name, and refused on the native passthrough too. Free = 0/7 in the
  Web UI under Models.

FILES
  ezdeepaicodeproxy.exe   the gateway (Web UI embedded; nothing else needed)
  install.ps1             installs/updates the service, starts it, verifies health
  uninstall.ps1           removes the service (-RemoveData also deletes your data)
  deeplane.toml           shipped config (port 6967); copied once on install

SERVICE
  Name: EzDeepAICodeProxy   Start: Automatic   Account: LocalSystem
  Install dir (default): C:\ProgramData\EzDeepAICodeProxy
    data\deeplane.sqlite3   keys + transcripts (treat as a secret)
    logs\deeplane-service.log
  Manage (Admin PowerShell):
           sc.exe stop EzDeepAICodeProxy
           sc.exe start EzDeepAICodeProxy
           Get-Service EzDeepAICodeProxy

UNINSTALL
  powershell -ExecutionPolicy Bypass -File .\uninstall.ps1
  (add -RemoveData to also delete C:\ProgramData\EzDeepAICodeProxy)

Fork of better-deepai-code-proxy (MIT). Unofficial; not affiliated with
DeepAI. Use may conflict with DeepAI's terms — at your own risk.
