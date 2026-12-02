#!/bin/sh
# Verify a dump in a scratch database and record its result for monitoring.
set -u
directory=$(dirname "$0")
status=0
sh "$directory/verify-backup.sh" "$@" || status=$?
if [ "$status" -eq 0 ]; then result=success; else result=failure; fi
if ! sh "$directory/monitoring/write-verification-metric.sh" "$result"; then
    echo 'Could not record backup verification status' >&2
    exit 1
fi
exit "$status"
