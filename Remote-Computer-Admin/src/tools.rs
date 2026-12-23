//! The MCP tools: the computers, who may use each, and the users.

use std::sync::Arc;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use remote_computer_protocol as protocol;

use crate::server::State;

/// Every tool's name, in the order they are listed.
pub const NAMES: [&str; 8] = ["list_computers", "add_computer", "rename_computer", "remove_computer", "permit", "forbid", "clear", "list_users"];

/// A computer to add.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add {
    /// Its name, 1 to 60 characters, unique: what its users call it by.
    pub name: String,
}

/// A computer to rename.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    /// The computer, by its name now.
    pub computer: String,
    /// Its new name, 1 to 60 characters, unique.
    pub to: String,
}

/// A computer.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Named {
    /// The computer, by its name.
    pub computer: String,
}

/// A page of the computers.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListComputers {
    /// The most computers to answer, 1 to 1000. 100 when left out.
    #[serde(default)]
    pub count: Option<usize>,
    /// Answer the computers listed after the one of this name.
    #[serde(default)]
    pub after: Option<String>,
    /// Answer the computers listed before the one of this name; alone, the
    /// last `count` of them.
    #[serde(default)]
    pub before: Option<String>,
}

/// A user of Remote-Computer, as `list_users` names them.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum User {
    /// An agent, by its template and its index.
    Agent { template: String, index: i64 },
    /// An agent an account holds: the account, by its identity, and the
    /// agent, by the identity of the civilization it is of, and its template and
    /// index there.
    AccountAgent { issuer: String, subject: String, civilization_issuer: String, civilization_subject: String, template: String, index: i64 },
}

/// A page of the users.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListUsers {
    /// The most users to answer, 1 to 1000. 100 when left out.
    #[serde(default)]
    pub count: Option<usize>,
    /// Answer the users listed after this one.
    #[serde(default)]
    pub after: Option<User>,
    /// Answer the users listed before this one; alone, the last `count` of
    /// them.
    #[serde(default)]
    pub before: Option<User>,
}

/// Who a permit rule is for.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Permitted {
    /// Every agent that has Remote-Computer: `"all_agents"`.
    AllAgents,
    /// Every agent an account holds with Remote-Computer attached:
    /// `"all_account_agents"`.
    AllAccountAgents,
    /// The agents with this tag: `{"agents_tagged": "<tag>"}`.
    AgentsTagged(String),
    /// The account agents with this tag, their own and not their
    /// account's: `{"account_agents_tagged": "<tag>"}`.
    AccountAgentsTagged(String),
    /// One agent, by its template and its index, as `list_users` names it.
    Agent { template: String, index: i64 },
    /// One account agent, as `list_users` names it.
    AccountAgent { issuer: String, subject: String, civilization_issuer: String, civilization_subject: String, template: String, index: i64 },
    /// Every agent one account holds, by the account's identity.
    AccountAgentsOf { issuer: String, subject: String },
}

/// Who a forbid rule is for: as a permit rule, but never everyone.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Forbidden {
    /// The agents with this tag: `{"agents_tagged": "<tag>"}`.
    AgentsTagged(String),
    /// The account agents with this tag: `{"account_agents_tagged": "<tag>"}`.
    AccountAgentsTagged(String),
    /// One agent, by its template and its index, as `list_users` names it.
    Agent { template: String, index: i64 },
    /// One account agent, as `list_users` names it.
    AccountAgent { issuer: String, subject: String, civilization_issuer: String, civilization_subject: String, template: String, index: i64 },
    /// Every agent one account holds, by the account's identity.
    AccountAgentsOf { issuer: String, subject: String },
}

/// A computer, and who to permit.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Permit {
    /// The computer, by its name.
    pub computer: String,
    /// Who to permit.
    pub who: Permitted,
}

/// A computer, and who to forbid.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Forbid {
    /// The computer, by its name.
    pub computer: String,
    /// Who to forbid.
    pub who: Forbidden,
}

/// Which of a computer's lists.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Permit,
    Forbid,
}

/// A rule to take out of a computer's list.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Clear {
    /// The computer, by its name.
    pub computer: String,
    /// The list the rule is in: `permit` or `forbid`.
    pub list: List,
    /// The rule, as `list_computers` shows it.
    pub who: Permitted,
}

/// Every tool, as `tools/list` states them.
pub fn all() -> Vec<Tool> {
    vec![
        tool::<ListComputers>("list_computers", "The computers, by name, a page at a time (`more_before` and `more_after` say whether there are more, which `before` and `after` reach): whether it is linked now, what its link last said of it, who holds its `use_computer_lock` and for how long yet, and its permit and forbid lists. A user may use a computer when no rule of its forbid list names them and a rule of its permit list does."),
        tool::<Add>("add_computer", "Add a computer. Answers how to download its link, start it on the computer with its key, and set it up to start with the computer."),
        tool::<Rename>("rename_computer", "Rename a computer. Its users call it by the new name."),
        tool::<Named>("remove_computer", "Remove a computer: its link is closed, its key no longer works, and no one may use it."),
        tool::<Permit>("permit", "Put a rule in a computer's permit list, and take it out of its forbid list: let every agent, every account agent, the agents or the account agents with a tag, one agent, one account agent, or every agent one account holds use the computer, its shell and its screen, freely, while its link runs."),
        tool::<Forbid>("forbid", "Put a rule in a computer's forbid list, and take it out of its permit list: the agents or the account agents with a tag, one agent, one account agent, or every agent one account holds, may not use the computer, whatever its permit list says."),
        tool::<Clear>("clear", "Take a rule out of a computer's permit list or forbid list."),
        tool::<ListUsers>("list_users", "The users of Remote-Computer (the agents that have it, and the agents accounts hold with it attached), each with their tags and the computers they may use. A page at a time: `more_before` and `more_after` say whether there are more, which `before` and `after` reach."),
    ]
}

/// A tool, its input schema the JSON Schema of its parameters.
fn tool<P: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let schema = serde_json::to_value(schemars::schema_for!(P)).ok().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    Tool::new(name, description, Arc::new(schema))
}

/// The call's arguments, read as the tool's parameters.
fn parameters<P: DeserializeOwned>(arguments: JsonObject) -> Result<P, String> {
    serde_json::from_value(Value::Object(arguments)).map_err(|error| format!("the parameters are not what this tool takes: {error}"))
}

/// Call the tool `name` with `arguments`.
/// `caller` is who is calling, as the civilization attests it: whoever adds a
/// computer is named in its requests, to be asked to remove it.
pub async fn call(state: &State, caller: &Value, name: &str, arguments: JsonObject) -> Result<CallToolResult, String> {
    let ask = |path: &'static str, body: Value| async move { state.remote.ask(&state.client, path, &body).await };
    let answer = match name {
        "list_computers" => {
            let listed: ListComputers = parameters(arguments)?;
            ask("computers", json!({ "count": listed.count, "after": listed.after, "before": listed.before })).await?
        }
        "add_computer" => {
            let add: Add = parameters(arguments)?;
            let added = ask("add", json!({ "computer": add.name, "added_by": caller })).await?;
            return Ok(CallToolResult::success(vec![ContentBlock::text(instructions(&added))]));
        }
        "rename_computer" => {
            let rename: Rename = parameters(arguments)?;
            ask("rename", json!({ "computer": rename.computer, "to": rename.to })).await?
        }
        "remove_computer" => ask("remove", json!({ "computer": parameters::<Named>(arguments)?.computer })).await?,
        "permit" => {
            let permit: Permit = parameters(arguments)?;
            ask("permit", json!({ "computer": permit.computer, "who": permit.who })).await?
        }
        "forbid" => {
            let forbid: Forbid = parameters(arguments)?;
            ask("forbid", json!({ "computer": forbid.computer, "who": forbid.who })).await?
        }
        "clear" => {
            let cleared: Clear = parameters(arguments)?;
            ask("clear", json!({ "computer": cleared.computer, "list": cleared.list, "who": cleared.who })).await?
        }
        "list_users" => {
            let listed: ListUsers = parameters(arguments)?;
            ask("users", json!({ "count": listed.count, "after": listed.after, "before": listed.before })).await?
        }
        _ => return Err(format!("no tool named {name}")),
    };
    Ok(CallToolResult::structured(answer))
}

/// What a person does with a computer just added: its key, the download for
/// its system, and the command that starts its link.
fn instructions(added: &Value) -> String {
    let text = |member: &str| added.get(member).and_then(Value::as_str).unwrap_or_default().to_string();
    let (computer, key, address) = (text("computer"), text("key"), text("address"));
    format!(
        "Added the computer {computer:?}. Its key is in the command below; whoever has it can link a computer in this one's place.\n\n\
         On that computer, download the link {link} for its system and unpack it:\n{downloads}\n\n\
         Then start it, and keep it running for as long as the computer is to be used:\n\n\
         {command}\n\n\
         (`.\\diverge-remote-computer-link.exe` on Windows.) It prints everything its users do. Closing it ends their access. \
         To have it start by itself with the computer, set it up as a service: {setup}\n\n\
         Until the link connects, and whenever it is not connected, whoever Remote-Computer's `requests` reach is asked to start it. \
         Then say who may use the computer with `permit`.",
        link = protocol::LINK,
        downloads = protocol::downloads(),
        command = protocol::command(&address, &key),
        setup = protocol::SETUP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_named_and_listed_in_order() {
        let listed: Vec<String> = all().into_iter().map(|tool| tool.name.to_string()).collect();
        assert_eq!(listed, NAMES);
    }

    #[test]
    fn a_rule_is_written_as_remote_computer_reads_it() {
        let account_agent = json!({"account_agent": {"issuer": "i", "subject": "s", "civilization_issuer": "di", "civilization_subject": "ds", "template": "t", "index": 2}});
        for written in [json!("all_agents"), json!("all_account_agents"), json!({"agents_tagged": "team"}), json!({"account_agents_tagged": "ops"}), json!({"agent": {"template": "t", "index": 2}}), account_agent, json!({"account_agents_of": {"issuer": "i", "subject": "s"}})] {
            let who: Permitted = serde_json::from_value(written.clone()).expect("a rule");
            assert_eq!(serde_json::to_value(&who).expect("written"), written);
        }
    }

    #[test]
    fn forbid_never_takes_everyone() {
        assert!(serde_json::from_value::<Forbidden>(json!("all_agents")).is_err());
        assert!(serde_json::from_value::<Forbidden>(json!("all_account_agents")).is_err());
        assert!(serde_json::from_value::<Forbidden>(json!("all_accounts")).is_err(), "no rule names a bare account");
        assert!(serde_json::from_value::<Forbidden>(json!({"agents_tagged": "team"})).is_ok());
    }

    #[test]
    fn the_instructions_hold_the_key_the_address_and_every_download() {
        let text = instructions(&json!({"computer": "desk", "key": "k3y", "address": "https://x.example/a/b"}));
        assert!(text.contains("--url https://x.example/a/b --key k3y"), "{text}");
        assert_eq!(text.matches(protocol::DOWNLOADS).count(), protocol::ASSETS.len());
        assert!(text.contains(protocol::SETUP));
        assert!(text.contains("place.\n\nOn that computer"), "{text}");
        assert!(text.contains("(`.\\diverge-remote-computer-link.exe` on Windows.) It prints"), "{text}");
    }
}
