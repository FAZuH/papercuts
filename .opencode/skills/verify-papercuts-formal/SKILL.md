---
name: verify-papercuts-formal
description: "Formal/model verification for papercuts' load-bearing properties: the append-only fold (first-wins cuts, resolve-anywhere, torn/malformed/unknown accounting) and locked concurrent add/resolve. Use when a change touches src/store.rs fold/lock/append (or add/resolve decisions) or a pstack skill asks to model-check or prove an invariant beyond the cases tests reach."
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

The checker is the repo's existing tear-pbt model suite — generated-sequence
property tests against the real code (`store::fold_bytes`) and the real binary
(30 racing agents on one store), with shrinking counterexamples:

```sh
cargo test --test tear_props --test tear_concurrency
```

Chosen over the alternatives for this repo:

- **TLA+/TLC hand model** — TLC is not installed here, and a hand model would
  prove the model, not `fold_bytes`. The tear fold model already encodes the
  same event algebra (9 event kinds, torn-tail mode) against the real fold.
- **loom** — would need `store.rs` locking swapped to loom sync types, a
  product refactor, to model-thread-check file locks that loom cannot model.
- **Kani** — not installed; its strength is code-level memory/overflow proofs,
  not interleavings of processes contending on a file lock.

Honest scope: this is bounded model/property checking of the real code, not a
proof for all inputs. A pass covers the bounds below. Revisit a real model
checker only if a property outgrows generated sequences (e.g. a lock-ordering
cycle across files).

## Bounds (as of the sync commit)

- `tests/tear_props.rs` — 5 properties, `runs = 200` each: fold sequences of
  length 0..=12 over cut/resolve/malformed/unknown events; arbitrary bytes up
  to 200 bytes never panic and never yield duplicate IDs; `parse_since` clock
  math for 0..=30d/h; `compute_id` determinism and tag-order insensitivity.
- `tests/tear_concurrency.rs` — `runs = 12` seeds over the full `u32` range;
  30 agents released by one barrier, each with 1..=3 adds and a derived script
  of adds/resolves (own, others', unknown-id). Invariants are checked on process
  exits, raw log lines, and the final `list` — never on interleaving order:
  adds exit 0, unknown resolves exit 66, every log line parses and ends
  newline-terminated, each distinct successful add id is stored exactly once,
  each resolved id has exactly one resolve event, final list count/status match.
- `src/commands/add.rs` — `generated_secret_values_never_survive_redaction`,
  `runs = 200` (evidence redaction is a safety property, not just a feature).
- `src/commands/mcp.rs` — three unit properties, `runs = 200` each:
  `tokens_equal_holds_iff_tokens_identical` (digest equality iff identical tokens);
  `authorization_accepted_iff_bearer_scheme_separator_and_exact_token`
  (Bearer-CI scheme + separator + exact token via `tokens_equal`);
  `load_auth_token_ok_iff_first_line_trimmed_at_least_16_chars` (valid UTF-8,
  first line trimmed to ≥16 chars, no token leak into errors).

## Coverage record

| Check | Code it covers | Last confirmed describing it |
|---|---|---|
| `fold_first_wins_and_resolve_anywhere`, `fold_warning_counts_match_generated_anomalies`, `fold_never_panics_on_arbitrary_bytes_and_ids_stay_unique` (`tests/tear_props.rs`) | `store::fold_bytes` (`src/store.rs:270`) | sync commit below |
| `thirty_agents_concurrent_add_resolve_never_lose_or_double_apply` (`tests/tear_concurrency.rs`) | `store::with_exclusive`/`with_shared`, `append_json`/`append_json_batch`/`append_bytes_with`, add/resolve decision-under-lock in `src/commands/add.rs` + `resolve.rs` | sync commit below |
| `compute_id_*`, `parse_since_*` (`tests/tear_props.rs`) | `compute_id`, `parse_since` (`src/lib.rs`) | sync commit below |
| secret redaction (`src/commands/add.rs`) | `redact_evidence` | sync commit below |
| `tokens_equal_holds_iff_tokens_identical` (`src/commands/mcp.rs`) | `tokens_equal` (`src/commands/mcp.rs:251`) | `df194b05ed0648c5bfcfb5f82f89eef0b97b63b5` |
| `authorization_accepted_iff_bearer_scheme_separator_and_exact_token` (`src/commands/mcp.rs`) | `bearer_credential`, `is_authorized` (`src/commands/mcp.rs:229`) | `df194b05ed0648c5bfcfb5f82f89eef0b97b63b5` |
| `load_auth_token_ok_iff_first_line_trimmed_at_least_16_chars` (`src/commands/mcp.rs`) | `load_auth_token` (`src/commands/mcp.rs:118`) | `df194b05ed0648c5bfcfb5f82f89eef0b97b63b5` |

Sync commit: `df194b05ed0648c5bfcfb5f82f89eef0b97b63b5` (tear auth properties +
`bearer_credential` extraction on `test/mcp-auth-tear`). Move it forward only
after re-reading the covered code at the new commit and seeing the check pass
there. If covered code changed since this commit, treat every pass as suspect
until you re-confirm.

Able-to-fail proof (run at creation, 2026-12-11): a scratch last-wins mutation
of `fold_bytes` made `fold_first_wins_and_resolve_anywhere` fail (exit 101),
shrunk to the 2-cut sequence `[Cut(pc_000000000001, "first", Minor),
Cut(pc_000000000001, "conflicting payload", Blocker)]` with a `tpbt1_` replay
token; reverting restored green. Re-run that break when the fold changes shape.

Able-to-fail proof for the auth properties (run 2026-12-11): planted bugs each
failed (exit 101), shrunk, replayed via `tpbt1_` token, then reverted green —
8-char prefix compare in `tokens_equal` → `("aaaaaaaa", "aaaaaaaab")`;
scheme-ignore in `bearer_credential` → `("a", "Basic a", false)`;
byte-length (`token.len()`) in `load_auth_token` → `"aaaaaaééééé\n"` (11 chars,
16 bytes). Re-run those breaks when the auth functions change shape.

Not covered: fsync durability (documented best-effort), network-filesystem
locking (documented unsupported), mid-write failure rollback in
`append_bytes_with` (no tear model injects write errors), clock/timezone
edges beyond `parse_since` math, MCP transport concurrency (auth header
parsing and token-file loading are covered at unit level by the three
`src/commands/mcp.rs` properties above; transport concurrency is not — the
transports are covered by `verify-papercuts`).

## When a change touches verified code

Touch list: `src/store.rs` (`fold_bytes`, lock helpers, `append_*`,
`discover`), `compute_id`/`parse_since`, add/resolve decision flow, evidence
redaction, MCP auth (`tokens_equal`, `bearer_credential`/`is_authorized`,
`load_auth_token` in `src/commands/mcp.rs`). On such a change:

1. Run the checker above once before changing anything; record the result.
2. Re-read the covered functions. If a step that was indivisible (one lock
   critical section, one `write_all`) became two, or a branch moved, update
   the tear model's mirror logic in the same change — from the code, not from
   the failing output. Never weaken a property to make it pass; a property
   changes only when the promise changed on purpose, citing the evidence
   (schema, AGENTS.md, commit message).
3. Run the checker, then the repo gate: `cargo test --all-features` 5x for
   store/concurrency-adjacent changes (AGENTS.md) — one green run proves
   nothing about races.
4. Break it once: make a scratch change that violates the property (e.g.
   last-wins instead of first-wins in `fold_bytes`), confirm the matching
   tear test fails with a shrunk counterexample, drop the scratch change,
   confirm green again.
5. Move the sync commit to the commit you just confirmed.

## Triaging a failure

- Replay the counterexample (`tpbt1_` token / shrunk case) against the real
  fold or binary step by step. If a step cannot happen in the code, the model
  is wrong: fix the model mirror, say what was wrong.
- If every step can happen, it is a bug in the code. Report it as a sequence
  of steps in the code's words plus the one-sentence harm. Do not change
  product code or weaken the property unless the user asks.
- A failure only under concurrency with no shrunk replay: suspect timing —
  rerun 5x; a property that fails intermittently is still a failure.

## Maintenance

Load `maintain-formal-verification-skill` to bring this check back in line
after merges or edits that skipped it (find commits since the sync commit
that touched the covered files, update, rerun, judge drift vs bug). The live
lane is `verify-papercuts`; green there never substitutes for this check.