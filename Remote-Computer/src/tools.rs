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
use crate::paging;
use crate::rules;
use crate::server::State;
use crate::store;

/// A command's timeout, and its wait for its channel, when none is given,
/// in seconds.
const TIMEOUT_DEFAULT: u64 = 120;

/// The longest a command's timeout, or its wait for its channel, may be,
/// in seconds.
const TIMEOUT_MAX: u64 = 3600;

/// The most text `type_text` types at once, in characters.
const TEXT_MAX: usize = 10_000;

/// Every tool's name, in the order they are listed.
pub const NAMES: [&str; 9] = ["list_computers", "shell", "screenshot", "click", "move_mouse", "drag", "scroll", "type_text", "press_key"];

/// A page of the computers you may use.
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

/// A command to run.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    /// The computer, by its name.
    pub computer: String,
    /// The command, as the computer's shell reads it (bash on Linux and
    /// macOS, PowerShell on Windows): anything a line of a shell may be,
    /// with pipes, redirections and several lines.
    pub command: String,
    /// The channel the command runs on, from 0 to 65535: a shell of its
    /// own, with its own working directory and exported environment kept.
    /// A channel runs one command at a time, and channels run beside each
    /// other. Your channels are yours alone.
    pub channel: u16,
    /// How long the command may run, in seconds, before it and everything
    /// it started are killed. Absent, 120. At most 3600.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    /// How long to wait, in seconds, for the channel, where another command
    /// is running on it. Absent, 120. At most 3600. A call that has waited
    /// this long is refused, and its command is not run.
    #[serde(default)]
    pub lock_timeout_seconds: Option<u64>,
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
        tool::<ListComputers>("list_computers", "The computers you may use, by name: each one's name, whether it is online now, its operating system, and the size of its screenshots. A page at a time: `more_before` and `more_after` say whether there are more, which `before` and `after` reach."),
        tool::<Shell>("shell", "Run one command on a computer: bash on Linux and macOS, PowerShell on Windows. Answers what it wrote (stdout and stderr together, its middle cut past 30000 characters), its exit code and the working directory after it. `cd` and exported variables carry over to your next command in the same channel, and your channels are yours alone."),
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

/// A number of seconds: [`TIMEOUT_DEFAULT`] where absent, else 1 to
/// [`TIMEOUT_MAX`].
fn within(name: &str, asked: Option<u64>) -> Result<u64, Failure> {
    match asked {
        None => Ok(TIMEOUT_DEFAULT),
        Some(seconds) if (1..=TIMEOUT_MAX).contains(&seconds) => Ok(seconds),
        Some(seconds) => Err(Failure::Parameters(format!("`{name}` is from 1 to {TIMEOUT_MAX}, and {seconds} is not"))),
    }
}

/// The call's arguments, read as the tool's parameters.
fn parameters<P: DeserializeOwned>(arguments: JsonObject) -> Result<P, Failure> {
    serde_json::from_value(Value::Object(arguments)).map_err(|error| Failure::Parameters(error.to_string()))
}

/// Call the tool `name` for `user` with `arguments`.
pub async fn call(state: &State, user: &User, name: &str, arguments: JsonObject) -> Result<CallToolResult, Failure> {
    let (computer, action) = match name {
        "list_computers" => return list_computers(state, user, parameters(arguments)?).await,
        "shell" => {
            let shell: Shell = parameters(arguments)?;
            if shell.command.trim().is_empty() {
                return Err(Failure::Parameters("`command` is empty".to_string()));
            }
            let timeout_seconds = within("timeout_seconds", shell.timeout_seconds)?;
            let lock_timeout_seconds = within("lock_timeout_seconds", shell.lock_timeout_seconds)?;
            (shell.computer, Action::Shell { channel: shell.channel, command: shell.command, timeout_seconds, lock_timeout_seconds })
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
    let id = usable(state, pool, user, &computer).await?;
    let outcome = state.links.ask(id, &computer, user.named(), action).await?;
    Ok(said(&computer, outcome))
}

/// The id of the computer named `name`, if `user` may use it (rule 1);
/// else refused, in the same words whether or not there is one.
async fn usable(state: &State, pool: &sqlx::PgPool, user: &User, name: &str) -> Result<i64, Failure> {
    let refusal = || refused!("there is no computer {name:?} you may use; `list_computers` says which you may");
    let Some(found) = store::named_computer(pool, name).await? else {
        return Err(refusal());
    };
    let rules = store::rules_of(pool, found.id).await?;
    let tags = if rules::needs_tags(&rules, user) { state.daemon.tags(&state.client, user).await? } else { Vec::new() };
    if rules::may(&rules, user, &tags) { Ok(found.id) } else { Err(refusal()) }
}

/// `list_computers`: rule 1.
async fn list_computers(state: &State, user: &User, asked: ListComputers) -> Result<CallToolResult, Failure> {
    let count = paging::count(asked.count)?;
    let pool = state.store.pool(&state.client).await?;
    let mut rules = store::rules(pool).await?;
    let tags = if rules.values().any(|rules| rules::needs_tags(rules, user)) { state.daemon.tags(&state.client, user).await? } else { Vec::new() };
    let mut usable: Vec<store::Computer> = store::computers(pool).await?.into_iter().filter(|computer| rules::may(&rules.remove(&computer.id).unwrap_or_default(), user, &tags)).collect();
    if usable.is_empty() {
        return Err(refused!("there is no computer you may use: an administrator of Remote-Computer allows you one"));
    }
    usable.sort_by(|one, other| one.name.cmp(&other.name));
    let page = paging::page(usable, |computer| computer.name.clone(), asked.after.as_ref(), asked.before.as_ref(), count);
    let computers: Vec<Value> = page
        .items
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
    Ok(CallToolResult::structured(json!({ "computers": computers, "more_before": page.more_before, "more_after": page.more_after })))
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
        let shell: Shell = parameters(json!({"computer": "desk", "command": "ls", "channel": 0}).as_object().cloned().expect("an object")).expect("parsed");
        assert_eq!((shell.channel, shell.timeout_seconds, shell.lock_timeout_seconds), (0, None, None));
        assert!(parameters::<Shell>(json!({"computer": "desk", "command": "ls"}).as_object().cloned().expect("an object")).is_err(), "the channel is required");
        assert_eq!(within("lock_timeout_seconds", None).expect("the default"), 120);
        assert!(within("lock_timeout_seconds", Some(3601)).is_err() && within("timeout_seconds", Some(0)).is_err());
        let click: Click = parameters(json!({"computer": "desk", "x": 1, "y": 2}).as_object().cloned().expect("an object")).expect("parsed");
        assert_eq!(click.button, Button::Left);
        assert!(parameters::<Screenshot>(json!({"computer": "desk", "zoom": 2}).as_object().cloned().expect("an object")).is_err());
        let listed: ListComputers = parameters(JsonObject::new()).expect("parsed");
        assert_eq!((listed.count, listed.after, listed.before), (None, None, None));
    }

    #[test]
    fn a_command_says_how_it_ended_and_where() {
        let result = said("desk", Outcome::Shell(remote_computer_protocol::Shelled { output: String::new(), exit_code: Some(1), directory: "/home".into(), timed_out: false }));
        let text = serde_json::to_string(&result).expect("written");
        assert!(text.contains("(no output)") && text.contains("exit code 1") && text.contains("/home"), "{text}");
    }
}
