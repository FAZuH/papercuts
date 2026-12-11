# pstack in OpenCode — verification record

Skipped in OpenCode: /setup-pstack model-rule file (`~/.cursor/rules/pstack-models.mdc`). Reason: OpenCode never reads Cursor rules files, and the pstack-opencode mapping says never pass a model per task — each subagent runs on its configured model. Writing Claude/Gemini slugs there would fail setup-pstack validation (every written slug must be in the detected set) and do nothing here.

## Detected models (this session, provider `opencode`)

Detected via the models API, own provider first:

| Model | Variants | Status |
|---|---|---|
| `opencode/muse-ember-1.1-free` | minimal, low, medium, high, xhigh, max | active |
| `opencode/subq-savant-1.4-free` | low, high, max | beta |
| `opencode/hy4-flash-free` | none, high | active |

Session model: `opencode/muse-ember-1.1-free`. No Claude or Gemini slugs are detected in this harness, so no such slug is written anywhere. Role budgets here are the model variant (`#low`…`#xhigh`), set in `opencode.json` per agent, not per task.

## Role mapping (pstack-opencode)

| pstack role | OpenCode subagent |
|---|---|
| poteto-agent, code-writing | `implement` |
| poteto-agent, judgment/helper; generalPurpose | `general` |
| readonly investigator | `explore` |
| arena panel / second opinion | N fresh `general` subagents, same brief (single-vendor) |
| comment-sicko | `general` with antislop-code brief, findings only |

No `model` is ever passed. To change what a role runs on, edit the agent's model in `~/.config/opencode/opencode.json`.

## Verification

Independent verification by a fresh `general` subagent (no model passed; inherited session model), run in this worktree at the global-only commit:

- `cargo test --all-features`: exit 0 — 12 + 58 + 2 tests passed, 0 failed (72 total).
- Smoke with `PAPERCUTS_DATA_DIR=<mktemp>`: `add` wrote `<tmp>/log.jsonl` (meta.file confirmed), `list` returned count 1.
- `-g list`: exit 2, error code `invalid_argument`.
- No `.papercuts.jsonl` created in the worktree root.
- Worktree clean apart from this record.

Re-run any time with:

```sh
cargo test --all-features
PAPERCUTS_DATA_DIR=$(mktemp -d) cargo run -- add "checks out" --agent verifier
```
