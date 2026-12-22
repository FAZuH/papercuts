# AGENTS.md — papercuts

Machine-facing contract for agents working in this repo.

## What this is

`papercuts` is a CLI written in Blood (load the `blood` skill before editing) that lets AI agents log friction into an append-only JSONL file. Agent-only tool: JSON envelopes on stdout, structured errors on stderr, stable exit codes. The normative contract is the output of `papercuts schema` — treat it as law. Deliberate deviations from the rust-agent-cli skill: exit 74 extension, diagnose-only doctor, no --quiet.

The Rust sources (`src/**/*.rs`, `tests/*.rs`, `Cargo.toml`) are the pre-port implementation, kept as a parity reference. The CI and release workflows still build them; they are not migrated to Blood. A `target` symlink left by cargo stops Blood from loading the package: delete the link.

## Build and gate

```bash
blood check
blood lint
blood build            # writes ./papercuts
blood test --release   # black-box tests run ./papercuts, so build first
```

All four must pass before any commit. Pass `--release` to `blood test`: the default dev link fails with GNU ld.bfd (anomalyco/blood#59). Run the test suite 5x when touching store.blood or anything concurrency-adjacent — a single green run proves nothing about races.

For focused tests, use `blood test --release -k TEXT`. Report-generation transforms must pass verbatim replacement text to `re.sub`/`re.subn` through a callable such as `lambda _: replacement`; use `seen.update(tokens)` or `seen |= tokens` for a Python set union, never `set.add(other_set)`.

## Verification skills (control)

- Live lane: `.opencode/skills/verify-papercuts/` (skill `verify-papercuts`) is this repo's `control-cli` — drive the real binary/MCP to prove behavior via its `features/` map. Load it whenever a playbook names a control skill.
- Formal lane: `.opencode/skills/verify-papercuts-formal/` (skill `verify-papercuts-formal`) — model properties for fold/lock/append in `store.blood`; required reading before changing covered code.

## Layout

- `src/store.blood` — file discovery, locking (bounded try_lock → exit 75), append (tear-heal + rollback), the normative fold. The riskiest file; change with care and tests.
- `src/{add,list,resolve,doctor,schema,mcp,http}.blood` — commands and MCP transports. Mutations run read→fold→decide→append inside one exclusive-lock critical section.
- `src/{cli,help,suggest}.blood` — the argument parser, help text and did-you-mean tips. Written by hand; parser output is part of the contract.
- `src/error.blood` — the public error contract (codes ↔ exit codes). Never add an undocumented code.
- `src/{output,json}.blood` — envelopes and the ordered JSON writer. Key order is part of the output.
- `src/clock.blood` — timestamp parsing and formatting, in microseconds.
- `tests/support_tests.blood` — black-box harness. Every test runs the binary in a sandbox with its own `HOME` and data directory; never run it against the real log.

## Invariants (do not break)

- Global-only store: default path is PAPERCUTS_DATA_DIR/log.jsonl, else <data_dir>/papercuts/log.jsonl; PAPERCUTS_FILE and --file override. No project-local file, no -g flag.
- Append-only: nothing rewrites the log file, ever. The only bytes added are appends (including the tear-healing `\n`).
- stdout = data only, one envelope; stderr = errors only. `--format md` and `--format table` are the sole raw-output exceptions.
- Deterministic: same input + `PAPERCUTS_NOW` → byte-identical output (non-TTY stdout; `--format table` widens its text column to a live terminal).
- Empty results are exit 0. Not-found IDs are 66. Lock timeout is 75 + `retryable:true`.
- Dogfood: when you hit friction working here, `blood build && ./papercuts add "..."`.
