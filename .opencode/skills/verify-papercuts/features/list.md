# List papercuts

List shows folded cuts (open by default) severity-first then newest, optionally filtered and rendered as one JSON envelope or the raw `md`/`table` views.

## Sub-features

- `list-empty` returns exit 0 with an empty array on a store with no cuts.
- `list-order` sorts by severity rank, then `ts` descending, then ID ascending.
- `list-filters` applies `--status`, `--agent`, `--tag`, `--severity`, and `--since` to cut fields.
- `list-limit` slices after sorting and reports `count`, `total`, and `truncated`.
- `list-formats` renders `json` (default), `md`, and `table`; only json carries the envelope.

## How to get to it (user POV)

- Run `papercuts list` in a terminal.
- Run `papercuts list --format md` or `--format table` for a human view.

## Driving it with control-papercuts

Preconditions:

- Store holds three cuts (drive `features/add.md` first, or seed):
  `control-papercuts cli -- add "minor one" --agent verifier --severity minor`
  then two more with `--severity blocker` and `--agent other` distinguished by tag `--tag keep`.

- **Virtual empty (discovered).** On a fresh dir with no `log.jsonl`, run the binary directly against the discovered path (the helper always passes an explicit `--file`, which is the next bullet): `PAPERCUTS_DATA_DIR="$PAPERCUTS_VERIFY_DIR" target/release/papercuts list`. Exit `0`, `data.count` is `0`, `data.items` is `[]`, meta warns no file yet. Never exit 1.
- **Explicit missing.** Run `control-papercuts cli -- list` before any add in this fresh dir. Exit `66` with error code `not_found`, because the helper's injected `--file` is explicit.
- **Default order.** Run `control-papercuts cli -- list --status all`. Items are ordered blocker, major/minor by rank, newest first within a rank; `data.total` equals the cut count.
- **Filter.** Run `control-papercuts cli -- list --status all --severity blocker`. Only blocker items remain; `data.total` is the filtered count before any limit.
- **Limit.** Run `control-papercuts cli -- list --status all --limit 1`. `data.count` is `1`, `data.truncated` is `true`, and the one item is the highest-severity-then-newest match from the unfiltered run.
- **Formats.** Run `control-papercuts cli -- list --status all --format md` and `--format table`. Exit `0` each; stdout is raw text with no JSON envelope, and both show the same cuts in the same order.
- **Proof.** Save the json stdout to `evidence/list.json`; it parses as one envelope with `meta.contract` = 1.

## Gotchas

- `--since` compares the cut `ts`, never the resolve `ts`; relative forms (`3d`, `12h`) use the effective (pinned) now.
- `table` widens its text column only on a TTY; piped output is fixed-layout. Assert content, not column widths, when piped.
- A missing file at a discovered location is virtual-empty (exit 0); a missing explicit `--file` is exit 66. The helper always injects an explicit `--file`, so the virtual-empty entry point must be driven discovered-style as in the recipe, still pointed at the isolated dir.