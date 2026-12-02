#!/bin/sh
set -eu
kind="$1"
case "$kind" in database|full) ;; *) exit 2 ;; esac
directory="${RUSTCHAT_MONITOR_TEXTFILE_DIR:-deployment/monitoring/textfile}"
mkdir -p "$directory"
temporary="$directory/rustchat_backup_${kind}.$$.tmp"
trap 'rm -f "$temporary"' EXIT
printf 'rustchat_backup_last_success_timestamp_seconds{kind="%s"} %s\n' "$kind" "$(date +%s)" > "$temporary"
mv "$temporary" "$directory/rustchat_backup_${kind}.prom"
trap - EXIT
