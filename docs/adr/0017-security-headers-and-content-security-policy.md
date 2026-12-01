# ADR 0017: Security headers and Content Security Policy

Status: Accepted

## Context

RustChat serves a static web client through Caddy and also exposes a Rust API. Both need browser-facing security headers, including when the API is reached without Caddy. Object storage and LiveKit can use separate operator-selected origins.

## Decision

The outer Rust router supplies `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'` on every response, preserving headers already set by a handler. API `Cache-Control: no-store` is unchanged. Caddy sets nosniff, no-referrer and HSTS for the site; its static-file handler sets the full document CSP, framing and browser-permission headers. Proxied API responses retain the API CSP. The LiveKit server-to-server webhook is also proxied.

At container startup `caddy-entrypoint.sh` validates configured LiveKit and object-storage URLs, extracts their origins and constructs the document policy. Invalid values fail startup rather than becoming CSP syntax. LiveKit must use `wss://` and object storage `https://`; the LiveKit URL must be an origin (trailing slashes are ignored; any other path is rejected). The storage URL may include a path, which is not part of the permitted origin. If neither is configured, neither origin appears. Caddy substitutes the request's full host and port in the same-origin WebSocket source.

The document policy is:

```
default-src 'none'; script-src 'self'; style-src 'self';
img-src 'self' data: <configured storage origin>; font-src 'self';
connect-src 'self' wss://<request host and port> <LiveKit wss and https origins> <storage origin>;
media-src 'self' blob:; worker-src 'self' blob:; manifest-src 'self';
frame-src blob:; frame-ancestors 'none'; object-src 'none';
base-uri 'none'; form-action 'self'
```

Self-hosted scripts, styles, fonts and manifests are allowed; no inline or eval scripts are permitted. Data images support local image use, and the storage origin allows signed image previews and uploads. The explicit WebSocket source accounts for browser differences in interpreting `self`. LiveKit's secure WebSocket and HTTPS counterparts allow its signaling and HTTP endpoints. Blob media and workers accommodate media clients; they have not yet been validated with a real LiveKit session under the policy. Only blob frames are permitted for PDF previews (ADR 0019); framing the app, plugins and base-URL changes are denied, while forms remain same-origin.

Caddy also adds `X-Frame-Options: DENY`, `Cross-Origin-Opener-Policy: same-origin`, and a Permissions Policy allowing camera, microphone and display capture only to this origin while denying geolocation, payment and USB. Microphone is required for voice; camera and display capture are reserved for possible future video/screen sharing. HSTS is `max-age=31536000`, without subdomains or preload; it is set at the site level, including a site deliberately configured for HTTP. Browsers ignore HSTS received over HTTP. `/`, `/index.html` and `/sw.js` receive `Cache-Control: no-cache` so updates are revalidated.

## Consequences and validation limits

Operators must pass the same LiveKit URL and browser-facing storage endpoint to the web container and the API. Redirects or presigned URLs to a different object-store origin require a policy change. New third-party origins also require a reviewed policy change. The Vite development server does not enforce this CSP. Reporting, nonces, Trusted Types, SRI and HSTS preload are not provided.

The production-served Playwright check covers login, messaging and the realtime socket on a disposable stack; it does not verify attachment upload/preview, real LiveKit media or push subscriptions. Those require separate end-to-end checks with the actual services and remain unverified until performed. See the phase status for the precise checks run.
