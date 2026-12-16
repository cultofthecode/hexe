# Architecture

Hexe has two parts today: the **desktop client** (`hexe-client`) with its modules, and **Hexe Runner** (`hexe-runner`), the process that runs agents. The only module today is **Hexe Code**. Later modules (Factory, Boards, Flows, Bots, Review) are not designed yet; section 3 lists the rules that keep them possible. The codebase uses **Vertical Slice Architecture (VSA)**. Code is grouped by feature, not by technical layer. Each slice owns one user workflow or capability from end to end.

In this file, **module** means a Hexe module such as Hexe Code. A Rust module is called a Rust module.

This file sets the rules for humans and coding agents. Read it before you add or change a feature.

This file describes the target design. The code may not match it yet; open issues track the gap. Write new code to this file, and leave existing code that differs to the issue that changes it.

## 1. Principles

- **Organize by feature, not by layer.** Do not create horizontal folders such as `services/`, `repositories/`, `models/`, `utils/` or `helpers/`.
- **One slice, one path, every crate.** A feature that crosses the wire has the same `<feature>` path in `hexe-shared`, `hexe-runner` and `hexe-client`.
- **The runner runs agents, nothing else.** Module logic lives in the client today, and in services later. The runner offers agent sessions to whoever calls it.
- **Local cohesion over early DRY.** Keep code in the slice even if another slice has a similar type. Extract shared code only after it repeats with a clear, stable invariant.
- **Rust modules first, crates when earned.** Slices are Rust modules inside the existing crates. Create a new crate only for a concrete reason, such as slow rebuilds or a separate binary.
- **Keep the UI thread free.** GPUI renders on the main thread. `Render::render` must be fast and pure. Run I/O and heavy work in the background.

## 2. Workspace

The workspace has three crates, split by process. Infrastructure lives at the crate root. Features live in `features/`, and client modules in `modules/`.

```text
hexe/
├── Cargo.toml                    # Workspace; every dependency and its version is pinned here (GPUI and rustcn too)
├── ARCHITECTURE.md
└── crates/
    ├── shared/                   # hexe-shared: the wire contract
    │   └── src/
    │       ├── lib.rs            # Suite-wide constants (APP_NAME, the local socket name)
    │       ├── jsonrpc.rs        # JSON-RPC 2.0 envelope (infrastructure)
    │       └── protocol/
    │           ├── mod.rs        # PROTOCOL_VERSION, initialize, suite-wide error codes
    │           └── <feature>.rs  # Method names + params/result/notification types of one slice
    ├── runner/                   # hexe-runner: runs agents
    │   ├── src/
    │   │   ├── main.rs           # Opens the local socket, calls serve()
    │   │   ├── lib.rs            # Transport: the local socket and the connection loop
    │   │   ├── rpc.rs            # Parses requests, handles initialize, routes "<feature>/…" to the feature
    │   │   ├── agents/           # One adapter per agent (claude, codex) behind one session interface (infrastructure)
    │   │   └── features/<feature>/   # What the runner offers over the wire, for example sessions
    │   │       ├── mod.rs        # Entry points called by rpc.rs
    │   │       ├── handler.rs    # Validation, rules, async I/O
    │   │       └── state.rs      # Slice-owned runner state, if any
    │   └── tests/
    │       └── <feature>.rs      # End-to-end tests over a real local socket
    └── client/                   # hexe-client: the single GPUI desktop app
        └── src/
            ├── main.rs           # Starts GPUI and opens the window
            ├── shell/            # Window, module rail, active module, layout, global keybindings
            ├── rpc.rs            # Connections to endpoints; today only the local runner (infrastructure)
            ├── local_runner.rs   # Starts the local runner when needed; keeps it running if the setting says so
            ├── features/<feature>/   # Suite-wide features: settings
            ├── modules/mod.rs    # The list of modules, in the order of the rail
            └── modules/<module>/
                ├── mod.rs        # Module root: its sidebar, its main pane, its action registration
                └── features/<feature>/
                    ├── mod.rs        # Public slice API: view, actions, events
                    ├── actions.rs    # Typed GPUI actions
                    ├── state.rs      # Slice state held in an Entity
                    ├── handler.rs    # Pure validation and calls to the runner
                    └── view.rs       # Render implementation and UI wiring
```

Create only the files a slice needs. A slice with one pure function can be a single `<feature>.rs`. Create the folders above when the first feature needs them, not before.

## 3. Runtime

### The client shell

The client is one window. A narrow **module rail** switches between modules. Each module shows its own **sidebar** and **main pane**.

- `shell/` owns the window, the module rail, which module is active, the layout and global keybindings. It contains no feature logic and no knowledge of features.
- `modules/<module>/mod.rs` is the module's root. It gives the shell the module's name, icon, sidebar and main pane, and it composes the module's features. The shell sees only this root.
- A module root can bind app-level shortcuts of its own features, such as cmd-n for a new session.
- Suite-wide features that belong to no module (settings) live in `client/src/features/`.

### The runner and its connection

- **Started by the client.** `local_runner.rs` starts the runner when none is running. The setting **Keep Hexe Runner running after the app closes** decides what happens when the app closes. Off (the default): the runner stops. On: the runner keeps running, and the next start of the app reuses it. The setting lives in `features/settings`, in `settings.json` in the user's config directory (`~/Library/Application Support/Hexe` on macOS, `$XDG_CONFIG_HOME/hexe` or `~/.config/hexe` on Linux). The settings dialog opens from the gear button at the bottom of the module rail.
- **The runner decides when it stops.** The runner has a `keepRunning` flag. When it is off, the runner stops once no client has been connected for 5 seconds (`UNUSED_GRACE`), through the same path as SIGTERM, so it stops its sessions cleanly. A connection counts as a client until the runner reads its end, that is until the client closes it or stops sending. So a client that has quit does not keep the runner running while a session it started sends no events. A client that only closes its sending side still gets its events, but it no longer keeps the runner running, because the runner cannot tell it from a client that has gone without writing to it. A line that is not UTF-8 gets a parse error, and the runner keeps reading. Any other read error, such as `ConnectionReset` on Linux when a client closes with lines it has not read, counts as the client's end. The client starts the runner with `--stop-when-unused` when the setting is off, so a runner whose app ends before it connects stops too. With the handshake and each time the setting changes, the client sends `lifetime/setKeepRunning`. When the app quits, it waits until the settings file is saved and reads the saved value again, because another instance may have changed it. It keeps its own last change instead when that change could not be saved. Then it opens a connection of its own to the runner, sends the value and blocks until the runner answers, for at most 2 seconds, because GPUI waits only 100 ms for quit tasks. This also works when the app's endpoint never connected. The runner keeps the last value any client sent; a connection that sends none, such as the client's start-up probe, changes nothing. So the app that quits last leaves the value saved last. If the runner closes between the client's probe and its handshake because it was just stopping, the client tries once more and starts a new runner. A runner from another version of Hexe, one that answers the handshake with `UNSUPPORTED_PROTOCOL_VERSION` or does not know `lifetime/setKeepRunning`, is left running, because another app may use it. The client shows an error that names its process id and tells the user to quit the other app or stop the runner. Only a crash of the app before the handshake leaves the runner with the value of its start flag. So a runner shared by two app windows keeps running until the last one closes, a crashed app does not leave its runner behind, and an app that reuses a runner it did not start (for example one kept by an earlier run) still stops it at close when the setting is off. A runner started by hand without the flag keeps running.
- **Local socket, never a network port.** The runner listens on a Unix socket, with permissions `0600`, in the user's runtime directory (`$XDG_RUNTIME_DIR`), or in `~/.hexe` when that is not set. Other users and web pages cannot reach it, and no token is needed. Hexe supports macOS and Linux; Windows is not supported for now.
- **One JSON message per line.** Each JSON-RPC message is one line of JSON ended by `\n` (newline-delimited JSON). `serde_json` never writes a raw newline inside a message.
- **JSON-RPC 2.0.** `rpc.rs` handles the suite-level `initialize` and routes every other method by its first segment to the feature, for example `sessions/start` to `features/sessions`.
- **Notifications.** The runner pushes data to a client with JSON-RPC notifications (no `id`, no response). A notification is named like a method, `<feature>/<noun>`, and its params are one typed struct in `hexe_shared::protocol::<feature>` that names the object it belongs to, for example `sessionId`. The runner sends a notification only on the connection whose request caused it, and only after that request's response, so a client always knows the id before the first notification about it. Each connection writes its lines from one writer task, so responses and notifications never interleave inside a line.
- **Session events.** The runner sends every event of a session as a `sessions/event` notification with `{"sessionId": "…", "event": {"type": "…", …, "raw": …}}` (`SessionEventParams`) to the connection that started the session, in order, with `exited` always last. `other` events, such as the agent's answer to its own `initialize`, can come before `started`. If that client disconnects, the session runs on until it ends, and its events are dropped. The notifications of each `sessions/start` wait in a backlog of 1024 lines (`NOTIFICATION_BACKLOG`) behind a writer queue of 64 lines that the whole connection shares. When a backlog is full, the runner takes no more notifications for it and disconnects the client after the line it is writing, also after the client stopped sending. So a client that stops reading cannot make the runner keep ever more events, and it never gets a stream with gaps. The limit counts lines, not bytes: a line can be up to the adapter's 1 MiB line limit, so in the worst case a client that stops reading holds about 1 GiB per session until it is disconnected. Typical event lines are a few KiB. When the runner itself stops, it closes its connections without waiting for queued lines, so a client can miss the last events, `exited` included. The client then shows that the connection closed.

### Agents

- `runner/src/agents/` has one adapter per agent: Claude Code first, Codex next. Each adapter starts the unmodified agent, streams its events and stops it cleanly.
- The adapters share one small set of session events (for example message, tool call, permission request, usage, done). Each event also carries the agent's raw event, so no detail is lost.
- An agent always runs with the sign-in of the user who started it. Agent sign-ins and tokens never cross the wire.
- Runner features start agents only through `agents/`.

#### How the runner hosts Claude Code

The runner starts the installed `claude` binary itself and speaks its stream-json protocol, exactly as the Claude Agent SDK does. The adapter is a Rust port of the SDK's transport and control protocol, not a Node or Python sidecar. The reference is the Python SDK (`SubprocessCLITransport` and `Query`, version 0.2.193) and the TypeScript SDK (`ProcessTransport`, version 0.3.346). Where the two differ, the adapter follows the Python SDK.

- **Why no sidecar.** The Agent SDK only starts `claude` and exchanges JSON lines with it. A sidecar adds a second runtime to install, a second process to supervise and a second protocol, and it gives nothing the binary does not already offer.
- **Find.** The adapter looks for `claude` the same way the SDK does, first in each absolute `PATH` entry, then in the usual install locations (`~/.npm-global/bin`, `/usr/local/bin`, `~/.local/bin`, `~/node_modules/.bin`, `~/.yarn/bin`, `~/.claude/local`). The SDKs can also run a copy of `claude` bundled with them. Hexe has none and always runs the user's installed binary.
- **Start.** The command is `claude --output-format stream-json --verbose --input-format stream-json --permission-prompt-tool=stdio`, without `--print`, in the project directory. Options such as `--model` or `--resume` use the SDK's `--flag=value` form. Stdin, stdout and stderr are piped. The SDK leaves stderr alone, but `claude` runs in its own process group here (see **Stop**), and a process outside the terminal's foreground group that writes to it can be stopped with SIGTTOU. So the adapter copies `claude`'s stderr to the runner's stderr. The environment is the user's own with these changes:
  - The variables a parent Claude session sets are removed, so they do not leak into the child when Hexe itself runs inside Claude Code: `CLAUDECODE`, `CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_HOST_SESSION_ID`, `CLAUDE_CODE_CHILD_SESSION`, `CLAUDE_CODE_SESSION_ATTENDED`, `CLAUDE_CODE_MESSAGING_SOCKET`, `CLAUDE_CODE_MESSAGING_TOKEN`, `CLAUDE_CODE_EXECPATH`, `CLAUDE_CODE_DESKTOP_APP_VERSION`, `CLAUDE_CODE_SSE_PORT`, `CLAUDE_CODE_CHILD_NOTES_DIR`, `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE`, `CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS`, `CLAUDE_EFFORT`, `CLAUDE_PID`, `CLAUDE_AGENT_SDK_VERSION` and `AI_AGENT`.
  - `CLAUDE_CODE_ENTRYPOINT` is always `hexe`. `PWD` is the project directory.
  - `CLAUDE_CODE_SDK_READS_SESSION_STATE=1` and `CLAUDE_AGENT_SDK_CLIENT_APP=hexe/<version>` are set only if the user has not set them.

  Claude Code reports the entrypoint to Anthropic. The SDK sets it to `sdk-py` or `sdk-ts` and also sends its own version in `CLAUDE_AGENT_SDK_VERSION`. Those values name Anthropic's SDKs, and Hexe is an app, not an SDK. So Hexe names itself, as T3 Code does with `t3-code` on top of the TypeScript SDK. Third-party Rust ports send `sdk-rs` or `sdk-rust`, which fits a library but not an app.
- **Initialize.** The adapter sends an `initialize` control request first and waits for its `control_response`. Only then does it send prompts. Each prompt is a `user` message with `session_id` set to `""`. Control request ids have the SDK's form, `req_<counter>_<8 random hex digits>`.
- **Read.** Each stdout line is one JSON message. A line that is not valid UTF-8 is decoded lossily. A line longer than 1 MiB, the SDK's default buffer size, is dropped and logged, so output without newlines cannot fill the runner's memory. Blank lines and lines that do not start with `{` are skipped. The adapter maps each message to shared session events. Permission prompts arrive as `control_request` messages with the subtype `can_use_tool`. The adapter answers with a `control_response`: `allow` with `updatedInput` (the original input if unchanged), or `deny` with a message. A `control_cancel_request` withdraws a pending request: the adapter stops waiting for it and sends no answer, as the SDK does. A control request with a subtype the adapter does not handle gets an `error` response. Until a client can answer permission requests, the adapter denies each `can_use_tool` right away with a message, so a session never waits for an answer nobody can give. It still sends the `permission_request` event.
- **End of a run.** A `result` message ends a turn. An interactive session, such as one in Hexe Code, keeps stdin open after a turn and waits for the next prompt until it is stopped. Only a one-shot run, which sends a single prompt, ends on its own. It keeps stdin open until `claude` reports `session_state_changed` with the state `idle` after a result, because background tasks can still start turns and ask for permission. If `claude` has reported no state at all, which happens only when the user sets `CLAUDE_CODE_SDK_READS_SESSION_STATE=0`, the input ends on the result, as in the SDK. If `idle` does not come within `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` (10 minutes by default, `0` waits without a limit) after the result, the run ends anyway, as in the SDK. The adapter then closes stdin, and `claude` exits on its own. Until clients can send more prompts, every Hexe session is such a one-shot run, so a session ends on its own after its first turn and never stays behind while the runner runs.
- **Interrupt.** To stop a turn, the adapter sends an `interrupt` control request. `claude` ends the turn with a `result` and waits for the next prompt.
- **Stop.** To stop the session, the adapter closes stdin and waits 5 seconds for `claude` to exit. In that time `claude` writes its session file. If `claude` is still running, the adapter sends SIGTERM and waits 5 more seconds, then kills it. `claude` starts its own children (MCP servers, shell commands, background tasks), and a signal to `claude` alone does not reach them. So the adapter starts `claude` in its own process group and sends SIGTERM and SIGKILL to the whole group. Only the adapter's I/O task reaps `claude` and signals its group; stopping or dropping a session sends that task a command. The task handles these commands and the exit of `claude` before stdout, and a write to stdin that takes longer than 5 seconds closes stdin, so neither a flood of output nor a `claude` that stops reading can delay a stop. The adapter watches the process itself, not the end of stdout, because a child of `claude` can hold stdout open. Right after `claude` has exited and been reaped, the adapter sends one final SIGKILL to the group, so children that outlive `claude` do not stay behind. This sweep runs after the reap, and the adapter never signals the group after it. A small race is left and accepted: if the group is already empty, its id could be given to a new group leader between the reap and the sweep. POSIX does not reuse an id while its group still has members, so the sweep can only miss its target when it has nothing to kill, and a wrong kill would need the pid numbers to wrap around in that moment. Closing the race needs `waitid` with `WNOWAIT`, which `nix` does not offer on macOS and which would otherwise need `unsafe` code. It reads the lines still in the pipe for at most one second and sends `exited`. The adapter also kills the group when a session is dropped, so a dropped session never leaves a process behind. A session is forgotten when its agent has exited. When the runner gets SIGTERM, SIGINT or SIGHUP, it closes its socket and releases its lock first, so a new runner can start at once. Then it takes no new sessions, stops every session this way and waits for every start still in progress before it exits, so a session that is still starting is not cut off. The client sends no signal to a runner at quit; the runner stops on its own when it is unused (see **The runner decides when it stops**). Only a runner that does not start listening in time gets SIGTERM from the client, which then waits up to 15 seconds, longer than the runner needs to stop a session. If that runner has not exited by then, it gets SIGKILL, sent to its own process group, which does not include the sessions. If the runner is killed with SIGKILL, `claude` sees its stdin close and exits, but its children can outlive it. All of this is async `tokio` I/O.
- **Sign-in.** Hexe never reads, stores or forwards Claude credentials. `claude` uses the user's own sign-in: a Claude subscription, an API key or a cloud provider. Anthropic's legal and compliance page for Claude Code allows a user to sign in to the unmodified Claude Code binary with their own subscription. It forbids apps that offer claude.ai login themselves, handle Claude tokens, or pay for or resell usage on behalf of their users. Hexe does none of these. For the same reason, the runner never modifies the binary and never removes any of its sign-in methods.

#### Shared session events

Every adapter maps its agent's output to these events. They are wire types in `hexe_shared::protocol::sessions` (`SessionEvent`), because the runner sends them to clients. Each event also carries the agent's raw message in `raw`.

| Event | Meaning | Claude Code source |
|-------|---------|--------------------|
| `started` | The session is ready. It has an agent session id and a model. Sent once per session. | The first `system` with the subtype `init` |
| `message` | Text from the agent. | `text` block in an `assistant` message |
| `tool_call` | The agent calls a tool. It has an id, a name and the input. | `tool_use` block in an `assistant` message |
| `tool_result` | A tool call ended. It has the call id and shows if the call failed. | `tool_result` block in a `user` message |
| `permission_request` | The agent asks to use a tool. The runner must answer. | `control_request` with the subtype `can_use_tool` |
| `permission_cancelled` | The agent withdrew a permission request. The runner drops the prompt and sends no answer. | `control_cancel_request` with the request id |
| `usage` | Tokens of the turn: input, output, cache read and cache creation. Also the session's running cost, not the cost of the turn. | `usage` and `total_cost_usd` in `result` |
| `done` | The turn ended, with or without an error. | `result` |
| `exited` | The agent process ended. It has the exit code, or none when a signal ended it. Always the last event of a session. | The runner, when the process has ended. `raw` is `null`. |
| `other` | Any other message (hook output, rate limits, state changes, a later `init`). Only `raw` carries it. | Any other message |

These rules answer the questions the HEX-8 spike left open:

- **Subagents.** `message`, `tool_call` and `tool_result` have a `parentToolUseId`. It is the id of the tool call that started the subagent, taken from the message's `parent_tool_use_id`, and it is `null` for the main agent. A client can group subagent output under that tool call.
- **A process that ends without a `result`.** `exited` is sent whenever the process ends: after a normal stop, after a crash or after a failed sign-in. A `done` without a later `exited` means the session waits for the next prompt. An `exited` without a `done` for the current turn means the turn failed.
- **`started` once or per turn.** `claude` can send `system` `init` at the start of every turn. The adapter sends `started` only for the first one, and maps later ones to `other`. A client sees exactly one `started` per session, and no detail is lost.

A message that maps to no event, for example an `assistant` message with only a thinking block, becomes `other`, so every message reaches the client. Codex fits the same set: its agent messages, command and file-change items, approval requests and turn completion map to `message`, `tool_call`, `tool_result`, `permission_request`, `usage` and `done`.
### Keep the future open

Later modules may run as services, on a server or locally, and call the runner. Nothing for them is built now. These rules keep that path open:

1. **The runner protocol is a long-term contract.** Do not assume the caller is the desktop app. `initialize` says who the caller is, so a service can call the runner later.
2. **The client will connect to many endpoints.** Keep connections in `crate::rpc`, one per endpoint. Do not create a global "the server" or "the runner" that the rest of the client assumes is the only one.
3. **No special local mode.** Anything that will later run as a service must run the same way on a laptop and on a server.
4. **No module logic in the runner.** If something reacts to events, stores shared data or serves several users, it belongs to a future service, not to the runner.
5. **Modules do not import each other.** When a second module arrives, decide how modules talk to each other (for example ports and bridges). Until then, keep each module self-contained.

## 4. How to implement a feature

Follow these steps in order.

### Step 1: Find or create the slice

1. Name the feature after the user workflow or capability, for example `sessions` in the runner or `code/sessions` in the client.
2. If the work fits an existing slice, change that slice.
3. If it is a new capability, create the slice in every crate it touches and register it (`rpc.rs` in the runner, the module's `mod.rs` in the client).
4. A purely local UI feature (for example a theme switcher) lives only in `hexe-client`. A purely internal runner job lives only in `hexe-runner`.

### Step 2: Define the contract (`hexe-shared`)

Skip this step if the slice does not cross the wire.

1. Add one constant per method. The method name is `<feature>/<action>`.
2. Add a `<Method>Params` and a `<Method>Result` struct for each request. Follow the existing types:

   ```rust
   /// Starts an agent session in a project directory.
   pub const SESSION_START: &str = "sessions/start";

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(rename_all = "camelCase")]
   pub struct SessionStartParams {
       pub project_path: String,
       pub prompt: String,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(rename_all = "camelCase")]
   pub struct SessionStartResult {
       pub session_id: String,
   }
   ```

3. Use slice-specific JSON-RPC error codes from the range JSON-RPC reserves for implementations (`-32000` to `-32099`). Put a code in `protocol/mod.rs` only if more than one feature returns it.
4. Runner-to-client pushes (streamed agent output) are JSON-RPC notifications (`jsonrpc::Notification`). Add one constant per notification, named `<feature>/<noun>`, and a `<Name>Params` struct that carries the id of the object it belongs to. `sessions/event` with `SessionEventParams` is the example.
5. Bump `PROTOCOL_VERSION` on every breaking change to the wire format.
6. The shared crate contains types and constants only. No I/O, no business logic.

### Step 3: Implement the runner side (`hexe-runner`)

1. Write validation and rules as plain functions that do not need a socket. They must be testable as unit tests.
2. Parse params in the slice. Map parse failures to `INVALID_PARAMS` and other failures to the slice's error codes, as `initialize` does.
3. Add one match arm per method in `rpc.rs`. It calls the slice and holds no feature logic.
4. Keep state the slice needs inside the slice. Do not create one global `RunnerState` with every feature's fields.
5. Never block inside async code. Use `tokio` async I/O, or `tokio::task::spawn_blocking` for blocking work.
6. Start agents only through `crate::agents`.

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

3. **Handler.** Put input validation and request building in plain functions that need no `Window` or `App`. Calls go through a connection in `crate::rpc`, with the types from `hexe_shared::protocol::<feature>`. A slice never opens its own socket.
4. **View.** Hold the slice `Entity` in the view. Do no blocking file, process or network work in `render` or in synchronous event handlers. Spawn the work and update the entity when it finishes:

   ```rust
   impl SessionsView {
       /// Validates the path, asks the runner to start a session and shows the outcome.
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

5. **Communication between slices.** If other slices must react to this slice, emit a typed event (`impl EventEmitter<SessionsEvent> for SessionsView`, `cx.emit(...)`). Wire slices of the same module in the module's `mod.rs`.

`crate::rpc` owns one `tokio` runtime on a thread of its own (`rpc::Runtime`, a GPUI global) and does all runner I/O there. Each endpoint is an `Entity<rpc::Endpoint>` with its status and its `rpc::Connection`. A slice receives notifications with `Connection::subscribe(method)`, called before the request that causes them, so none is missed. The connection closes on a line that is neither a response nor a notification. The methods of a connection, such as `call`, only use runtime-agnostic channels, so a view awaits them in `cx.spawn`, updates its state and calls `cx.notify()`. Slices never start their own runtime and never use `tokio` I/O on the GPUI executor.

### Step 5: Test the slice

1. Unit-test handlers in a `#[cfg(test)] mod tests` at the bottom of the file. Use `use super::*;`.
2. Name tests after the behavior: `initialize_rejects_other_protocol_version`. Separate arrange, act and assert with blank lines.
3. Add end-to-end runner tests in `crates/runner/tests/<feature>.rs`. Start a runner on a temporary socket and talk to it over that socket.
4. Test agent adapters against a fake agent process, not the real agent, so tests need no sign-in and no network.
5. Add `#[gpui::test]` tests in `view.rs` only to check action dispatch, focus or state-to-UI reactivity.
6. Tests run on Linux and macOS in CI. Do not hard-code paths or socket names.

## 5. Code standards

These apply to every slice.

- **Lints.** The workspace denies `unsafe_code` and warns on `missing_debug_implementations` and all of `clippy::all`. CI treats warnings as errors, so every public type needs `Debug`.
- **Dependencies.** Declare every dependency and its version in the root `[workspace.dependencies]`. Crates use `<name>.workspace = true`.
- **UI components.** Build the client's UI with [rustcn](https://github.com/cultoftheai/rustcn), our component library for GPUI. Use a rustcn component before you write your own. rustcn decides the GPUI version: pin GPUI at the version rustcn uses.
- **Comments.** Put doc comments (`///`, `//!`) on items: Rust modules, types, constants and functions. Do not write comments inside function bodies. If a body needs explaining, split it into well-named functions.
- **Functions.** Keep each function at one level of abstraction. Put the high-level steps in the entry point and the details in small private functions below it.
- **Visibility.** A slice's `mod.rs` exports only what other code calls: the entry points (runner), or the view, actions and events (client). A module's `mod.rs` exports only its root. Everything else stays private.
- **Formatting.** `rustfmt.toml` and `.editorconfig` define the style. Run `just fmt`.

## 6. Guardrails

| Rule | Do | Do not |
|------|----|--------|
| Boundaries | Import from `hexe_shared`, crate infrastructure and your own slice. Talk to other slices through events, wired in the module root or the shell. | Import state, handlers or private types from another `features::<other>` module. |
| Contract | Keep wire types in `hexe_shared::protocol::<feature>`. | Define wire types in the runner or client, or put logic in `hexe-shared`. |
| Connections | Reach an endpoint through its connection in `crate::rpc`. | Open a socket in a slice, assume one global endpoint, or listen on a network port in the runner. |
| Agents | Start agents through `crate::agents`, with the sign-in of the user who started them. | Start an agent process in a slice, or send agent sign-ins or tokens over the wire. |
| Runner scope | Offer agent sessions and what they need. | Put module logic, shared data or event handling in the runner. |
| State | Keep state inside the slice that owns it. | Create a global `AppState` or `RunnerState` that holds every feature's fields. |
| Shared code | Put true primitives in infrastructure: the RPC envelope, connections, agent adapters, suite-wide error codes. | Turn infrastructure into a `utils/`, `services/` or `common/` dumping ground. |
| Shell | Keep `shell/` to the window, module rail, layout and global keybindings. | Put feature logic or feature-specific UI in the shell. |
| Main thread | Keep `Render::render` fast and declarative. | Do file, process or network I/O, or heavy CPU loops, in `render` or in synchronous handlers. |
| Async runner | Use async I/O and `spawn_blocking`. | Call blocking APIs inside an async handler. |
| Slice size | Slice around a coherent user task. | Make a slice for a one-line toggle, or put unrelated workflows in one slice. |
| Crates | Keep slices as Rust modules. | Create a crate per module or per slice without a measured reason. |

## 7. Checklist before you finish

- [ ] The feature's code lives in its slice (`features/<feature>/` in the runner, `modules/<module>/features/<feature>/` or `features/<feature>/` in the client) and `protocol/<feature>.rs`, plus its registration.
- [ ] No slice imports internals of a sibling slice. No module imports another module's code.
- [ ] Wire types are in `hexe-shared`. `PROTOCOL_VERSION` is bumped if the change breaks the wire format.
- [ ] Validation and rules are free of GPUI and sockets, and have unit tests.
- [ ] New runner methods have an end-to-end test in `crates/runner/tests/`.
- [ ] Client I/O runs in the background and updates state with `cx.notify()`. Runner code never blocks the async runtime.
- [ ] Agents start only through `crate::agents`. The runner holds no module logic.
- [ ] New dependencies are declared in the workspace `Cargo.toml`.
- [ ] `just ci` passes.
