//! What Remote-Computer and the program run on a computer (the link) say to
//! each other, over the link's WebSocket: each message one JSON text frame.
//!
//! The rules:
//!
//! 1. **The link speaks first**: one [`FromLink::Hello`], saying what it is
//!    and what the computer is, on every connection.
//! 2. **The tool asks, the link answers**: each [`Request`] carries an id,
//!    the user it is for and one [`Action`]; the link answers each once, by
//!    its id ([`FromLink::Answer`]), in any order, so many may be under way
//!    at once.
//! 3. **The screen is the whole desktop**: every monitor, where it is, as
//!    one picture: the [`Desktop`]. A screenshot is it scaled to fit
//!    [`LONGEST_EDGE`] and [`MOST_PIXELS`] ([`scaled`]), and every
//!    coordinate is a pixel of a screenshot; the link maps it to the desktop
//!    ([`to_desktop`]). A zoom shows a region of the screenshot at the
//!    desktop's own resolution, and coordinates stay the screenshot's.
//! 4. **The computer's actions are Claude's computer toolset's**, by its
//!    names and parameters: [`Step`]. One [`Action::Computer`] is a list of
//!    them, run in order, one at a time; the first that fails ends it, and
//!    its answer holds an outcome for each step that ran.
//! 5. **A command carries its shell's state**: the directory it starts in
//!    and the environment it starts with, as changes from the link's own
//!    ([`Environment`]); its answer, the directory and the environment it
//!    ended with. The link keeps nothing between commands: whose shell it
//!    is, and in which channel, is the tool's.
//! 6. Keeping the connection alive is the WebSocket's own pings, not a
//!    message here.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The longest a screenshot's long edge is, in pixels: rule 3. What every
/// current Claude model takes without shrinking it.
pub const LONGEST_EDGE: u32 = 1568;

/// The most pixels a screenshot has: rule 3.
pub const MOST_PIXELS: u64 = 1_150_000;

/// The longest a `wait` or a `hold_key` is, in seconds.
pub const LONGEST_HOLD: f64 = 300.0;

/// The protocol's version, said in the hello: a link of another is refused.
pub const VERSION: u32 = 3;

/// The link a release of these tools hands out: the version of
/// `Remote-Computer-Link/Cargo.toml`, released as `link-v<it>`.
macro_rules! link {
    () => {
        "1.0.0"
    };
}

/// The link's version: [`link!`]'s.
pub const LINK: &str = link!();

/// Where the link is downloaded from: its own release, by the asset's name.
/// Never `latest`: a release of these tools names the link it was made with.
pub const DOWNLOADS: &str = concat!("https://github.com/divergenetwork/Remote-Computer/releases/download/link-v", link!());

/// The link's downloads: each system, and its asset.
pub const ASSETS: [(&str, &str); 6] = [
    ("Windows, x86-64", "diverge-remote-computer-link-windows-x86_64.zip"),
    ("Windows, ARM", "diverge-remote-computer-link-windows-aarch64.zip"),
    ("macOS, Apple silicon", "diverge-remote-computer-link-macos-aarch64.tar.gz"),
    ("macOS, Intel", "diverge-remote-computer-link-macos-x86_64.tar.gz"),
    ("Linux, x86-64", "diverge-remote-computer-link-linux-x86_64.tar.gz"),
    ("Linux, ARM", "diverge-remote-computer-link-linux-aarch64.tar.gz"),
];

/// How to set the link up, as a service that starts with the computer
/// included, on every system.
pub const SETUP: &str = "https://github.com/divergenetwork/Remote-Computer#setting-up-the-link";

/// The link's downloads, a line each: `- <system>: <address>`.
pub fn downloads() -> String {
    ASSETS.iter().map(|(system, asset)| format!("- {system}: {DOWNLOADS}/{asset}")).collect::<Vec<_>>().join("\n")
}

/// The command that starts the link, for a computer's address and key.
pub fn command(address: &str, key: &str) -> String {
    format!("diverge-remote-computer-link --url {address} --key {key}")
}

/// A size, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The desktop: the smallest rectangle holding every monitor, where its top
/// left corner is in the system's own coordinates (which may be negative,
/// for a monitor left of or above the primary), and its size. Rule 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desktop {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Desktop {
    /// Its size.
    pub fn size(&self) -> Size {
        Size { width: self.width, height: self.height }
    }
}

/// A desktop's size as its screenshots have it (rule 3): scaled down,
/// its proportions kept, until its long edge is at most [`LONGEST_EDGE`]
/// and it has at most [`MOST_PIXELS`]; a desktop within both as it is.
pub fn scaled(desktop: Size) -> Size {
    let (width, height) = (f64::from(desktop.width), f64::from(desktop.height));
    if width == 0.0 || height == 0.0 {
        return desktop;
    }
    let factor = 1f64.min(f64::from(LONGEST_EDGE) / width.max(height)).min((MOST_PIXELS as f64 / (width * height)).sqrt());
    if factor >= 1.0 {
        return desktop;
    }
    Size { width: ((width * factor).floor() as u32).max(1), height: ((height * factor).floor() as u32).max(1) }
}

/// A point of a screenshot, on the desktop, in the system's own coordinates
/// (rule 3): the middle of the desktop's pixels the screenshot's pixel
/// stands for. A point past the screenshot's edge is its edge.
pub fn to_desktop(desktop: Desktop, x: u32, y: u32) -> (i32, i32) {
    let shot = scaled(desktop.size());
    let map = |value: u32, from: u32, to: u32| -> i64 {
        if from == 0 || to == 0 {
            return 0;
        }
        let value = u64::from(value.min(from - 1));
        (((2 * value + 1) * u64::from(to)) / (2 * u64::from(from))).min(u64::from(to - 1)) as i64
    };
    ((i64::from(desktop.x) + map(x, shot.width, desktop.width)) as i32, (i64::from(desktop.y) + map(y, shot.height, desktop.height)) as i32)
}

/// A point of the desktop, in the system's own coordinates, as a pixel of a
/// screenshot: [`to_desktop`]'s other way, for `cursor_position`.
pub fn to_screenshot(desktop: Desktop, x: i32, y: i32) -> (u32, u32) {
    let shot = scaled(desktop.size());
    let map = |value: i64, from: u32, to: u32| -> u32 {
        if from == 0 || to == 0 {
            return 0;
        }
        let value = value.clamp(0, i64::from(from) - 1) as u64;
        ((value * u64::from(to)) / u64::from(from)).min(u64::from(to - 1)) as u32
    };
    (map(i64::from(x) - i64::from(desktop.x), desktop.width, shot.width), map(i64::from(y) - i64::from(desktop.y), desktop.height, shot.height))
}

/// What the link says of itself and the computer: rule 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// The protocol's version: [`VERSION`].
    pub protocol: u32,
    /// The link program's own version.
    pub link: String,
    /// `windows`, `macos` or `linux`.
    pub os: String,
    /// `x86_64` or `aarch64`.
    pub arch: String,
    /// The computer's name for itself.
    pub host: String,
    /// The desktop, where the link can see one.
    pub desktop: Option<Desktop>,
    /// How many monitors make the desktop.
    pub monitors: u32,
    /// How the link sees the screen: `windows`, `macos`, `x11`, `wayland`,
    /// `unsupported` (a Wayland desktop the link cannot work yet, whose
    /// shell still works), or `none` (a computer with no display, a
    /// server's, whose shell alone works). Absent from a link that does not
    /// say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

/// Which way to scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// A point of a screenshot: `[x, y]`.
pub type Coordinate = [u32; 2];

/// One of the computer's actions: Claude's computer toolset's, by its names
/// and parameters (rule 4). A `text` beside a click or a scroll is the
/// modifier keys held for it, such as `shift` or `ctrl+shift`; a key's
/// `text` is a key or keys joined by `+`, such as `Return`, `ctrl+s` or
/// `alt+Tab`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// The whole desktop, as an image.
    Screenshot,
    /// A region of the screenshot, `[x0, y0, x1, y1]` (its top left and
    /// bottom right corners), at the desktop's own resolution, as an image.
    Zoom { region: [u32; 4] },
    /// A left click at `coordinate`, or where the pointer is.
    LeftClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A right click at `coordinate`, or where the pointer is.
    RightClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A middle click at `coordinate`, or where the pointer is.
    MiddleClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A double click at `coordinate`, or where the pointer is.
    DoubleClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A triple click at `coordinate`, or where the pointer is.
    TripleClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The left button pressed at `start_coordinate`, the pointer moved to
    /// `coordinate`, and the button let go there.
    LeftClickDrag {
        start_coordinate: Coordinate,
        coordinate: Coordinate,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The pointer moved to `coordinate`, nothing clicked.
    MouseMove { coordinate: Coordinate },
    /// The left button pressed where the pointer is, and held.
    LeftMouseDown,
    /// The left button let go where the pointer is.
    LeftMouseUp,
    /// Where the pointer is, as a pixel of the screenshot.
    CursorPosition,
    /// The wheel turned `scroll_amount` notches toward `scroll_direction`,
    /// at `coordinate` or where the pointer is.
    Scroll {
        scroll_direction: Direction,
        scroll_amount: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coordinate: Option<Coordinate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// The text typed, as a keyboard types it, where the focus is.
    Type { text: String },
    /// A key, or keys together, pressed `repeat` times (1 when absent).
    Key {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat: Option<u32>,
    },
    /// A key, or keys together, held down for `duration` seconds.
    HoldKey { text: String, duration: f64 },
    /// Nothing, for `duration` seconds: while something loads.
    Wait { duration: f64 },
}

impl Step {
    /// How long the step itself holds the computer, in seconds: a `wait`'s
    /// or a `hold_key`'s `duration`; nothing for the rest.
    pub fn holds(&self) -> f64 {
        match self {
            Step::Wait { duration } | Step::HoldKey { duration, .. } => duration.clamp(0.0, LONGEST_HOLD),
            _ => 0.0,
        }
    }
}

/// An environment, as changes from the link's own: each variable's value,
/// or `null` for one taken away. Rule 5.
pub type Environment = BTreeMap<String, Option<String>>;

/// One thing a user asks of the computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// A command, run once: bash on Linux and macOS, PowerShell on Windows.
    /// It starts in `directory` (the user's home where absent) with
    /// `environment` (rule 5), and is killed, with all it started, past
    /// `timeout_seconds`.
    Shell {
        command: String,
        timeout_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        environment: Environment,
    },
    /// The computer's actions, in order (rule 4).
    Computer { steps: Vec<Step> },
}

/// What the tool asks of the link: rule 2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Answered by.
    pub id: u64,
    /// Who it is for, as the link shows them and keeps their shells apart.
    pub user: String,
    pub action: Action,
}

/// A shell command's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelled {
    /// What it wrote, stdout and stderr together, in order; its middle cut
    /// past a length, and said so.
    pub output: String,
    /// Its exit code; none when it was killed.
    pub exit_code: Option<i32>,
    /// The working directory after it: where it started, where it was
    /// killed.
    pub directory: String,
    /// The environment after it, as changes from the link's own (rule 5):
    /// what it started with, where it was killed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub environment: Environment,
    /// Whether it ran past its timeout, and was killed.
    pub timed_out: bool,
}

/// An image: a PNG, as base64, and its size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub png: String,
    pub size: Size,
}

/// How one step went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stepped {
    /// A screenshot or a zoom.
    Image(Shot),
    /// Done, in a few words: `OK`, or where the pointer is.
    Done(String),
    /// Not done, and why; the steps after it were not run.
    Error(String),
}

/// How an action went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Shell(Shelled),
    /// Each step that ran, in order (rule 4): every one, or up to and with
    /// the first that failed.
    Computer(Vec<Stepped>),
    /// Not done, and why.
    Error(String),
}

/// The link's answer to one request: rule 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub id: u64,
    pub outcome: Outcome,
}

/// What the link sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromLink {
    Hello(Hello),
    Answer(Answer),
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn round<T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug>(value: &T) {
        let text = serde_json::to_string(value).expect("written");
        assert_eq!(&serde_json::from_str::<T>(&text).expect("read"), value, "{text}");
    }

    #[test]
    fn every_message_reads_back_as_written() {
        round(&FromLink::Hello(Hello {
            protocol: VERSION,
            link: "1.0.0".into(),
            os: "windows".into(),
            arch: "x86_64".into(),
            host: "desk".into(),
            desktop: Some(Desktop { x: -2560, y: 0, width: 7680, height: 2880 }),
            monitors: 6,
            display: Some("wayland".into()),
        }));
        round(&Request { id: 7, user: "agent Fred".into(), action: Action::Shell { command: "ls".into(), timeout_seconds: 120, directory: Some("/home/fred".into()), environment: Environment::from([("A".into(), Some("1".into())), ("PATH_OLD".into(), None)]) } });
        round(&Request { id: 7, user: "agent Fred".into(), action: Action::Shell { command: "ls".into(), timeout_seconds: 120, directory: None, environment: Environment::new() } });
        let steps = vec![
            Step::Screenshot,
            Step::Zoom { region: [1, 2, 3, 4] },
            Step::LeftClick { coordinate: Some([1, 2]), text: Some("shift".into()) },
            Step::RightClick { coordinate: None, text: None },
            Step::MiddleClick { coordinate: None, text: None },
            Step::DoubleClick { coordinate: Some([3, 4]), text: None },
            Step::TripleClick { coordinate: Some([3, 4]), text: None },
            Step::LeftClickDrag { start_coordinate: [1, 2], coordinate: [3, 4], text: None },
            Step::MouseMove { coordinate: [5, 6] },
            Step::LeftMouseDown,
            Step::LeftMouseUp,
            Step::CursorPosition,
            Step::Scroll { scroll_direction: Direction::Down, scroll_amount: 3, coordinate: None, text: None },
            Step::Type { text: "héllo".into() },
            Step::Key { text: "ctrl+s".into(), repeat: Some(2) },
            Step::HoldKey { text: "shift".into(), duration: 1.5 },
            Step::Wait { duration: 2.0 },
        ];
        round(&Request { id: 8, user: "agent Fred".into(), action: Action::Computer { steps } });
        round(&FromLink::Answer(Answer { id: 9, outcome: Outcome::Computer(vec![Stepped::Image(Shot { png: "AA==".into(), size: Size { width: 1, height: 1 } }), Stepped::Done("OK".into()), Stepped::Error("no screen".into())]) }));
        round(&FromLink::Answer(Answer { id: 9, outcome: Outcome::Shell(Shelled { output: "x".into(), exit_code: Some(0), directory: "/".into(), environment: Environment::from([("A".into(), Some("1".into()))]), timed_out: false }) }));
    }

    #[test]
    fn a_step_is_written_as_claudes_computer_toolset_writes_it() {
        let read = |value: serde_json::Value| serde_json::from_value::<Step>(value).expect("a step");
        assert_eq!(read(json!({"action": "left_click", "coordinate": [640, 360]})), Step::LeftClick { coordinate: Some([640, 360]), text: None });
        assert_eq!(read(json!({"action": "zoom", "region": [100, 200, 400, 350]})), Step::Zoom { region: [100, 200, 400, 350] });
        assert_eq!(read(json!({"action": "scroll", "scroll_direction": "down", "scroll_amount": 5})), Step::Scroll { scroll_direction: Direction::Down, scroll_amount: 5, coordinate: None, text: None });
        assert_eq!(read(json!({"action": "key", "text": "ctrl+s"})), Step::Key { text: "ctrl+s".into(), repeat: None });
        assert!(serde_json::from_value::<Step>(json!({"action": "left_click", "x": 1})).is_err(), "a stranger is refused");
    }

    #[test]
    fn the_downloads_are_the_links_own_version() {
        let manifest = include_str!("../../Remote-Computer-Link/Cargo.toml");
        let version = manifest.lines().find_map(|line| line.strip_prefix("version = \"")).and_then(|rest| rest.strip_suffix('"')).expect("the link's version");
        assert_eq!(LINK, version, "the link handed out is the link's own version");
        assert!(DOWNLOADS.ends_with(&format!("/releases/download/link-v{version}")), "{DOWNLOADS}");
        assert_eq!(downloads().matches(DOWNLOADS).count(), ASSETS.len());
        assert_eq!(downloads().lines().count(), ASSETS.len());
    }

    /// The README's downloads are the link these tools hand out, and its
    /// setup section is where [`SETUP`] points.
    #[test]
    fn the_readme_downloads_the_link_handed_out() {
        let readme = include_str!("../../README.md");
        for (_, asset) in ASSETS {
            assert!(readme.contains(&format!("{DOWNLOADS}/{asset}")), "the README downloads {asset} of link {LINK}");
        }
        assert!(readme.contains("\n## Setting up the link\n") && SETUP.ends_with("#setting-up-the-link"));
    }

    #[test]
    fn a_desktop_is_scaled_to_the_limits() {
        // One 2560×1440 monitor: the long edge decides.
        assert_eq!(scaled(Size { width: 2560, height: 1440 }), Size { width: 1429, height: 804 });
        // Six of them, three by two: the long edge decides again.
        let six = scaled(Size { width: 7680, height: 2880 });
        assert!(six.width <= LONGEST_EDGE && u64::from(six.width) * u64::from(six.height) <= MOST_PIXELS, "{six:?}");
        // A square one: the pixels decide.
        let square = scaled(Size { width: 1500, height: 1500 });
        assert!(u64::from(square.width) * u64::from(square.height) <= MOST_PIXELS && square.width < 1500, "{square:?}");
        // A small one is as it is.
        assert_eq!(scaled(Size { width: 1024, height: 768 }), Size { width: 1024, height: 768 });
    }

    #[test]
    fn a_point_maps_to_the_desktop_and_back() {
        let desktop = Desktop { x: -2560, y: 0, width: 7680, height: 2880 };
        let shot = scaled(desktop.size());
        let (left, top) = to_desktop(desktop, 0, 0);
        assert!((-2560..-2555).contains(&left) && (0..5).contains(&top), "{left},{top}");
        let (x, y) = to_desktop(desktop, shot.width / 2, shot.height / 2);
        assert!((x - 1280).abs() <= 5 && (y - 1440).abs() <= 5, "{x},{y}");
        // A point past the edge is the edge.
        assert_eq!(to_desktop(desktop, 99_999, 99_999), to_desktop(desktop, shot.width - 1, shot.height - 1));
        let (right, bottom) = to_desktop(desktop, shot.width - 1, shot.height - 1);
        assert!(right > -2560 + 7680 - 5 && right < -2560 + 7680 && bottom > 2880 - 5 && bottom < 2880, "{right},{bottom}");
        let (back_x, back_y) = to_screenshot(desktop, x, y);
        assert!(back_x.abs_diff(shot.width / 2) <= 1 && back_y.abs_diff(shot.height / 2) <= 1);
        // A small desktop maps one to one.
        let small = Desktop { x: 0, y: 0, width: 1024, height: 768 };
        assert_eq!(to_desktop(small, 10, 20), (10, 20));
        assert_eq!(to_screenshot(small, 10, 20), (10, 20));
    }
}
