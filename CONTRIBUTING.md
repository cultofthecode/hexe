# Contributing to Hexe

This guide sets the rules and workflows for contributions to Hexe. It applies to human contributors and to AI agents.

## 1. Repository map and context files

Read the project context files before you write or change code:

- **[`AGENTS.md`](AGENTS.md)**: Instructions for AI agents. Read this file first.
- **[`ARCHITECTURE.md`](ARCHITECTURE.md)**: Vertical slices, modules, ports and bridges, and the steps to implement a feature.
- **[`PRODUCT_BRIEF.md`](PRODUCT_BRIEF.md)**: Product scope, modules and roadmap.
- **`justfile`**: Commands to run, format, lint and test the project.
- **`rust-toolchain.toml`, `rustfmt.toml` and `.editorconfig`**: The pinned Rust toolchain and the formatting rules.

### Workspace crates (`crates/`)

The Cargo workspace has four crates, split by process:

- **`crates/shared`** (`hexe-shared`): The wire contract. The JSON-RPC 2.0 envelope (`jsonrpc.rs`), the protocol types (`protocol.rs`) and suite-wide constants (`lib.rs`).
- **`crates/server`** (`hexe-server`): The WebSocket server. Transport (`lib.rs`), request routing (`rpc.rs`) and the binary (`main.rs`). End-to-end tests live in `crates/server/tests/`.
- **`crates/client`** (`hexe-client`): The client application (`main.rs`) and the local server process (`local_server.rs`).
- **`crates/cli`** (`hexe-cli`): Hexe CLI, the `hexe` binary. Command line parsing (`main.rs`), saved servers and `hexe server …` (`servers.rs`), the server connection (`rpc.rs`) and output and exit codes (`output.rs`). End-to-end tests live in `crates/cli/tests/`.

`ARCHITECTURE.md` describes the target layout. New features go into `modules/<module>/features/<feature>/` and `protocol/<module>/<feature>.rs`.

## 2. Rules for AI agents

Follow these six rules when you work on Hexe:

1. **Read the context files first.** Read `AGENTS.md`, `ARCHITECTURE.md`, the root `Cargo.toml` and the `justfile` before you plan or edit code.
2. **Respect crate and slice boundaries.**
   - Put protocol types, JSON-RPC envelopes and method names in `crates/shared`. This crate holds types and constants only: no I/O and no business logic.
   - Keep server state, RPC dispatch and backend logic in `crates/server`. Expose testable interfaces through `crates/server/src/lib.rs`.
   - Keep client orchestration and local server spawning in `crates/client`.
   - Do not create circular dependencies between crates or between Hexe modules. Follow the dependency table in `ARCHITECTURE.md`.
3. **Keep the protocol in sync.** When you change the protocol or `jsonrpc.rs` in `crates/shared`, update the client and the server in the same change. Bump `PROTOCOL_VERSION` on every breaking change. Verify the change with the end-to-end tests in `crates/server/tests/`.
4. **Keep diffs small.** Change only the files the task needs. Do not do unrelated refactors, formatting sweeps or dependency updates.
5. **Run all checks.** Run the full verification (section 5) with zero warnings before you finish.
6. **Do not bypass checks.** Never use `#[allow(...)]`, `.unwrap()`, `todo!()` or `unimplemented!()` to silence compiler or Clippy warnings in production code.

## 3. How to write simple Rust

Every line of code adds maintenance cost. Before you add types, traits, Rust modules or crates, trace the execution path in the files you touch. Stop at the first step that solves the problem:

1. **Check if the code must exist.** Skip speculative flags, unused config fields and hooks for future features.
2. **Check Hexe first.** Search `crates/shared` and your own slice before you write new types or parsers.
3. **Use `std` when possible.** Use `std::path`, `std::io`, `std::sync`, iterators and standard combinators (`?`, `Option::as_deref`, `Iterator::filter_map`) instead of custom helpers.
4. **Reuse existing dependencies.** Use the crates in the root `[workspace.dependencies]` before you add a new one.
5. **Prefer concrete types and plain functions.** Use concrete structs, enums and plain functions by default. Add a trait, a generic parameter (`<T: ...>`) or a macro only when the codebase has two or more real implementations now. The exception is a port between Hexe modules, as `ARCHITECTURE.md` describes.
6. **Keep structures flat.** Avoid builder patterns, wrapper newtypes and multi-layer service abstractions, unless they enforce an invariant at a trust boundary.
7. **Write the minimum code that passes.** Use early returns (`let ... else`, `?`) to keep control flow shallow. Avoid deep `match` or `if let` nesting.

### Safety and reliability boundaries

Simplify architecture and boilerplate, but never remove these safeguards:

- **Validate trust boundaries.** Always validate incoming JSON-RPC messages and external process inputs.
- **Keep error context.** Never replace a propagated `Result` error with `.unwrap()`, `.expect()` or `.ok()` to save lines.
- **Clean up processes and tasks.** Always stop child processes (for example in `crates/client/src/local_server.rs`) and close WebSocket connections cleanly on drop or shutdown.

## 4. Environment setup

- **Rust toolchain:** `rustup` installs the pinned toolchain, `rustfmt` and `clippy` from `rust-toolchain.toml`.
- **Task runner:** Install [`just`](https://github.com/casey/just) to run the recipes in the `justfile`.
- **Formatting:** `just fmt` formats the code with the rules in `rustfmt.toml`.

## 5. Verification

Run these two commands before you commit:

```bash
# Formatting, Clippy and tests, the same checks as CI
just ci

# Documentation, failing on broken intra-doc links
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

`just ci` runs:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTFLAGS="-D warnings" cargo test --workspace --all-targets --locked
```

CI runs the tests on Linux, macOS and Windows.

## 6. Rust coding standards

Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) and the code standards in `ARCHITECTURE.md`. These rules also apply:

### 6.1 Error handling

- **Libraries (`crates/shared`, `crates/server/src/lib.rs`):** Define typed errors as explicit error enums that map to JSON-RPC error codes. Do not return untyped errors from library or protocol functions.
- **Binaries and tests (`crates/client`, `crates/server/src/main.rs`, `tests/`):** Add context to errors from startup, process management (`local_server.rs`) and tests.
- **No panics in production code:** Do not use `.unwrap()` or `.expect()` in library or request-handling paths. Propagate errors with `?`. If an invariant cannot fail, say why with `.expect("invariant: <reason>")`.

### 6.2 Protocol and API design (`crates/shared`)

- **Use typed structures.** Model protocol states, JSON-RPC methods and payloads as Rust structs and enums with `serde` derives. Do not use raw `serde_json::Value` maps when the schema is known.
- **Accept borrowed types.** Use `&str` instead of `&String`, `&[T]` instead of `&Vec<T>` and `impl AsRef<Path>` instead of `PathBuf` in function parameters.
- **Limit visibility.** Keep items private by default. Use `pub(crate)` to share items between Rust modules inside a crate. Expose `pub` items only from `crates/shared` or `crates/server/src/lib.rs`.

### 6.3 Async, WebSockets and process lifecycle

- **Do not block the async runtime.** Never call blocking I/O (`std::fs`, synchronous sleeps, blocking locks held across `.await`) inside async WebSocket or RPC handlers. Use `tokio` async I/O or `tokio::task::spawn_blocking`.
- **Stop background tasks and child processes.** If you edit `crates/client/src/local_server.rs` or server tasks, make sure child processes and background tasks stop cleanly on drop or shutdown.
- **Handle dropped connections.** Async message loops and `select!` branches must handle partial reads, partial writes and closed sockets without a panic.

### 6.4 Unsafe code and dependencies

- **No `unsafe`.** The workspace denies `unsafe_code`.
- **Keep dependencies minimal.** Reuse the crates in the workspace before you add a new one. Declare every new crate and its version in the root `[workspace.dependencies]`, with `default-features = false` and only the features you need. Crates use `<name>.workspace = true`.

## 7. Testing rules

- **Unit tests:** Put unit tests in a `#[cfg(test)] mod tests` block at the bottom of the file they test, for example JSON-RPC parsing in `crates/shared/src/jsonrpc.rs` or request handling in `crates/server/src/rpc.rs`.
- **End-to-end tests:** Put WebSocket and client-server tests in `crates/server/tests/`, as `crates/server/tests/websocket.rs` does. New slices use `crates/server/tests/<module>_<feature>.rs`. Keep server logic in `crates/server/src/lib.rs` so tests can start servers in process.
- **Deterministic tests:** Bind test servers to ephemeral ports (`127.0.0.1:0`). Use synchronization primitives instead of fixed sleeps. Do not rely on network access. Do not hard-code paths or executable suffixes.
- **Bug fix tests:** Every bug fix PR includes a regression test that fails without the fix.

## 8. Documentation rules

- **Update the architecture.** If you change the wire protocol, RPC methods or the client-server lifecycle, update `ARCHITECTURE.md` in the same PR. Update `AGENTS.md` if agent workflows change.
- **Write Rustdoc comments.** Document public types and functions in `crates/shared` and `crates/server/src/lib.rs` with `///` comments. Add `# Errors` and `# Examples` sections where they help, and link types with intra-doc links (such as `` [`protocol`] ``). Do not write comments inside function bodies.

## 9. Git and pull request workflow

### 9.1 Commit messages

Write commit messages in the [gitmoji](https://gitmoji.dev/) format. Start the summary with the emoji that shows the intent of the change. Use the Unicode emoji, not the `:shortcode:`. Use the crate as the scope (`shared`, `server`, `client`, `docs`) when it helps:

```text
<emoji> [(<scope>)] <imperative summary>

<optional body that explains why the change was made>
```

- **Examples:**
  - `✨ (shared) Add heartbeat message variant to protocol`
  - `🐛 (client) Terminate local_server child process on exit`
  - `✅ (server) Add websocket reconnection test case`
- **Common emojis:**

  | Emoji | Use it for |
  |-------|------------|
  | ✨ | A new feature |
  | 🐛 | A bug fix |
  | 🚑️ | A critical hotfix |
  | ♻️ | A refactor |
  | ⚡️ | A performance improvement |
  | ✅ | Tests |
  | 📝 | Documentation |
  | 🎨 | Code structure or formatting |
  | 🔥 | Removed code or files |
  | 🔧 | Configuration files |
  | 👷 | CI |
  | ⬆️ | A dependency upgrade |
  | ➕ | A new dependency |
  | ➖ | A removed dependency |

  See [gitmoji.dev](https://gitmoji.dev/) for the full list.

### 9.2 Pull request titles

Name a pull request in the same gitmoji format as a commit message. The title becomes the commit message when the pull request is squash-merged:

```text
📝 (docs) Add contributing guide
```

### 9.3 Pull request checklist

Check these items before you open a PR:

- [ ] The PR title and the commit messages follow the gitmoji format.
- [ ] The code follows `AGENTS.md` and `ARCHITECTURE.md`.
- [ ] `just ci` passes.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` passes.
- [ ] `ARCHITECTURE.md` and the Rustdoc comments reflect any protocol or API changes.
