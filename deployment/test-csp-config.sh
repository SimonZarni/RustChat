#!/bin/sh
set -eu
script=$(CDPATH= cd -- "$(dirname "$0")/../frontend/deployment" && pwd)/caddy-entrypoint.sh
policy() { sh "$script" printenv RUSTCHAT_CSP; }
unset RUSTCHAT_LIVEKIT_URL RUSTCHAT_S3_ENDPOINT
plain=$(policy)
case "$plain" in *"frame-src blob:; frame-ancestors 'none'; object-src 'none'"*) ;; *) echo 'Missing restricted PDF preview frame policy' >&2; exit 1 ;; esac
case "$plain" in *'https://'*|*'wss://'*'https://'* ) echo 'Unexpected configured origin' >&2; exit 1 ;; esac
export RUSTCHAT_LIVEKIT_URL='wss://voice.example.test:7880'
export RUSTCHAT_S3_ENDPOINT='https://objects.example.test/storage'
both=$(policy)
case "$both" in *'wss://voice.example.test:7880'*'https://voice.example.test:7880'*'https://objects.example.test'*) ;; *) echo 'Missing configured origins' >&2; exit 1 ;; esac
unset RUSTCHAT_LIVEKIT_URL
storage=$(policy)
case "$storage" in *'https://objects.example.test'*) ;; *) exit 1 ;; esac
unset RUSTCHAT_S3_ENDPOINT
export RUSTCHAT_LIVEKIT_URL='wss://[::1]:7880'
ipv6=$(policy)
case "$ipv6" in *'wss://[::1]:7880'*'https://[::1]:7880'*) ;; *) exit 1 ;; esac
export RUSTCHAT_LIVEKIT_URL='wss://voice.example.test:7880/'
slash=$(policy)
case "$slash" in *'wss://voice.example.test:7880 https://voice.example.test:7880'*) ;; *) echo 'Trailing slash not accepted' >&2; exit 1 ;; esac
export RUSTCHAT_LIVEKIT_URL='wss://voice.example.test/path'
if policy >/dev/null 2>&1; then echo 'LiveKit URL with a path accepted' >&2; exit 1; fi
export RUSTCHAT_LIVEKIT_URL='wss://voice.example.test;script-src *'
if policy >/dev/null 2>&1; then echo 'Unsafe LiveKit URL accepted' >&2; exit 1; fi
export RUSTCHAT_LIVEKIT_URL='wss://voice.example.test'
export RUSTCHAT_S3_ENDPOINT='https://objects.example.test@attacker.test'
if policy >/dev/null 2>&1; then echo 'Unsafe storage URL accepted' >&2; exit 1; fi
echo 'CSP origin configuration checks passed.'
