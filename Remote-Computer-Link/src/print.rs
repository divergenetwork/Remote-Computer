//! What the person at the computer sees: one line for each thing the link
//! does, as it does it.
//!
//! The rules:
//!
//! 1. **Every action is printed when it begins**, as one line: the time, the
//!    user it is for and what it does, such as
//!    `[12:03:04] agent Fred · shell #1 · ls -la`.
//! 2. **An action that fails is printed again**, with why.
//! 3. **What a user sent is printed as text, and only as text**: a control
//!    character in it, which could move the cursor or recolour the terminal,
//!    is shown as a space, and a long command is shortened to its start.
//! 4. **The key is never printed.**
//! 5. A line that cannot be written, as when the output is closed, is
//!    skipped: printing never stops the link.

use std::io::Write as _;

use remote_computer_protocol::{Action, Button, Direction};

/// The most characters of a command or a text shown on a line.
const LONGEST: usize = 160;

/// Print one line, after the time.
fn line(text: &str) {
    let time = chrono::Local::now().format("%H:%M:%S");
    let _ = writeln!(std::io::stdout().lock(), "[{time}] {text}");
}

/// Something the link says of itself, such as that it is connected.
pub fn note(text: &str) {
    line(text);
}

/// An action, as it begins: rule 1.
pub fn action(user: &str, action: &Action) {
    line(&format!("{} · {}", clean(user), described(action)));
}

/// An action that failed, and why: rule 2.
pub fn failed(user: &str, action: &Action, why: &str) {
    line(&format!("{} · {} · failed: {}", clean(user), described(action), clean(why)));
}

/// `text` with every control character a space, and shortened to
/// [`LONGEST`] characters: rule 3.
pub fn clean(text: &str) -> String {
    let mut cleaned: String = text.chars().take(LONGEST).map(|character| if character.is_control() { ' ' } else { character }).collect();
    if text.chars().nth(LONGEST).is_some() {
        cleaned.push('…');
    }
    cleaned
}

/// What an action does, in a few words.
pub fn described(action: &Action) -> String {
    match action {
        Action::Shell { channel, command, .. } => format!("shell #{channel} · {}", clean(command.trim())),
        Action::Screenshot => "screenshot".to_string(),
        Action::Click { x, y, button, count } => {
            let times = match count {
                0 | 1 => "",
                2 => "double ",
                _ => "triple ",
            };
            let which = match button {
                Button::Left => "",
                Button::Right => "right ",
                Button::Middle => "middle ",
            };
            format!("{times}{which}click {x},{y}")
        }
        Action::MoveMouse { x, y } => format!("move the mouse to {x},{y}"),
        Action::Drag { from_x, from_y, to_x, to_y } => format!("drag {from_x},{from_y} to {to_x},{to_y}"),
        Action::Scroll { x, y, direction, amount } => {
            let direction = match direction {
                Direction::Up => "up",
                Direction::Down => "down",
                Direction::Left => "left",
                Direction::Right => "right",
            };
            format!("scroll {direction} {amount} at {x},{y}")
        }
        Action::TypeText { text } => format!("type \"{}\"", clean(text)),
        Action::PressKey { keys } => format!("press {}", clean(keys)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_said_in_a_few_words() {
        assert_eq!(described(&Action::Shell { channel: 1, command: "ls -la\n".into(), timeout_seconds: 120, lock_timeout_seconds: 120 }), "shell #1 · ls -la");
        assert_eq!(described(&Action::Click { x: 640, y: 360, button: Button::Left, count: 1 }), "click 640,360");
        assert_eq!(described(&Action::Click { x: 1, y: 2, button: Button::Right, count: 2 }), "double right click 1,2");
        assert_eq!(described(&Action::Scroll { x: 5, y: 6, direction: Direction::Down, amount: 3 }), "scroll down 3 at 5,6");
        assert_eq!(described(&Action::PressKey { keys: "ctrl+c".into() }), "press ctrl+c");
    }

    #[test]
    fn what_a_user_sent_is_only_text() {
        assert_eq!(clean("a\x1b[2Jb\nc"), "a [2Jb c");
        let long = "x".repeat(LONGEST + 5);
        assert_eq!(clean(&long), format!("{}…", "x".repeat(LONGEST)));
        assert_eq!(clean(&"x".repeat(LONGEST)), "x".repeat(LONGEST));
    }
}
