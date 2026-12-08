# Hexe Code

An Agentic Development Environment written in Rust.

## Workspace

| Crate | Path | Description |
|-------|------|-------------|
| `hexe-client` | `crates/client` | Client application |
| `hexe-server` | `crates/server` | Server application |
| `hexe-shared` | `crates/shared` | Code shared by client and server |

## Development

The toolchain is pinned in `rust-toolchain.toml` and installed automatically by `rustup`.

Common tasks are defined in the `justfile` ([just](https://github.com/casey/just)):

```sh
just server   # run the server
just client   # run the client (starts a local server if none is running)
just fmt      # format code
just lint     # clippy, warnings as errors
just test     # run tests
just ci       # everything CI checks
```

See [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.
