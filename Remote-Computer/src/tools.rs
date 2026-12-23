//! The MCP tools: the computers a user may use, a shell, and the screen,
//! mouse and keyboard, by Claude's computer toolset's actions.
//!
//! The rules:
//!
//! 1. **A user acts only on a computer they are allowed to use**, and one
//!    they are not allowed to use is never named to them.
//! 2. **Every action carries its user** to the link, which shows it and
//!    keeps each user's shells their own.
//! 3. **Coordinates are the screenshot's**: every coordinate is a pixel of
//!    a screenshot, which is the whole desktop (every monitor) scaled to fit
//!    the protocol's limits; a zoom does not change them.
//! 4. **The desktop is one user's at a time** ([`desktop`](crate::desktop)):
//!    `use_computer` is refused to anyone but the holder of its lock, and
//!    its clock is stopped while the call is under way.
//! 5. **`use_computer` runs its actions in order**, and the first that
//!    fails stops it: the actions after it are said not to have run, in
//!    Claude's computer toolset's own words ([`NOT_RUN`]).

use std::sync::Arc;

use remote_computer_protocol::{Action, LONGEST_HOLD, Outcome, Step, Stepped, scaled};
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

/// The most text a `type` types at once, in characters.
const TEXT_MAX: usize = 10_000;

/// The most actions one `use_computer` takes.
const ACTIONS_MAX: usize = 50;

/// What an action after one that failed answers: rule 5.
pub const NOT_RUN: &str = "Not executed: an earlier computer action in this turn failed.";

/// Every tool's name, in the order they are listed.
pub const NAMES: [&str; 5] = ["list_computers", "shell", "acquire_use_computer_lock", "release_use_computer_lock", "use_computer"];

/// How long `acquire_use_computer_lock` waits when no timeout is given, in
/// seconds.
const ACQUIRE_DEFAULT: u64 = 15 * 60;

/// The longest `acquire_use_computer_lock` waits, in seconds.
const ACQUIRE_MAX: u64 = 24 * 60 * 60;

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

/// A computer's desktop to take.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Acquire {
    /// The computer, by its name.
    pub computer: String,
    /// How long to wait, in seconds, while another holds the desktop.
    /// Absent, 900 (15 minutes). At most 86400 (24 hours); 0 does not wait.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

/// A computer's desktop to give back.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Release {
    /// The computer, by its name.
    pub computer: String,
}

/// Actions on a computer's screen, mouse and keyboard.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseComputer {
    /// The computer, by its name.
    pub computer: String,
    /// The actions, 1 to 50, run in order; the first that fails stops the
    /// rest. Each is Claude's computer toolset's, by its name in `action`
    /// and its parameters beside it, such as `{"action": "left_click",
    /// "coordinate": [640, 360]}`. Coordinates are pixels of the screenshot.
    pub actions: Vec<Step>,
}

/// Every tool, as `tools/list` states them.
pub fn all() -> Vec<Tool> {
    vec![
        tool::<ListComputers>("list_computers", "The computers you may use, by name: each one's name, whether it is online now, its operating system, the size of its screenshots, and who holds its `use_computer_lock`, if anyone: whether it is you, whether they are working the desktop now, and how many seconds their lock lasts yet. A page at a time: `more_before` and `more_after` say whether there are more, which `before` and `after` reach."),
        tool::<Shell>("shell", "Run one command on a computer: bash on Linux and macOS, PowerShell on Windows. Answers what it wrote (stdout and stderr together, its middle cut past 30000 characters), its exit code and the working directory after it. `cd` and exported variables carry over to your next command in the same channel, and your channels are yours alone."),
        tool::<Acquire>(
            "acquire_use_computer_lock",
            "Take a computer's desktop: its screen, mouse and keyboard are one user's at a time, and `use_computer` works only for the one holding its lock. Waits up to `timeout_seconds` while another holds it, then fails, saying who holds it and for how long yet. The lock lasts 10 minutes, and each `use_computer` call starts that again from the top once it ends. Acquiring a lock you hold refreshes it.",
        ),
        tool::<Release>("release_use_computer_lock", "Give a computer's desktop back, for the next user waiting for it."),
        tool::<UseComputer>(
            "use_computer",
            "Work a computer's screen, mouse and keyboard, holding its desktop's lock (`acquire_use_computer_lock`): a list of actions, run in order, as Claude's computer toolset has them. `screenshot` shows the whole desktop, every monitor, as one image; every coordinate is a pixel of it. `zoom` shows a region of it, `[x0, y0, x1, y1]`, at full resolution, to read what is small; coordinates stay the screenshot's. Then `left_click`, `right_click`, `middle_click`, `double_click`, `triple_click`, `left_click_drag`, `mouse_move`, `left_mouse_down`, `left_mouse_up`, `cursor_position`, `scroll`, `type`, `key`, `hold_key` and `wait`. End with a `screenshot` to see what happened. The first action that fails stops the rest.",
        ),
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
            return run(state, user, shell, timeout_seconds, lock_timeout_seconds).await;
        }
        "acquire_use_computer_lock" => {
            let acquire: Acquire = parameters(arguments)?;
            let wait = acquire.timeout_seconds.unwrap_or(ACQUIRE_DEFAULT);
            if wait > ACQUIRE_MAX {
                return Err(Failure::Parameters(format!("`timeout_seconds` is from 0 to {ACQUIRE_MAX}, and {wait} is not")));
            }
            let pool = state.store.pool(&state.client).await?;
            let id = usable(state, pool, user, &acquire.computer).await?;
            state.desktops.acquire(id, &acquire.computer, user, std::time::Duration::from_secs(wait)).await?;
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "You hold the desktop of {:?}. It lasts 10 minutes, and each `use_computer` starts that again once it ends; `release_use_computer_lock` gives it back.",
                acquire.computer
            ))]));
        }
        "release_use_computer_lock" => {
            let release: Release = parameters(arguments)?;
            let pool = state.store.pool(&state.client).await?;
            let id = usable(state, pool, user, &release.computer).await?;
            state.desktops.release(id, &release.computer, user)?;
            return Ok(CallToolResult::success(vec![ContentBlock::text(format!("You gave the desktop of {:?} back.", release.computer))]));
        }
        "use_computer" => {
            let using: UseComputer = parameters(arguments)?;
            checked(&using.actions)?;
            (using.computer, Action::Computer { steps: using.actions })
        }
        _ => return Err(Failure::Parameters(format!("no tool named {name}"))),
    };
    let pool = state.store.pool(&state.client).await?;
    let id = usable(state, pool, user, &computer).await?;
    let asked = match &action {
        Action::Computer { steps } => steps.iter().map(|step| serde_json::to_value(step).ok().and_then(|value| value.get("action").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()).collect(),
        Action::Shell { .. } => Vec::new(),
    };
    // Rule 4: the lock's clock is stopped until the answer is in.
    let _using = match &action {
        Action::Computer { .. } => Some(state.desktops.begin(id, &computer, user)?),
        Action::Shell { .. } => None,
    };
    let outcome = state.links.ask(id, &computer, user.named(), action).await?;
    Ok(said(&computer, &asked, outcome))
}

/// `shell`: the channel's turn (rule 3 of [`channels`](crate::channels)),
/// its directory and environment sent with the command, and what the command
/// ended with kept for the channel's next.
async fn run(state: &State, user: &User, shell: Shell, timeout_seconds: u64, lock_timeout_seconds: u64) -> Result<CallToolResult, Failure> {
    let pool = state.store.pool(&state.client).await?;
    let id = usable(state, pool, user, &shell.computer).await?;
    let _turn = state.channels.turn(id, user, shell.channel, std::time::Duration::from_secs(lock_timeout_seconds)).await?;
    let (directory, environment) = store::channel(pool, id, user, shell.channel).await?;
    let action = Action::Shell { command: shell.command, timeout_seconds, directory, environment };
    let outcome = state.links.ask(id, &shell.computer, user.named(), action).await?;
    if let Outcome::Shell(shelled) = &outcome
        && !shelled.timed_out
    {
        store::keep_channel(pool, id, user, shell.channel, &shelled.directory, &shelled.environment).await?;
    }
    Ok(said(&shell.computer, &[], outcome))
}

/// The actions, checked before any is sent: their count, and each one's
/// numbers and text.
fn checked(steps: &[Step]) -> Result<(), Failure> {
    if !(1..=ACTIONS_MAX).contains(&steps.len()) {
        return Err(Failure::Parameters(format!("`actions` holds 1 to {ACTIONS_MAX} actions")));
    }
    for (index, step) in steps.iter().enumerate() {
        let wrong = |why: String| Failure::Parameters(format!("action {} is wrong: {why}", index + 1));
        match step {
            Step::Zoom { region: [x0, y0, x1, y1] } if x0 >= x1 || y0 >= y1 => return Err(wrong("a zoom's `region` is `[x0, y0, x1, y1]`, its top left corner before its bottom right".to_string())),
            Step::Scroll { scroll_amount, .. } if !(1..=100).contains(scroll_amount) => return Err(wrong("`scroll_amount` is 1 to 100".to_string())),
            Step::Type { text } if !(1..=TEXT_MAX).contains(&text.chars().count()) => return Err(wrong(format!("`text` is 1 to {TEXT_MAX} characters"))),
            Step::Key { text, repeat } => {
                if text.trim().is_empty() {
                    return Err(wrong("`text` names a key".to_string()));
                }
                if repeat.is_some_and(|repeat| !(1..=100).contains(&repeat)) {
                    return Err(wrong("`repeat` is 1 to 100".to_string()));
                }
            }
            Step::HoldKey { text, duration } => {
                if text.trim().is_empty() {
                    return Err(wrong("`text` names a key".to_string()));
                }
                if !(0.0..=LONGEST_HOLD).contains(duration) {
                    return Err(wrong(format!("`duration` is 0 to {LONGEST_HOLD} seconds")));
                }
            }
            Step::Wait { duration } if !(0.0..=LONGEST_HOLD).contains(duration) => return Err(wrong(format!("`duration` is 0 to {LONGEST_HOLD} seconds"))),
            _ => {}
        }
    }
    Ok(())
}

/// The id of the computer named `name`, if `user` may use it (rule 1);
/// else refused, in the same words whether or not there is one.
async fn usable(state: &State, pool: &sqlx::PgPool, user: &User, name: &str) -> Result<i64, Failure> {
    let refusal = || refused!("there is no computer {name:?} you may use; `list_computers` says which you may");
    let Some(found) = store::named_computer(pool, name).await? else {
        return Err(refusal());
    };
    let rules = store::rules_of(pool, found.id).await?;
    let tags = if rules::needs_tags(&rules, user) { state.civilization.tags(&state.client, user).await? } else { Vec::new() };
    if rules::may(&rules, user, &tags) { Ok(found.id) } else { Err(refusal()) }
}

/// `list_computers`: rule 1.
async fn list_computers(state: &State, user: &User, asked: ListComputers) -> Result<CallToolResult, Failure> {
    let count = paging::count(asked.count)?;
    let pool = state.store.pool(&state.client).await?;
    let mut rules = store::rules(pool).await?;
    let tags = if rules.values().any(|rules| rules::needs_tags(rules, user)) { state.civilization.tags(&state.client, user).await? } else { Vec::new() };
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
            let mut listed = json!({ "name": computer.name, "online": open.is_some(), "use_computer_lock": state.desktops.listed(computer.id, Some(user)) });
            if let Some(hello) = hello {
                listed["os"] = json!(hello.os);
                listed["host"] = json!(hello.host);
                listed["monitors"] = json!(hello.monitors);
                if let Some(display) = hello.display {
                    listed["display"] = json!(display);
                }
                if let Some(desktop) = hello.desktop {
                    listed["screenshot_size"] = json!(scaled(desktop.size()));
                }
            }
            listed
        })
        .collect();
    Ok(CallToolResult::structured(json!({ "computers": computers, "more_before": page.more_before, "more_after": page.more_after })))
}

/// What the link answered, as the tool's result. `asked` names each action
/// of a `use_computer`, in order.
fn said(computer: &str, asked: &[String], outcome: Outcome) -> CallToolResult {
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
        Outcome::Computer(stepped) => {
            let mut content = Vec::new();
            let mut failed = false;
            for (index, action) in asked.iter().enumerate() {
                let number = index + 1;
                match stepped.get(index) {
                    Some(Stepped::Image(shot)) if action == "zoom" => {
                        content.push(ContentBlock::text(format!("{number}. zoom: {}×{} pixels of {computer:?}'s desktop; coordinates are still the screenshot's", shot.size.width, shot.size.height)));
                        content.push(ContentBlock::image(shot.png.clone(), "image/png"));
                    }
                    Some(Stepped::Image(shot)) => {
                        content.push(ContentBlock::text(format!("{number}. {action}: {computer:?}'s desktop, {}×{} pixels; every coordinate is a pixel of this image", shot.size.width, shot.size.height)));
                        content.push(ContentBlock::image(shot.png.clone(), "image/png"));
                    }
                    Some(Stepped::Done(done)) => content.push(ContentBlock::text(format!("{number}. {action}: {done}"))),
                    Some(Stepped::Error(error)) => {
                        failed = true;
                        content.push(ContentBlock::text(format!("{number}. {action}: {error}")));
                    }
                    None => {
                        failed = true;
                        content.push(ContentBlock::text(format!("{number}. {action}: {NOT_RUN}")));
                    }
                }
            }
            if failed { CallToolResult::error(content) } else { CallToolResult::success(content) }
        }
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
        let using: UseComputer = parameters(json!({"computer": "desk", "actions": [{"action": "left_click", "coordinate": [1, 2]}, {"action": "screenshot"}]}).as_object().cloned().expect("an object")).expect("parsed");
        assert_eq!(using.actions.len(), 2);
        assert!(parameters::<UseComputer>(json!({"computer": "desk", "actions": [], "zoom": 2}).as_object().cloned().expect("an object")).is_err());
        let listed: ListComputers = parameters(JsonObject::new()).expect("parsed");
        assert_eq!((listed.count, listed.after, listed.before), (None, None, None));
    }

    #[test]
    fn a_command_says_how_it_ended_and_where() {
        let result = said("desk", &[], Outcome::Shell(remote_computer_protocol::Shelled { output: String::new(), exit_code: Some(1), directory: "/home".into(), environment: Default::default(), timed_out: false }));
        let text = serde_json::to_string(&result).expect("written");
        assert!(text.contains("(no output)") && text.contains("exit code 1") && text.contains("/home"), "{text}");
    }

    #[test]
    fn actions_are_checked_before_any_is_sent() {
        assert!(checked(&[]).is_err());
        assert!(checked(&vec![Step::Screenshot; ACTIONS_MAX + 1]).is_err());
        assert!(checked(&[Step::Zoom { region: [10, 10, 5, 20] }]).is_err());
        assert!(checked(&[Step::Wait { duration: 301.0 }]).is_err());
        assert!(checked(&[Step::Key { text: "Return".into(), repeat: Some(0) }]).is_err());
        assert!(checked(&[Step::Type { text: String::new() }]).is_err());
        assert!(checked(&[Step::Zoom { region: [0, 0, 10, 10] }, Step::Key { text: "ctrl+s".into(), repeat: None }, Step::Wait { duration: 1.5 }]).is_ok());
    }

    #[test]
    fn the_actions_after_a_failure_are_said_not_to_have_run() {
        let asked = ["left_click".to_string(), "type".to_string(), "screenshot".to_string()];
        let result = said("desk", &asked, Outcome::Computer(vec![Stepped::Done("OK".into()), Stepped::Error("no such key".into())]));
        let text = serde_json::to_string(&result).expect("written");
        assert!(text.contains("1. left_click: OK") && text.contains("2. type: no such key") && text.contains(&format!("3. screenshot: {NOT_RUN}")), "{text}");
        assert_eq!(result.is_error, Some(true));
    }
}
