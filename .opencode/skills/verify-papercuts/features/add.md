# Add a papercut

Add files one friction note to the append-only log and returns the stored record with the resolved file path and agent source in envelope meta.

## Sub-features

- `add-text` files positional text and returns `changed:true` on a fresh store.
- `add-stdin` files text read from stdin (`-`, or omitted with piped stdin).
- `add-flags` records `--agent`, repeatable `--tag`, and `--severity` on the cut.
- `add-dry-run` reports the would-be record and creates no file.
- `add-dedupe` returns the existing record with `changed:false` for an identical repeat under the pinned clock.

## How to get to it (user POV)

- Run `papercuts add "<text>"` in a terminal.
- Run `papercuts add -` and type or pipe the text.
- Run `papercuts log` — the alias of `add`.

## Driving it with control-papercuts

Preconditions:

- `control-papercuts doctor` passes.
- `$PAPERCUTS_VERIFY_DIR/log.jsonl` does not exist yet.

- **Dry run creates nothing.** Run `control-papercuts cli -- add "dry run cut" --agent verifier --dry-run`. Exit `0`, `data.changed` is `false`, a record with the text is shown, and `test ! -e "$PAPERCUTS_VERIFY_DIR/log.jsonl"` still passes.
- **Positional add.** Run `control-papercuts cli -- add "yarn test finds no files" --agent verifier --tag tooling --severity major`. Exit `0`, `data.changed` is `true`, `data.record.text` matches, `data.record.id` matches `pc_[0-9a-f]{12}`, and `meta.file` ends with `/papercuts-verify.<...>/log.jsonl` under `$PAPERCUTS_VERIFY_DIR`.
- **Second view.** Run `control-papercuts cli -- list --status all`. The new cut appears once with the same ID, agent `verifier`, tags `["tooling"]`, severity `major`.
- **Stdin add.** Run `printf 'piped cut\n' | control-papercuts cli -- add - --agent verifier`. Exit `0`; a subsequent `list --status all` shows text `piped cut`.
- **Fixed-clock dedupe.** Repeat the positional add exactly. Exit `0`, `data.changed` is `false` with an `already` warning, and `list --status all` still shows that cut once.

## Gotchas

- The pinned clock makes an identical repeat a dedupe, not a second cut. To file the same text twice, change the text or unset `PAPERCUTS_VERIFY_NOW` between runs.
- Evidence flags (`--cmd`, `--exit`, `--evidence`, `--stderr-file`) are not part of the ID; evidence-only changes dedupe to the first record.
- Text starting with optional whitespace plus `RESOLUTION`/`RESOLVED` succeeds with a warning suggesting `resolve`; it is never blocked.