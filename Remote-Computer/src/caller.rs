//! Who is calling, as the daemon attests it, and never as a request says of
//! itself: a user (an agent, or an account) on an MCP call, and the admin
//! tool on an admin request.

use std::fmt;

use axum::http::HeaderMap;
use diverge_sdk::shared::Identity;
use diverge_sdk::shared::mcp::attestation::{self, Caller, Tool};
use rmcp::model::MetaObject;
use serde::{Deserialize, Serialize};

use crate::failure::Failure;

/// A user of Remote-Computer: an agent that has it, or an account the daemon
/// lets connect to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum User {
    /// An agent, by its template and its index.
    Agent { template: String, index: i64 },
    /// An account, by its identity.
    Account { issuer: String, subject: String },
}

impl User {
    /// The user as the link shows them, and keeps their shells apart by:
    /// whole, so two users are never one.
    pub fn named(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            User::Agent { template, index } => write!(f, "agent {template}#{index}"),
            User::Account { issuer, subject } => write!(f, "account {subject} at {issuer}"),
        }
    }
}

/// The user an MCP call is from, by its `_meta`: an agent, or an account
/// connected through `tools connect`. A tool, or the public, is refused.
pub fn user(meta: &MetaObject) -> Result<User, Failure> {
    match attestation::request(meta).map_err(|error| Failure::Caller(error.to_string()))? {
        Caller::Agent(agent) => Ok(User::Agent { template: agent.key.template, index: agent.key.index as i64 }),
        Caller::Client { identity, .. } => Ok(account(identity)),
        Caller::Tool { .. } => Err(Failure::Caller("a tool is calling, and only agents and accounts use Remote-Computer".to_string())),
        Caller::Public { .. } => Err(Failure::Caller("the public is calling, and only agents and accounts use Remote-Computer".to_string())),
    }
}

/// An identity, as a user.
pub fn account(identity: Identity) -> User {
    User::Account { issuer: identity.issuer, subject: identity.subject }
}

/// The tool an API request is from, with its image, by the `diverge.network`
/// header the daemon sets on it: an admin request must come from one (rule
/// 1 of [`admin`](crate::admin)). Anything else is refused.
pub fn tool(headers: &HeaderMap) -> Result<Tool, Failure> {
    let value = headers.get(diverge_sdk::shared::mcp::KEY).ok_or_else(|| Failure::Caller("the request has no caller".to_string()))?;
    let value = value.to_str().map_err(|error| Failure::Caller(format!("the caller could not be read: {error}")))?;
    match serde_json::from_str::<Caller>(value).map_err(|error| Failure::Caller(format!("the caller could not be read: {error}")))? {
        Caller::Tool { tool, .. } => Ok(tool),
        _ => Err(Failure::Caller("only Remote-Computer-Admin may ask this".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_users_are_never_one_name() {
        let agent = User::Agent { template: "9f2c".into(), index: 1 };
        let account = User::Account { issuer: "https://identity.diverge.network".into(), subject: "ronald.admin".into() };
        assert_eq!(agent.named(), "agent 9f2c#1");
        assert_eq!(account.named(), "account ronald.admin at https://identity.diverge.network");
        assert_ne!(agent.named(), User::Agent { template: "9f2c".into(), index: 2 }.named());
    }

    fn headed(value: &str) -> Result<Tool, Failure> {
        let mut headers = HeaderMap::new();
        headers.insert(diverge_sdk::shared::mcp::KEY, value.parse().expect("a header"));
        tool(&headers)
    }

    #[test]
    fn only_a_tool_makes_an_admin_request() {
        assert!(matches!(headed(r#"{"kind":"public","scope":"x"}"#), Err(Failure::Caller(_))));
        assert!(matches!(headed(r#"{"kind":"client","identity":{"issuer":"i","subject":"s"},"scope":"x"}"#), Err(Failure::Caller(_))));
        assert!(matches!(tool(&HeaderMap::new()), Err(Failure::Caller(_))));
    }
}
