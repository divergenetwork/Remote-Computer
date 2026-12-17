//! The MCP tools: the computers, who may use each, and the users.

use std::sync::Arc;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::server::State;

/// Where the link is downloaded from: the newest release, by the asset's
/// name.
const DOWNLOADS: &str = "https://github.com/divergenetwork/Remote-Computer/releases/latest/download";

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
pub const NAMES: [&str; 7] = ["list_computers", "add_computer", "rename_computer", "remove_computer", "allow", "disallow", "list_users"];

/// No parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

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

/// A user of Remote-Computer, as `list_users` names them.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum User {
    /// An agent, by its template and its index.
    Agent { template: String, index: i64 },
    /// An account, by its identity.
    Account { issuer: String, subject: String },
}

/// A computer, and a user.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Allowing {
    /// The computer, by its name.
    pub computer: String,
    /// The user, as `list_users` names them: `{"agent": {"template": …,
    /// "index": …}}` or `{"account": {"issuer": …, "subject": …}}`.
    pub user: User,
}

/// Every tool, as `tools/list` states them.
pub fn all() -> Vec<Tool> {
    vec![
        tool::<Nothing>("list_computers", "Every computer: whether it is linked now, what its link last said of it, and who may use it."),
        tool::<Add>("add_computer", "Add a computer. Answers its key, shown this once, and how to download and start its link on the computer."),
        tool::<Rename>("rename_computer", "Rename a computer. Its users call it by the new name."),
        tool::<Named>("remove_computer", "Remove a computer: its link is closed, its key no longer works, and no one may use it."),
        tool::<Allowing>("allow", "Let a user use a computer: its shell and its screen, freely, while its link runs."),
        tool::<Allowing>("disallow", "Stop a user using a computer."),
        tool::<Nothing>("list_users", "Every user of Remote-Computer: the agents that have it and the accounts that may connect to it, each with the computers they may use."),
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
            parameters::<Nothing>(arguments)?;
            ask("computers", json!({})).await?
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
        "allow" | "disallow" => {
            let allowing: Allowing = parameters(arguments)?;
            ask(if name == "allow" { "allow" } else { "disallow" }, json!({ "computer": allowing.computer, "user": allowing.user })).await?
        }
        "list_users" => {
            parameters::<Nothing>(arguments)?;
            ask("users", json!({})).await?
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
         Then let users use the computer with `allow`.",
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
    fn a_user_is_named_as_remote_computer_names_them() {
        let user: User = serde_json::from_value(json!({"agent": {"template": "t", "index": 2}})).expect("a user");
        assert_eq!(serde_json::to_value(&user).expect("written"), json!({"agent": {"template": "t", "index": 2}}));
    }

    #[test]
    fn the_instructions_hold_the_key_the_address_and_every_download() {
        let text = instructions(&json!({"computer": "desk", "key": "k3y", "address": "https://x.example/a/b"}));
        assert!(text.contains("--url https://x.example/a/b --key k3y"), "{text}");
        assert_eq!(text.matches(DOWNLOADS).count(), 6);
    }
}
