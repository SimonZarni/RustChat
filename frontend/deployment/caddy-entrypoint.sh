#!/bin/sh
set -eu

# Only allow origins, never arbitrary CSP source expressions or Caddyfile syntax.
# Object-store endpoints can have a path, but the browser policy needs the origin.
origin() {
    value=$1
    expected=$2
    case "$value" in
        "$expected"*) rest=${value#"$expected"} ;;
        *) echo "Invalid configured origin: expected $expected" >&2; exit 1 ;;
    esac
    authority=${rest%%/*}
    case "$authority" in
        ''|*[!a-zA-Z0-9.:[\]-]*|*..*|:*|*:) echo 'Invalid configured origin authority' >&2; exit 1 ;;
    esac
    if ! printf '%s\n' "$authority" | grep -Eq '^([A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?|\[[0-9A-Fa-f:.]+\])(:[0-9]{1,5})?$'; then
        echo 'Invalid configured origin authority' >&2; exit 1
    fi
    # Reject query, fragment, whitespace, userinfo and Caddy interpolation syntax.
    case "$rest" in *'?'*|*'#'*|*'@'*|*'{'*|*'}'*|*[[:space:]]*) echo 'Invalid configured origin' >&2; exit 1 ;; esac
    printf '%s%s' "$expected" "$authority"
}

connect="'self' wss://{http.request.hostport}"
images="'self' data:"
if [ -n "${RUSTCHAT_LIVEKIT_URL:-}" ]; then
    # A trailing slash is harmless, so it is accepted; any other path is not.
    configured=$RUSTCHAT_LIVEKIT_URL
    while [ "${configured%/}" != "$configured" ]; do configured=${configured%/}; done
    livekit=$(origin "$configured" 'wss://')
    case "$configured" in "$livekit") ;; *) echo 'RUSTCHAT_LIVEKIT_URL must be a wss:// origin without a path' >&2; exit 1 ;; esac
    connect="$connect $livekit https://${livekit#wss://}"
fi
if [ -n "${RUSTCHAT_S3_ENDPOINT:-}" ]; then
    storage=$(origin "$RUSTCHAT_S3_ENDPOINT" 'https://')
    connect="$connect $storage"
    images="$images $storage"
fi
export RUSTCHAT_CSP="default-src 'none'; script-src 'self'; style-src 'self'; img-src $images; font-src 'self'; connect-src $connect; media-src 'self' blob:; worker-src 'self' blob:; manifest-src 'self'; frame-src 'none'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'"

exec "$@"
