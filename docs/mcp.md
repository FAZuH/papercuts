# Papercuts MCP server

`papercuts mcp` serves the full CLI surface over MCP (JSON-RPC 2.0 on stdio). One global store, same resolution as the CLI: `--file`, `PAPERCUTS_FILE`, `PAPERCUTS_DATA_DIR`, else `<data_dir>/papercuts/log.jsonl`.

## Tools

| Tool | Arguments | Mirrors |
|---|---|---|
| `papercuts_add` | `text` (required), `agent`, `tags`, `severity`, `cmd`, `exit`, `stderr_file`, `evidence`, `dry_run` | `papercuts add` |
| `papercuts_list` | `status`, `agent`, `tag`, `severity`, `since`, `limit`, `format` (`json\|md\|table`) | `papercuts list` |
| `papercuts_resolve` | `ids` (required, non-empty), `note`, `agent`, `dry_run` | `papercuts resolve` |
| `papercuts_doctor` | none | `papercuts doctor` |
| `papercuts_schema` | `target`: `all\|record\|error\|exit-codes` | `papercuts schema` |

Tool results carry the CLI envelope as text content and the data object as `structuredContent`. Execution errors return `isError: true` with the structured error envelope as text. Protocol errors (unknown method/tool, bad arguments, malformed JSON) are JSON-RPC errors.

## Resources

- `papercuts://schema` — the machine contract as JSON.
- `papercuts://log` — raw JSONL of the resolved store file (empty until the first `add`).

## Client setup

OpenCode (`opencode.json`):

```json
{
  "mcp": {
    "servers": {
      "papercuts": {
        "type": "local",
        "command": ["papercuts", "mcp"]
      }
    }
  }
}
```

Clients that read `.mcp.json` (this repo ships one):

```json
{
  "mcpServers": {
    "papercuts": { "command": "papercuts", "args": ["mcp"] }
  }
}
```

Point a client at a specific store with an env var in its server config, e.g. `PAPERCUTS_DATA_DIR=/path/to/dir` (the log lands at `<dir>/log.jsonl`), or start the server as `papercuts --file PATH mcp`.
