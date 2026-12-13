#[tokio::main]
async fn main() -> std::io::Result<()> {
    let path = hexe_runner::default_path()?;
    let listener = hexe_runner::bind(&path)?;
    println!("Listening on {}", path.display());
    hexe_runner::serve(listener).await;
    Ok(())
}
