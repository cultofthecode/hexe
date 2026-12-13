use tokio::signal::unix::{Signal, SignalKind, signal};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let path = hexe_runner::default_path()?;
    let listener = hexe_runner::bind(&path)?;
    let terminate = signal(SignalKind::terminate())?;
    let hangup = signal(SignalKind::hangup())?;
    println!("Listening on {}", path.display());
    hexe_runner::serve(listener, shutdown_requested(terminate, hangup)).await;
    Ok(())
}

/// Completes when the runner receives SIGINT (Ctrl+C), SIGTERM or SIGHUP.
async fn shutdown_requested(mut terminate: Signal, mut hangup: Signal) {
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
        _ = hangup.recv() => {}
    }
}
