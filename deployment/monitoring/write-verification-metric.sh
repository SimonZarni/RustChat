#!/bin/sh
set -eu
result="$1"
case "$result" in success) value=1 ;; failure) value=0 ;; *) exit 2 ;; esac
directory="${RUSTCHAT_MONITOR_TEXTFILE_DIR:-deployment/monitoring/textfile}"
mkdir -p "$directory"
temporary="$directory/rustchat_verify.$$.tmp"
trap 'rm -f "$temporary"' EXIT
timestamp=$(date +%s)
if [ "$value" = 1 ]; then
    printf 'rustchat_backup_verification_last_success_timestamp_seconds %s\n' "$timestamp" > "$temporary"
    mv "$temporary" "$directory/rustchat_backup_verified.prom"
fi
printf 'rustchat_backup_verification_last_attempt_timestamp_seconds %s\nrustchat_backup_verification_last_attempt_success %s\n' "$timestamp" "$value" > "$temporary"
mv "$temporary" "$directory/rustchat_backup_verification.prom"
trap - EXIT
