# Store and contract

## Location

One global append-only JSONL file for every repo. There is no per-repo file and no `-g` flag.

Resolution order:

1. `--file PATH`
2. `PAPERCUTS_FILE`
3. `PAPERCUTS_DATA_DIR/log.jsonl`
4. `<data_dir>/papercuts/log.jsonl` (`$XDG_DATA_HOME`, else `~/.local/share` on Linux)

Each record stores the cwd and repo root it was filed from. A missing default file is an empty result (exit 0), not an error.

## Output and exit codes

stdout is one JSON envelope per command. Errors go to stderr with stable codes and exit codes (0, 2, 65, 66, 70, 74, 75 retryable lock timeout, 77, 78). `papercuts schema` returns the whole contract.

## Concurrent writers

Concurrent writers are safe: advisory lock, append-only writes, torn-tail healing. `resolve` appends an event; history is never rewritten.

## Evidence on `add`

File it and keep working: `papercuts add "<friction>" --tag <area>`, severity `minor|major|blocker`.

Evidence flags: `--cmd`, `--exit`, `--stderr-file` (regular UTF-8 file, at most 1 MiB, stored redacted at most 4096 bytes), `--evidence`. Redaction is best-effort — never feed raw environment dumps.
