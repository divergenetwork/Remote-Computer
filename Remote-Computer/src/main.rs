//! `remote-computer`: the tool agents and accounts use a real computer with, by its shell and its screen.
//!
//! The program is an HTTP server on the container's loopback, at the port
//! [`diverge_sdk::container_proxy::inside::port()`] names; the proxy the
//! provider puts beside it is its only caller. `--schema` prints the JSON
//! Schema of the arguments it takes, the `schema` of its
//! `.diverge/DIVERGE.md`.
//!
//! The proxy sends the registration once, the moment the container starts,
//! so the program listens before anything else.

mod api;
mod caller;
mod channels;
mod daemon;
mod desktop;
mod eligible;
mod failure;
mod links;
mod paging;
mod register;
mod rules;
mod server;
mod store;
mod tools;
mod trust;

use std::io::Write as _;
use std::sync::Arc;

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};

use crate::server::{RemoteComputer, State};

/// The image's name, as its MCP server states it: `name` in
/// `.diverge/DIVERGE.md`.
const NAME: &str = "remote-computer";

/// The arguments the tool takes: none.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Arguments", description = "Remote-Computer takes no arguments: `{}`. Any member is refused.")]
pub struct Arguments {}

/// The program: the server, or on `--schema`, the schema.
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => {}
        ["--schema"] => {
            let text = serde_json::to_string_pretty(&schemars::schema_for!(Arguments)).expect("the schema is JSON");
            let _ = writeln!(std::io::stdout(), "{text}");
            return;
        }
        _ => {
            let _ = writeln!(std::io::stderr(), "usage: {NAME} [--schema]");
            std::process::exit(2);
        }
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("the runtime could not be built");
    runtime.block_on(serve());
}

/// The server, for the container's life, on the loopback: the
/// registration, the MCP server at `/mcp`, and the API beneath `/api`.
async fn serve() {
    let state = Arc::new(State::default());
    let server = RemoteComputer::new(state.clone());
    let mcp = StreamableHttpService::new(move || Ok(server.clone()), sessions(), StreamableHttpServerConfig::default());
    let app = axum::Router::new().route("/register", axum::routing::post(register::register)).nest_service("/mcp", mcp).merge(api::routes()).with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", diverge_sdk::container_proxy::inside::port())).await.expect("the port could not be bound");
    axum::serve(listener, app).await.expect("the server stopped unexpectedly");
}

/// The MCP sessions: kept for as long as their callers keep them, with no
/// time limit of their own.
fn sessions() -> Arc<LocalSessionManager> {
    let mut sessions = LocalSessionManager::default();
    sessions.session_config.keep_alive = None;
    sessions.session_config.init_timeout = None;
    Arc::new(sessions)
}

#[cfg(test)]
mod tests {
    use diverge_sdk::shared::containers::info::Document;

    use super::*;

    /// The image's `.diverge/DIVERGE.md` is one Diverge accepts, and says
    /// what the program says: its type, its name, the schema of its
    /// arguments, and that it is one tool for its template, lazy.
    #[test]
    fn the_document_agrees_with_the_program() {
        let document = Document::parse(include_str!("../.diverge/DIVERGE.md"), false).expect("the document is valid");
        let document = serde_json::to_value(&document).expect("the document is JSON");
        assert_eq!(document["type"], "tool");
        assert_eq!(document["name"], NAME);
        assert_eq!(document["schema"], serde_json::to_value(schemars::schema_for!(Arguments)).expect("the schema is JSON"));
        assert_eq!((document["scope"].clone(), document["mode"].clone()), (serde_json::json!("template"), serde_json::json!("lazy")));
    }
}
