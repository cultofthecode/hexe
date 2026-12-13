# List available recipes
default:
    @just --list

# Run the server
server *args:
    cargo run -p hexe-server -- {{args}}

# Run the client; without a URL it starts a local server if none is running
client *args:
    cargo build -p hexe-server
    cargo run -p hexe-client -- {{args}}

# Run Hexe CLI (`hexe`)
cli *args:
    cargo run -p hexe-cli -- {{args}}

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
