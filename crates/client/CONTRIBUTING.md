# Contributing — hexe-client

> Outline. Adds to [../../CONTRIBUTING.md](../../CONTRIBUTING.md).

## Adding a method call

1. Define the method in `hexe-shared` first.
2. Add the call in `src/features/<slice>/`. Use typed params and results from `hexe-shared`.
3. Add a client ↔ server test ([TESTING.md](TESTING.md)).

## Rules

- Keep `main.rs` for wiring only.
- Do not build JSON by hand. Use the types from `hexe-shared`.
