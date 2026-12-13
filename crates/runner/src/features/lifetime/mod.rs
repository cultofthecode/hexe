//! The `lifetime` slice: whether the runner keeps running when no client is connected.

mod state;

use hexe_shared::jsonrpc::{ErrorObject, INVALID_PARAMS};
use hexe_shared::protocol::lifetime::{SetKeepRunningParams, SetKeepRunningResult};
use serde_json::Value;

pub(crate) use state::{Connected, Lifetime};

/// Handles [`LIFETIME_SET_KEEP_RUNNING`](hexe_shared::protocol::lifetime::LIFETIME_SET_KEEP_RUNNING):
/// parses the params and records whether this client wants the runner to keep running after the
/// last client disconnects. The last client to disconnect decides.
pub(crate) fn set_keep_running(connected: &Connected, params: Value) -> Result<Value, ErrorObject> {
    let params: SetKeepRunningParams = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    connected.set_keep_running(params.keep_running);
    Ok(serde_json::to_value(SetKeepRunningResult {})
        .expect("invariant: SetKeepRunningResult always serializes"))
}
