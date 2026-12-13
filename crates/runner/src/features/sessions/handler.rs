//! Validation and start of a session.

use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;

use hexe_shared::jsonrpc::{ErrorObject, INVALID_PARAMS};
use hexe_shared::protocol::sessions::{
    AGENT_START_FAILED, PROJECT_FOLDER_NOT_FOUND, SessionEvent, SessionStartParams,
    SessionStartResult,
};
use tokio::sync::mpsc;

use super::state::Sessions;
use crate::agents::ClaudeSession;

/// Checks the project folder, starts Claude Code in it with the first message and keeps the
/// session until its agent exits. The start counts as in progress until it returns, so a runner
/// that stops waits for it.
pub(super) async fn start(
    sessions: &Sessions,
    params: SessionStartParams,
) -> Result<SessionStartResult, ErrorObject> {
    let _permit = sessions.begin_start().ok_or_else(runner_stopping)?;
    let project = project_folder(&params.project_path).await?;
    let (events, received) = mpsc::unbounded_channel();
    let session = ClaudeSession::start(&project, params.prompt, events)
        .await
        .map_err(|error| {
            ErrorObject::new(
                AGENT_START_FAILED,
                format!("cannot start Claude Code: {error}"),
            )
        })?;
    let session_id = new_session_id();
    keep(sessions, session_id.clone(), session).await?;
    tokio::spawn(forget_when_exited(
        sessions.clone(),
        session_id.clone(),
        received,
    ));
    Ok(SessionStartResult { session_id })
}

/// Keeps the session, or stops it when the runner is stopping.
async fn keep(sessions: &Sessions, id: String, session: ClaudeSession) -> Result<(), ErrorObject> {
    let Err(session) = sessions.insert(id, session) else {
        return Ok(());
    };
    session.stop().await;
    Err(runner_stopping())
}

/// The error for a start while the runner stops.
fn runner_stopping() -> ErrorObject {
    ErrorObject::new(
        AGENT_START_FAILED,
        "cannot start Claude Code: the runner is stopping",
    )
}

/// Drops the session's events as they arrive, because no client receives them yet, and forgets
/// the session when its agent has exited and the events end.
async fn forget_when_exited(
    sessions: Sessions,
    id: String,
    mut events: mpsc::UnboundedReceiver<SessionEvent>,
) {
    while events.recv().await.is_some() {}
    sessions.remove(&id);
}

/// The project folder at `path`. It must be absolute and must be an existing folder.
async fn project_folder(path: &str) -> Result<PathBuf, ErrorObject> {
    let folder = PathBuf::from(path);
    if !folder.is_absolute() {
        return Err(ErrorObject::new(
            INVALID_PARAMS,
            format!("projectPath must be an absolute path: {path}"),
        ));
    }
    match tokio::fs::metadata(&folder).await {
        Ok(metadata) if metadata.is_dir() => Ok(folder),
        Ok(_) => Err(ErrorObject::new(
            PROJECT_FOLDER_NOT_FOUND,
            format!("project folder {path} is not a folder"),
        )),
        Err(error) => Err(ErrorObject::new(
            PROJECT_FOLDER_NOT_FOUND,
            format!("project folder {path} cannot be opened: {error}"),
        )),
    }
}

/// A new session id of 32 hex digits. It comes from the standard library's hasher seed, not from
/// a secure random source: it only has to be unique within the runner and is no secret, because
/// only the socket's owner can connect.
fn new_session_id() -> String {
    let random = RandomState::new();
    format!("{:016x}{:016x}", random.hash_one(0), random.hash_one(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hexe-handler-test-{}-{name}", std::process::id()))
    }

    #[tokio::test]
    async fn project_folder_accepts_existing_folder() {
        let folder = std::env::temp_dir();

        let result = project_folder(folder.to_str().unwrap()).await;

        assert_eq!(result.unwrap(), folder);
    }

    #[tokio::test]
    async fn project_folder_rejects_missing_folder() {
        let folder = temp_path("missing");

        let error = project_folder(folder.to_str().unwrap()).await.unwrap_err();

        assert_eq!(error.code, PROJECT_FOLDER_NOT_FOUND);
    }

    #[tokio::test]
    async fn project_folder_rejects_file() {
        let file = temp_path("file");
        std::fs::write(&file, "").unwrap();

        let error = project_folder(file.to_str().unwrap()).await.unwrap_err();

        assert_eq!(error.code, PROJECT_FOLDER_NOT_FOUND);
        std::fs::remove_file(&file).unwrap();
    }

    #[tokio::test]
    async fn project_folder_rejects_relative_path() {
        let error = project_folder("some/project").await.unwrap_err();

        assert_eq!(error.code, INVALID_PARAMS);
    }

    #[test]
    fn new_session_ids_differ() {
        assert_ne!(new_session_id(), new_session_id());
    }
}
