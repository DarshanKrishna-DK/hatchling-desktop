# Make your Hatchling Desktop mascot play a move (Windows).
#   powershell -NoProfile -File hatchling-move.ps1 celebrate
# Reads the port and token from the app's config.json. Exits quietly if the app is not running.
param([string]$Move = "celebrate")
$cfgPath = Join-Path $env:APPDATA "com.get-hatchling.desktop\config.json"
if (-not (Test-Path $cfgPath)) { exit 0 }
$cfg = Get-Content -Raw $cfgPath | ConvertFrom-Json
try {
  Invoke-RestMethod -Method Post -TimeoutSec 2 -Uri "http://127.0.0.1:$($cfg.hookPort)/move/$Move" -Headers @{ "x-token" = $cfg.hookToken } | Out-Null
} catch { }
exit 0
