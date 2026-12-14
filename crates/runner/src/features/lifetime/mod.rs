//! The `lifetime` slice: whether the runner keeps running when no client is connected.

mod state;

use hexe_shared::jsonrpc::{ErrorObject, INVALID_PARAMS};
use hexe_shared::protocol::lifetime::{SetKeepRunningParams, SetKeepRunningResult};
use serde_json::Value;

pub(crate) use state::{Connected, Lifetime};

/// Handles [`LIFETIME_SET_KEEP_RUNNING`](hexe_shared::protocol::lifetime::LIFETIME_SET_KEEP_RUNNING):
/// parses the params and records whether the runner keeps running when no client is connected.
/// The last value any client sent holds.
pub(crate) fn set_keep_running(lifetime: &Lifetime, params: Value) -> Result<Value, ErrorObject> {
    let params: SetKeepRunningParams = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    lifetime.set_keep_running(params.keep_running);
    Ok(serde_json::to_value(SetKeepRunningResult {})
        .expect("invariant: SetKeepRunningResult always serializes"))
}
