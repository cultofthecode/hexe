# AGENTS.md — hexe-client

Client that connects to a Hexe Code server over WebSocket and performs the `initialize` handshake.
Without a URL argument it starts a local `hexe-server` if none is running. Root guide: [../../AGENTS.md](../../AGENTS.md).

## Contents

| File | Purpose |
|------|---------|
| `src/main.rs` | Entry point, handshake, request/response helper |
| `src/local_server.rs` | Finds, starts and waits for the local `hexe-server` binary |

## Rules

- The `hexe-server` binary must sit next to the client binary. `just client` builds both.
- `wss://` uses `rustls` with the `ring` provider and native roots.

## Run

```sh
just client                    # local server
just client ws://host:7420/ws  # remote server
```

## Documents

[ARCHITECTURE.md](ARCHITECTURE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [TESTING.md](TESTING.md) · [REVIEW.md](REVIEW.md)
