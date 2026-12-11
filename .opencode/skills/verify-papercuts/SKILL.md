---
name: verify-papercuts
description: "Control-cli verification skill for papercuts: drives the real Rust CLI (add/list/resolve/schema/doctor) and the MCP stdio + HTTP surfaces with an isolated store and captures stdout/stderr/exit evidence. Use whenever a pstack/poteto playbook names control-cli/control-ui or 'the control skill', or when proving papercuts behavior change live the way a user would."
---

# Verify papercuts (control-cli)

This is the control skill for this repo. Where a pstack skill says
`control-cli`, `control-ui`, or "the control skill", load this skill
(`verify-papercuts`) and drive through the helper below. papercuts has no
UI surface, so `control-ui` resolves here too: the CLI is the product, and
MCP stdio/HTTP are second surfaces of the same commands (see
`features/mcp.md`). Do not invent a browser surface.

Normative contract: `papercuts schema`. Invariants: `AGENTS.md`.

## Launch

Short-lived CLI: there is no server to keep alive (except MCP HTTP, below).
Launch = build once, then drive each run in its own isolated data dir.

```sh
cargo build --release
export PAPERCUTS_VERIFY_DIR="$(mktemp -d /tmp/opencode/papercuts-verify.XXXXXX)"
export PATH="$PWD/.opencode/skills/verify-papercuts/scripts:$PATH"
mkdir -p "$PAPERCUTS_VERIFY_DIR/evidence"
```

- Binary resolution in the helper: `$PAPERCUTS_VERIFY_BIN`, else
  `target/release/papercuts`, else `target/debug/papercuts`, else `papercuts`
  on `PATH`.
- Every drive writes only to `$PAPERCUTS_VERIFY_DIR/log.jsonl`. The helper
  injects `--file` and unsets `PAPERCUTS_FILE`, `PAPERCUTS_DATA_DIR`, and
  `XDG_DATA_HOME` for the child, so a drive can never touch the real global
  store. Never drive the default store.
- Clock is pinned (`PAPERCUTS_NOW=2026-07-09T18:30:00.123456Z` by default,
  override with `PAPERCUTS_VERIFY_NOW`) so IDs and timestamps in evidence are
  reproducible. Same input + same pinned clock means byte-identical output.
- MCP HTTP launch (only for `features/mcp.md` HTTP recipes):
  `control-papercuts serve` starts `papercuts mcp --http --bind 127.0.0.1:0`
  in the background, records the bound address in
  `$PAPERCUTS_VERIFY_DIR/http.addr` and the pid in `$PAPERCUTS_VERIFY_DIR/http.pid`.
  Port `0` means parallel runs never collide. `control-papercuts stop` kills
  exactly that pid. Never kill by process name.

## Doctor

Run before the first drive of a run, and again after any failed drive:

```sh
control-papercuts doctor
```

Pass means: binary found and executable, `--version` prints `papercuts …`,
`schema` reports `"contract":1`, and `list` against a missing file in a fresh
temp dir exits 0 (virtual empty state). `curl` is reported because the MCP
HTTP recipes need it; a missing `curl` fails doctor. If doctor fails, fix the
setup (rebuild, set `PAPERCUTS_VERIFY_BIN`) before driving; do not drive an
instance you have not health-checked.

## Drive

Read `features/README.md`, then the feature file for what you are proving.
Commands, through the helper:

```sh
control-papercuts cli -- add "text" --agent verifier --tag verify
control-papercuts cli -- list --status all
control-papercuts mcp < "$PAPERCUTS_VERIFY_DIR/evidence/requests.jsonl"
control-papercuts serve   # MCP HTTP only; then:
control-papercuts post --body '{"jsonrpc":"2.0","id":1,"method":"ping"}'
control-papercuts stop
```

Rules:

- Do not pass `--file` yourself; the helper injects it (if you pass one, the
  helper leaves yours in place and isolation is your problem).
- Start every recipe from the baseline in `features/README.md` unless its
  preconditions say otherwise. Treat recipe commands as literal.
- Exit codes are part of the contract (0/1/2/65/66/70/74/75/77/78). Record
  them; a recipe that expects 66 and gets 0 has failed, not passed loosely.

## Evidence

For each proof, capture the command, stdout, stderr, and exit code — not just
the final state. The helper appends every `cli`/`post` invocation (command
line and exit code) to `$PAPERCUTS_VERIFY_DIR/evidence/transcript.txt`; save
stdout/stderr next to it as you go (redirect in the shell). A mutation proof
needs a second, read-only view of stored state (usually `list --status all`
after `add`/`resolve`).

Proof standards:

- Exercise the real user path (the binary, MCP tools over stdio/HTTP).
  Internal setters and `cargo test` are not substitutes; tests are the formal
  lane (`verify-papercuts-formal`), this skill is the live lane.
- Evidence lives in `$PAPERCUTS_VERIFY_DIR/evidence/` and survives cleanup.
  Name the evidence file and feature ID with every artifact.
- Report an unreachable path with the attempted command and the unmet
  precondition. Never report a skipped entry point as verified through a
  different path.

## Cleanup

- `control-papercuts stop` if you served HTTP. Kill only the pid in
  `http.pid`; never `pkill papercuts`.
- Remove the store (`rm "$PAPERCUTS_VERIFY_DIR/log.jsonl"` and any token
  fixture) but keep `$PAPERCUTS_VERIFY_DIR/evidence/`. After cleanup, confirm
  the evidence still exists at its named path; a cleanup that eats the proof
  fails the run.
- Run cleanup after every failed iteration too, so a broken attempt strands
  no server, port, or store.

## Helpers

- `control-papercuts doctor` — read-only health check (see Doctor).
- `control-papercuts cli -- <args>` — run the binary against the isolated
  store with pinned clock; stdout/stderr inherited, exit code propagated,
  invocation appended to the transcript.
- `control-papercuts mcp < requests.jsonl` — one stdio MCP session: feeds the
  file to `papercuts mcp` on the isolated store, stdout is the JSON-RPC
  responses, stderr must stay empty.
- `control-papercuts serve [--token-file PATH]` — start MCP HTTP on
  `127.0.0.1:0` (or with the token file); writes `http.addr`/`http.pid`.
- `control-papercuts post --body JSON [--token-file PATH] [--path /mcp]` —
  one HTTP POST to the running server; prints body then `HTTP_STATUS:<n>`.
- `control-papercuts stop` — stop the server this helper started.

Maintenance: load `maintain-verification-skill` to audit this skill and its
feature map (its OpenCode path is `.opencode/skills/verify-*/`).