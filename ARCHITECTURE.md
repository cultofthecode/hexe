# Architecture

Hexe is a suite of modules in one desktop client: **Hexe Code** (agentic development environment), **Hexe Boards** (boards and tasks), **Hexe Flow** (agent-based automations) and **Hexe Review** (code review). **Hexe CLI** (`hexe`) is a second client that gives agents and people access to the modules from a terminal. The codebase uses **Vertical Slice Architecture (VSA)**. Code is grouped by module and by feature, not by technical layer. Each slice owns one user workflow or capability from end to end.

In this file, **module** means a Hexe module such as Hexe Code. A Rust module is called a Rust module.

This file sets the rules for humans and coding agents. Read it before you add or change a feature.

## 1. Principles

- **Organize by feature, not by layer.** Do not create horizontal folders such as `services/`, `repositories/`, `models/`, `utils/` or `helpers/`.
- **Modules group features.** Every feature belongs to one module (`code`, `boards`, `flow`, `review`) or to the suite itself (settings, account).
- **One slice, one path, every crate.** A feature that crosses the wire has the same `<module>/<feature>` path in `hexe-shared`, `hexe-server`, `hexe-client` and `hexe-cli`.
- **Modules can move to their own server.** Today one server hosts every module. Write server code so any module can later run in a separate server without changes to the other modules.
- **Local cohesion over early DRY.** Keep code in the slice even if another slice has a similar type. Extract shared code only after it repeats with a clear, stable invariant.
- **Rust modules first, crates when earned.** Hexe modules and slices are Rust modules inside the existing crates. Move a Hexe module into its own crate only for a concrete reason, such as slow rebuilds or a separate server binary.
- **Keep the UI thread free.** GPUI renders on the main thread. `Render::render` must be fast and pure. Run I/O and heavy work in the background.

## 2. Workspace

The workspace has four crates, split by process. Infrastructure lives at the crate root. Modules and their features live in `modules/`.

```text
hexe/
├── Cargo.toml                    # Workspace; every dependency and its version is pinned here (GPUI too)
├── ARCHITECTURE.md
└── crates/
    ├── shared/                   # hexe-shared: the wire contract
    │   └── src/
    │       ├── lib.rs            # Suite-wide constants (APP_NAME, DEFAULT_SERVER_ADDRESS, WEBSOCKET_PATH)
    │       ├── jsonrpc.rs        # JSON-RPC 2.0 envelope (infrastructure)
    │       └── protocol/
    │           ├── mod.rs        # PROTOCOL_VERSION, initialize, suite-wide error codes
    │           └── <module>/
    │               ├── mod.rs
    │               └── <feature>.rs  # Method names + params/result/notification types of one slice
    ├── server/                   # hexe-server: does the work (files, processes, agents, boards)
    │   ├── src/
    │   │   ├── main.rs           # Binds the listener, calls serve()
    │   │   ├── lib.rs            # Transport: axum router, WebSocket loop; lists the hosted modules
    │   │   ├── rpc.rs            # Parses requests, handles initialize, routes "<module>/…" to the module
    │   │   ├── bridges/          # Implements one module's ports with another module (section 3)
    │   │   └── modules/<module>/
    │   │       ├── mod.rs        # The module's dispatch: one match arm per method
    │   │       └── features/<feature>/  # or <feature>.rs while the slice is small
    │   │           ├── mod.rs        # Entry points called by the module's dispatch
    │   │           ├── handler.rs    # Validation, domain rules, async I/O
    │   │           └── state.rs      # Slice-owned server state, if any
    │   └── tests/
    │       └── <module>_<feature>.rs  # End-to-end tests over a real WebSocket
    ├── client/                   # hexe-client: the single GPUI desktop app
    │   └── src/
    │       ├── main.rs           # Starts GPUI and opens the window
    │       ├── shell/            # Composition root: module rail, active module, layout, global keybindings, bridges/
    │       ├── rpc.rs            # Connections to servers, one per endpoint (infrastructure)
    │       ├── local_server.rs   # Starts a local server when needed
    │       ├── features/<feature>/   # Suite-wide features: settings, account
    │       └── modules/<module>/
    │           ├── mod.rs        # Module root: its sidebar, its main pane, its action registration
    │           └── features/<feature>/
    │               ├── mod.rs        # Public slice API: view, actions, events
    │               ├── actions.rs    # Typed GPUI actions
    │               ├── state.rs      # Slice state held in an Entity
    │               ├── handler.rs    # Pure validation and calls to the server
    │               └── view.rs       # Render implementation and UI wiring
    └── cli/                      # hexe-cli: the `hexe` binary for agents and people
        └── src/
            ├── main.rs           # Parses the command line, runs the command, sets the exit code
            ├── servers.rs        # Saved servers, the default server, --server; `hexe server …` (infrastructure)
            ├── rpc.rs            # One connection to the chosen server (infrastructure)
            ├── output.rs         # Text and --json output, exit codes (infrastructure)
            └── modules/<module>/
                ├── mod.rs        # The module's subcommand: one variant per feature
                └── features/<feature>.rs  # Arguments, request and output of one slice's commands
```

Create only the files a slice needs. A server slice with one pure function can be a single `features/<feature>.rs`. A slice with distinct sub-flows can nest them as `features/<feature>/<sub_flow>/` with the same layout.

`modules/<module>/` has the same inner layout a future per-module crate would have. If a module earns its own crate (for example `hexe-boards-server`), extract the folder as it is.

### Current state

The only feature today is the suite-level `initialize` handshake. It still lives in `shared/src/protocol.rs`, `server/src/rpc.rs` and `client/src/main.rs`. The client is still a command-line program, and GPUI is not a dependency yet. `APP_NAME` and the README still say "Hexe Code" where they mean the suite. `hexe-cli` has the `hexe server …` commands and no modules yet. It does not start a local server yet. Create the folders above when the first feature needs them, not before.

## 3. Modules

### The client shell

The client is one window. A narrow **module rail** switches between modules. Each module shows its own **sidebar** and **main pane**.

- `shell/` owns the window, the module rail, which module is active, the layout and global keybindings. It contains no feature logic and no knowledge of features.
- `modules/<module>/mod.rs` is the module's root. It gives the shell the module's name, icon, sidebar and main pane, and it composes the module's features. The shell sees only this root.
- Suite-wide features that belong to no module (settings, account) live in `client/src/features/`.

### Servers and connections

- Today one server hosts every module. Later a module can run in its own server, and one client can connect to several servers at once, for example a team server with Hexe Boards and a local server with Hexe Code.
- Every method name starts with its module: `code/…`, `boards/…`, `flow/…`, `review/…`. `rpc.rs` handles the suite-level `initialize` and routes everything else by prefix to `modules/<module>/mod.rs`.
- The client's `rpc.rs` keeps one connection per server endpoint. Each module knows the endpoint it uses. Today every module uses the local server.
- A board can live on the local server or on a remote Hexe server shared by a team. The client reaches both through the same `boards/…` protocol.
- Hexe CLI talks to one server per command: the server given with `--server`, or else the default server set with `hexe server use`. It uses the same JSON-RPC protocol as the desktop client.

### Dependencies between modules

Modules work together: Code picks tasks from Boards, Boards says which agent may pick a task, Review reviews changes from Code sessions and from other people's pull requests, and Flow reacts to and acts on everything. Three rules keep this free of cycles and keep modules movable between servers.

1. **Direction.** A module may use another module only in an allowed direction:

   | Module | May use |
   |-----|---------|
   | `flow` | `code`, `boards`, `review` |
   | `review` | `code`, `boards` |
   | `code` | `boards` |
   | `boards` | none |

   This covers protocol types too: `protocol::code` may use `protocol::boards` types (for example `TaskId`), but not the reverse. Change this table on purpose, in its own commit. Never create a cycle.

2. **Ports, not imports.** A module never imports another module's code, on the server, the client or the CLI. When a module needs another module, it declares a **port** in its own code: a trait or an event, written in its own words. For example, Code declares a `TaskSource` trait for "give me the next task this agent may pick".

3. **Bridges in the composition root.** The composition root implements each port with the other module in a **bridge**: `server/src/bridges/` on the server, `client/src/shell/bridges/` on the client. One file per pair, named `<consumer>_<provider>.rs`. A bridge holds translation only, no feature logic. Today a server bridge calls the other module in the same process. When the modules run on different servers, the bridge calls the other server over JSON-RPC, and neither module changes.

**When the need points the wrong way**, the module lower in the table declares a port in its own terms, and a bridge implements it with the module above. Boards must not know about agents. So Boards owns an `Assignee` concept and an `AssigneeDirectory` port, and the `code_boards` bridge fills it with Code's agents. Boards stores and shows assignees. Code reads them when it picks tasks.

## 4. How to implement a feature

Follow these steps in order.

### Step 1: Find or create the slice

1. Name the module and the user workflow, for example `code/sessions`, `boards/tasks`, `flow/triggers` or `review/comments`.
2. If the work fits an existing slice, change that slice.
3. If it is a new capability, create the slice in every crate it touches and register it in the module's `mod.rs`.
4. A purely local UI feature (for example a theme switcher) lives only in `hexe-client`. A purely internal server job lives only in `hexe-server`.

### Step 2: Define the contract (`hexe-shared`)

Skip this step if the slice does not cross the wire.

1. Add one constant per method. The method name is `<module>/<feature>/<action>`.
2. Add a `<Method>Params` and a `<Method>Result` struct for each request. Follow the existing types:

   ```rust
   /// Starts an agent session in a project directory.
   pub const SESSION_START: &str = "code/sessions/start";

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(rename_all = "camelCase")]
   pub struct SessionStartParams {
       pub project_path: String,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(rename_all = "camelCase")]
   pub struct SessionStartResult {
       pub session_id: String,
   }
   ```

3. Use slice-specific JSON-RPC error codes from the server range (`-32000` to `-32099`). Put a code in `protocol/mod.rs` only if more than one module returns it.
4. Server-to-client pushes (streamed agent output, board updates) are JSON-RPC notifications. `jsonrpc.rs` has no notification type yet. Add it there, in infrastructure, the first time a slice needs one.
5. Bump `PROTOCOL_VERSION` on every breaking change to the wire format.
6. The shared crate contains types and constants only. No I/O, no business logic.

### Step 3: Implement the server side (`hexe-server`)

1. Write validation and domain rules as plain functions that do not need a socket. They must be testable as unit tests.
2. Parse params in the slice. Map parse failures to `INVALID_PARAMS` and domain failures to the slice's error codes, as `initialize` does.
3. Add exactly one match arm per method in the module's `mod.rs`. It calls the slice and holds no feature logic. Add a module to `rpc.rs` once, when the module is created.
4. Keep state the slice needs inside the slice. Do not create one global `ServerState` with every feature's fields.
5. Never block inside async code. Use `tokio` async I/O, or `tokio::task::spawn_blocking` for blocking work.

### Step 4: Implement the client side (`hexe-client`)

1. **Actions.** Define typed GPUI actions in the slice namespace. Keybindings, menus and buttons dispatch these actions instead of raw strings or ad-hoc callbacks.

   ```rust
   #[derive(Action, Clone, Debug, PartialEq, Eq)]
   #[action(namespace = code_sessions, no_json)]
   pub struct StartSession {
       pub project_path: String,
   }
   ```

2. **State.** Define one state struct owned by the slice and hold it in an `Entity`.

   ```rust
   #[derive(Debug, Default)]
   pub struct SessionsState {
       pub sessions: Vec<SessionSummary>,
       pub is_loading: bool,
       pub error: Option<String>,
   }
   ```

3. **Handler.** Put input validation and request building in plain functions that need no `Window` or `App`. Calls to the server go through the module's connection from `crate::rpc`, with the types from `hexe_shared::protocol::<module>::<feature>`. A slice never opens its own socket.
4. **View.** Hold the slice `Entity` in the view. Do no blocking file, process or network work in `render` or in synchronous event handlers. Spawn the work and update the entity when it finishes:

   ```rust
   impl SessionsView {
       /// Validates the path, asks the server to start a session and shows the outcome.
       fn start_session(&mut self, action: &StartSession, cx: &mut Context<Self>) {
           let path = match handler::validate_project_path(&action.project_path) {
               Ok(path) => path,
               Err(error) => return self.show_error(error.to_string(), cx),
           };
           let state = self.state.clone();
           cx.spawn(async move |_, cx| {
               let result = handler::start_session(path).await;
               state.update(cx, |state, cx| {
                   state.apply_start_result(result);
                   cx.notify();
               })
           })
           .detach();
       }
   }
   ```

   GPUI changes often before 1.0. Check the exact signatures of `spawn`, `update` and `Action` against the version pinned in `Cargo.toml`.

5. **Communication between slices.** If other slices must react to this slice, emit a typed event (`impl EventEmitter<SessionsEvent> for SessionsView`, `cx.emit(...)`). Slices in the same module are wired in the module's `mod.rs`. Slices in different modules meet only through ports and bridges (see section 3).

The client connections in `crate::rpc` do not exist yet. The first GPUI slice that talks to a server must add them there, together with the code that runs the `tokio` runtime `tokio-tungstenite` needs next to the GPUI executor. It does not belong inside a slice.

### Step 5: Implement the CLI side (`hexe-cli`)

Skip this step if agents and people have no need for the slice from a terminal.

1. **Command.** The command path follows the method name: `<module>/<feature>/<action>` becomes `hexe <module> <feature> <action>`, for example `hexe boards tasks move`. Add the feature to the module's subcommand in `modules/<module>/mod.rs`.
2. **Arguments.** Turn the arguments into the slice's `<Method>Params` from `hexe_shared::protocol::<module>::<feature>`. Send one request through `crate::rpc`. A command never opens its own socket and never chooses the server itself.
3. **No domain logic.** The server owns validation and domain rules. A command only turns arguments into a request and the result into output.
4. **Output.** Print text for people by default. With `--json`, print the `<Method>Result` as JSON. Agents depend on the JSON output, the arguments and the exit codes, so a change to them is a breaking change, like a change to the wire format.
5. **Errors.** Print errors to stderr and exit with a non-zero code. Use the exit codes defined in `output.rs`.

### Step 6: Test the slice

1. Unit-test handlers in a `#[cfg(test)] mod tests` at the bottom of the file. Use `use super::*;`.
2. Name tests after the behavior: `initialize_rejects_other_protocol_version`. Separate arrange, act and assert with blank lines.
3. Add end-to-end server tests in `crates/server/tests/<module>_<feature>.rs`. Start a server on `127.0.0.1:0` and talk to it over a real WebSocket, as `tests/websocket.rs` does.
4. Add `#[gpui::test]` tests in `view.rs` only to check action dispatch, focus or state-to-UI reactivity.
5. Unit-test CLI commands: arguments to params, and result to text and `--json` output.
6. Tests run on Linux, macOS and Windows in CI. Do not hard-code paths, ports or executable suffixes.

## 5. Code standards

These apply to every slice.

- **Lints.** The workspace denies `unsafe_code` and warns on `missing_debug_implementations` and all of `clippy::all`. CI treats warnings as errors, so every public type needs `Debug`.
- **Dependencies.** Declare every dependency and its version in the root `[workspace.dependencies]`. Crates use `<name>.workspace = true`.
- **Comments.** Put doc comments (`///`, `//!`) on items: Rust modules, types, constants and functions. Do not write comments inside function bodies. If a body needs explaining, split it into well-named functions.
- **Functions.** Keep each function at one level of abstraction. Put the high-level steps in the entry point and the details in small private functions below it.
- **Visibility.** A slice's `mod.rs` exports only what other code calls: the entry points (server), or the view, actions and events (client). A module's `mod.rs` exports only its root and its ports. Everything else stays private.
- **Formatting.** `rustfmt.toml` and `.editorconfig` define the style. Run `just fmt`.

## 6. Guardrails

| Rule | Do | Do not |
|------|----|--------|
| Boundaries | Import from `hexe_shared`, crate infrastructure and your own slice. Talk to other slices through events, wired in the module root or the shell. | Import state, handlers or private types from another `features::<other>` module. |
| Modules | Reach another module through a port in your module and a bridge in the composition root, in an allowed direction. | Import another module's code, or create a cycle between modules. |
| Contract | Keep wire types in `hexe_shared::protocol::<module>::<feature>`. Prefix every method with its module. | Define wire types in the server or client, or put logic in `hexe-shared`. |
| Connections | Reach a server through the module's connection in `crate::rpc`. | Assume every module talks to the same server, or open a socket in a slice. |
| State | Keep state inside the slice that owns it. | Create a global `AppState` or `ServerState` that holds every feature's fields. |
| Shared code | Put true primitives in infrastructure: the RPC envelope, connections, suite-wide error codes. | Turn infrastructure into a `utils/`, `services/` or `common/` dumping ground. |
| Shell | Keep `shell/` to the window, module rail, layout and global keybindings. | Put feature logic or feature-specific UI in the shell. |
| CLI | Turn arguments into a request and the result into output. Keep `--json` output and exit codes stable. | Put domain rules in a command, or open a socket in a command. |
| Main thread | Keep `Render::render` fast and declarative. | Do file, process or network I/O, or heavy CPU loops, in `render` or in synchronous handlers. |
| Async server | Use async I/O and `spawn_blocking`. | Call blocking APIs inside an async handler. |
| Slice size | Slice around a coherent user task. | Make a slice for a one-line toggle, or put unrelated workflows in one slice. |
| Crates | Keep Hexe modules and slices as Rust modules. | Create a crate per module or per slice without a measured reason. |

## 7. Checklist before you finish

- [ ] The feature's code lives in `modules/<module>/features/<feature>/` and `protocol/<module>/<feature>.rs` (or `features/<feature>/` for suite-wide features), plus registration in the module's `mod.rs`.
- [ ] No slice imports internals of a sibling slice. No module imports another module's code: cross-module needs go through a port and a bridge, in an allowed direction.
- [ ] Wire types are in `hexe-shared`, and method names start with the module. `PROTOCOL_VERSION` is bumped if the change breaks the wire format.
- [ ] Validation and domain rules are free of GPUI and sockets, and have unit tests.
- [ ] New server methods have an end-to-end test in `crates/server/tests/`.
- [ ] Client I/O runs in the background and updates state with `cx.notify()`. Server code never blocks the async runtime.
- [ ] Agents can use the feature through `hexe-cli`, with `--json` output and unit tests, if they need it.
- [ ] New dependencies are declared in the workspace `Cargo.toml`.
- [ ] `just ci` passes.
