# Contributing (for agents)

> Outline. Sections marked _TBD_ need a decision.

## Before you start

1. Read [AGENTS.md](AGENTS.md) and the `AGENTS.md` of each crate you will touch.
2. Read [ARCHITECTURE.md](ARCHITECTURE.md) to find the slice your change belongs to.
3. If the task is unclear or has more than one reading, ask before you write code.

## Workflow

1. State your assumptions and a short plan.
2. Write a failing test that describes the goal ([TESTING.md](TESTING.md)).
3. Write the smallest change that makes it pass.
4. Run `just ci`. Fix every failure.
5. Review your own diff with [REVIEW.md](REVIEW.md).

## Scope

- Change only what the task needs.
- Do not refactor, reformat or "improve" code next to your change.
- Remove imports and code that your change made unused. Leave other dead code; mention it instead.

## Code style

- `rustfmt.toml` and `.editorconfig` define formatting. Run `just fmt`.
- Doc comments (`///`, `//!`) on items are welcome. No comments inside function bodies.
- Keep functions small, with one level of abstraction. Split complex code into well-named functions.
- No `unwrap` in non-test code. `expect` only for real invariants, with a message that states the invariant.
- New dependencies go in `[workspace.dependencies]` in the root `Cargo.toml`. Explain why you need them.

## Protocol changes

- Change wire types only in `hexe-shared`.
- A breaking change bumps `PROTOCOL_VERSION`.
- Update server and client in the same change.

## Commits and pull requests

- Do not commit or push unless you are asked to.
- _TBD: commit message format._
- _TBD: branch naming and PR template._

## Definition of done

- [ ] Tests describe the new behaviour and pass.
- [ ] `just ci` passes.
- [ ] Docs (`AGENTS.md`, `ARCHITECTURE.md`, ...) match the code.
