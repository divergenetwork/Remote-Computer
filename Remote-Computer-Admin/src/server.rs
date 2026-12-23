//! The MCP server: the admin tool's state, and its tools served.

use std::sync::Arc;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::shared::mcp::attestation::{self, Caller};
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult, MetaObject, PaginatedRequestParams, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};

use crate::remote::Remote;
use crate::tools;

/// What every MCP session shares.
#[derive(Default)]
pub struct State {
    /// The proxy, from the inside.
    pub client: Client,
    /// Remote-Computer, as reached through the civilization.
    pub remote: Remote,
}

/// The server one MCP session is served by.
#[derive(Clone)]
pub struct Admin {
    state: Arc<State>,
}

impl Admin {
    /// The server, over the container's state.
    pub fn new(state: Arc<State>) -> Admin {
        Admin { state }
    }
}

/// The instructions an MCP client is handed on connecting.
const INSTRUCTIONS: &str = "Administer Remote-Computer: add the computers its users work on, and say who may use each. \
`add_computer` answers a computer's key and how to start its link there. `list_users` names the users that `permit` and `forbid` take.";

impl ServerHandler for Admin {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(crate::NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::all()))
    }

    /// Every call, its own failure its error result, for the caller to read.
    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if !tools::NAMES.contains(&request.name.as_ref()) {
            return Err(ErrorData::invalid_params(format!("Remote-Computer-Admin has no tool named {}", request.name), None));
        }
        // rmcp moves a request's `_meta` into the context; the params' own
        // is read only when the context holds none.
        let attested = |meta: &MetaObject| meta.0.contains_key(diverge_sdk::shared::mcp::KEY);
        let meta = match request.meta.as_ref() {
            Some(meta) if !attested(&context.meta.0) && attested(&meta.0) => meta,
            _ => &context.meta,
        };
        let caller = match caller(meta) {
            Ok(caller) => caller,
            Err(error) => return Ok(CallToolResponse::from(CallToolResult::error(vec![ContentBlock::text(error)]))),
        };
        Ok(CallToolResponse::from(match tools::call(&self.state, &caller, &request.name, request.arguments.unwrap_or_default()).await {
            Ok(result) => result,
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
        }))
    }
}

/// Who is calling, as the civilization attests it, as Remote-Computer names its
/// users: an agent, by its template and index, or an account's agent, by
/// the account and the agent. An account calling for no agent of its own,
/// and anyone else, is refused.
fn caller(meta: &MetaObject) -> Result<serde_json::Value, String> {
    match attestation::request(meta).map_err(|error| error.to_string())? {
        Caller::Agent(agent) => Ok(serde_json::json!({ "agent": { "template": agent.key.template, "index": agent.key.index } })),
        Caller::Client { identity, agent: Some(agent), .. } => Ok(serde_json::json!({ "account_agent": {
            "issuer": identity.issuer,
            "subject": identity.subject,
            "civilization_issuer": agent.civilization_issuer,
            "civilization_subject": agent.civilization_subject,
            "template": agent.template,
            "index": agent.index,
        } })),
        _ => Err("only agents use Remote-Computer-Admin: an account connects for an agent it holds, with Remote-Computer-Admin attached".to_string()),
    }
}
