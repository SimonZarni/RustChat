# Self-hosted deployment baseline

The Compose stack builds the Rust API and web client, serves HTTPS through Caddy, and keeps PostgreSQL off the host network. One `server` container is the default, and several can run against the same database (see "Running more than one server instance"): authentication rate limits, realtime events, outbox dispatch and presence are all coordinated through PostgreSQL.

## First start

1. Install Docker Engine with the Compose plugin and point `RUSTCHAT_DOMAIN` at this host.
2. Copy `deployment/.env.example` to `deployment/.env` and replace all passwords and the domain with unique values. Passwords must use letters, digits, `_` or `-` because Compose embeds them in database URLs. Keep `.env` private and out of source control.
3. Start the database and apply migrations: `docker compose --env-file deployment/.env -f deployment/compose.yml up -d db`, then `docker compose --env-file deployment/.env -f deployment/compose.yml --profile operations run --rm migrate`.
4. Start the application: `docker compose --env-file deployment/.env -f deployment/compose.yml up -d --build`.
5. Verify `https://$RUSTCHAT_DOMAIN/healthz` and `/readyz` return `{"status":"ok"}` and register an account. Compose waits for PostgreSQL and server readiness before starting Caddy.

## Configuration reference

`deployment/.env` is read by Compose. Settings you can change there:

`RUSTCHAT_PROJECT` (default `rustchat`) names the Compose project that the `.sh` backup, restore and verification scripts act on; set it if you start the stack under another project name.

The web container also receives `RUSTCHAT_LIVEKIT_URL` and `RUSTCHAT_S3_ENDPOINT`: its startup script validates their secure origins and adds them to the production Content Security Policy. Use the same browser-facing endpoints for the API and web containers. If an integration uses another origin or redirects to one, update and review the policy rather than adding a wildcard. Invalid URLs prevent the web container from starting; see [ADR 0017](adr/0017-security-headers-and-content-security-policy.md).

After starting a stack, run `bash deployment/check-headers.sh https://chat.example.test` from the repository root (on Windows, use Git Bash). The command checks HTML, service-worker, API and health headers; configure the system trust store or `CURL_CA_BUNDLE` when using an internal CA. The optional production browser test creates accounts and sends a message, so run it only against a disposable test stack: `E2E_BASE_URL=https://chat.example.test pnpm --filter @rustchat/web exec playwright test e2e/csp.spec.ts` from `frontend/`.

| Variable | Default | Purpose |
|---|---|---|
| `RUSTCHAT_DOMAIN` | required | Public host name; Caddy serves HTTPS for it and `RUSTCHAT_ALLOWED_ORIGINS` is set to `https://<domain>` |
| `RUSTCHAT_REGISTRATION` | `open` | `open` or `closed` account registration |
| `RUSTCHAT_DB_MAX_CONNECTIONS` | `10` | PostgreSQL pool size |
| `RUSTCHAT_GROUP_MEMBER_LIMIT` | `100` | Group conversation cap, 2–500 |
| `RUSTCHAT_MFA_ENCRYPTION_KEY`, `RUSTCHAT_MFA_ISSUER` | empty, `RustChat` | Two-step verification with authenticator apps; see below |
| `RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS` | `7` | Days of inactivity after which a session ends, 1–30 (the absolute lifetime is 30 days) |
| `RUSTCHAT_LOGIN_PER_IP_LIMIT`, `RUSTCHAT_LOGIN_PER_USERNAME_LIMIT`, `RUSTCHAT_REGISTER_PER_IP_LIMIT` | `30`, `10`, `5` | Authentication rate-limit thresholds (windows are fixed) |
| `RUSTCHAT_API_READ_LIMIT`, `RUSTCHAT_API_WRITE_LIMIT`, `RUSTCHAT_MESSAGE_SEND_LIMIT`, `RUSTCHAT_CREATE_LIMIT`, `RUSTCHAT_UNAUTHENTICATED_LIMIT` | `600`, `120`, `60`, `30`, `120` | General API budgets: reads, other writes and message sends per user per minute, creations per user per hour, and failed-authentication requests per client network per minute. Counted in each server process's memory, so they apply per instance |
| `RUSTCHAT_ADMIN_USER_IDS` | empty | Instance administrator account UUIDs (see below) |
| `RUSTCHAT_ATTACHMENT_MAX_MIB`, `RUSTCHAT_ATTACHMENT_QUOTA_GIB` | `25`, `2` | Maximum size per file (1–100 MiB) and ready-file quota per user (1–100000 GiB) |
| `RUSTCHAT_S3_ENDPOINT`, `RUSTCHAT_S3_REGION`, `RUSTCHAT_S3_BUCKET`, `RUSTCHAT_S3_ACCESS_KEY_ID`, `RUSTCHAT_S3_SECRET_ACCESS_KEY` | empty | Configure all five to enable attachments; Garage is selected but must be provisioned separately |
| `RUSTCHAT_CLAMAV_ADDR`, `RUSTCHAT_CLAMAV_TIMEOUT_SECS` | empty, `60` | Optional ClamAV `clamd` TCP address (`host:port`) and per-file scan time limit (1–600 s). When set, every upload is streamed to clamd and refused unless clean; if clamd is unreachable, errors or times out, completion fails closed. Requires object storage. Keep clamd `StreamMaxLength` at or above `RUSTCHAT_ATTACHMENT_MAX_MIB`, keep its signatures updated (`freshclam`), and do not publish its port: clamd has no authentication |
| `RUSTCHAT_WEB_PUSH_VAPID_PUBLIC_KEY`, `RUSTCHAT_WEB_PUSH_VAPID_PRIVATE_KEY_PEM`, `RUSTCHAT_WEB_PUSH_SUBJECT` | empty | Configure all three to enable background browser notifications |
| `RUSTCHAT_LIVEKIT_URL`, `RUSTCHAT_LIVEKIT_API_KEY`, `RUSTCHAT_LIVEKIT_API_SECRET` | empty | Configure all three to enable voice rooms; LiveKit is operated separately from the Compose stack |
| `RUSTCHAT_VIDEO_ENABLED` | `false` | Set `true` to let tokens grant camera and screen sharing |
| `RUSTCHAT_VIDEO_MAX_STREAMS` | `8` | Most camera and screen streams one room takes at once (1 to 50) |
| `RUSTCHAT_LIVEKIT_API_URL` | from `RUSTCHAT_LIVEKIT_URL` | `http(s)` address the server uses to reach LiveKit, if the public one does not work from there |
| `RUSTCHAT_SERVER_IMAGE`, `RUSTCHAT_WEB_IMAGE` | local build tags | Release image tags |

Set by `compose.yml` and not meant to be changed: `RUSTCHAT_BIND`, `RUSTCHAT_COOKIE_SECURE=true`, `RUSTCHAT_ALLOWED_ORIGINS`, and `RUSTCHAT_TRUSTED_PROXY_HOPS=1`. The last one makes the server take the client address from the `X-Forwarded-For` entry that Caddy appends, so authentication rate limits apply per client rather than to Caddy's address as a whole. It is safe only because port 8080 is not published; do not expose the server port directly or put another proxy in front of Caddy without adjusting it.

**Attachments:** provisioning a private S3-compatible bucket and least-privilege credentials is an operator step; Compose does not run Garage. Set all five S3 variables together or leave them all empty (attachments then return `503`). The endpoint is contacted directly by browsers for signed uploads/downloads, so it must be publicly reachable over HTTPS and configured with bucket CORS for the exact RustChat origin, `PUT` and `GET`, and the signed `Content-Type` header. Apply an object-store lifecycle rule to expire the `staging/` prefix after a short period. The server also deletes expired pending uploads from object storage and PostgreSQL once per minute; failed object deletions remain queued for retry. Use the full snapshot scripts below to stop the application while the database and bucket are copied together.

To exercise the attachment routes against PostgreSQL and a configured S3-compatible service, set `DATABASE_URL` and the five `RUSTCHAT_S3_*` variables in the test shell, then run `cargo test -p rustchat-http --test attachments_api -- --ignored` from `backend/`. This covers signed upload, completion, message association, authorized member download and outsider rejection. The test's bucket is not created automatically.

**Background browser notifications** use Web Push and are optional. Configure `RUSTCHAT_WEB_PUSH_VAPID_PUBLIC_KEY`, `RUSTCHAT_WEB_PUSH_VAPID_PRIVATE_KEY_PEM`, and `RUSTCHAT_WEB_PUSH_SUBJECT` together; the private PEM must remain secret and the subject must be a `mailto:` or HTTPS contact. The VAPID public key is a URL-safe base64 encoded uncompressed P-256 public key, and the private key is the matching P-256 PEM. The service worker requires HTTPS (localhost is accepted by browsers). Push subscription endpoints are stored privately and accepted only for known browser push-service hostnames. When no VAPID config is supplied, in-tab notifications continue to work and the background alert control reports that the server is not configured.

**LiveKit voice:** voice uses a separately operated LiveKit server. Set `RUSTCHAT_LIVEKIT_URL` to its public `wss://` URL and configure the matching API key and secret; leave all three empty to disable voice. Keep the secret private. The LiveKit endpoint and WebRTC media ports must be reachable from clients; configure its TLS, public IP, UDP/TCP firewall, and TURN settings for your network. See [LiveKit self-hosting deployment](https://docs.livekit.io/transport/self-hosting/deployment/) and [ports and firewall](https://docs.livekit.io/transport/self-hosting/ports-firewall/). RustChat issues room-scoped ten-minute credentials and never exposes the API secret. To record call durations, point LiveKit's webhook configuration at `https://<your RustChat host>/webhooks/livekit` using the same API key and secret (`webhook: { api_key: ..., urls: [...] }` in the LiveKit server config); RustChat verifies each request's signed body digest. Without it calls work normally but history shows no durations, and the video limit is applied by the web client only. The server also calls LiveKit's API to stop video, so it must be able to reach LiveKit over HTTP. Calls and webhooks were checked locally against LiveKit 1.13.11 with two browser clients on one machine; real networks, TURN and TLS are not verified.

**Local LiveKit for development (Windows, no Docker):** download `livekit_<version>_windows_amd64.zip` from the [LiveKit releases](https://github.com/livekit/livekit/releases), check it against `checksums.txt`, and unpack it to `%LOCALAPPDATA%\RustChatDev\livekit`. Set `RUSTCHAT_LIVEKIT_URL=ws://127.0.0.1:7880` and a key and secret (the secret at least 16 characters) in `deployment/.env`, then run `powershell -File scripts/dev-livekit.ps1`. Signalling listens on loopback only; the media TCP port 7881 listens on all interfaces, so do not open it in the firewall. The API server needs the same variables and `RUSTCHAT_COOKIE_SECURE=false` for a `ws://` URL. `http://localhost` is enough for camera and screen capture on the same machine.

For HTTPS in development, create a certificate with [mkcert](https://github.com/FiloSottile/mkcert) (`mkcert -install`, then `mkcert -cert-file <cert> -key-file <key> localhost 127.0.0.1 ::1`) outside the repository, and start Vite with `RUSTCHAT_DEV_TLS_CERT` and `RUSTCHAT_DEV_TLS_KEY` set to those paths. Then add `https://localhost:5173` to `RUSTCHAT_ALLOWED_ORIGINS` and set `RUSTCHAT_LIVEKIT_URL=wss://localhost:5173`; Vite forwards `/rtc` to LiveKit. This setup does not cover calls from another device on the network.

**Two-step verification** is off until you set `RUSTCHAT_MFA_ENCRYPTION_KEY` to 64 hexadecimal characters (`openssl rand -hex 32`). The key encrypts each user's authenticator secret before it is stored (AES-256-GCM, bound to the account), so a copy of the database alone does not reveal them. Treat it like a password: keep it out of source control and **back it up separately from the database** — if it is lost or changed, enrolled authenticators can no longer be verified and users can only sign in with their recovery codes, after which they must set up again. Rotating the key is not supported yet. Without a key the settings screen says the server has not been set up for authenticator apps, and sign-in is unchanged.

**Password-recovery email** is optional and off by default. Set `RUSTCHAT_SMTP_HOST`, `RUSTCHAT_EMAIL_FROM` and `RUSTCHAT_PUBLIC_URL` (the HTTPS URL used in reset links) together; the server refuses to start with only some of them. `RUSTCHAT_SMTP_PORT` defaults to `465`. `RUSTCHAT_SMTP_USERNAME` and `RUSTCHAT_SMTP_PASSWORD` must be set together or not at all. Without this configuration the password-reset request endpoint returns `503 EMAIL_UNAVAILABLE`.

## Configure the first instance administrator

Instance administrators are explicitly assigned by account UUID; community roles do not grant instance-wide authority. After registering the intended administrator account, sign in and call `GET /api/v1/auth/me` to obtain its `user.id`. Put that UUID in `RUSTCHAT_ADMIN_USER_IDS` in `deployment/.env` (comma-separate multiple IDs), then recreate the server with `docker compose --env-file deployment/.env -f deployment/compose.yml up -d --force-recreate server`. The administration panel and `/api/v1/admin/users` become available to those accounts after restart. Keep the ID list limited to trusted operators.

Caddy obtains and renews certificates automatically when public DNS and inbound ports 80/443 reach the host. For local-only evaluation, use `localhost` and configure Caddy's local certificate trust as described by Caddy before relying on secure cookies.

## Backups and restore

The runtime API and schema migrator use separate database credentials from the PostgreSQL bootstrap superuser. The role initialization script runs only when PostgreSQL creates a new data volume; existing databases need an explicit role/grant migration before using this Compose stack.

Create a PostgreSQL custom-format backup with `./deployment/backup.ps1`. Store copies outside the host and protect them as sensitive data; they contain account, session, community and message records. The script writes into `./backups` by default. Backups are not validated merely by existing. During the Phase 1 audit, the documented workflow was exercised with a fresh Compose volume: all migrations ran, two accounts exchanged a message, a backup was restored, and the restored health endpoint, session, and message history were verified. Repeat this process on the target host and on a scheduled basis before relying on it for operations.

To restore, stop the server and run `./deployment/restore.ps1 -BackupFile <path>`. This replaces database contents. The restore scripts keep each object's recorded owner, so the `rustchat_app` and `rustchat_migrator` roles must already exist, as they do in a database created by the Compose stack. A database restored with an earlier copy of these scripts left every table owned by the superuser, which makes the next `migrate` fail with `permission denied`; restoring the same backup again with the current script repairs it. Afterward, start the stack and check health and sign-in. For operational validation, restore a recent backup into an isolated test instance and verify migrations, account sign-in, and message history before relying on the backup process.

For attachments, use a paired snapshot so database metadata and file bytes come from one quiesced point in time:

```powershell
./deployment/backup-full.ps1
./deployment/restore-full.ps1 -SnapshotDirectory ./backups/rustchat-snapshot-<timestamp>
```

The full backup stops every Compose `server` replica, creates the PostgreSQL dump, copies the configured bucket and available CORS/lifecycle configuration into one snapshot directory, writes `snapshot.json`, and restarts the server. It requires AWS CLI credentials configured through the S3 variables and the target bucket to be reachable. Keep snapshots encrypted and off-host. Full restore requires an **empty object bucket**, stops the API, restores bucket contents/configuration and PostgreSQL, and starts the API only after both succeed; on failure it leaves the API stopped to avoid serving mismatched data. Test restore in an isolated deployment first. Object-byte transfer and checksum recovery were validated against a local Garage S3-compatible instance; this does not replace a rehearsal using the production provider and its credentials.

### Rehearsing restores

`python3 deployment/test-restore.py` runs `backup.sh`, `restore.sh` and, where PowerShell is installed, `restore.ps1`, `backup-full.ps1` and `restore-full.ps1` against a disposable database and bucket, then removes them. It needs Docker, the AWS CLI and a built `rustchat-server`. CI runs it on every push. It does not replace a rehearsal with your own storage provider and data.

### Verifying backups automatically

A backup you have never restored is a hope, not a backup. `deployment/verify-backup.sh <file>` restores a dump into a **throwaway database** on the same PostgreSQL server (the live database is never touched), runs consistency checks, drops the scratch database and exits non-zero if anything is wrong. It checks that the file is readable (and, with `RUSTCHAT_MAX_BACKUP_AGE_HOURS`, recent), that `pg_restore` finishes without errors, that every migration is recorded as successful (matching the number of migration files when run from the repository, or `RUSTCHAT_EXPECTED_MIGRATIONS`), that the core tables exist, that no message points at a missing conversation, that conversation counters are not behind their messages, that the application database role can use the restored tables, and that the backup contains users (`RUSTCHAT_ALLOW_EMPTY_BACKUP=1` for a brand new instance). It prints how long the restore took.

```sh
RUSTCHAT_ENV_FILE=deployment/.env deployment/backup.sh /srv/rustchat-backups        # take a backup (Linux and macOS)
RUSTCHAT_ENV_FILE=deployment/.env RUSTCHAT_MAX_BACKUP_AGE_HOURS=26     sh deployment/verify-backup-monitored.sh "$(ls -t /srv/rustchat-backups/*.dump | head -1)"     # verify and record the result
python3 deployment/backup-status.py                                                 # show creation and verification status
```

Run both from cron (for example backup at 02:00, verify at 02:30) and alert on a non-zero exit. The monitored wrapper records the latest verification result and the most recent successful verification separately. `backup-status.py` reads these markers without accessing backup contents; it exits non-zero for missing, stale or failed checks. Use `--require-full` if paired snapshots are required, and adjust `--backup-max-hours` or `--verification-max-hours` for your schedule. The status does not validate attachment objects, off-host copies or recoverability on another machine. `backup.sh`, `restore.sh` and `verify-backup.sh` are the POSIX counterparts of the PowerShell scripts; set `PGHOST` (and `PGUSER`, `PGPASSWORD`) to use them against a PostgreSQL server directly instead of the Compose database. The continuous-integration `restore-check` job runs the same scripts on every change: it migrates a fresh database, creates data through the API, backs it up, verifies the restore, and confirms a damaged dump is rejected.

### Recovery objectives

These are targets for you to confirm on your own hardware, not guarantees:

- **Recovery point objective (RPO):** at most the time since the last good backup. With the daily schedule above, up to 24 hours of messages and changes can be lost. Run backups more often if that is too much; every dump is a full copy, so size and frequency trade against each other. There is no continuous archiving (point-in-time recovery) in this baseline.
- **Recovery time objective (RTO):** the time to start a database, restore the newest dump and restart the stack. `verify-backup.sh` reports the restore step; on a small test instance it took a few seconds, and it grows with the database size, so re-measure as yours grows. Add the time to provision a replacement host and restore DNS if the whole host is lost, and keep the `.env` file, the Caddy volume (certificates) and `RUSTCHAT_MFA_ENCRYPTION_KEY` backed up separately: a database dump alone does not restore two-step verification.
- Keep copies off the host, encrypted, and rehearse a full restore onto a spare machine at least once.

## Upgrade and rollback

Keep a copy of the current `deployment/.env` and the exact server and web image tags used by that release. Use a new, immutable tag for each release; do not reuse `latest` or overwrite a tag that may be needed for rollback. The example environment file has separate `RUSTCHAT_SERVER_IMAGE` and `RUSTCHAT_WEB_IMAGE` settings so Compose can retain both versions. It also exposes the database connection pool size, group member cap, and login/registration rate thresholds; rate-limit windows remain fixed in this baseline.

Upgrade in this order:

1. Build or publish the server image with its release tag and the web image with its matching release tag. Set both image values in `deployment/.env` and keep the previous environment file and images available.
2. Create a database backup with `./deployment/backup.ps1` and confirm that the backup file exists and is readable.
3. Stop the running API to avoid serving requests while applying schema changes: `docker compose --env-file deployment/.env -f deployment/compose.yml stop server`.
4. Apply the new schema with `docker compose --env-file deployment/.env -f deployment/compose.yml --profile operations run --rm migrate`.

   **Message search index (upgrading an existing install).** Message search uses PostgreSQL's `pg_trgm` extension for a fast index. The migration role cannot create extensions, so new installs get it from `deployment/postgres-init.sh`; on an install created before search existed, run this once as the database superuser, before or after step 4: `docker compose --env-file deployment/.env -f deployment/compose.yml exec db psql -U rustchat -d rustchat -c "CREATE EXTENSION IF NOT EXISTS pg_trgm;"`. Do it **before** step 4 and the migration builds the index itself. If you do it after, either run the migration again or create the index by hand: `CREATE INDEX IF NOT EXISTS messages_content_trgm_idx ON messages USING gin (content gin_trgm_ops) WHERE deleted_at IS NULL;` (as the role that owns `messages`, `rustchat_migrator`). Without the extension the upgrade still succeeds and search still works, only more slowly on large histories, and the server logs a warning at startup until the index exists.
5. Start the release: `docker compose --env-file deployment/.env -f deployment/compose.yml up -d server web`.
6. Check `https://$RUSTCHAT_DOMAIN/healthz`, sign-in, and a representative conversation workflow. Retain the previous images and backup until the release has been accepted.

Database migrations are forward-only in this baseline. If a release fails after a migration has changed the schema, stop the API, restore the pre-upgrade backup with `./deployment/restore.ps1 -BackupFile <backup-path>`, restore the saved environment file with the previous image tags, then start `server` and `web` again. This replaces the database with its pre-upgrade state, so writes made after that backup are lost. If the migration did not run or made no schema change, redeploy the previous tagged images without restoring the database. Test this rollback procedure on an isolated copy before using it for a production incident.

## Running more than one server instance

The server is stateless apart from PostgreSQL, so you can run several replicas for capacity or to upgrade without downtime: `docker compose --env-file deployment/.env -f deployment/compose.yml up -d --scale server=2`. Caddy discovers the replicas through Docker DNS and spreads connections across them; WebSocket clients need no sticky routing. Realtime events, outbox dispatch and presence are coordinated through PostgreSQL (ADR 0014), so a message sent through one replica reaches clients connected to another.

- Each replica opens its own database pool (`RUSTCHAT_DB_MAX_CONNECTIONS`, default 10) plus a connection that listens for events, so size PostgreSQL's `max_connections` for all replicas together.
- The general API rate limits (reads, writes, sends, creations) are counted per replica, so the effective limit grows with the replica count; the authentication limits are shared.
- A replica that crashes leaves its users "online" for up to a minute without an offline event, and requests in flight to a replica that is stopped can fail once (an HTTP 502) before Caddy stops using it; clients retry and WebSockets reconnect and resynchronize.
- Run the `migrate` job once, before starting new replicas of a release that adds migrations.

## Operations and limits

- Migrations are explicit: run the `migrate` profile before starting a release that adds migrations. The server does not migrate automatically.
- Keep release-specific image tags and a pre-upgrade database backup; this runbook does not make schema migrations reversible.
- PostgreSQL data and Caddy certificates/configuration persist in named volumes.
- Use a firewall, restrict host access, rotate secrets, monitor disk space, and retain encrypted off-host backups.
- The server exposes low-cardinality HTTP response totals, database readiness, and optional authenticated attachment-bucket readiness at `/metrics` on the private Compose network; Caddy blocks external access. Run `docker compose --env-file deployment/.env -f deployment/compose.yml --profile monitoring up -d prometheus` to start Prometheus, Alertmanager, node-exporter and blackbox-exporter. Prometheus retains 15 days of samples and its UI listens only on `127.0.0.1:9090`; access a remote host through an SSH tunnel. Docker DNS discovery scrapes each `server` IPv4 address separately. An alert detects missing targets, but DNS discovery cannot know the desired replica count or detect an otherwise healthy replica that has disappeared from DNS.

### Monitoring integrations and delivery

- Configure `deployment/monitoring/targets/livekit.json` and optionally `storage.json` with file-discovery arrays, for example `[{"targets":["https://voice.example/"],"labels":{"service":"livekit"}}]`. Leave a file as `[]` when that integration is intentionally disabled; no blackbox probe or missing-target alert exists until configured. Do not include credentials or sensitive query parameters in targets. Prometheus reloads target files automatically. LiveKit uses a 2xx HTTP probe. The optional unauthenticated storage probe checks endpoint reachability only. Independently, when attachment storage is configured, each backend's private `/metrics` performs a signed `HeadBucket` request with the configured application credentials and exposes `rustchat_storage_configured` and `rustchat_storage_ready`; a failed or three-second-timed-out check raises an alert after two minutes. Grant the S3-compatible credentials permission for `HeadBucket` (AWS S3 requires `s3:ListBucket`). This checks bucket access, not object read/write, browser CORS, or media flow. No endpoint, bucket name, credentials, or raw error is included in these metrics. When storage is disabled, the ready gauge is absent and no storage-access alert fires.
- On Linux, node-exporter mounts the host root read-only, shares the host PID namespace, and watches root filesystem free space. This exposes host filesystem and process metadata to the exporter container; use a dedicated host and restrict access to the private monitoring network. Docker Desktop reports its Linux VM filesystem rather than the Windows/macOS host's real disk; monitor those hosts separately. Other mount points and external storage need separate rules.
- Successful `backup.sh` and `backup.ps1` runs write a database-success marker; `backup-full.ps1` also writes a separate full-snapshot marker only after its manifest is written. `verify-backup-monitored.sh` records the latest scratch-restore verification result and last successful verification. The default marker directory is `deployment/monitoring/textfile`, and `RUSTCHAT_MONITOR_TEXTFILE_DIR` can override it (the node-exporter mount must match). Alerts cover missing or stale database backups, stale full snapshots, failed verification, missing verification and verification older than seven days. A never-created full marker does not alert, so configure a separate missing-full alert if full snapshots are required. Verification tests a database dump on the current server; it does not verify attachment files or recovery on another host. Backup scripts must run from the repository root with write permission for the marker directory; a marker write failure makes the script report failure even if the dump was created.
- By default Alertmanager has an empty receiver and **does not deliver notifications**. Copy `deployment/monitoring/alertmanager.webhook.example.yml` outside the repository, replace its URL with a private receiver you control, and set `RUSTCHAT_ALERTMANAGER_CONFIG` to that file's absolute path in the operator's environment or ignored `deployment/.env`. Restrict file permissions because webhook URLs can be secrets, then recreate the monitoring profile. Prometheus sends firing alerts to Alertmanager, which groups and retries them. Use an actual receiver and verify a test notification; the shipped example URL is not a real destination. Alertmanager cannot deliver its own outage alert while it is down, so monitor its status independently. `deployment/monitoring/test-alert-delivery.py` exercises a synthetic alert against a temporary local receiver with Docker Desktop, without contacting an external service.
- These checks and alerts do not establish a tested disaster-recovery objective. Alert thresholds assume daily backups; adjust them and review backup requirements for your deployment. Exporter and alert delivery services are optional third-party containers and are not covered by Rust/npm dependency scans.

Outgoing webhooks are disabled unless `RUSTCHAT_OUTGOING_WEBHOOK_KEY` is set to 32 random bytes encoded as 64 hexadecimal characters (`openssl rand -hex 32`). Use the same secret on every backend replica, and back it up separately from the database. Losing or changing it invalidates existing destinations and receiver signing secrets; delete and recreate integrations. Apply migration 0056 before enabling the worker. Only public HTTPS destinations are supported.

Optional `RUSTCHAT_PRIVATE_DUPLICATE_LIMIT` controls how many matching messages a sender can send or edit across DMs and groups per minute (0 disables; 1–100 enables). Set the same value on every replica. One-minute normalized text hashes are sensitive; backup retention is separate.
