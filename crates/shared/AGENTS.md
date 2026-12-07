# AGENTS.md — hexe-shared

The protocol contract between client and server. Root guide: [../../AGENTS.md](../../AGENTS.md).

## Contents

| Module | Purpose |
|--------|---------|
| `src/lib.rs` | App-wide constants: `APP_NAME`, `DEFAULT_SERVER_ADDRESS`, `WEBSOCKET_PATH` |
| `src/jsonrpc.rs` | JSON-RPC 2.0 framing: `Request`, `Response`, `ErrorObject`, standard error codes |
| `src/protocol.rs` | Hexe Code methods, their params and results, `PROTOCOL_VERSION` |

## Rules

- Every change here is a protocol change. Check it against [CONTRIBUTING.md](CONTRIBUTING.md).
- No I/O, no async runtime. Dependencies: `serde` and `serde_json` only.

## Documents

[ARCHITECTURE.md](ARCHITECTURE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [TESTING.md](TESTING.md) · [REVIEW.md](REVIEW.md)
