//! The `sessions` slice: starts agent sessions and keeps them while the runner runs.

mod handler;
mod state;

use hexe_shared::jsonrpc::{ErrorObject, INVALID_PARAMS};
use serde_json::Value;

pub(crate) use state::Sessions;

use crate::rpc::Notifier;

/// Handles [`SESSION_START`](hexe_shared::protocol::sessions::SESSION_START): parses the params,
/// starts the session and returns its id. The session's events go to `client`.
pub(crate) async fn start(
    sessions: &Sessions,
    params: Value,
    client: Notifier,
) -> Result<Value, ErrorObject> {
    let params = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    let result = handler::start(sessions, params, client).await?;
    Ok(serde_json::to_value(result).expect("invariant: SessionStartResult always serializes"))
}
