param([ValidateSet('database', 'full')][Parameter(Mandatory=$true)][string]$Kind)
$ErrorActionPreference = 'Stop'
$directory = if ($env:RUSTCHAT_MONITOR_TEXTFILE_DIR) { $env:RUSTCHAT_MONITOR_TEXTFILE_DIR } else { 'deployment/monitoring/textfile' }
New-Item -ItemType Directory -Path $directory -Force | Out-Null
$target = Join-Path $directory "rustchat_backup_$Kind.prom"
$temporary = Join-Path $directory "rustchat_backup_${Kind}.$PID.tmp"
try {
    $timestamp = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($temporary), "rustchat_backup_last_success_timestamp_seconds{kind=`"$Kind`"} $timestamp`n", [Text.UTF8Encoding]::new($false))
    Move-Item -LiteralPath $temporary -Destination $target -Force
} finally {
    if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary }
}
