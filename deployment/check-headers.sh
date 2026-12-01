#!/bin/sh
set -eu

base=${1:?Usage: check-headers.sh https://rustchat.example.test}
base=${base%/}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM
for entry in 'html:/' 'deep:/rustchat-header-check' 'worker:/sw.js' 'api:/api/v1/auth/me' 'health:/healthz' 'webhook:/webhooks/livekit'; do
    name=${entry%%:*}
    path=${entry#*:}
    status=$(curl --silent --show-error --dump-header "$tmp/$name" --output /dev/null --write-out '%{http_code}' "$base$path")
    case "$name:$status" in html:200|deep:200|worker:200|health:200|api:401|webhook:405) ;; *) echo "Unexpected HTTP status for $path: $status" >&2; exit 1 ;; esac
    tr -d '\r' < "$tmp/$name" > "$tmp/$name.clean"
    grep -qi '^x-content-type-options: *nosniff$' "$tmp/$name.clean"
    grep -qi '^referrer-policy: *no-referrer$' "$tmp/$name.clean"
    grep -qi '^content-security-policy:' "$tmp/$name.clean"
    [ "$(grep -ic '^content-security-policy:' "$tmp/$name.clean")" -eq 1 ]
done
grep -qi "^content-security-policy:.*frame-ancestors 'none'" "$tmp/html.clean"
grep -qi "^content-security-policy:.*object-src 'none'" "$tmp/html.clean"
grep -qi "^content-security-policy:.*frame-src blob:" "$tmp/html.clean"
grep -qi "^content-security-policy:.*base-uri 'none'" "$tmp/html.clean"
policy=$(grep -i '^content-security-policy:' "$tmp/html.clean")
scripts=$(printf '%s\n' "$policy" | tr ';' '\n' | grep -i 'script-src ')
if printf '%s\n' "$scripts" | grep -Eqi "'unsafe-inline'|'unsafe-eval'"; then
    echo 'Unsafe script CSP directive' >&2; exit 1
fi
grep -qi '^x-frame-options: *DENY$' "$tmp/html.clean"
grep -qi '^permissions-policy:' "$tmp/html.clean"
grep -qi '^cross-origin-opener-policy: *same-origin$' "$tmp/html.clean"
grep -qi "^content-security-policy: *default-src 'none'; *frame-ancestors 'none'$" "$tmp/api.clean"
grep -qi "^content-security-policy: *default-src 'none'; *frame-ancestors 'none'$" "$tmp/health.clean"
grep -qi "^content-security-policy: *default-src 'none'; *frame-ancestors 'none'$" "$tmp/webhook.clean"
grep -qi '^cache-control: *no-store$' "$tmp/api.clean"
grep -qi '^cache-control: *no-cache$' "$tmp/html.clean"
grep -qi '^cache-control: *no-cache$' "$tmp/deep.clean"
grep -qi '^cache-control: *no-cache$' "$tmp/worker.clean"
case "$base" in https://*) grep -qi '^strict-transport-security: *max-age=31536000$' "$tmp/html.clean" ;; esac
echo 'Security headers verified for HTML, API, health and webhook responses.'
