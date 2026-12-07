# AGENTS.md — hexe-server

WebSocket server that answers Hexe Code protocol requests. Built on `axum`. Root guide: [../../AGENTS.md](../../AGENTS.md).

## Contents

| File | Purpose |
|------|---------|
| `src/main.rs` | Binary: binds `DEFAULT_SERVER_ADDRESS` and calls `serve` |
| `src/lib.rs` | `serve(listener)`, router, WebSocket loop |
| `src/rpc.rs` | Parses a JSON-RPC frame, dispatches by method, builds the response |
| `tests/websocket.rs` | Server API tests over a real WebSocket |

## Rules

- Keep `main.rs` thin. Logic lives in the library so tests can use it.
- Client input must never panic the server. Every request gets a response.

## Run

```sh
just server
cargo test -p hexe-server
```

## Documents

[ARCHITECTURE.md](ARCHITECTURE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [TESTING.md](TESTING.md) · [REVIEW.md](REVIEW.md)
