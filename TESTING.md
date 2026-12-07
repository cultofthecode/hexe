# Testing

> Outline. Sections marked _TBD_ need a decision.

## Running tests

```sh
just test                                   # whole workspace
cargo test -p hexe-server                   # one crate
cargo test -p hexe-server --test websocket  # one integration test file
cargo test -p hexe-shared success_response  # tests whose name matches
```

CI runs tests on Linux, macOS and Windows. Tests must not depend on the platform.

## Test levels

| Level | What it proves | Where | Crate guide |
|-------|----------------|-------|-------------|
| Wire format | Types serialize to the exact JSON the protocol defines | `#[cfg(test)]` in `hexe-shared` | [shared](crates/shared/TESTING.md) |
| Handler unit | Slice logic gives the right result or error, no socket | `#[cfg(test)]` in `hexe-server` | [server](crates/server/TESTING.md) |
| Server API | A real server answers real WebSocket frames | `crates/server/tests/` | [server](crates/server/TESTING.md) |
| Client ↔ server | Client code and server agree end to end | `crates/client/tests/` (_TBD_) | [client](crates/client/TESTING.md) |
| Process | Client starts and stops the server binary | _TBD_ | [client](crates/client/TESTING.md) |

## How to test each element

### Protocol types (`hexe-shared`)

- Compare against literal JSON with `serde_json::json!`, not against another serialization.
- Test both directions: serialize and deserialize.
- Test that invalid input is rejected.

### Server API (`hexe-server`)

- For every method: one success case and one case for each error code it can return.
- Start the server in-process on port `0` (`TcpListener::bind("127.0.0.1:0")`) and call `hexe_server::serve`.
- Send raw JSON text frames, so the test also checks the wire format.

### Client ↔ server communication

- Start the real server in-process on port `0` and run client code against it.
- Assert on typed results, not on printed output.
- _TBD: `hexe-client` is binary-only today. It needs a library target, and `hexe-server` as a dev-dependency._

### Process lifecycle

- _TBD: how to test `local_server::ensure_running` without the fixed port `7420`._

## Conventions

- Name a test after the behaviour: `initialize_rejects_other_protocol_version`.
- Arrange, act and assert, separated by blank lines.
- Put helpers (`start_server`, `exchange`) at the top of the test file.
- Never use fixed ports. Bind to port `0`.
- Never use `sleep` to wait for something. Poll with a timeout.
- No network access outside `127.0.0.1`.
