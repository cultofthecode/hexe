use hexe_shared::APP_NAME;
use hexe_shared::jsonrpc::{
    ErrorObject, INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR, Request, Response,
};
use hexe_shared::protocol::{
    INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION, UNSUPPORTED_PROTOCOL_VERSION,
};
use serde_json::Value;

/// Turns one incoming JSON-RPC message into the serialized response.
pub fn handle_text(text: &str) -> String {
    let response = match serde_json::from_str::<Request>(text) {
        Ok(request) => dispatch(request),
        Err(error) => Response::new(None, Err(ErrorObject::new(PARSE_ERROR, error.to_string()))),
    };
    serde_json::to_string(&response).expect("JSON-RPC responses always serialize")
}

fn dispatch(request: Request) -> Response {
    let result = match request.method.as_str() {
        INITIALIZE => initialize(request.params),
        method => Err(ErrorObject::new(
            METHOD_NOT_FOUND,
            format!("unknown method: {method}"),
        )),
    };
    Response::new(Some(request.id), result)
}

fn initialize(params: Value) -> Result<Value, ErrorObject> {
    let params: InitializeParams = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    ensure_supported_version(params.protocol_version)?;
    let result = InitializeResult {
        protocol_version: PROTOCOL_VERSION,
        server_name: format!("{APP_NAME} server"),
    };
    Ok(serde_json::to_value(result).expect("InitializeResult always serializes"))
}

fn ensure_supported_version(version: u32) -> Result<(), ErrorObject> {
    if version == PROTOCOL_VERSION {
        return Ok(());
    }
    Err(ErrorObject::new(
        UNSUPPORTED_PROTOCOL_VERSION,
        format!("unsupported protocol version {version}, server speaks {PROTOCOL_VERSION}"),
    ))
}
