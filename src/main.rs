mod analysis;
mod completion;
mod docs;
mod features;
mod git;
mod hygiene;
mod manifest;
mod members;
mod registry;
mod server;
mod text;
mod workspace;

use tower_lsp_server::{LspService, Server};

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return;
    }
    let registry = match registry::Registry::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cargo-ws-lsp: cannot set up the HTTP client: {e}");
            std::process::exit(1);
        }
    };
    let (service, socket) = LspService::new(move |client| server::Backend::new(client, registry));
    Server::new(tokio::io::stdin(), tokio::io::stdout(), socket)
        .serve(service)
        .await;
}
