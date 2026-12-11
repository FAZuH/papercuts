# MCP server

The MCP surface serves the same commands as JSON-RPC 2.0 tools/resources over stdio, or statelessly over HTTP `POST /mcp` with optional bearer auth.

## Sub-features

- `mcp-stdio-tools` answers `initialize`, `tools/list`, and `tools/call` for add/list/resolve/doctor/schema on stdio, with stderr empty.
- `mcp-stdio-resources` serves `papercuts://schema` and `papercuts://log`.
- `mcp-http-roundtrip` serves the same tools at `POST /mcp`: id requests get 200, no-id notifications get 202 with an empty body.
- `mcp-http-errors` returns plain 404 (wrong path), 405 (GET), 413 (body over 1 MiB), and 415 (non-JSON content type).
- `mcp-http-auth` requires `Authorization: Bearer <token>` (token from `--auth-token-file` or `PAPERCUTS_AUTH_TOKEN_FILE`, at least 16 chars, checked before the store is touched; failures get 401) and refuses a non-loopback bind without a token at startup.

## How to get to it (user POV)

- Run `papercuts mcp` and speak JSON-RPC on stdin/stdout (an MCP client does this).
- Run `papercuts mcp --http --bind 127.0.0.1:8787` and POST JSON-RPC to `/mcp`; add `--auth-token-file PATH` for bearer auth.

## Driving it with control-papercuts

Preconditions:

- `control-papercuts doctor` passes. Fresh `$PAPERCUTS_VERIFY_DIR` for the auth steps.

- **Stdio session.** Write requests to `evidence/requests.jsonl`, one JSON object per line: `initialize` (id 1, protocolVersion `2025-06-18`), `notifications/initialized` (no id), `tools/list` (id 2), `tools/call papercuts_add` with text `mcp cut` (id 3), `tools/call papercuts_list` (id 4), `ping` (id 5). Run `control-papercuts mcp < evidence/requests.jsonl`. Exit `0`, stderr empty, exactly 5 response lines (the notification gets none), ids match, and the add result carries the stored record. A following `control-papercuts cli -- list --status all` shows `mcp cut`.
- **HTTP round trip.** Run `control-papercuts serve`. Write a `tools/call papercuts_add` request body to a variable and run `control-papercuts post --body '<jsonrpc add, id 1>'`. Output shows the JSON-RPC result then `HTTP_STATUS:200`. Post `{"jsonrpc":"2.0","method":"notifications/initialized"}`: `HTTP_STATUS:202` with an empty body. Run `control-papercuts stop`.
- **HTTP errors.** Serve again. `post --path /wrong` gives `HTTP_STATUS:404`; a GET is not drivable through `post` (use `curl -o /dev/null -w '%{http_code}'` against the served addr and expect `405`). Stop the server.
- **Auth.** Create a token fixture outside evidence text: `printf 'verify-token-0123456789\n' > "$PAPERCUTS_VERIFY_DIR/token.txt"` (never commit a real token). Run `control-papercuts serve --token-file "$PAPERCUTS_VERIFY_DIR/token.txt"`. Post without a token: `HTTP_STATUS:401` and a following CLI `list` proves the store was untouched. Post with `--token-file`: `HTTP_STATUS:200`. Run `control-papercuts stop` and delete the token fixture.
- **Proof.** Transcript shows each post with its status; stdio responses saved to `evidence/mcp-responses.jsonl`.

## Gotchas

- HTTP is stateless: no session headers, but a client must still send `initialize` first per MCP lifecycle; the server answers later requests either way.
- Check order over HTTP is path, then method, then auth, then content type — a 401 probe to a wrong path reports 404, not 401.
- The token is never a flag value and never logged: `--auth-token-file` names a file whose first trimmed line is the token. `PAPERCUTS_AUTH_TOKEN_FILE` counts only in HTTP mode; an empty value counts as absent, and stdio ignores it.
- A non-loopback `--bind` without a token fails startup before listening (exit 78). `--bind`/`--auth-token-file` without `--http` is likewise a startup error.
- There is no health endpoint and no TLS; the startup line on stderr (`evidence/http-server.err`) is the readiness signal the helper waits for.