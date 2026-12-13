# Hexe

An Agentic Development Environment written in Rust.

## Workspace

| Crate | Path | Description |
|-------|------|-------------|
| `hexe-client` | `crates/client` | The desktop app |
| `hexe-runner` | `crates/runner` | Hexe Runner, the process that runs agents |
| `hexe-shared` | `crates/shared` | Code shared by client and runner |

Hexe runs on macOS and Linux. Hexe Runner listens on a Unix socket, never on a network port: `hexe-runner.sock`, mode `0600`, in `$XDG_RUNTIME_DIR`, or in `~/.hexe` when that is not set. The runner creates `~/.hexe` with mode `0700` and refuses to start if other users can open the directory. When the desktop app starts the runner, the runner writes its output to `hexe-runner.log` next to the socket.

## Development

The toolchain is pinned in `rust-toolchain.toml` and installed automatically by `rustup`.

Common tasks are defined in the `justfile` ([just](https://github.com/casey/just)):

```sh
just runner   # run Hexe Runner
just client   # run the desktop app (starts Hexe Runner if none is running)
just fmt      # format code
just lint     # clippy, warnings as errors
just test     # run tests
just ci       # everything CI checks
```

See [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.
