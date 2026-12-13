//! Hexe Code methods and their parameter and result types.

use serde::{Deserialize, Serialize};

pub mod lifetime;
pub mod sessions;

/// Version of the Hexe Code protocol. Bump it on breaking changes.
pub const PROTOCOL_VERSION: u32 = 1;

/// Error code sent when client and server protocol versions differ.
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32000;

/// The first request a client sends after connecting.
pub const INITIALIZE: &str = "initialize";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol_version: u32,
    pub client_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol_version: u32,
    pub server_name: String,
}
