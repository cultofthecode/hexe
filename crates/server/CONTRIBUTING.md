# Contributing — hexe-server

> Outline. Adds to [../../CONTRIBUTING.md](../../CONTRIBUTING.md).

## Adding a method

1. Define the method in `hexe-shared` first.
2. Add the handler in `src/features/<slice>/`.
3. Register it in the dispatch in `src/rpc.rs`.
4. Map bad params to `INVALID_PARAMS`, domain failures to slice error codes.
5. Add a handler unit test and a server API test ([TESTING.md](TESTING.md)).

## Rules

- No `unwrap` on data that comes from the client.
- Do not put logic in `main.rs`.
