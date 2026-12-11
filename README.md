<div align="center">

# papercuts

**One global, append-only log where AI agents file the friction they hit during work — so it can be reviewed and fixed instead of forgotten.**

</div>

<hr>

<div align="center">
● <a href="#installation">Installation</a> ﻿  ● <a href="#usage">Usage</a> ﻿  ● <a href="#docs">Docs</a> ﻿  ● <a href="#license">License</a>
</div>

## Installation

```bash
git clone https://github.com/FAZuH/papercuts
cd papercuts
cargo install --path .
```

Requires GitHub access to this private repository.

## Usage

```bash
papercuts add "yarn web:test with a root-relative path finds no files" --tag tooling
papercuts list                  # open cuts, severity-first then newest (JSON envelope)
papercuts list --format table   # terminal table for humans
papercuts resolve pc_2cf0       # full ID or unique hex prefix; multiple IDs append atomically
papercuts doctor                # validate the log (diagnose-only)
papercuts schema                # the full machine contract, for self-orientation
papercuts mcp                   # MCP server on stdio (see Docs)
```

```
$ papercuts add "yarn web:test with a root-relative path finds no files" --tag tooling
{"ok":true,"data":{"changed":true,"record":{"kind":"cut","id":"pc_2cf05a0bc400","ts":"2026-07-09T21:14:03.412Z","agent":"tester","text":"yarn web:test with a root-relative path finds no files","tags":["tooling"],"severity":"minor","cwd":"/work/repo","repo":"/work/repo"}},"meta":{"contract":1,"file":"$HOME/.local/share/papercuts/log.jsonl","agent_source":"flag"}}
```

**Store.** One global append-only JSONL file for every repo; there is no per-repo file and no `-g` flag. Resolution order: `--file PATH` > `PAPERCUTS_FILE` > `PAPERCUTS_DATA_DIR/log.jsonl` > `<data_dir>/papercuts/log.jsonl` (`$XDG_DATA_HOME`, else `~/.local/share` on Linux). Each record stores the cwd and repo root it was filed from. A missing default file is an empty result (exit 0), not an error.

- stdout is one JSON envelope per command; errors go to stderr with stable codes and exit codes (0, 2, 65, 66, 70, 74, 75 retryable lock timeout, 77, 78). `papercuts schema` returns the whole contract.
- File it and keep working: `papercuts add "<friction>" --tag <area>`, severity `minor|major|blocker`.
- Concurrent writers are safe: advisory lock, append-only writes, torn-tail healing. `resolve` appends an event; history is never rewritten.
- Evidence on `add`: `--cmd`, `--exit`, `--stderr-file` (regular UTF-8 file, at most 1 MiB, stored redacted at most 4096 bytes), `--evidence`. Redaction is best-effort — never feed raw environment dumps.

## Docs

- [MCP](docs/mcp.md): tools, resources, and client setup (OpenCode, `.mcp.json`)
- [Design](docs/plans/2026-07-09-papercuts-design.md): normative contract; the global-only store amendment is recorded in AGENTS.md
- [Development](AGENTS.md): build and test gate, invariants for contributors
- [Changelog](CHANGELOG.md): release history

## License

MIT — see [LICENSE](LICENSE).