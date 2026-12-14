//! The `lifetime` slice: whether the runner keeps running when no client is connected.

use serde::{Deserialize, Serialize};

/// Sets whether the runner keeps running when no client is connected. When `keepRunning` is
/// false, the runner stops its sessions and exits once no client has been connected for a few
/// seconds. The setting holds until the next call, from any client.
pub const LIFETIME_SET_KEEP_RUNNING: &str = "lifetime/setKeepRunning";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetKeepRunningParams {
    pub keep_running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetKeepRunningResult {}
