# Resolve papercuts

Resolve appends resolution events (never rewrites history) for one or more cuts, addressed by full ID or unique hex prefix of at least 4 digits.

## Sub-features

- `resolve-one` resolves one cut and returns `{changed, record}` with its resolution.
- `resolve-prefix` resolves by unique `pc_`-less or `pc_` hex prefix.
- `resolve-again` is idempotent: already-resolved returns `changed:false`.
- `resolve-multi` resolves two or more IDs in canonical order with one `{changed, records}` reply.
- `resolve-atomic` aborts the whole command with no appends when any ID is invalid, ambiguous, or unknown.
- `resolve-dry-run` reports what would append without writing.

## How to get to it (user POV)

- Run `papercuts resolve <ID>...` in a terminal.
- Run `papercuts resolve <ID> --note "<text>" --agent <name> --dry-run` to preview.

## Driving it with control-papercuts

Preconditions:

- Store holds at least two open cuts from `features/add.md`; note their full IDs from `list --status all` output as `<ID1>` and `<ID2>`.

- **Dry run writes nothing.** Run `control-papercuts cli -- resolve <ID1> --dry-run --agent verifier`. Exit `0`, `data.changed` is `false`, and `list --status all` still shows the cut open. The log line count is unchanged.
- **Resolve one.** Run `control-papercuts cli -- resolve <ID1> --note "fixed" --agent verifier`. Exit `0`, `data.changed` is `true`, `data.record.status` is `resolved` with resolution agent/note as given.
- **Idempotent again.** Repeat the same command. Exit `0`, `data.changed` is `false`, meta warns `already resolved`; log line count unchanged since the previous step.
- **Unknown ID.** Run `control-papercuts cli -- resolve pc_deadbeef0000`. Exit `66`, stderr envelope error code `not_found`, and the suggested fix names `papercuts list --status all`.
- **Atomic multi abort.** Run `control-papercuts cli -- resolve <ID2> pc_deadbeef0000`. Exit `66`; afterwards `<ID2>` is still open and the log line count is unchanged.
- **Multi resolve.** Run `control-papercuts cli -- resolve <ID2> <ID1> --agent verifier`. Exit `0`; duplicate/already-resolved inputs collapse into one warning; records come back in canonical ID order.
- **Proof.** Final `list --status all` shows both resolved; save it to `evidence/resolve-list.json`.

## Gotchas

- Prefixes need at least 4 hex digits after optional `pc_`; shorter is `invalid_argument` (exit 2), ambiguous is `ambiguous_id` (exit 65) listing candidates sorted.
- Resolve-before-cut in the file (possible after a merge) still counts: resolution status is computed after the full fold, and a resolve with no cut anywhere is an orphan warning, never a candidate ID.
- Two racing resolves of one cut yield exactly one `changed:true`; that race is proven by the formal lane, not by hand here.