# Architecture — hexe-server

> Outline. Adds to [../../ARCHITECTURE.md](../../ARCHITECTURE.md).

## Request flow

```
WebSocket frame ─▶ lib.rs (transport) ─▶ rpc.rs (parse + dispatch) ─▶ slice handler ─▶ Response
```

## Layout (target)

```
src/
├── main.rs
├── lib.rs              # serve, router, socket loop
├── rpc.rs              # parse, dispatch table, error mapping
└── features/
    └── initialize/
        └── mod.rs      # handler + unit tests
```

- `lib.rs` and `rpc.rs` are cross-cutting. They know nothing about slice logic.
- `rpc.rs` dispatch is the only place that lists every slice.
- A handler takes typed params and returns `Result<T, ErrorObject>`, where `T` is the slice's result type (for example `InitializeResult`). _TBD: exact handler signature and shared state._

## Current state

`initialize` is implemented inside `rpc.rs`. It is the first slice to move to `features/initialize/`.

## Open questions

- _TBD:_ per-connection state (session after `initialize`).
- _TBD:_ concurrent requests and notifications.
