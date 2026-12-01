# ADR 0019: Previewing text and PDF attachments

Status: Accepted

## Context

Members need to inspect common documents without trusting user-controlled markup or serving document files inline from the application or object-store origin. Downloads remain authorized, short-lived, forced-attachment URLs. The former document CSP forbade all child frames.

## Decision

The web client requests an authorized download URL only when a user opens a preview, fetches the bytes with no credentials, referrer or redirects, and enforces a streaming size limit regardless of response headers. UTF-8 text up to 256 KiB is rendered as React text in a `pre` element, never as HTML. PDFs up to 10 MiB must begin with the PDF signature; the client creates a PDF-typed blob URL and embeds it in a labelled frame, with an open-in-new-tab and download fallback. Object URLs are revoked on close. Unsupported browsers and oversized or invalid documents receive an explicit message.

The document CSP changes from `frame-src 'none'` to `frame-src blob:`. `frame-ancestors 'none'` and `object-src 'none'` remain. This allows blob frames created by application code, so it is broader than the previous policy: frame contents must never be created from arbitrary untrusted HTML. PDF rendering is delegated to the browser's built-in PDF viewer, whose sandbox is browser-managed. An iframe `sandbox` attribute is not used because it can prevent native viewers from loading; see [MDN iframe PDF embedding](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/iframe#embedding_pdfs). Signed downloads still use `application/octet-stream` and attachment disposition; object storage must allow cross-origin GET from the web origin.

## Alternatives and limits

Allowing the storage origin in `frame-src` would permit arbitrary storage documents to be framed and was rejected. Rendering PDF as application HTML or trusting a filename or MIME declaration was rejected. A bundled PDF renderer would add a substantial dependency and maintenance surface; it can be reconsidered if native viewers prove inadequate. A PDF signature is not proof that a document is harmless, and optional malware scanning remains separately configured. The preview caps, browser PDF support, CORS, CSP and native-viewer behavior should be checked in the deployment environment.
