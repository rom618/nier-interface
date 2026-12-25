pub async fn run() -> anyhow::Result<()> {
    crate::platform::term::server::run().await?;
    Ok(())
}
