# Contributing — hexe-shared

> Outline. Adds to [../../CONTRIBUTING.md](../../CONTRIBUTING.md).

## Adding a method

1. Add a `const` for the method name.
2. Add `<Method>Params` and `<Method>Result` with `#[serde(rename_all = "camelCase")]`.
3. Add slice-specific error codes as constants.
4. Add wire format tests ([TESTING.md](TESTING.md)).

## Changing a type

- Breaking: removing or renaming a field or method, changing a type. Bump `PROTOCOL_VERSION`.
- _TBD: are new optional fields breaking?_
- Update server and client in the same change.

## Dependencies

Do not add dependencies beyond `serde` and `serde_json` without a discussion.
