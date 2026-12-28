# mediastack-rs docs

- `../README.md`: setup, configuration, API overview, migrations, and architecture.
- API base path: `/api/v1`.
- Current scope: authentication, system status, managed-service registry, remote status aggregation, unified library aggregation across Radarr/Sonarr/Lidarr/Readarr (with item/group truncation flags, byte/item caps, isolated concurrency, and a process-wide admission budget with chunked delivery deadline), individual library item details and optimistic monitored updates (with browser-session binding, upstream strong ETag preconditions when available, service revalidation against concurrent config edits, and upstream response confirmation; admission is retained through response delivery), unified Prowlarr-backed search, and a local request/watchlist queue with optimistic versions, service-link guards, and database-history plus browser-session identity tokens required on mutations.
- Built-in web UI at `/` for setup/login, service health, unified library browsing with item details and monitored-state editing, request/watchlist management, release search, and service management; deploy behind HTTPS (use `MEDIASTACK_RS_SECURE_COOKIES=true`); the panel refuses to load over non-loopback plain HTTP.
- Optional scheduled Prowlarr application sync via `MEDIASTACK_RS_SYNC_INTERVAL_SECONDS` (non-forced, starts one interval after startup, logs per-run summaries and per-service errors).
- Planned next: deeper *arr parity (metadata/profiles) and broader unified detail/edit flows.
