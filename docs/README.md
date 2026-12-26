# mediastack-rs docs

- `../README.md`: setup, configuration, API overview, migrations, and architecture.
- API base path: `/api/v1`.
- Current scope: authentication, system status, managed-service registry, remote status aggregation, unified library aggregation across Radarr/Sonarr/Lidarr/Readarr (with item/group truncation flags, byte/item caps, isolated concurrency, and a process-wide admission budget with chunked delivery deadline), unified Prowlarr-backed search, and a local request/watchlist queue with optimistic versions, service-link guards, and database-history plus browser-session identity tokens required on mutations.
- Built-in web UI at `/` for setup/login, service health, unified library browsing, request/watchlist management, release search, and service management; deploy behind HTTPS (use `MEDIASTACK_RS_SECURE_COOKIES=true`); the panel refuses to load over non-loopback plain HTTP.
- Planned next: richer UI detail views/edit flows, shared auth/secret handling with the app crates, in-process shared core.
