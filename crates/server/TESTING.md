# Testing — hexe-server

> Outline. Adds to [../../TESTING.md](../../TESTING.md).

## Handler unit tests

- Call the handler with typed params. No socket.
- Use them for logic with many cases.
- Location: `#[cfg(test)] mod tests` in the slice module.

## Server API tests

Location: `tests/`. Pattern from `tests/websocket.rs`:

```rust
async fn start_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(hexe_server::serve(listener));
    format!("ws://{address}{WEBSOCKET_PATH}")
}
```

For each method, cover:

- [ ] success
- [ ] invalid params → `INVALID_PARAMS`
- [ ] every slice error code

For the transport, cover:

- [x] invalid JSON → `PARSE_ERROR`
- [x] unknown method → `METHOD_NOT_FOUND`
- [ ] _TBD:_ binary frames, closed connection, several requests on one connection

## Organization

_TBD:_ one test file per slice (`tests/<slice>.rs`) with shared helpers in `tests/common/mod.rs`.
