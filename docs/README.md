# mediastack-rs docs

- `../README.md`: setup, configuration, API overview, migrations, and architecture.
- API base path: `/api/v1`.
- Current scope: authentication, system status, managed-service registry, remote status aggregation, unified library aggregation across Radarr/Sonarr/Lidarr/Readarr (with item/group truncation flags, byte/item caps, isolated concurrency, and a process-wide admission budget with chunked delivery deadline), and unified Prowlarr-backed search.
- Planned next: request/watchlist flows, frontend UI, shared auth/secret handling with the app crates, in-process shared core.
