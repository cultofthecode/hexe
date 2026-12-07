# AGENTS.md

Hexe Code is an Agentic Development Environment written in Rust.
A client talks to a server over WebSocket using JSON-RPC 2.0.
This file is the entry point for coding agents. Read it first.

## Workspace

| Crate | Path | Role | Agent guide |
|-------|------|------|-------------|
| `hexe-shared` | `crates/shared` | Protocol contract: JSON-RPC types, methods, params and results | [AGENTS.md](crates/shared/AGENTS.md) |
| `hexe-server` | `crates/server` | WebSocket server that answers protocol requests | [AGENTS.md](crates/server/AGENTS.md) |
| `hexe-client` | `crates/client` | Client that connects to a server (starts a local one if needed) | [AGENTS.md](crates/client/AGENTS.md) |

## Commands

```sh
just server   # run the server
just client   # run the client
just fmt      # format code
just lint     # clippy, warnings as errors
just test     # run tests
just ci       # everything CI checks; must pass before you finish
```

## Documents

| File | Read it when |
|------|--------------|
| [ARCHITECTURE.md](ARCHITECTURE.md) | You add a feature or move code |
| [CONTRIBUTING.md](CONTRIBUTING.md) | You start any change |
| [TESTING.md](TESTING.md) | You write or run tests |
| [REVIEW.md](REVIEW.md) | You review a change |

Each crate has its own copy of these files.
Crate files add crate-specific rules to the root files. They never contradict them.

## Ground rules

- The toolchain is pinned in `rust-toolchain.toml`. Edition 2024.
- `unsafe` code is denied. Clippy warnings are errors.
- The protocol is defined only in `hexe-shared`. Client and server never define wire types themselves.
- Organize code by feature (vertical slices), not by layer. See [ARCHITECTURE.md](ARCHITECTURE.md).
