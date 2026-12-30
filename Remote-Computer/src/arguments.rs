//! Remote-Computer's arguments: whom it asks to start a computer's link
//! while the link is not running.

use diverge_sdk::civilization::endpoints::requests::create::client::request::Only;
use diverge_sdk::civilization::key::exact;
use diverge_sdk::civilization::reference;
use diverge_sdk::shared::Identity;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Whom Remote-Computer asks to start a computer's link, while it is not
/// running.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Arguments", example = example())]
pub struct Arguments {
    /// Whom Remote-Computer asks to start a computer's link while it is
    /// not running: the request holds the address and the computer's key,
    /// which let whoever has them link a computer in that one's place.
    /// With every list empty, nobody is asked.
    pub requests: Requests,
}

/// Some accounts, agents and tools. Every member is required.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requests {
    /// The accounts: people, and programs that act as one.
    pub accounts: Accounts,
    /// The agents.
    pub agents: Agents,
    /// The tools.
    pub tools: Tools,
}

/// Some accounts. Both lists are required, and may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Accounts {
    /// These accounts.
    pub identities: Vec<Identity>,
    /// The accounts that carry any one of these tags.
    pub tags: Vec<String>,
}

/// Some agents. Both lists are required, and may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Agents {
    /// These agents.
    pub instances: Vec<exact::Agent>,
    /// The agents that carry any one of these tags.
    pub tags: Vec<String>,
}

/// Some tools. Both lists are required, and may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    /// These tools.
    pub instances: Vec<Tool>,
    /// The tools that carry any one of these tags.
    pub tags: Vec<String>,
}

/// One tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// Its tool template, by id.
    pub template: String,
    /// The agent whose own it is. Absent for a shared tool, which is no
    /// one agent's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<exact::Agent>,
}

fn example() -> Value {
    json!({ "requests": {
        "accounts": { "identities": [{ "issuer": "https://identity.diverge.network", "subject": "ronald.admin" }], "tags": [] },
        "agents": { "instances": [], "tags": [] },
        "tools": { "instances": [], "tags": [] },
    } })
}

impl Requests {
    /// Whom a request is made of: exactly those named, and never everyone.
    /// Nothing where nobody is.
    pub fn to(&self) -> Option<Only> {
        let agent = |agent: &exact::Agent| reference::Agent::TemplateIndex { template: agent.template.clone(), index: agent.index };
        let tool = |tool: &Tool| reference::Tool { template: tool.template.clone(), owner: tool.owner.as_ref().map_or(reference::Owner::Template, |owner| reference::Owner::Agent(agent(owner))) };
        let only = Only {
            accounts: self.accounts.identities.clone(),
            account_tags: self.accounts.tags.clone(),
            agents: self.agents.instances.iter().map(agent).collect(),
            agent_tags: self.agents.tags.clone(),
            tools: self.tools.instances.iter().map(tool).collect(),
            tool_tags: self.tools.tags.clone(),
        };
        (only != Only::default()).then_some(only)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(kind: &str, value: Value) -> Value {
        let mut requests = json!({ "accounts": { "identities": [], "tags": [] }, "agents": { "instances": [], "tags": [] }, "tools": { "instances": [], "tags": [] } });
        requests[kind] = value;
        json!({ "requests": requests })
    }

    #[test]
    fn a_request_is_made_of_exactly_those_named() {
        let given: Arguments = serde_json::from_value(json!({ "requests": {
            "accounts": { "identities": [{ "issuer": "https://identity.diverge.network", "subject": "ronald.admin" }], "tags": ["ops"] },
            "agents": { "instances": [{ "template": "9f2c", "index": 2 }], "tags": ["helpers"] },
            "tools": { "instances": [{ "template": "66cc" }, { "template": "77aa", "owner": { "template": "9f2c", "index": 2 } }], "tags": ["desk"] },
        } }))
        .expect("arguments");
        assert_eq!(
            serde_json::to_value(given.requests.to()).expect("JSON"),
            json!({
                "accounts": [{ "issuer": "https://identity.diverge.network", "subject": "ronald.admin" }], "account_tags": ["ops"],
                "agents": [{ "template": "9f2c", "index": 2 }], "agent_tags": ["helpers"],
                "tools": [{ "template": "66cc", "owner": "template" }, { "template": "77aa", "owner": { "agent": { "template": "9f2c", "index": 2 } } }], "tool_tags": ["desk"],
            })
        );
        assert!(serde_json::from_value::<Arguments>(example()).expect("the example").requests.to().is_some());
        // With every list empty, nobody is asked.
        assert_eq!(Requests::default().to(), None);
    }

    #[test]
    fn everyone_is_never_asked_and_every_member_is_required() {
        for wrong in [
            json!({}),
            json!({ "requests": [] }),
            json!({ "requests": "all" }),
            json!({ "requests": { "accounts": { "identities": [], "tags": [] } } }),
            with("accounts", json!("all")),
            with("accounts", json!({ "identities": [] })),
            with("agents", json!("attached")),
            with("agents", json!({ "instances": [{ "name": "helper" }], "tags": [] })),
            with("agents", json!({ "instances": [{ "template": "9f2c", "index": 2, "name": "helper" }], "tags": [] })),
            with("roles", json!([])),
        ] {
            assert!(serde_json::from_value::<Arguments>(wrong.clone()).is_err(), "{wrong}");
        }
    }
}
