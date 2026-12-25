# mediastack-rs docs

- `../README.md`: setup, configuration, API overview, migrations, and architecture.
- API base path: `/api/v1`.
- Current scope: authentication, system status, managed-service registry, remote status aggregation, unified library aggregation across Radarr/Sonarr/Lidarr/Readarr (with item/group truncation flags, byte/item caps, isolated concurrency, and a process-wide admission budget with chunked delivery deadline), and unified Prowlarr-backed search.
- Built-in web UI at `/` for setup/login, service health, unified library browsing, release search, and service management; deploy behind HTTPS (use `MEDIASTACK_RS_SECURE_COOKIES=true`); the panel disables sign-in/service management over non-loopback plain HTTP.
- Planned next: request/watchlist flows, richer UI detail views/edit flows, shared auth/secret handling with the app crates, in-process shared core.
