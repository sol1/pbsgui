#[tokio::main]
async fn main() -> std::process::ExitCode {
    // Keep the command dispatch future off Windows' small main-thread stack.
    match Box::pin(pbsgui_cli::run()).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {}", pbsgui_cli::client::safe(&format!("{error:#}")));
            std::process::ExitCode::FAILURE
        }
    }
}
