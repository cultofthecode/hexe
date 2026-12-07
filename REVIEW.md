# Review guide

> Outline. Sections marked _TBD_ need a decision.

## How to review

1. Read the task. Then read the diff against it.
2. Run `just ci`.
3. Go through the checklists below and the `REVIEW.md` of each touched crate.

## Checklist

### Scope

- [ ] Every changed line traces back to the task.
- [ ] No unrelated refactors or formatting changes.

### Architecture

- [ ] New code sits in the right slice ([ARCHITECTURE.md](ARCHITECTURE.md)).
- [ ] No slice imports from another slice.
- [ ] Wire types are defined only in `hexe-shared`.

### Protocol

- [ ] Breaking changes bump `PROTOCOL_VERSION`.
- [ ] Field names use `camelCase` on the wire.
- [ ] Error codes are constants, not literals.

### Correctness

- [ ] Client input can never panic the server.
- [ ] Errors are returned, not swallowed.

### Tests

- [ ] New behaviour has tests at the right level ([TESTING.md](TESTING.md)).
- [ ] Tests use port `0` and no `sleep`.

### Style

- [ ] No comments inside function bodies.
- [ ] Small functions with one level of abstraction.

## Findings

Label every finding:

- **blocking**: must be fixed before merge.
- **should fix**: fix now or open a follow-up.
- **nit**: optional.

_TBD: output format for agent reviewers (file:line, summary, suggested fix)._
