# Runs a LiveKit server for local development. Signalling listens on loopback;
# the media port (TCP 7881) listens on all interfaces, so keep the firewall on.
# The key, secret and flag come from deployment/.env (git-ignored).
# Usage: powershell -File scripts/dev-livekit.ps1 [-Server <path to livekit-server.exe>]
param(
    [string]$Server = "$env:LOCALAPPDATA\RustChatDev\livekit\livekit-server.exe"
)
$ErrorActionPreference = 'Stop'

function Read-Setting([string]$Name) {
    $envFile = Join-Path $PSScriptRoot '..\deployment\.env'
    $line = Get-Content $envFile | Where-Object { $_ -match "^$Name=" } | Select-Object -Last 1
    $value = ($line -replace "^$Name=", '').Trim()
    if (-not $value) { throw "Set $Name in deployment/.env" }
    return $value
}

if (-not (Test-Path $Server)) { throw "livekit-server not found at $Server (see docs/DEPLOYMENT.md)" }
$key = Read-Setting 'RUSTCHAT_LIVEKIT_API_KEY'
$secret = Read-Setting 'RUSTCHAT_LIVEKIT_API_SECRET'

# Passed through the environment so the secret is not visible in the process list.
$env:LIVEKIT_CONFIG = @"
port: 7880
bind_addresses: ['127.0.0.1']
rtc:
  tcp_port: 7881
  port_range_start: 50000
  port_range_end: 50100
  use_external_ip: false
  node_ip: 127.0.0.1
  enable_loopback_candidate: true
keys:
  ${key}: '${secret}'
webhook:
  api_key: ${key}
  urls: ['http://127.0.0.1:8080/webhooks/livekit']
"@
& $Server
