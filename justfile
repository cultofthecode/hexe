# List available recipes
default:
    @just --list

# Run Hexe Runner on the local socket
runner:
    cargo run -p hexe-runner

# Run the client; it starts Hexe Runner if none is running
client:
    cargo build -p hexe-runner
    cargo run -p hexe-client

# Format all code
fmt:
    cargo fmt --all

# Run clippy with warnings as errors
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# Run all tests
test:
    RUSTFLAGS="-D warnings" cargo test --workspace --all-targets --locked

# Run the same checks as CI
ci:
    cargo fmt --all --check
    just lint
    just test
