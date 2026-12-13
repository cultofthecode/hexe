//! `hexe`: the terminal client for Hexe servers, for agents and people.

mod output;
mod rpc;
mod servers;

use std::ffi::OsString;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{Parser, Subcommand};

use crate::output::{CliError, ErrorCode, Format};
use crate::servers::{ServerCommand, ServerOutput, Servers};

/// Terminal client for Hexe servers.
#[derive(Debug, Parser)]
#[command(name = "hexe", version)]
struct Cli {
    /// Saved server to talk to instead of the default server
    #[arg(long, global = true, value_name = "NAME")]
    server: Option<String>,
    /// Print results and errors as JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Manage saved servers
    #[command(subcommand)]
    Server(ServerCommand),
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => return usage_failure(error, wants_json(&args)),
    };
    let format = Format::from_json_flag(cli.json);
    match run(cli).await {
        Ok(result) => {
            println!("{}", output::success(format, &result, result.text()));
            ExitCode::SUCCESS
        }
        Err(error) => failure(format, &error),
    }
}

/// Loads the saved servers, checks `--server` and runs the command.
async fn run(cli: Cli) -> Result<ServerOutput, CliError> {
    let path = servers::config_path()?;
    let saved = Servers::load(&path)?;
    if let Some(name) = cli.server.as_deref() {
        saved.find(name)?;
    }
    match cli.command {
        Command::Server(command) => servers::run(command, saved, &path).await,
    }
}

/// Reports a command line clap cannot parse. Help and version output exit as clap decides.
fn usage_failure(error: clap::Error, json: bool) -> ExitCode {
    let is_help_or_version = matches!(
        error.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    );
    if !json || is_help_or_version {
        error.exit();
    }
    failure(
        Format::Json,
        &CliError::new(ErrorCode::Usage, usage_message(&error)),
    )
}

fn failure(format: Format, error: &CliError) -> ExitCode {
    eprintln!("{}", output::failure(format, error));
    ExitCode::from(error.code.exit_code())
}

/// The first paragraph of clap's message on one line, without its `error: ` prefix.
fn usage_message(error: &clap::Error) -> String {
    let rendered = error.to_string();
    let message = rendered
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    message
        .strip_prefix("error: ")
        .unwrap_or(&message)
        .to_string()
}

fn wants_json(args: &[OsString]) -> bool {
    args.iter().any(|arg| arg == "--json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("hexe").chain(args.iter().copied()))
    }

    #[test]
    fn global_flags_are_accepted_after_the_subcommand() {
        let cli = parse(&["server", "list", "--json", "--server", "team"]).unwrap();

        assert!(cli.json);
        assert_eq!(cli.server.as_deref(), Some("team"));
        assert!(matches!(cli.command, Command::Server(ServerCommand::List)));
    }

    #[test]
    fn server_add_takes_name_and_url() {
        let cli = parse(&["server", "add", "team", "wss://hexe.example.com/ws"]).unwrap();

        let Command::Server(ServerCommand::Add { name, url }) = cli.command else {
            panic!("expected server add");
        };
        assert_eq!(name, "team");
        assert_eq!(url, "wss://hexe.example.com/ws");
    }

    #[test]
    fn missing_argument_is_a_usage_error_with_a_one_line_message() {
        let error = parse(&["server", "use"]).unwrap_err();

        let message = usage_message(&error);

        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        assert!(message.contains("<NAME>"), "{message}");
        assert!(!message.starts_with("error:"));
    }

    #[test]
    fn json_flag_is_found_before_parsing() {
        let args: Vec<OsString> = ["hexe", "server", "--json"].map(OsString::from).into();

        assert!(wants_json(&args));
    }
}
