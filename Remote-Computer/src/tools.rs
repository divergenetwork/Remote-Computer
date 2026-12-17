//! The MCP tools: the computers a user may use, a shell, and one tool for
//! each thing done to a screen.
//!
//! The rules:
//!
//! 1. **A user acts only on a computer they are allowed to use**, and one
//!    they are not allowed to use is never named to them.
//! 2. **Every action carries its user** to the link, which shows it and
//!    keeps each user's shells their own.
//! 3. **Coordinates are the screenshot's**: every `x` and `y` is a pixel of
//!    a screenshot, which is the screen scaled to at most 1280 pixels wide.

use std::sync::Arc;

use remote_computer_protocol::{Action, Button, Direction, Outcome, scaled};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::caller::User;
use crate::failure::{Failure, refused};
use crate::server::State;
use crate::store;

/// A command's timeout when none is given, in seconds.
const TIMEOUT_DEFAULT: u64 = 120;

/// The longest a command's timeout may be, in seconds.
const TIMEOUT_MAX: u64 = 3600;

/// The most text `type_text` types at once, in characters.
const TEXT_MAX: usize = 10_000;

/// Every tool's name, in the order they are listed.
pub const NAMES: [&str; 9] = ["list_computers", "shell", "screenshot", "click", "move_mouse", "drag", "scroll", "type_text", "press_key"];

/// No parameters.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

/// A command to run.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    /// The computer, by its name.
    pub computer: String,
    /// Your shell channel, 0 to 65535: each keeps its own working directory
    /// and exported variables from one command to the next. 0 when left out.
    #[serde(default)]
    pub channel: u16,
    /// The command: bash on Linux and macOS, PowerShell on Windows.
    pub command: String,
    /// How long the command may run before it is killed, in seconds: 1 to
    /// 3600. 120 when left out.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

/// A computer.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Screenshot {
    /// The computer, by its name.
    pub computer: String,
}

/// A click.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Click {
    /// The computer, by its name.
    pub computer: String,
    /// The pixel's column, in the screenshot.
    pub x: u32,
    /// The pixel's row, in the screenshot.
    pub y: u32,
    /// `left`, `right` or `middle`. `left` when left out.
    #[serde(default)]
    pub button: Button,
    /// How many clicks in a row, 1 to 3: 2 is a double click. 1 when left
    /// out.
    #[serde(default)]
    pub count: Option<u8>,
}

/// A point to move the pointer to.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveMouse {
    /// The computer, by its name.
    pub computer: String,
    /// The pixel's column, in the screenshot.
    pub x: u32,
    /// The pixel's row, in the screenshot.
    pub y: u32,
}

/// A drag, with the left button held.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drag {
    /// The computer, by its name.
    pub computer: String,
    /// Where the drag starts: the pixel's column, in the screenshot.
    pub from_x: u32,
    /// Where the drag starts: the pixel's row, in the screenshot.
    pub from_y: u32,
    /// Where the drag ends: the pixel's column, in the screenshot.
    pub to_x: u32,
    /// Where the drag ends: the pixel's row, in the screenshot.
    pub to_y: u32,
}

/// A turn of the wheel.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scroll {
    /// The computer, by its name.
    pub computer: String,
    /// Where to scroll: the pixel's column, in the screenshot.
    pub x: u32,
    /// Where to scroll: the pixel's row, in the screenshot.
    pub y: u32,
    /// `up`, `down`, `left` or `right`.
    pub direction: Direction,
    /// How many notches, 1 to 50. 3 when left out.
    #[serde(default)]
    pub amount: Option<u32>,
}

/// Text to type.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TypeText {
    /// The computer, by its name.
    pub computer: String,
    /// The text, typed where the keyboard's focus is: 1 to 10000
    /// characters.
    pub text: String,
}

/// Keys to press together.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PressKey {
    /// The computer, by its name.
    pub computer: String,
    /// The keys, joined by `+`: `enter`, `ctrl+c`, `ctrl+shift+t`,
    /// `alt+tab`, `cmd+space`, `f5`, `page_down`.
    pub keys: String,
}

/// Every tool, as `tools/list` states them.
pub fn all() -> Vec<Tool> {
    vec![
        tool::<Nothing>("list_computers", "The computers you may use: each one's name, whether it is online now, its operating system, and the size of its screenshots."),
        tool::<Shell>("shell", "Run one command on a computer: bash on Linux and macOS, PowerShell on Windows. Answers what it wrote (stdout and stderr together, its middle cut past 30000 characters), its exit code and the working directory after it. `cd` and exported variables carry over to your next command in the same channel."),
        tool::<Screenshot>("screenshot", "See a computer's screen, scaled to at most 1280 pixels wide. Every x and y the other tools take is a pixel of this image."),
        tool::<Click>("click", "Click at a pixel of the screenshot."),
        tool::<MoveMouse>("move_mouse", "Move the pointer to a pixel of the screenshot, as to hover."),
        tool::<Drag>("drag", "Hold the left button at one pixel of the screenshot, move to another and let go."),
        tool::<Scroll>("scroll", "Turn the wheel at a pixel of the screenshot."),
        tool::<TypeText>("type_text", "Type text, as a keyboard would, where the keyboard's focus is. Click into a field first."),
        tool::<PressKey>("press_key", "Press keys together, such as `enter`, `ctrl+c` or `alt+tab`."),
    ]
}

/// A tool, its input schema the JSON Schema of its parameters.
fn tool<P: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let schema = serde_json::to_value(schemars::schema_for!(P)).ok().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    Tool::new(name, description, Arc::new(schema))
}

/// The call's arguments, read as the tool's parameters.
fn parameters<P: DeserializeOwned>(arguments: JsonObject) -> Result<P, Failure> {
    serde_json::from_value(Value::Object(arguments)).map_err(|error| Failure::Parameters(error.to_string()))
}

/// Call the tool `name` for `user` with `arguments`.
pub async fn call(state: &State, user: &User, name: &str, arguments: JsonObject) -> Result<CallToolResult, Failure> {
    let (computer, action) = match name {
        "list_computers" => {
            parameters::<Nothing>(arguments)?;
            return list_computers(state, user).await;
        }
        "shell" => {
            let shell: Shell = parameters(arguments)?;
            if shell.command.trim().is_empty() {
                return Err(Failure::Parameters("`command` is empty".to_string()));
            }
            let timeout_seconds = shell.timeout_seconds.unwrap_or(TIMEOUT_DEFAULT);
            if !(1..=TIMEOUT_MAX).contains(&timeout_seconds) {
                return Err(Failure::Parameters(format!("`timeout_seconds` is 1 to {TIMEOUT_MAX}")));
            }
            (shell.computer, Action::Shell { channel: shell.channel, command: shell.command, timeout_seconds })
        }
        "screenshot" => (parameters::<Screenshot>(arguments)?.computer, Action::Screenshot),
        "click" => {
            let click: Click = parameters(arguments)?;
            let count = click.count.unwrap_or(1);
            if !(1..=3).contains(&count) {
                return Err(Failure::Parameters("`count` is 1 to 3".to_string()));
            }
            (click.computer, Action::Click { x: click.x, y: click.y, button: click.button, count })
        }
        "move_mouse" => {
            let moved: MoveMouse = parameters(arguments)?;
            (moved.computer, Action::MoveMouse { x: moved.x, y: moved.y })
        }
        "drag" => {
            let drag: Drag = parameters(arguments)?;
            (drag.computer, Action::Drag { from_x: drag.from_x, from_y: drag.from_y, to_x: drag.to_x, to_y: drag.to_y })
        }
        "scroll" => {
            let scroll: Scroll = parameters(arguments)?;
            let amount = scroll.amount.unwrap_or(3);
            if !(1..=50).contains(&amount) {
                return Err(Failure::Parameters("`amount` is 1 to 50".to_string()));
            }
            (scroll.computer, Action::Scroll { x: scroll.x, y: scroll.y, direction: scroll.direction, amount })
        }
        "type_text" => {
            let typed: TypeText = parameters(arguments)?;
            if !(1..=TEXT_MAX).contains(&typed.text.chars().count()) {
                return Err(Failure::Parameters(format!("`text` is 1 to {TEXT_MAX} characters")));
            }
            (typed.computer, Action::TypeText { text: typed.text })
        }
        "press_key" => {
            let pressed: PressKey = parameters(arguments)?;
            if pressed.keys.trim().is_empty() {
                return Err(Failure::Parameters("`keys` is empty".to_string()));
            }
            (pressed.computer, Action::PressKey { keys: pressed.keys })
        }
        _ => return Err(Failure::Parameters(format!("no tool named {name}"))),
    };
    let pool = state.store.pool(&state.client).await?;
    let id = store::usable(pool, user, &computer).await?;
    let outcome = state.links.ask(id, &computer, user.named(), action).await?;
    Ok(said(&computer, outcome))
}

/// `list_computers`: rule 1.
async fn list_computers(state: &State, user: &User) -> Result<CallToolResult, Failure> {
    let pool = state.store.pool(&state.client).await?;
    let computers: Vec<Value> = store::computers_of(pool, user)
        .await?
        .into_iter()
        .map(|computer| {
            let open = state.links.get(computer.id);
            let hello = open.as_ref().map(|link| link.hello.clone()).or(computer.hello);
            let mut listed = json!({ "name": computer.name, "online": open.is_some() });
            if let Some(hello) = hello {
                listed["os"] = json!(hello.os);
                listed["host"] = json!(hello.host);
                if let Some(screen) = hello.screen {
                    listed["screenshot_size"] = json!(scaled(screen));
                }
            }
            listed
        })
        .collect();
    if computers.is_empty() {
        return Err(refused!("there is no computer you may use: an administrator of Remote-Computer allows you one"));
    }
    Ok(CallToolResult::structured(json!({ "computers": computers })))
}

/// What the link answered, as the tool's result.
fn said(computer: &str, outcome: Outcome) -> CallToolResult {
    match outcome {
        Outcome::Shell(shelled) => {
            let ended = if shelled.timed_out {
                "it ran past its timeout, and was killed".to_string()
            } else {
                match shelled.exit_code {
                    Some(code) => format!("exit code {code}"),
                    None => "it was killed".to_string(),
                }
            };
            let output = if shelled.output.is_empty() { "(no output)".to_string() } else { shelled.output };
            CallToolResult::success(vec![ContentBlock::text(format!("{output}\n\n[{ended}; the working directory is {}]", shelled.directory))])
        }
        Outcome::Screenshot(shot) => CallToolResult::success(vec![
            ContentBlock::image(shot.png, "image/png"),
            ContentBlock::text(format!("The screen of {computer:?}, {}×{} pixels: every x and y you give is a pixel of this image.", shot.size.width, shot.size.height)),
        ]),
        Outcome::Done(done) => CallToolResult::success(vec![ContentBlock::text(done)]),
        Outcome::Error(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
    }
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
    fn the_parameters_take_their_defaults_and_refuse_strangers() {
        let shell: Shell = parameters(json!({"computer": "desk", "command": "ls"}).as_object().cloned().expect("an object")).expect("parsed");
        assert_eq!((shell.channel, shell.timeout_seconds), (0, None));
        let click: Click = parameters(json!({"computer": "desk", "x": 1, "y": 2}).as_object().cloned().expect("an object")).expect("parsed");
        assert_eq!(click.button, Button::Left);
        assert!(parameters::<Screenshot>(json!({"computer": "desk", "zoom": 2}).as_object().cloned().expect("an object")).is_err());
    }

    #[test]
    fn a_command_says_how_it_ended_and_where() {
        let result = said("desk", Outcome::Shell(remote_computer_protocol::Shelled { output: String::new(), exit_code: Some(1), directory: "/home".into(), timed_out: false }));
        let text = serde_json::to_string(&result).expect("written");
        assert!(text.contains("(no output)") && text.contains("exit code 1") && text.contains("/home"), "{text}");
    }
}
