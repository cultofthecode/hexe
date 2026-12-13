use tokio::signal::unix::{Signal, SignalKind, signal};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let path = hexe_runner::default_path()?;
    let listener = hexe_runner::bind(&path)?;
    let terminate = signal(SignalKind::terminate())?;
    println!("Listening on {}", path.display());
    hexe_runner::serve(listener, shutdown_requested(terminate)).await;
    Ok(())
}

/// Completes when the runner receives SIGINT (Ctrl+C) or SIGTERM.
async fn shutdown_requested(mut terminate: Signal) {
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
