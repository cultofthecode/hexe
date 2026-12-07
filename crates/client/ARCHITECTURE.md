# Architecture — hexe-client

> Outline. Adds to [../../ARCHITECTURE.md](../../ARCHITECTURE.md).

## Layout (target)

```
src/
├── main.rs             # argument parsing, wiring only
├── lib.rs              # _TBD_: library target so tests can drive the client
├── connection.rs       # socket, request ids, call()
├── local_server.rs     # start and wait for local server
└── features/
    └── initialize/
        └── mod.rs      # handshake call + presentation
```

- `connection.rs` and `local_server.rs` are cross-cutting.
- A slice uses the connection to call its methods. It does not touch the socket.

## Current state

Binary only. Handshake and `call` live in `main.rs`.

## Open questions

- _TBD:_ user interface (CLI, TUI, GUI).
- _TBD:_ request id allocation and matching responses when requests run concurrently.
