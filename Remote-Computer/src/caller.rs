//! Who is calling, as the civilization attests it, and never as a request says of
//! itself: a user (an agent, or an account's agent) on an MCP call, and the
//! admin tool on an admin request.

use std::fmt;

use axum::http::HeaderMap;
use diverge_sdk::shared::Identity;
use diverge_sdk::shared::mcp::attestation::{self, AccountAgent, Caller, Tool};
use rmcp::model::MetaObject;
use serde::{Deserialize, Serialize};

use crate::failure::Failure;

/// A user of Remote-Computer: an agent of this civilization's that has it, or an
/// agent an account holds here with it attached. Each is a user of its own:
/// two agents of one account are two users.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum User {
    /// An agent of this civilization's, by its template and its index.
    Agent { template: String, index: i64 },
    /// An agent an account holds: the account, by its identity, and the
    /// agent, by the identity of the civilization it is of, and its template and
    /// index there.
    AccountAgent { issuer: String, subject: String, civilization_issuer: String, civilization_subject: String, template: String, index: i64 },
}

impl User {
    /// The user as the link shows them, and keeps their shells apart by:
    /// whole, so two users are never one.
    pub fn named(&self) -> String {
        self.to_string()
    }

    /// An account's agent, as a user.
    pub fn account_agent(account: Identity, agent: AccountAgent) -> User {
        User::AccountAgent {
            issuer: account.issuer,
            subject: account.subject,
            civilization_issuer: agent.civilization_issuer,
            civilization_subject: agent.civilization_subject,
            template: agent.template,
            index: agent.index as i64,
        }
    }

    /// The account and the agent, where the user is an account's agent.
    pub fn held(&self) -> Option<(Identity, AccountAgent)> {
        match self {
            User::Agent { .. } => None,
            User::AccountAgent { issuer, subject, civilization_issuer, civilization_subject, template, index } => Some((
                Identity { issuer: issuer.clone(), subject: subject.clone() },
                AccountAgent { civilization_issuer: civilization_issuer.clone(), civilization_subject: civilization_subject.clone(), template: template.clone(), index: u64::try_from(*index).unwrap_or_default() },
            )),
        }
    }
}

impl fmt::Display for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            User::Agent { template, index } => write!(f, "agent {template}#{index}"),
            User::AccountAgent { issuer, subject, civilization_issuer, civilization_subject, template, index } => {
                write!(f, "agent {template}#{index} of civilization {civilization_subject} at {civilization_issuer}, held by account {subject} at {issuer}")
            }
        }
    }
}

/// The user an MCP call is from, by its `_meta`: an agent, or an account's
/// agent over `tools connect`. An account with no agent, a tool, or the
/// public is refused.
pub fn user(meta: &MetaObject) -> Result<User, Failure> {
    match attestation::request(meta).map_err(|error| Failure::Caller(error.to_string()))? {
        Caller::Agent(agent) => Ok(User::Agent { template: agent.key.template, index: agent.key.index as i64 }),
        Caller::Client { identity, agent: Some(agent), .. } => Ok(User::account_agent(identity, agent)),
        Caller::Client { agent: None, .. } => Err(Failure::Caller(
            "an account is calling for no agent of its own, and only agents use Remote-Computer: connect for an agent the account holds, with Remote-Computer attached".to_string(),
        )),
        Caller::Tool { .. } => Err(Failure::Caller("a tool is calling, and only agents use Remote-Computer".to_string())),
        Caller::Public { .. } => Err(Failure::Caller("the public is calling, and only agents use Remote-Computer".to_string())),
    }
}

/// The tool an API request is from, with its image, by the `diverge.network`
/// header the civilization sets on it: an admin request must come from one (rule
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
    use serde_json::json;

    use super::*;

    fn held(subject: &str, index: i64) -> User {
        User::AccountAgent {
            issuer: "https://identity.diverge.network".into(),
            subject: subject.into(),
            civilization_issuer: "https://identity.diverge.network".into(),
            civilization_subject: "ronald.civilization-b".into(),
            template: "9f2c".into(),
            index,
        }
    }

    #[test]
    fn two_users_are_never_one_name() {
        let agent = User::Agent { template: "9f2c".into(), index: 1 };
        assert_eq!(agent.named(), "agent 9f2c#1");
        assert_ne!(agent.named(), User::Agent { template: "9f2c".into(), index: 2 }.named());
        // Two agents of one account are two users, and neither is a local agent of the same template and index.
        assert_ne!(held("ronald.civilization-b", 1).named(), held("ronald.civilization-b", 2).named());
        assert_ne!(held("ronald.civilization-b", 1).named(), held("ronald.civilization-c", 1).named());
        assert_ne!(held("ronald.civilization-b", 1).named(), agent.named());
    }

    fn stamped(caller: serde_json::Value) -> Result<User, Failure> {
        let mut meta = MetaObject::default();
        meta.0.insert(diverge_sdk::shared::mcp::KEY.to_string(), caller);
        user(&meta)
    }

    #[test]
    fn an_account_uses_it_only_as_one_of_its_agents() {
        let identity = json!({ "issuer": "https://identity.diverge.network", "subject": "ronald.civilization-b" });
        let agent = json!({ "civilization_issuer": "https://identity.diverge.network", "civilization_subject": "ronald.civilization-b", "template": "9f2c", "index": 1 });
        assert_eq!(stamped(json!({ "kind": "client", "identity": identity, "scope": "s", "agent": agent })).ok(), Some(held("ronald.civilization-b", 1)));
        assert!(matches!(stamped(json!({ "kind": "client", "identity": identity, "scope": "s" })), Err(Failure::Caller(_))));
        assert!(matches!(stamped(json!({ "kind": "public", "scope": "s" })), Err(Failure::Caller(_))));
        let (account, agent) = held("ronald.civilization-b", 1).held().expect("an account's agent");
        assert_eq!((account.subject.as_str(), agent.template.as_str(), agent.index), ("ronald.civilization-b", "9f2c", 1));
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
