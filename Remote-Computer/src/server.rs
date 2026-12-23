//! The MCP server: Remote-Computer's state, and its tools served.

use std::sync::Arc;

use diverge_sdk::container_proxy::inside::Client;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult, MetaObject, PaginatedRequestParams, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};

use crate::asked::Asks;
use crate::caller;
use crate::channels::Channels;
use crate::civilization::Civilization;
use crate::desktop::Desktops;
use crate::links::Links;
use crate::store::Store;
use crate::tools;

/// What every MCP session and every API request shares.
#[derive(Default)]
pub struct State {
    /// The proxy, from the inside.
    pub client: Client,
    /// The template compartment, as its owner.
    pub store: Store,
    /// The civilization.
    pub civilization: Civilization,
    /// The computers linked now.
    pub links: Links,
    /// Each computer's desktop lock.
    pub desktops: Desktops,
    /// Each channel's queue.
    pub channels: Channels,
    /// The requests for links not running.
    pub asks: Asks,
}

/// The server one MCP session is served by: every session is a clone of
/// one, so the state is the container's.
#[derive(Clone)]
pub struct RemoteComputer {
    state: Arc<State>,
}

impl RemoteComputer {
    /// The server, over the container's state.
    pub fn new(state: Arc<State>) -> RemoteComputer {
        RemoteComputer { state }
    }
}

/// The instructions an MCP client is handed on connecting.
const INSTRUCTIONS: &str = "Use real computers that their owners have linked to Remote-Computer: run commands in their shells, and see and work their screens. \
`list_computers` says which computers you may use, and whether each is online now. \
`shell` runs one command; its working directory and exported variables carry over to your next command in the same `channel`, and no one else shares your channels. \
The screen, mouse and keyboard are one user's at a time: take the computer's desktop with `acquire_use_computer_lock` first, and give it back with `release_use_computer_lock` when you are done; it is let go by itself after 10 minutes without a `use_computer`. \
`use_computer` works the screen, mouse and keyboard with a list of actions, run in order, as Claude's computer toolset has them. A `screenshot` is the whole desktop, every monitor; every coordinate is a pixel of it, so take one before you point at anything. `zoom` a region to read what is small. End with a `screenshot` to see what happened.";

impl ServerHandler for RemoteComputer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(crate::NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::all()))
    }

    /// Every call: the attested caller, then the tool. A tool's own failure
    /// is its error result, for the caller to read.
    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if !tools::NAMES.contains(&request.name.as_ref()) {
            return Err(ErrorData::invalid_params(format!("Remote-Computer has no tool named {}", request.name), None));
        }
        let outcome = async {
            // rmcp moves a request's `_meta` into the context; the params'
            // own is read only when the context holds none.
            let attested = |meta: &MetaObject| meta.0.contains_key(diverge_sdk::shared::mcp::KEY);
            let meta = match request.meta.as_ref() {
                Some(meta) if !attested(&context.meta.0) && attested(&meta.0) => meta,
                _ => &context.meta,
            };
            let user = caller::user(meta)?;
            tools::call(&self.state, &user, &request.name, request.arguments.unwrap_or_default()).await
        }
        .await;
        Ok(CallToolResponse::from(match outcome {
            Ok(result) => result,
            Err(failure) => CallToolResult::error(vec![ContentBlock::text(failure.to_string())]),
        }))
    }
}
