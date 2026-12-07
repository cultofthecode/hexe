# Testing — hexe-shared

> Outline. Adds to [../../TESTING.md](../../TESTING.md).

## What to test

- Wire format: each type serializes to the exact JSON in the protocol.
- Parsing: valid JSON deserializes into the expected value.
- Rejection: invalid JSON (wrong `jsonrpc` version, missing fields) fails to parse.

## Where

`#[cfg(test)] mod tests` at the bottom of the module that defines the type.

## Pattern

```rust
#[test]
fn success_response_uses_result_member() {
    let response = Response::new(Some(RequestId::Number(1)), Ok(json!("ok")));

    let value = serde_json::to_value(&response).unwrap();

    assert_eq!(value, json!({"jsonrpc": "2.0", "id": 1, "result": "ok"}));
}
```

Compare with literal `json!`. A round trip alone does not catch a renamed field.

## Gaps

- _TBD:_ wire format tests for `InitializeParams` and `InitializeResult`.
