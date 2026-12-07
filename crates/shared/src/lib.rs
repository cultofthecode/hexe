pub mod jsonrpc;
pub mod protocol;

/// Name of the application, shared between client and server.
pub const APP_NAME: &str = "Hexe Code";

/// Address the local server listens on by default.
pub const DEFAULT_SERVER_ADDRESS: &str = "127.0.0.1:7420";

/// HTTP path where the server accepts WebSocket connections.
pub const WEBSOCKET_PATH: &str = "/ws";
