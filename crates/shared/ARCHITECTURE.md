# Architecture — hexe-shared

> Outline. Adds to [../../ARCHITECTURE.md](../../ARCHITECTURE.md).

## Role

The single source of truth for the wire format. Client and server both depend on it.

## Layout

- Cross-cutting: `jsonrpc.rs` (framing), `lib.rs` (constants). Not part of any slice.
- Slices: _target_ `src/protocol/<slice>.rs`, one file per slice.

```
src/
├── lib.rs
├── jsonrpc.rs
└── protocol/
    ├── mod.rs          # PROTOCOL_VERSION, shared error codes
    └── initialize.rs   # INITIALIZE, InitializeParams, InitializeResult
```

## Current state

All methods are in `src/protocol.rs`. Split it when the second slice arrives.
