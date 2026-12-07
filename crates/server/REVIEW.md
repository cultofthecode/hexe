# Review — hexe-server

> Outline. Adds to [../../REVIEW.md](../../REVIEW.md).

- [ ] No path from client input to a panic (`unwrap`, indexing, `expect` on input).
- [ ] Every request gets exactly one response.
- [ ] New handler is in its own slice and registered in dispatch.
- [ ] Errors use constants from `hexe-shared`.
- [ ] Server API test exists for each new method and error.
