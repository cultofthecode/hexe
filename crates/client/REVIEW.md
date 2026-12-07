# Review — hexe-client

> Outline. Adds to [../../REVIEW.md](../../REVIEW.md).

- [ ] Server responses and disconnects are handled as errors, never with `unwrap`.
- [ ] Calls use typed params and results from `hexe-shared`.
- [ ] A started local server is stopped when the client exits.
- [ ] New calls have a client ↔ server test.
