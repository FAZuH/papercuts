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

## HTTP transport

By default `papercuts mcp` speaks JSON-RPC 2.0 on stdio, unchanged. Pass `--http` to serve the same tools and resources over HTTP instead:

```sh
papercuts mcp --http --bind 127.0.0.1:8787
papercuts mcp --http --bind 0.0.0.0:8787 --auth-token-file /path/to/token
```

| Flag | Meaning |
|---|---|
| `--http` | Serve HTTP instead of stdio. |
| `--bind ADDR` | Listen address as an IP literal socket address (default `127.0.0.1:8787` when `--http` is given). Hostnames are not resolved. Requires `--http`. |
| `--auth-token-file PATH` | File whose first line is the bearer token. Requires `--http`. The token itself is never a flag value. |

`--bind` or `--auth-token-file` without `--http` is a startup config error (exit 78; an unparseable `--bind` value fails earlier with exit 2). On startup the server prints the bound address to stderr. The endpoint is `POST /mcp`; any other path gets 404.

Requests are a single JSON-RPC message per POST:

- Requests with an `id` get `200` with `application/json` and one JSON-RPC response, except id-bearing `notifications/*` requests, which get `202`.
- Any JSON object with no `id` member (such as `notifications/initialized`) gets `202` with an empty body and is not passed to the tools.
- Body must be `application/json` (parameters such as `; charset=utf-8` are accepted, case-insensitive). Other content types get `415`.
- Bodies over 1 MiB get `413`.
- `GET /mcp` gets `405`: the server never sends server-initiated messages, so there is no server-to-client stream.

The HTTP transport is stateless. It issues no session identifier and requires none; each POST is independent. A client must still send `initialize` first per the MCP lifecycle; the stateless server does not enforce that order and answers later requests either way.

### Authentication

With a token configured, every `POST /mcp`, including `initialize`, must carry `Authorization: Bearer <token>`. The scheme is case-insensitive. Both tokens are SHA-256 hashed and their digests compared with a fixed 32-byte XOR accumulation, so the comparison step does not short-circuit on a mismatch (hashing time can still depend on input length). A missing or wrong token gets `401` with a `WWW-Authenticate: Bearer` header and a plain `unauthorized` body; the store is not touched. The token and request bodies are never logged.

The token comes from `--auth-token-file PATH`, or from `PAPERCUTS_AUTH_TOKEN_FILE` when the flag is absent (HTTP mode only; an empty value counts as absent, and stdio ignores it). The file's first line is trimmed and must be at least 16 characters. Startup fails (non-zero, on stderr) when the named file is missing or unreadable, or when the trimmed token is shorter than 16 characters. One shared token only; there is no per-client identity and no health endpoint.

Without a token, HTTP may bind loopback addresses only. A non-loopback `--bind` without a token fails startup before listening, so an unauthenticated network listener cannot be started by accident.

There is no TLS in the server. Use it on loopback or a private network, or terminate TLS in whatever fronts the server.

### OpenCode remote client

Start the server on the host machine with a token file, using the same port the client URL below uses:

```sh
papercuts mcp --http --bind 0.0.0.0:8787 --auth-token-file /path/to/token
```

Then point OpenCode at it as a remote server. Replace `<host>` and port with your deployment's values, and use `https://` instead of `http://` when a TLS-fronting proxy sits in front of the server (`http://` is only for loopback or a private network):

```json
{
  "mcp": {
    "servers": {
      "papercuts": {
        "type": "remote",
        "url": "http://<host>:8787/mcp",
        "headers": {
          "Authorization": "Bearer {env:PAPERCUTS_MCP_TOKEN}"
        },
        "oauth": false
      }
    }
  }
}
```

Set `PAPERCUTS_MCP_TOKEN` in the client process environment to the same value as the server token file's first line; OpenCode substitutes `{env:PAPERCUTS_MCP_TOKEN}` at startup. Do not paste the real token into `opencode.json` and commit that file: keep the token, and any config containing one, out of version control (a user-level config outside the repo, or a gitignored project config). Prefer the `{env:NAME}` substitution above in committed configs.
