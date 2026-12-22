---
name: verify-papercuts-formal
description: "Formal/model verification for papercuts' load-bearing properties: the append-only fold (first-wins cuts, resolve-anywhere, torn/malformed/unknown accounting) and locked concurrent add/resolve. Use when a change touches src/store.blood fold/lock/append (or add/resolve decisions) or a pstack skill asks to model-check or prove an invariant beyond the cases tests reach."
---

# Verify papercuts formally (fold + locked append)

## Property

Hold for every generated event sequence and every interleaving at the stated
bounds: the fold keeps the first cut payload per ID, applies resolves found
anywhere in the file (orphans ignored and counted), skips and counts torn,
malformed, and unknown lines without panicking, and locked concurrent
add/resolve never loses, duplicates, or partially applies an operation.

Harm if broken: history silently changes meaning — a later duplicate or a
racing writer overwrites the first record, a resolve vanishes, or the log
ends up corrupt — in a tool whose whole value is a trustworthy append-only log.

## Checker, and why this one

The checker is the repo's seeded model suite — generated-sequence property
tests against the real code (`fold_bytes`) and the real binary (30 racing
agents on one store):

```sh
blood build
blood test --release tests/property_tests.blood tests/concurrency_tests.blood \
  src/store_tests.blood src/redact_tests.blood src/http_tests.blood
```

For a wider sweep add `--seeds 0:40`. A failure prints a `blood test --replay`
command that reruns that seed. Failures print their inputs but do not shrink.

Chosen over the alternatives for this repo:

- **TLA+/TLC hand model** — TLC is not installed here, and a hand model would
  prove the model, not `fold_bytes`. The property tests encode the same event
  algebra (9 event codes, torn-tail mode) against the real fold.
- **pkg/verify** — would shrink counterexamples, at the price of the package's
  first dependency. Revisit if a failure is too large to read.

Honest scope: this is bounded model/property checking of the real code, not a
proof for all inputs. A pass covers the bounds below. Revisit a real model
checker only if a property outgrows generated sequences (e.g. a lock-ordering
cycle across files).

## Bounds

A seeded test runs 8 seeds by default.

- `tests/property_tests.blood` — 5 properties, 200 cases each (25 per seed):
  fold sequences of length 0..=12 over cut/resolve/malformed/unknown events;
  arbitrary bytes up to 200 bytes never panic and never yield duplicate IDs;
  `parse_since` clock math for 0..=30d/h; `compute_id` determinism and
  tag-order insensitivity.
- `tests/concurrency_tests.blood` — 16 cases (2 per seed); 30 agent shells
  released by one barrier, each with 1..=3 adds and a derived script of
  adds/resolves (own, others', unknown-id). Invariants are checked on process
  exits, raw log lines, and the final `list` — never on interleaving order:
  adds exit 0, unknown resolves exit 66, every log line parses and ends
  newline-terminated, each distinct successful add id is stored exactly once,
  each resolved id has exactly one resolve event, final list count/status match.
- `src/redact_tests.blood` — `generated secret values never survive redaction`,
  200 cases (evidence redaction is a safety property, not just a feature).
- `src/http_tests.blood` — three properties, 200 cases each:
  `tokens equal holds iff tokens identical`;
  `authorization accepted iff bearer scheme separator and exact token`;
  `load auth token ok iff first line trimmed at least 16 chars` (valid UTF-8,
  first line trimmed to ≥16 chars, no token leak into errors).
- `src/store_tests.blood` — `fold matrix` and the batch-append rollback after a
  real partial write (needs `prlimit`).

## Coverage record

| Check | Code it covers |
|---|---|
| `fold first wins and resolve anywhere`, `fold warning counts match generated anomalies`, `fold never panics on arbitrary bytes and ids stay unique` | `fold_bytes` (`src/store.blood`) |
| `thirty agents concurrent add resolve never lose or double apply` | `open_shared`/`open_exclusive`, `append_records` (`src/store.blood`), add/resolve decision-under-lock (`src/add.blood`, `src/resolve.blood`) |
| `batch append rollback restores a torn tail after partial write failure` | `append_records` (`src/store.blood`) |
| `compute id ...`, `parse since ...` | `compute_id` (`src/record.blood`), `parse_since` (`src/clock.blood`) |
| secret redaction | `redact_evidence` (`src/redact.blood`) |
| `tokens equal ...` | `tokens_equal` (`src/http.blood`) |
| `authorization accepted ...` | `bearer_credential`, `is_authorized` (`src/http.blood`) |
| `load auth token ...` | `load_auth_token` (`src/http.blood`) |

Sync: the Blood port on `feat/blood-rewrite` (not yet committed). Replace this
line with the commit hash once it lands, and move it forward only after
re-reading the covered code and seeing the check pass there.

Able-to-fail proof for the fold (run 2026-12-23): a scratch last-wins mutation
of `fold_bytes` made `fold first wins and resolve anywhere` fail on seed 0;
the other four properties passed. Re-run that break when the fold changes shape.
Making writers take a shared lock also made the suite fail.

Known weak spots: requiring `=` or `:` after `bearer` in redaction goes
unnoticed (the generated header is also caught by the `Authorization` rule), a
loosened token comparison goes unnoticed (random digests almost never come that
close), and the arbitrary-bytes fold test rarely builds a valid record.

Not covered: fsync durability (documented best-effort), network-filesystem
locking (documented unsupported), clock/timezone edges beyond `parse_since`
math, MCP transport concurrency (the transports are covered by
`verify-papercuts`).

## When a change touches verified code

Touch list: `src/store.blood` (`fold_bytes`, lock helpers, `append_*`,
`discover`), `compute_id`/`parse_since`, add/resolve decision flow, evidence
redaction, MCP auth (`tokens_equal`, `bearer_credential`/`is_authorized`,
`load_auth_token` in `src/http.blood`). On such a change:

1. Run the checker above once before changing anything; record the result.
2. Re-read the covered functions. If a step that was indivisible (one lock
   critical section, one append write) became two, or a branch moved, update
   the property model's mirror logic in the same change — from the code, not from
   the failing output. Never weaken a property to make it pass; a property
   changes only when the promise changed on purpose, citing the evidence
   (schema, AGENTS.md, commit message).
3. Run the checker, then the repo gate: `blood test --release` 5x (with `BLOOD_NO_VERDICT_CACHE=1`) for
   store/concurrency-adjacent changes (AGENTS.md) — one green run proves
   nothing about races.
4. Break it once: make a scratch change that violates the property (e.g.
   last-wins instead of first-wins in `fold_bytes`), confirm the matching
   property test fails, drop the scratch change,
   confirm green again.
5. Move the sync commit to the commit you just confirmed.

## Triaging a failure

- Replay the counterexample (`blood test --replay` command) against the real
  fold or binary step by step. If a step cannot happen in the code, the model
  is wrong: fix the model mirror, say what was wrong.
- If every step can happen, it is a bug in the code. Report it as a sequence
  of steps in the code's words plus the one-sentence harm. Do not change
  product code or weaken the property unless the user asks.
- A failure only under concurrency that does not replay: suspect timing —
  rerun 5x; a property that fails intermittently is still a failure.

## Maintenance

Load `maintain-formal-verification-skill` to bring this check back in line
after merges or edits that skipped it (find commits since the sync commit
that touched the covered files, update, rerun, judge drift vs bug). The live
lane is `verify-papercuts`; green there never substitutes for this check.