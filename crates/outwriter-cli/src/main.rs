#![allow(clippy::double_must_use)]

#[tokio::main]
async fn main() {
    if let Err(err) = outwriter_cli::run_from_env().await {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}
