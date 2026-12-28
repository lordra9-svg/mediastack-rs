# mediastack-rs

A unified self-hosted media-stack control plane for the Rust *arr applications
(`radarr-rs`, `sonarr-rs`, `lidarr-rs`, `readarr-rs`, and `prowlarr-rs`).
The project is MIT licensed and clean-room.

A built-in web control panel is served at `/` (static HTML/CSS/JS with a strict
self-only Content-Security-Policy). It supports setup/login, service health,
unified library browsing with item details and monitored-state editing, a
request/watchlist queue, release search, application indexer sync, and service management.

The public API lives under `/api/v1`:

- `GET /health`
- First-run auth under `/api/v1/auth`: `status`, `setup`, `login`, `logout`, `me`; `status` returns `authRevision` and the current cookie session identity (`sessionId`, or `null` when unauthenticated), `setup`/`login` accept an optional `authRevision` and reject stale attempts with 409, and `logout` atomically revokes all sessions and advances the revision. Session cookies are revision-scoped (`mediastack_session_r<revision>`), so a delayed response from an older revision cannot overwrite a newer sign-in cookie; logout clears only the cookie for the revision it revoked and rejects cross-origin browser requests.
- `GET /api/v1/system/status`
- Managed service registry: `GET/POST /api/v1/service`, `GET/PUT/DELETE /api/v1/service/{id}` (`DELETE` accepts an optional optimistic `version` query parameter)
- `POST /api/v1/service/test` validates configuration and checks the remote native system-status endpoint; when `id` is supplied, a blank or masked `apiKey` tests with the stored key only for an enabled service and only when the optional `version` still matches (unless `baseUrl` changes, which requires an explicit key), and the row is rechecked after queueing before the probe is sent
- `GET /api/v1/status` aggregates health/version status from enabled services
- `GET /api/v1/library?kind=...&query=...` aggregates normalized library items from enabled Radarr/Sonarr/Lidarr/Readarr services (per-service errors are reported in the group)
- `GET /api/v1/library/{serviceId}/{remoteId}` returns normalized details for one remote library item; `PUT /api/v1/library/{serviceId}/{remoteId}` with `{ version, monitored, sessionId? }` requires the managed service's current optimistic `version` (stale values return 409) and returns 202 with `Location` and the updated item. Browser-session callers must send the current `sessionId` from auth status (missing returns 400 and a changed session returns 409); API-key callers are not bound to a browser session. Updates fetch the remote resource, change only `monitored`, revalidate the service under a per-service write gate shared with service edits, send `If-Match` when the service supplied a strong ETag (HTTP 412 maps to 409), PUT the full resource back for native *arr compatibility, and require the response to confirm the requested `monitored` value; remote 404s map to 404, precondition failures to 409, and other remote or unconfirmed failures to 502. The managed service version protects configuration changes, not independent edits made directly on the remote service; services that do not support conditional writes can still be overwritten between the read and write, so reload before editing and verify remote state when concurrent external edits are possible
- `GET /api/v1/search?query=...&limit=...` aggregates search results from enabled `prowlarr-rs` services
- `POST /api/v1/sync` with optional `{ "forceSync": true }` triggers application indexer sync on every enabled Prowlarr service and returns `[{ serviceId, serviceName, result?, error? }]` with per-service results or sanitized errors (partial failures do not fail the request)
- Request/watchlist queue: `GET/POST /api/v1/request`, `GET/PUT/DELETE /api/v1/request/{id}` stores wanted/requested/available media items linked to a managed service and optional remote library id. `GET /api/v1/request` returns `{ historyId, sessionId, requests }`; every mutation must send that database-history `historyId` (`POST`/`PUT` field or `DELETE` query parameter) so a stale panel cannot target rows recreated after restoring a pre-upgrade database snapshot. Browser-session callers also receive their current `sessionId` from the queue response (and auth status) and must send it on every mutation; a missing value returns HTTP 400 and a session that changed after the queue was loaded (for example after another tab signs in or out) returns HTTP 409. API-key callers receive `sessionId: null` and are not bound to a browser session. `PUT` replaces editable fields, preserves status when omitted, and accepts an optional optimistic `version`; `DELETE` also accepts an optional optimistic `version` query parameter

Supported managed service kinds and native status endpoints:

| Kind | Status endpoint |
|---|---|
| `radarr` | `/api/v3/system/status` |
| `sonarr` | `/api/v3/system/status` |
| `lidarr` | `/api/v1/system/status` |
| `readarr` | `/api/v1/system/status` |
| `prowlarr` | `/api/v1/system/status` |

Native service API keys are masked as `********` in responses. The placeholder
preserves the stored key on update; changing `baseUrl` requires entering the API
key again. Outbound requests send `X-Api-Key` (never the key in a URL), disable
automatic `Referer`, follow only same-origin redirects, enforce timeouts, and
bound response bodies (1 MiB for status and library item details, 4 MiB for application sync, 8 MiB for search and library collections).

## Web panel transport security

Do not enter credentials in the built-in panel over plain HTTP on an untrusted
network: setup/login passwords, session cookies, and managed-service API keys
are sent with the request and can be observed in transit. Put MediaStack behind
an HTTPS reverse proxy, set `MEDIASTACK_RS_SECURE_COOKIES=true`, and access the
panel over HTTPS. The reverse proxy must preserve the browser-facing `Host`
header (including any non-default port, for example with nginx
`proxy_set_header Host $http_host;`): logout and cookie-authenticated unsafe
API requests (`POST`/`PUT`/`DELETE`) compare `Origin` with `Host` and return
403 cross-origin, so the proxy must not rewrite `Host` to the backend authority.
API-key requests and non-browser clients that omit `Origin` are unaffected.
Verify sign
out through the proxy after changing its configuration. The panel refuses to
load over plain HTTP on a non-loopback
host and makes no API requests there; localhost HTTP remains available for local
development. A browser may still attach an existing session cookie to the
initial page request over plain HTTP, so use HTTPS with
`MEDIASTACK_RS_SECURE_COOKIES=true` and revoke existing sessions if a cookie may
have been sent over plain HTTP.

## Run

```bash
cargo run
```

Defaults:

- Listen: `0.0.0.0:7979`
- Database: `sqlite://data/mediastack-rs.db?mode=rwc`

Environment:

| Variable | Default |
|---|---|
| `MEDIASTACK_RS_HOST` | `0.0.0.0` |
| `MEDIASTACK_RS_PORT` | `7979` |
| `MEDIASTACK_RS_DATABASE_URL` | `sqlite://data/mediastack-rs.db?mode=rwc` |
| `MEDIASTACK_RS_API_KEY` | generated on first use and stored in the database |
| `MEDIASTACK_RS_SECURE_COOKIES` | `false` (set `true` behind HTTPS) |
| `MEDIASTACK_RS_SYNC_INTERVAL_SECONDS` | unset (disabled; when set, must be `0` or at least `60`) |

When `MEDIASTACK_RS_SYNC_INTERVAL_SECONDS` is set to a value of at least 60,
the hub runs a non-forced Prowlarr application sync across enabled Prowlarr
services at that interval, starting one full interval after startup. Each run
logs a summary and any per-service errors; sync failures do not stop future
runs. Changes to the interval require a restart.

## API examples

```bash
# First-run setup
curl -X POST http://localhost:7979/api/v1/auth/setup \
  -H 'content-type: application/json' \
  -d '{"username":"admin","password":"a-long-password"}'

# Register a remote Rust *arr service
curl -X POST http://localhost:7979/api/v1/service \
  -H 'x-api-key: <key>' \
  -H 'content-type: application/json' \
  -d '{"name":"Radarr","kind":"radarr","baseUrl":"http://127.0.0.1:7878","apiKey":"<radarr-api-key>"}'

# Aggregate status and search through Prowlarr
curl -H 'x-api-key: <key>' http://localhost:7979/api/v1/status
curl -H 'x-api-key: <key>' 'http://localhost:7979/api/v1/search?query=matrix&limit=50'
```

## Database migrations and rollback

SQLx records applied migrations in `_sqlx_migrations`. Once a migration is
applied, an older binary that only embeds earlier migrations rejects the
database at startup under default SQLx validation. Before upgrading, stop the
server and take a verified backup of the SQLite database. To restore an earlier
binary, stop the server, restore the verified pre-upgrade backup, and start the
earlier binary. Because a snapshot can also restore sessions logged out after
the backup, invalidate sessions before starting the earlier binary if needed,
for example with `DELETE FROM sessions;`. Before rolling back to a binary that
predates optimistic version checks, drain open browser panels and revoke their
sessions: older binaries ignore submitted `version` fields and can accept stale
form writes over newer changes. Panels check `versionedMutations` in
`/api/v1/system/status` before writes and refuse to mutate a server that does
not advertise it; they also check `libraryItemMutations` before remote library
item updates. Draining remains the safe procedure. Restoring a
pre-upgrade snapshot regenerates the request history id when migration 3 is
applied, so request mutations from panels loaded against the previous database
history are rejected with HTTP 409 until the panel reloads the queue. A SQLite
restore can also reuse a managed service id/version pair for a different
configuration than the one an open panel loaded; reopen library item details
against the intended service before saving and verify remote state after any
interrupted write.

## Static musl build

```bash
rustup target add x86_64-unknown-linux-musl
MUSL_CC=/path/to/x86_64-linux-musl-gcc ./scripts/build-musl.sh
```

The result is a static-pie binary at
`target/x86_64-unknown-linux-musl/release/mediastack-rs`.

## Test

```bash
cargo test
```

## Architecture

```text
HTTP (Axum)  ->  services  ->  repository traits  ->  SQLite implementation
                      |
                      +-> bounded outbound HTTP client -> Rust *arr services
```

- Managed services are stored in SQLite with optimistic versions and masked API keys.
- Outbound status/search calls share a four-slot concurrency pool; library calls use an isolated two-slot pool so library reads cannot starve status or search, plus a process-wide two-request library admission budget.
- Search queries enabled `prowlarr` services and wraps results with their service id/name.
- Partial search results are returned if at least one Prowlarr succeeds; 502 is returned when all fail.
- The request/watchlist queue validates kind, title, year, status, optional service-kind matching, and optional remote id; duplicate kind/title/year entries return HTTP 409. Deleting a linked service atomically clears the link and advances the request `version`/`updated_at`; changing a service kind while linked requests would no longer match is rejected, and database triggers enforce service-link consistency under concurrent writes.
- Library item detail reads and monitored updates share the isolated library admission and concurrency budgets and retain admission through serialization and chunked response delivery like the aggregate library route. Updates revalidate the service after the remote read under a per-service write gate shared with service edits, merge the requested `monitored` value into the freshly fetched resource, use an upstream strong ETag precondition when available, and require the upstream response to confirm the requested value before reporting success.
- Library groups normalize common `id`/title/year/monitored/path fields; groups are bounded to 5,000 filtered items and 1 MiB per service, and 20,000 items / 4 MiB total, setting `truncated: true` when items were trimmed. The response envelope is `{ groups, groupsTruncated }`; emitted groups preserve per-service metadata/errors, and `groupsTruncated: true` signals groups omitted because group metadata alone exceeded the remaining response budget. Library requests are admitted under a process-wide two-request budget covering serialization and chunked response delivery (30-second absolute delivery deadline enforced through body consumption, with timeout surfaced as a body error, and the deadline task releases admission and drops unsent body bytes even if body polling stalls); excess concurrent requests receive HTTP 429. Byte budgets include JSON envelope/array/group framing and metadata.
