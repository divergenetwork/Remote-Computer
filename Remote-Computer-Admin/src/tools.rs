//! The MCP tools: the computers, who may use each, and the users.

use std::sync::Arc;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::server::State;

/// The link this release of the admin tool hands out: the version of
/// `Remote-Computer-Link/Cargo.toml`, which its release tags `link-v<it>`.
macro_rules! link {
    () => {
        "1.0.0"
    };
}

/// Where the link is downloaded from: its release, `link!()`'s, by the
/// asset's name. Never `latest`: each release of the admin tool names the
/// link it was made with.
const DOWNLOADS: &str = concat!("https://github.com/divergenetwork/Remote-Computer/releases/download/link-v", link!());

/// The link's downloads: each system, and its asset.
const ASSETS: [(&str, &str); 6] = [
    ("Windows, x86-64", "remote-computer-link-windows-x86_64.zip"),
    ("Windows, ARM", "remote-computer-link-windows-aarch64.zip"),
    ("macOS, Apple silicon", "remote-computer-link-macos-aarch64.tar.gz"),
    ("macOS, Intel", "remote-computer-link-macos-x86_64.tar.gz"),
    ("Linux, x86-64", "remote-computer-link-linux-x86_64.tar.gz"),
    ("Linux, ARM", "remote-computer-link-linux-aarch64.tar.gz"),
];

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
    /// An account, by its identity.
    Account { issuer: String, subject: String },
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
    /// Every account that may connect to Remote-Computer: `"all_accounts"`.
    AllAccounts,
    /// The agents with this tag: `{"agents_tagged": "<tag>"}`.
    AgentsTagged(String),
    /// The accounts with this tag: `{"accounts_tagged": "<tag>"}`.
    AccountsTagged(String),
    /// One agent, by its template and its index, as `list_users` names it.
    Agent { template: String, index: i64 },
    /// One account, by its identity, as `list_users` names it.
    Account { issuer: String, subject: String },
}

/// Who a forbid rule is for: as a permit rule, but never everyone.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Forbidden {
    /// The agents with this tag: `{"agents_tagged": "<tag>"}`.
    AgentsTagged(String),
    /// The accounts with this tag: `{"accounts_tagged": "<tag>"}`.
    AccountsTagged(String),
    /// One agent, by its template and its index, as `list_users` names it.
    Agent { template: String, index: i64 },
    /// One account, by its identity, as `list_users` names it.
    Account { issuer: String, subject: String },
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
        tool::<Add>("add_computer", "Add a computer. Answers its key, shown this once, and how to download and start its link on the computer."),
        tool::<Rename>("rename_computer", "Rename a computer. Its users call it by the new name."),
        tool::<Named>("remove_computer", "Remove a computer: its link is closed, its key no longer works, and no one may use it."),
        tool::<Permit>("permit", "Put a rule in a computer's permit list, and take it out of its forbid list: let every agent, every account, the agents or the accounts with a tag, or one agent or account use the computer, its shell and its screen, freely, while its link runs."),
        tool::<Forbid>("forbid", "Put a rule in a computer's forbid list, and take it out of its permit list: the agents or the accounts with a tag, or one agent or account, may not use the computer, whatever its permit list says."),
        tool::<Clear>("clear", "Take a rule out of a computer's permit list or forbid list."),
        tool::<ListUsers>("list_users", "The users of Remote-Computer (the agents that have it, and the accounts that may connect to it), each with their tags and the computers they may use. A page at a time: `more_before` and `more_after` say whether there are more, which `before` and `after` reach."),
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
pub async fn call(state: &State, name: &str, arguments: JsonObject) -> Result<CallToolResult, String> {
    let ask = |path: &'static str, body: Value| async move { state.remote.ask(&state.client, path, &body).await };
    let answer = match name {
        "list_computers" => {
            let listed: ListComputers = parameters(arguments)?;
            ask("computers", json!({ "count": listed.count, "after": listed.after, "before": listed.before })).await?
        }
        "add_computer" => {
            let add: Add = parameters(arguments)?;
            let added = ask("add", json!({ "computer": add.name })).await?;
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
    let downloads: Vec<String> = ASSETS.iter().map(|(system, asset)| format!("- {system}: {DOWNLOADS}/{asset}")).collect();
    format!(
        "Added the computer {computer:?}. Its key is shown this once, so keep it now: {key}\n\n\
         On that computer, download the link for its system and unpack it:\n{}\n\n\
         Then start it, and keep it running for as long as the computer is to be used:\n\n\
         remote-computer-link --url {address} --key {key}\n\n\
         (`.\\remote-computer-link.exe` on Windows.) It prints everything its users do. Closing it ends their access. \
         Then say who may use it with `permit`.",
        downloads.join("\n")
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
        for written in [json!("all_agents"), json!("all_accounts"), json!({"agents_tagged": "team"}), json!({"accounts_tagged": "ops"}), json!({"agent": {"template": "t", "index": 2}}), json!({"account": {"issuer": "i", "subject": "s"}})] {
            let who: Permitted = serde_json::from_value(written.clone()).expect("a rule");
            assert_eq!(serde_json::to_value(&who).expect("written"), written);
        }
    }

    #[test]
    fn forbid_never_takes_everyone() {
        assert!(serde_json::from_value::<Forbidden>(json!("all_agents")).is_err());
        assert!(serde_json::from_value::<Forbidden>(json!("all_accounts")).is_err());
        assert!(serde_json::from_value::<Forbidden>(json!({"agents_tagged": "team"})).is_ok());
    }

    #[test]
    fn the_instructions_hold_the_key_the_address_and_every_download() {
        let text = instructions(&json!({"computer": "desk", "key": "k3y", "address": "https://x.example/a/b"}));
        assert!(text.contains("--url https://x.example/a/b --key k3y"), "{text}");
        assert_eq!(text.matches(DOWNLOADS).count(), 6);
    }

    #[test]
    fn the_downloads_are_the_links_own_version() {
        let manifest = include_str!("../../Remote-Computer-Link/Cargo.toml");
        let version = manifest.lines().find_map(|line| line.strip_prefix("version = \"")).and_then(|rest| rest.strip_suffix('"')).expect("the link's version");
        assert_eq!(link!(), version, "the link handed out is the link's own version");
        assert!(DOWNLOADS.ends_with(&format!("/releases/download/link-v{version}")), "{DOWNLOADS}");
    }
}
