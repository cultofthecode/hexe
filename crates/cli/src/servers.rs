//! Saved servers, the default server and `hexe server …`.
//!
//! Servers are saved in `servers.json` in the config directory. The local server is always
//! available as `local` and is not saved in the file.

use std::io;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use hexe_shared::{DEFAULT_SERVER_ADDRESS, WEBSOCKET_PATH};
use serde::{Deserialize, Serialize};

use crate::output::{CliError, ErrorCode};
use crate::rpc;

/// Name of the server on this machine.
const LOCAL: &str = "local";

/// Name of the file that holds the saved servers.
const CONFIG_FILE: &str = "servers.json";

/// `hexe server …`: manage saved servers.
#[derive(Debug, Subcommand)]
pub(crate) enum ServerCommand {
    /// Connect to a server and save it under a name
    Add {
        /// Name to save the server under (letters, digits, `-` and `_`)
        name: String,
        /// WebSocket URL of the server, starting with ws:// or wss://
        url: String,
    },
    /// Make a saved server the default server
    Use {
        /// Name of a saved server
        name: String,
    },
    /// List saved servers and mark the default server
    List,
}

/// A server that `hexe` can talk to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Server {
    name: String,
    url: String,
}

/// The saved servers and the default server, as stored in `servers.json`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Servers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<String>,
    #[serde(default)]
    servers: Vec<Server>,
}

impl Servers {
    /// Reads the saved servers. A missing file means no saved servers.
    pub(crate) fn load(path: &Path) -> Result<Self, CliError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(config_error(path, error)),
        };
        serde_json::from_str(&text).map_err(|error| config_error(path, error))
    }

    /// Finds a server by name: `local` or a saved server.
    pub(crate) fn find(&self, name: &str) -> Result<Server, CliError> {
        self.all()
            .into_iter()
            .find(|server| server.name == name)
            .ok_or_else(|| {
                CliError::new(
                    ErrorCode::ServerNotFound,
                    format!("no saved server named '{name}'"),
                )
            })
    }

    fn save(&self, path: &Path) -> Result<(), CliError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| config_error(path, error))?;
        }
        let text =
            serde_json::to_string_pretty(self).expect("invariant: saved servers always serialize");
        std::fs::write(path, text + "\n").map_err(|error| config_error(path, error))
    }

    /// The local server followed by the saved servers.
    fn all(&self) -> Vec<Server> {
        let local = Server {
            name: LOCAL.into(),
            url: local_url(),
        };
        std::iter::once(local)
            .chain(self.servers.iter().cloned())
            .collect()
    }

    fn default_name(&self) -> &str {
        self.default.as_deref().unwrap_or(LOCAL)
    }

    /// Saves a server, replacing a saved server with the same name.
    fn insert(&mut self, server: Server) {
        self.servers.retain(|saved| saved.name != server.name);
        self.servers.push(server);
        self.servers.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// The result of a `hexe server …` command.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ServerOutput {
    Add(AddOutput),
    Use(Server),
    List(ListOutput),
}

impl ServerOutput {
    /// The result as text for people.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Add(added) => format!(
                "Added {} ({}, protocol v{})",
                added.name, added.server_name, added.protocol_version
            ),
            Self::Use(server) => format!("Default server: {}", server.name),
            Self::List(list) => list_text(list),
        }
    }
}

/// The result of `hexe server add`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddOutput {
    name: String,
    url: String,
    server_name: String,
    protocol_version: u32,
}

/// The result of `hexe server list`.
#[derive(Debug, Serialize)]
pub(crate) struct ListOutput {
    servers: Vec<ListEntry>,
}

#[derive(Debug, Serialize)]
struct ListEntry {
    name: String,
    url: String,
    default: bool,
}

/// Runs a `hexe server …` command against the servers saved at `path`.
pub(crate) async fn run(
    command: ServerCommand,
    servers: Servers,
    path: &Path,
) -> Result<ServerOutput, CliError> {
    match command {
        ServerCommand::Add { name, url } => add(servers, path, name, url).await,
        ServerCommand::Use { name } => use_server(servers, path, &name),
        ServerCommand::List => Ok(ServerOutput::List(list(&servers))),
    }
}

/// Path of `servers.json`: in `$HEXE_CONFIG_DIR`, or else in the platform's config directory.
pub(crate) fn config_path() -> Result<PathBuf, CliError> {
    config_dir()
        .map(|dir| dir.join(CONFIG_FILE))
        .ok_or_else(|| {
            CliError::new(
                ErrorCode::Internal,
                "cannot find a config directory, set HEXE_CONFIG_DIR",
            )
        })
}

async fn add(
    mut servers: Servers,
    path: &Path,
    name: String,
    url: String,
) -> Result<ServerOutput, CliError> {
    validate_name(&name)?;
    validate_url(&url)?;
    let info = rpc::handshake(&url).await?;
    servers.insert(Server {
        name: name.clone(),
        url: url.clone(),
    });
    servers.save(path)?;
    Ok(ServerOutput::Add(AddOutput {
        name,
        url,
        server_name: info.server_name,
        protocol_version: info.protocol_version,
    }))
}

fn use_server(mut servers: Servers, path: &Path, name: &str) -> Result<ServerOutput, CliError> {
    let server = servers.find(name)?;
    servers.default = Some(server.name.clone());
    servers.save(path)?;
    Ok(ServerOutput::Use(server))
}

fn list(servers: &Servers) -> ListOutput {
    let default = servers.default_name();
    let servers = servers
        .all()
        .into_iter()
        .map(|server| ListEntry {
            default: server.name == default,
            name: server.name,
            url: server.url,
        })
        .collect();
    ListOutput { servers }
}

fn list_text(list: &ListOutput) -> String {
    let width = list
        .servers
        .iter()
        .map(|entry| entry.name.len())
        .max()
        .unwrap_or(0);
    list.servers
        .iter()
        .map(|entry| {
            let marker = if entry.default { '*' } else { ' ' };
            format!("{marker} {:<width$}  {}", entry.name, entry.url)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn validate_name(name: &str) -> Result<(), CliError> {
    if name == LOCAL {
        return Err(usage(format!(
            "'{LOCAL}' is reserved for the server on this machine"
        )));
    }
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(usage(format!(
            "invalid server name '{name}', use letters, digits, '-' and '_'"
        )));
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<(), CliError> {
    if url.starts_with("ws://") || url.starts_with("wss://") {
        return Ok(());
    }
    Err(usage(format!(
        "invalid server URL '{url}', it must start with ws:// or wss://"
    )))
}

/// URL of the server on this machine.
fn local_url() -> String {
    format!("ws://{DEFAULT_SERVER_ADDRESS}{WEBSOCKET_PATH}")
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = env_dir("HEXE_CONFIG_DIR") {
        return Some(dir);
    }
    let base = if cfg!(windows) {
        env_dir("APPDATA")
    } else {
        env_dir("XDG_CONFIG_HOME").or_else(|| env_dir("HOME").map(|home| home.join(".config")))
    };
    base.map(|dir| dir.join("hexe"))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn usage(message: String) -> CliError {
    CliError::new(ErrorCode::Usage, message)
}

fn config_error(path: &Path, error: impl std::fmt::Display) -> CliError {
    CliError::new(
        ErrorCode::Internal,
        format!("cannot use {}: {error}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn team() -> Server {
        Server {
            name: "team".into(),
            url: "wss://hexe.example.com/ws".into(),
        }
    }

    fn with_team() -> Servers {
        let mut servers = Servers::default();
        servers.insert(team());
        servers
    }

    fn temp_path(test: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("hexe-cli-{}-{test}", std::process::id()))
            .join(CONFIG_FILE)
    }

    fn to_json(output: &ServerOutput) -> Value {
        serde_json::to_value(output).unwrap()
    }

    #[test]
    fn list_without_saved_servers_has_local_as_default() {
        let servers = Servers::default();

        let output = ServerOutput::List(list(&servers));

        assert_eq!(
            to_json(&output),
            json!({"servers": [{"name": "local", "url": "ws://127.0.0.1:7420/ws", "default": true}]})
        );
    }

    #[test]
    fn list_marks_the_default_server() {
        let mut servers = with_team();
        servers.default = Some("team".into());

        let output = ServerOutput::List(list(&servers));

        assert_eq!(
            to_json(&output),
            json!({"servers": [
                {"name": "local", "url": "ws://127.0.0.1:7420/ws", "default": false},
                {"name": "team", "url": "wss://hexe.example.com/ws", "default": true}
            ]})
        );
    }

    #[test]
    fn list_text_aligns_urls_and_stars_the_default() {
        let servers = with_team();

        let text = ServerOutput::List(list(&servers)).text();

        assert_eq!(
            text,
            "* local  ws://127.0.0.1:7420/ws\n  team   wss://hexe.example.com/ws"
        );
    }

    #[test]
    fn add_output_prints_text_and_camel_case_json() {
        let output = ServerOutput::Add(AddOutput {
            name: "team".into(),
            url: "wss://hexe.example.com/ws".into(),
            server_name: "Hexe Code server".into(),
            protocol_version: 1,
        });

        let text = output.text();

        assert_eq!(text, "Added team (Hexe Code server, protocol v1)");
        assert_eq!(
            to_json(&output),
            json!({"name": "team", "url": "wss://hexe.example.com/ws", "serverName": "Hexe Code server", "protocolVersion": 1})
        );
    }

    #[test]
    fn use_output_prints_text_and_json() {
        let output = ServerOutput::Use(team());

        let text = output.text();

        assert_eq!(text, "Default server: team");
        assert_eq!(
            to_json(&output),
            json!({"name": "team", "url": "wss://hexe.example.com/ws"})
        );
    }

    #[test]
    fn find_unknown_server_fails_with_server_not_found() {
        let servers = with_team();

        let error = servers.find("foo").unwrap_err();

        assert_eq!(error.code, ErrorCode::ServerNotFound);
        assert_eq!(error.message, "no saved server named 'foo'");
    }

    #[test]
    fn find_local_works_without_saved_servers() {
        let servers = Servers::default();

        let server = servers.find("local").unwrap();

        assert_eq!(server.url, local_url());
    }

    #[test]
    fn insert_replaces_a_server_with_the_same_name() {
        let mut servers = with_team();

        servers.insert(Server {
            name: "team".into(),
            url: "ws://10.0.0.1:7420/ws".into(),
        });

        assert_eq!(servers.servers.len(), 1);
        assert_eq!(servers.find("team").unwrap().url, "ws://10.0.0.1:7420/ws");
    }

    #[test]
    fn validate_name_rejects_local_and_bad_characters() {
        let names = ["local", "", "my server", "a/b"];

        let codes: Vec<_> = names
            .iter()
            .map(|name| validate_name(name).unwrap_err().code)
            .collect();

        assert_eq!(codes, [ErrorCode::Usage; 4]);
        assert!(validate_name("team-1_a").is_ok());
    }

    #[test]
    fn validate_url_accepts_only_websocket_urls() {
        let accepted = ["ws://127.0.0.1:7420/ws", "wss://hexe.example.com/ws"];

        let rejected = validate_url("http://hexe.example.com").unwrap_err();

        assert!(accepted.iter().all(|url| validate_url(url).is_ok()));
        assert_eq!(rejected.code, ErrorCode::Usage);
    }

    #[test]
    fn use_unknown_server_fails_without_writing() {
        let path = temp_path("use-unknown");

        let error = use_server(Servers::default(), &path, "foo").unwrap_err();

        assert_eq!(error.code, ErrorCode::ServerNotFound);
        assert!(!path.exists());
    }

    #[test]
    fn use_server_saves_the_default() {
        let path = temp_path("use-saves");

        use_server(with_team(), &path, "team").unwrap();

        let saved = Servers::load(&path).unwrap();
        assert_eq!(saved.default_name(), "team");
        assert_eq!(saved.servers, [team()]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn load_missing_file_has_no_saved_servers() {
        let path = temp_path("load-missing");

        let servers = Servers::load(&path).unwrap();

        assert_eq!(servers, Servers::default());
    }
}
