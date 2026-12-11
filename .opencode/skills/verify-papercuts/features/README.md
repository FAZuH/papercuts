# Papercuts verification map

This directory is the maintained source for verifying the user-facing behavior of papercuts. Read the index before driving the app, then use the matching feature file as the recipe.

## Baseline preconditions

- Build once: `cargo build --release` in the repo root.
- Fresh isolated store per run: `export PAPERCUTS_VERIFY_DIR="$(mktemp -d /tmp/opencode/papercuts-verify.XXXXXX)"`.
- Put the control helper on `PATH`: `export PATH="$PWD/.opencode/skills/verify-papercuts/scripts:$PATH"`.
- Clock pinned by the helper (`PAPERCUTS_NOW=2026-07-09T18:30:00.123456Z`) so IDs in evidence are reproducible; identical re-`add` therefore dedupes (`changed:false`).
- Run `control-papercuts doctor` and require every line to start `ok`.
- Never drive the default global store; the helper injects `--file $PAPERCUTS_VERIFY_DIR/log.jsonl` and unsets the discovery env vars.

## Driving conventions

- Start every recipe from an empty store unless its preconditions say otherwise.
- Drive only through `control-papercuts cli -- ...` (or `mcp`/`serve`/`post` for MCP). Do not pass `--file` yourself.
- Treat every command as literal. Keep quoted text and flags unchanged.
- Errors go to stderr as an error envelope; stdout successes are one JSON envelope (`md`/`table` list formats are the raw-output exceptions). Record exit codes.
- Restore or discard the disposable store after a mutation; never remove proof artifacts (transcript + saved stdout under `evidence/`).

## Proof and skip reporting

- Capture the user action and the resulting state: envelope + a second read (`list`) after any mutation.
- CLI proof includes the command, stdout, stderr, and exit code.
- Record the feature ID and entry point used with every artifact.
- Report an unreachable path with the attempted command and the unmet precondition.
- Do not report a skipped entry point as verified through a different path.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior. It then uses exactly four H2 sections in this order.

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with control-papercuts` starts with `Preconditions:` and uses labeled bullets that pair each user action with an exact command and observable result.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

Keep implementation details out of the map. Name only user paths, stable handles, required state, commands, and observable proof.

## Features

- [Add a papercut](./add.md) covers positional and stdin text, flags, dry-run, and fixed-clock dedupe.
- [List papercuts](./list.md) covers ordering, filters, limit/truncation, and the json/md/table formats.
- [Resolve papercuts](./resolve.md) covers single and multi-ID resolve, prefixes, dry-run, and atomic aborts.
- [Schema and doctor](./doctor-schema.md) covers the machine contract and log validation, including torn/malformed fixtures.
- [MCP server](./mcp.md) covers the stdio and HTTP JSON-RPC surfaces, tools, resources, and bearer auth.