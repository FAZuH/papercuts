# Changelog

## [0.3.0] - 2026-12-11

### Added

- MCP server (`papercuts mcp`): tools for add/list/resolve/doctor/schema plus contract/log resources over stdio.
- `PAPERCUTS_DATA_DIR` env var: directory holding `log.jsonl`, overriding the system data dir.

### Changed

- Store is global-only: default log is `<data_dir>/papercuts/log.jsonl` for every repo (breaking: no per-repo `.papercuts.jsonl` discovery).
- Dependencies updated to latest releases (jiff 1, sha2 0.11, dirs 7, clap 4.6, serde 1.0.230).

### Removed

- `-g`/`--global` flag (the store is always global).
- Tracked per-repo `.papercuts.jsonl` file (name gitignored).

## [0.2.0] - 2026-07-16

### Added

- Attach bounded evidence to `add` with `--cmd`, `--exit`, `--stderr-file`, and `--evidence`.
- Resolve multiple IDs or unique prefixes atomically in one `resolve` command.

### Changed

- Redact common credential assignments, authorization values, high-entropy tokens, and URL userinfo before evidence is returned or stored. Redaction remains best-effort.
- Reject non-regular, non-UTF-8, and larger-than-1-MiB stderr inputs; truncate sanitized stored stderr to 4096 UTF-8 bytes.
- Preserve the single-ID resolve response while returning sorted, deduplicated records for multi-ID resolves and warnings for already-resolved IDs.
- Expand `schema` with the evidence record and multi-ID resolve contracts.
- Expand doctor/fold test coverage for malformed records, duplicate cuts, ID conflicts, orphan resolves, conflict markers, torn lines, and append recovery.
- Limit the published crate to source, tests, and release documentation.

### Fixed

- Roll back failed batch appends so partial multi-resolve writes do not corrupt the append-only log.
- Accept leading-hyphen values for evidence and resolution notes without swallowing later options.
- Preserve paths and URLs during best-effort credential redaction while covering token-only URL userinfo and lowercase compound credential keys.

## [0.1.0] - 2026-07-10

- Initial release.