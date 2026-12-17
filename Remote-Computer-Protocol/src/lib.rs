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
//! 3. **Coordinates are the screenshot's**: every `x` and `y` is a pixel of
//!    the screenshot the link takes ([`scaled`]), which is the screen scaled
//!    to at most [`WIDEST`] pixels wide; the link maps them to the screen.
//!    No state is kept between a screenshot and an action.
//! 4. **Each user's shell is their own**: a shell's channel is the user's,
//!    and the same channel of two users is two shells.
//! 5. Keeping the connection alive is the WebSocket's own pings, not a
//!    message here.

use serde::{Deserialize, Serialize};

/// The widest a screenshot is, in pixels: rule 3.
pub const WIDEST: u32 = 1280;

/// The protocol's version, said in the hello: a link of another is refused.
pub const VERSION: u32 = 1;

/// A size, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// A screen's size as its screenshots have it (rule 3): scaled to at most
/// [`WIDEST`] wide, its proportions kept; a narrower screen as it is.
pub fn scaled(screen: Size) -> Size {
    if screen.width <= WIDEST || screen.width == 0 {
        return screen;
    }
    let height = (u64::from(screen.height) * u64::from(WIDEST)).div_ceil(u64::from(screen.width));
    Size { width: WIDEST, height: height as u32 }
}

/// A point of a screenshot, on the screen it was taken of (rule 3).
pub fn to_screen(screen: Size, x: u32, y: u32) -> (u32, u32) {
    let shot = scaled(screen);
    if shot == screen || shot.width == 0 || shot.height == 0 {
        return (x.min(screen.width.saturating_sub(1)), y.min(screen.height.saturating_sub(1)));
    }
    let map = |value: u32, from: u32, to: u32| ((u64::from(value) * u64::from(to)) / u64::from(from)).min(u64::from(to.saturating_sub(1))) as u32;
    (map(x, shot.width, screen.width), map(y, shot.height, screen.height))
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
    /// The primary screen's size, where the link can see one.
    pub screen: Option<Size>,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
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

/// One thing a user asks of the computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// A command, in the user's channel (rule 4): bash on Linux and macOS,
    /// PowerShell on Windows. It waits for its channel at most
    /// `lock_timeout_seconds`, and is not run past that.
    Shell { channel: u16, command: String, timeout_seconds: u64, lock_timeout_seconds: u64 },
    /// The primary screen, scaled (rule 3).
    Screenshot,
    /// A click at a point, `count` times in a row.
    Click { x: u32, y: u32, button: Button, count: u8 },
    /// The pointer moved to a point.
    MoveMouse { x: u32, y: u32 },
    /// The left button held from one point to another.
    Drag { from_x: u32, from_y: u32, to_x: u32, to_y: u32 },
    /// The wheel turned at a point.
    Scroll { x: u32, y: u32, direction: Direction, amount: u32 },
    /// Text typed, as a keyboard types it.
    TypeText { text: String },
    /// Keys pressed together, such as `ctrl+c`, `enter` or `alt+tab`.
    PressKey { keys: String },
}

/// What the tool asks of the link: rule 2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The channel's working directory after it.
    pub directory: String,
    /// Whether it ran past its timeout, and was killed.
    pub timed_out: bool,
}

/// A screenshot: a PNG, as base64, and its size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub png: String,
    pub size: Size,
}

/// How an action went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Shell(Shelled),
    Screenshot(Shot),
    /// Done, in a sentence.
    Done(String),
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
        round(&FromLink::Hello(Hello { protocol: VERSION, link: "1.0.0".into(), os: "windows".into(), arch: "x86_64".into(), host: "desk".into(), screen: Some(Size { width: 2560, height: 1440 }) }));
        for action in [
            Action::Shell { channel: 1, command: "ls".into(), timeout_seconds: 120, lock_timeout_seconds: 120 },
            Action::Screenshot,
            Action::Click { x: 1, y: 2, button: Button::Right, count: 2 },
            Action::MoveMouse { x: 3, y: 4 },
            Action::Drag { from_x: 1, from_y: 2, to_x: 3, to_y: 4 },
            Action::Scroll { x: 5, y: 6, direction: Direction::Down, amount: 3 },
            Action::TypeText { text: "héllo".into() },
            Action::PressKey { keys: "ctrl+c".into() },
        ] {
            round(&Request { id: 7, user: "agent Fred".into(), action });
        }
        for outcome in [
            Outcome::Shell(Shelled { output: "x".into(), exit_code: Some(0), directory: "/".into(), timed_out: false }),
            Outcome::Screenshot(Shot { png: "AA==".into(), size: Size { width: 1, height: 1 } }),
            Outcome::Done("clicked".into()),
            Outcome::Error("no screen".into()),
        ] {
            round(&FromLink::Answer(Answer { id: 9, outcome }));
        }
    }

    #[test]
    fn the_wire_names_are_plain() {
        let request = Request { id: 1, user: "u".into(), action: Action::Click { x: 1, y: 2, button: Button::Left, count: 1 } };
        assert_eq!(serde_json::to_value(&request).expect("written"), json!({ "id": 1, "user": "u", "action": { "action": "click", "x": 1, "y": 2, "button": "left", "count": 1 } }));
        assert_eq!(serde_json::to_value(FromLink::Answer(Answer { id: 1, outcome: Outcome::Done("ok".into()) })).expect("written"), json!({ "type": "answer", "id": 1, "outcome": { "done": "ok" } }));
    }

    #[test]
    fn a_wide_screen_is_scaled_and_its_points_mapped_back() {
        let screen = Size { width: 2560, height: 1440 };
        assert_eq!(scaled(screen), Size { width: 1280, height: 720 });
        assert_eq!(to_screen(screen, 640, 360), (1280, 720));
        assert_eq!(to_screen(screen, 1279, 719), (2558, 1438));
        // A point past the edge is the edge.
        assert_eq!(to_screen(screen, 5000, 5000), (2559, 1439));
    }

    #[test]
    fn a_narrow_screen_is_as_it_is() {
        let screen = Size { width: 1024, height: 768 };
        assert_eq!(scaled(screen), screen);
        assert_eq!(to_screen(screen, 10, 20), (10, 20));
    }
}
