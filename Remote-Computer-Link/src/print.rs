//! What the person at the computer sees: one line for each thing the link
//! does, as it does it.
//!
//! The rules:
//!
//! 1. **Every shell command and every step is printed when it begins**, as
//!    one line: the time, the user it is for and what it does, such as
//!    `[12:03:04] agent Fred · shell #1 · ls -la` or
//!    `[12:03:05] agent Fred · left_click 640,360`.
//! 2. **One that fails is printed again**, with why.
//! 3. **What a user sent is printed as text, and only as text**: a control
//!    character in it, which could move the cursor or recolour the terminal,
//!    is shown as a space, and a long command is shortened to its start.
//! 4. **The key is never printed.**
//! 5. A line that cannot be written, as when the output is closed, is
//!    skipped: printing never stops the link.

use std::io::Write as _;

use remote_computer_protocol::{Coordinate, Direction, Step};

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

/// A shell command, as it begins: rule 1.
pub fn shell(user: &str, channel: u16, command: &str) {
    line(&format!("{} · shell #{channel} · {}", clean(user), clean(command.trim())));
}

/// A shell command that could not be run, and why: rule 2.
pub fn shell_failed(user: &str, channel: u16, why: &str) {
    line(&format!("{} · shell #{channel} · failed: {}", clean(user), clean(why)));
}

/// A step of the computer's, as it begins: rule 1.
pub fn step(user: &str, step: &Step) {
    line(&format!("{} · {}", clean(user), described(step)));
}

/// A step that failed, and why: rule 2.
pub fn step_failed(user: &str, step: &Step, why: &str) {
    line(&format!("{} · {} · failed: {}", clean(user), described(step), clean(why)));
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

/// Where a step acts: ` 640,360`, or nothing for where the pointer is.
fn at(coordinate: &Option<Coordinate>) -> String {
    coordinate.map_or_else(String::new, |[x, y]| format!(" {x},{y}"))
}

/// The keys held for a click or a scroll: ` with shift`, or nothing.
fn holding(text: &Option<String>) -> String {
    text.as_deref().map(str::trim).filter(|text| !text.is_empty()).map_or_else(String::new, |text| format!(" with {}", clean(text)))
}

/// What a step does, in a few words, by its name in Claude's computer
/// toolset.
pub fn described(step: &Step) -> String {
    match step {
        Step::Screenshot => "screenshot".to_string(),
        Step::Zoom { region: [x0, y0, x1, y1] } => format!("zoom {x0},{y0} to {x1},{y1}"),
        Step::LeftClick { coordinate, text } => format!("left_click{}{}", at(coordinate), holding(text)),
        Step::RightClick { coordinate, text } => format!("right_click{}{}", at(coordinate), holding(text)),
        Step::MiddleClick { coordinate, text } => format!("middle_click{}{}", at(coordinate), holding(text)),
        Step::DoubleClick { coordinate, text } => format!("double_click{}{}", at(coordinate), holding(text)),
        Step::TripleClick { coordinate, text } => format!("triple_click{}{}", at(coordinate), holding(text)),
        Step::LeftClickDrag { start_coordinate: [x0, y0], coordinate: [x1, y1], text } => format!("left_click_drag {x0},{y0} to {x1},{y1}{}", holding(text)),
        Step::MouseMove { coordinate: [x, y] } => format!("mouse_move {x},{y}"),
        Step::LeftMouseDown => "left_mouse_down".to_string(),
        Step::LeftMouseUp => "left_mouse_up".to_string(),
        Step::CursorPosition => "cursor_position".to_string(),
        Step::Scroll { scroll_direction, scroll_amount, coordinate, text } => {
            let direction = match scroll_direction {
                Direction::Up => "up",
                Direction::Down => "down",
                Direction::Left => "left",
                Direction::Right => "right",
            };
            format!("scroll {direction} {scroll_amount}{}{}", coordinate.map_or_else(String::new, |[x, y]| format!(" at {x},{y}")), holding(text))
        }
        Step::Type { text } => format!("type \"{}\"", clean(text)),
        Step::Key { text, repeat } => match repeat {
            Some(times) if *times > 1 => format!("key {} ×{times}", clean(text)),
            _ => format!("key {}", clean(text)),
        },
        Step::HoldKey { text, duration } => format!("hold_key {} {duration}s", clean(text)),
        Step::Wait { duration } => format!("wait {duration}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_said_in_a_few_words() {
        assert_eq!(described(&Step::LeftClick { coordinate: Some([640, 360]), text: None }), "left_click 640,360");
        assert_eq!(described(&Step::RightClick { coordinate: None, text: Some("shift".into()) }), "right_click with shift");
        assert_eq!(described(&Step::Scroll { scroll_direction: Direction::Down, scroll_amount: 3, coordinate: Some([5, 6]), text: None }), "scroll down 3 at 5,6");
        assert_eq!(described(&Step::Key { text: "ctrl+s".into(), repeat: Some(2) }), "key ctrl+s ×2");
        assert_eq!(described(&Step::Type { text: "a
b".into() }), "type \"a b\"");
        assert_eq!(described(&Step::Wait { duration: 1.5 }), "wait 1.5s");
    }

    #[test]
    fn what_a_user_sent_is_only_text() {
        assert_eq!(clean("a\x1b[2Jb\nc"), "a [2Jb c");
        let long = "x".repeat(LONGEST + 5);
        assert_eq!(clean(&long), format!("{}…", "x".repeat(LONGEST)));
        assert_eq!(clean(&"x".repeat(LONGEST)), "x".repeat(LONGEST));
    }
}
