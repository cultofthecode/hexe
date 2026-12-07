# Testing — hexe-client

> Outline. Adds to [../../TESTING.md](../../TESTING.md).

## Client ↔ server tests

- Start the real server in-process on port `0` with `hexe_server::serve`.
- Point client code at that URL and assert on the typed result.
- Location: `tests/`.

Prerequisites (_TBD_):

- [ ] A library target (`src/lib.rs`) so tests can call client code.
- [ ] `hexe-server` as a dev-dependency.

## Unit tests

- Request building: the client sends the expected `Request` for each call.
- Response handling: error responses become errors, not panics.

## Local server lifecycle

- _TBD:_ `local_server` uses the fixed address `127.0.0.1:7420`. Make the address a parameter before testing it.
- Cases: server already running, server started, binary missing, start timeout.

## Current state

No tests yet.
