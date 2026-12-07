# Architecture

> Outline. Sections marked _TBD_ need a decision.

## Overview

```
hexe-client  ── WebSocket, JSON-RPC 2.0 ──▶  hexe-server
      │                                          │
      └──────────────▶  hexe-shared  ◀───────────┘
                    (protocol contract)
```

- Transport: WebSocket at `ws://127.0.0.1:7420/ws`. One JSON-RPC message per text frame.
- Without a URL argument, the client starts the `hexe-server` binary when no server listens on the default address.

## Crate dependencies

- `hexe-client` → `hexe-shared`
- `hexe-server` → `hexe-shared`
- `hexe-client` and `hexe-server` never depend on each other at build time (dev-dependencies for tests are allowed).
- `hexe-shared` has no I/O and no async runtime.

## Vertical slices

### Principle

Code is grouped by feature, not by technical layer.
A slice is one protocol method or a small group of related methods (for example `initialize`, `session`, `files`).
A slice owns its types, its logic and its tests.

### Where a slice lives

| Crate | Location | Contents |
|-------|----------|----------|
| `hexe-shared` | `src/protocol/<slice>.rs` | Method name constants, params and result types, slice error codes |
| `hexe-server` | `src/features/<slice>/` | Handler, domain logic, unit tests |
| `hexe-client` | `src/features/<slice>/` | Call wrapper, presentation |

### Rules

- A slice does not import from another slice.
- Code that two slices need moves to a cross-cutting module, not into one of the slices. _TBD: name of that module._
- Cross-cutting code (transport, JSON-RPC framing, dispatch) lives outside slices.
- Dispatch is the only place that knows every slice. It maps a method name to a slice handler.
- Deleting a slice means deleting its folders and its dispatch entry. Nothing else should break.

### Adding a slice (checklist)

1. Add `protocol/<slice>.rs` in `hexe-shared`.
2. Add `features/<slice>/` in `hexe-server` and register it in dispatch.
3. Add `features/<slice>/` in `hexe-client`.
4. Add tests at each level from [TESTING.md](TESTING.md).

### Current state

The code is not sliced yet. `initialize` lives in `crates/shared/src/protocol.rs` and `crates/server/src/rpc.rs`.
It is the first candidate to move to the layout above.

## Protocol versioning

- `PROTOCOL_VERSION` in `hexe-shared` is bumped on every breaking change.
- The server rejects other versions during `initialize` with `UNSUPPORTED_PROTOCOL_VERSION`.
- _TBD: what counts as breaking (new optional fields, new methods)._

## Open questions

- _TBD:_ server-to-client notifications and streaming.
- _TBD:_ concurrent requests on one connection.
- _TBD:_ authentication for remote servers.
- _TBD:_ persistence and state ownership.
