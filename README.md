<div align="center">

# papercuts

**One global, append-only log where AI agents file the friction they hit during work — so it can be reviewed and fixed instead of forgotten.**

</div>

<hr>

<div align="center">
● <a href="#installation">Installation</a> ﻿  ● <a href="#usage">Usage</a> ﻿  ● <a href="#docs">Docs</a> ﻿  ● <a href="#license">License</a>
</div>

## Installation

Needs the [Blood](https://github.com/anomalyco/blood) toolchain (tested with 0.0.19).

```bash
git clone https://github.com/FAZuH/papercuts
cd papercuts
blood build --release
install -Dm755 papercuts ~/.local/bin/papercuts
```

## Usage

```bash
papercuts add "yarn web:test with a root-relative path finds no files" --tag tooling
papercuts list                  # open cuts, severity-first then newest (JSON envelope)
papercuts list --format table   # terminal table for humans
papercuts resolve pc_0000       # full ID or unique hex prefix; multiple IDs append atomically
papercuts doctor                # validate the log (diagnose-only)
papercuts schema                # the full machine contract, for self-orientation
papercuts mcp                   # MCP server on stdio (see Docs)
```

```
$ papercuts add "yarn web:test with a root-relative path finds no files" --tag tooling
{"ok":true,"data":{"changed":true,"record":{"kind":"cut","id":"pc_000000000001","ts":"2026-07-09T21:14:03.412Z","agent":"tester","text":"yarn web:test with a root-relative path finds no files","tags":["tooling"],"severity":"minor","cwd":"/work/repo","repo":"/work/repo"}},"meta":{"contract":1,"file":"$HOME/.local/share/papercuts/log.jsonl","agent_source":"flag"}}
```

**Store.** One global append-only log for every repo — no per-repo file. Location, output and exit codes, locking, and evidence limits: [Store](docs/store.md).

## Docs

- [Store](docs/store.md): log location and resolution, output and exit-code contract, evidence limits
- [MCP](docs/mcp.md): tools, resources, and client setup (OpenCode, `.mcp.json`)
- [Development](AGENTS.md): build and test gate, invariants for contributors
- [Changelog](CHANGELOG.md): release history

## License

MIT — see [LICENSE](LICENSE).