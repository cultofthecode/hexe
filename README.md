# Hexe Code

An Agentic Development Environment written in Rust.

## Workspace

| Crate | Path | Description |
|-------|------|-------------|
| `hexe-client` | `crates/client` | Client application |
| `hexe-runner` | `crates/runner` | Hexe Runner, the process that runs agents |
| `hexe-shared` | `crates/shared` | Code shared by client and runner |

Hexe Runner listens on a local socket, never on a network port. On macOS and Linux it is a Unix socket (`hexe-runner.sock`, mode `0600`) in `$XDG_RUNTIME_DIR`, or in the temporary directory when that is not set. The directory must be private to the user. On Windows it is the named pipe `\\.\pipe\hexe-runner-<user name>`, which only the current user can open.

## Development

The toolchain is pinned in `rust-toolchain.toml` and installed automatically by `rustup`.

Common tasks are defined in the `justfile` ([just](https://github.com/casey/just)):

```sh
just runner   # run Hexe Runner
just client   # run the client (starts Hexe Runner if none is running)
just fmt      # format code
just lint     # clippy, warnings as errors
just test     # run tests
just ci       # everything CI checks
```

See [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.
