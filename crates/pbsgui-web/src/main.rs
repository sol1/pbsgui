#[tokio::main]
async fn main() -> anyhow::Result<()> {
    pbsgui_web::cli(false).await
}
