# Schema and doctor

Schema prints the machine contract for self-orientation; doctor validates the log file (diagnose-only, never fixes) and reports structured findings with line numbers.

## Sub-features

- `schema-all` returns contract 1 with every command, flag, record shape, error code, and exit code.
- `schema-parts` returns the `record`, `error`, and `exit-codes` views on request.
- `doctor-clean` exits 0 healthy on a well-formed log and on a missing discovered store.
- `doctor-findings` exits 1 with typed findings for torn, malformed, unknown-kind, orphan, duplicate, conflict-marker, and ID-mismatch lines.
- `doctor-readonly` never modifies the file it checks.

## How to get to it (user POV)

- Run `papercuts schema` (optionally `papercuts schema record`).
- Run `papercuts doctor` in a terminal.

## Driving it with control-papercuts

Preconditions:

- `control-papercuts doctor` passes.

- **Schema.** Run `control-papercuts cli -- schema`. Exit `0`, stdout is one envelope with `data.contract` = 1 and `data.commands` containing `add`, `list`, `resolve`, `schema`, `doctor`, `mcp`.
- **Schema part.** Run `control-papercuts cli -- schema exit-codes`. Exit `0`; the view lists exit `75` as lock timeout `retryable` and `74` as the documented I/O extension.
- **Doctor clean.** After `features/add.md` drives, run `control-papercuts cli -- doctor`. Exit `0`, `data.healthy` is `true`, `data.findings` is `[]`, `data.checked_lines` equals the log line count.
- **Doctor findings (fixture).** Seed damage directly — this is fixture setup, not a user path: `printf 'not json\n' >> "$PAPERCUTS_VERIFY_DIR/log.jsonl"` and truncate the final line without a newline (`printf '{"kind":"cut"' >> "$PAPERCUTS_VERIFY_DIR/log.jsonl"`). Run `control-papercuts cli -- doctor`. Exit `1`, `data.healthy` is `false`, findings include a malformed line and a torn line with 1-based line numbers.
- **Read-only.** Hash before and after: `sha256sum "$PAPERCUTS_VERIFY_DIR/log.jsonl"` is identical across the doctor runs above. Doctor has no `--fix`.
- **Proof.** Save schema stdout and both doctor stdouts under `evidence/` with exit codes in the transcript.

## Gotchas

- Byte-identical duplicate cut lines are a warning (`duplicate_cut`), expected after git concat-merges; same ID with a different payload or a failing ID recomputation is `id_conflict`, an error.
- A cut whose text merely mentions `<<<<<<<` parses as valid JSON and is never flagged; only complete physical conflict-marker lines are findings.
- Doctor exit 1 means findings, not a crash; exit 0 with findings `[]` is the only healthy verdict.