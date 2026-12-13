//! The `sessions` slice: starts agent sessions and keeps them while the runner runs.

mod handler;
mod state;

use hexe_shared::jsonrpc::{ErrorObject, INVALID_PARAMS};
use serde_json::Value;

pub(crate) use state::Sessions;

/// Handles [`SESSION_START`](hexe_shared::protocol::sessions::SESSION_START): parses the params,
/// starts the session and returns its id.
pub(crate) async fn start(sessions: &Sessions, params: Value) -> Result<Value, ErrorObject> {
    let params = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    let result = handler::start(sessions, params).await?;
    Ok(serde_json::to_value(result).expect("invariant: SessionStartResult always serializes"))
}
