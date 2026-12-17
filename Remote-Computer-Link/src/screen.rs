//! The screen: screenshots of it, and the mouse and keyboard on it.
//!
//! The rules:
//!
//! 1. **One thing at a time on the screen**: every screenshot and every input
//!    is done by the one desk ([`Desk::serve`]), in the order asked, on the
//!    program's main thread, where macOS wants its keyboard and display
//!    calls made. Shell commands run beside them.
//! 2. **The screen is the primary monitor, measured in the pointer's units**
//!    ([`Desk::screen`]): its size is what the hello says and what every
//!    point is mapped onto, by [`to_screen`] (the protocol's rule 3).
//!    - **Windows**: the link makes itself per-monitor DPI aware before
//!      anything else ([`crate::main`]), so the pointer is moved in physical
//!      pixels, and the monitor's size (`dmPelsWidth`) and its capture are
//!      physical pixels too. With display scaling at 150%, a 2560-wide
//!      screen is 2560, not 1707.
//!    - **macOS**: the pointer is moved in points, and the monitor's size
//!      (`CGDisplayBounds`) is in points; its capture is in pixels, twice as
//!      wide on a Retina display. The capture is scaled to the points' size
//!      (or less), so a point of the screenshot is a point of the screen.
//!    - **Linux (X11)**: pixels throughout. The pointer's coordinates are of
//!      the whole X screen, so the primary monitor's position is added.
//!
//!    The screenshot is always the capture resized to [`scaled`] of that
//!    size, whatever the capture's own size, so the two agree however a
//!    platform counts.
//! 3. **A screenshot is a PNG**, its alpha dropped, scaled with a triangle
//!    filter, in base64.
//! 4. **The mouse goes where it acts**: a click, a scroll and a drag first
//!    move the pointer to their point. A click is 1 to 3 clicks in a row; a
//!    scroll of 0 notches is 3.
//! 5. **Keys pressed together** ([`parse`]): modifiers are pressed in order,
//!    the key is clicked, and the modifiers are released in reverse, even
//!    where a press failed.
//! 6. **A failure is an answer, never a crash**: an error of the system's is
//!    [`Outcome::Error`], and a panic in a platform library is caught, and
//!    answered as one.

use std::io::Cursor;
use std::panic::AssertUnwindSafe;
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine as _;
use enigo::{Axis, Coordinate, Direction as Press, Enigo, Key, Keyboard as _, Mouse as _, Settings};
use remote_computer_protocol::{Action, Button, Direction, Outcome, Shot, Size, scaled, to_screen};
use tokio::sync::oneshot;

/// The notches a scroll of no amount turns: rule 4.
const NOTCHES: u32 = 3;

/// How many steps a drag moves in, between its two points.
const STEPS: u32 = 12;

/// What the desk is asked.
enum Job {
    /// The screen's size, where there is one.
    Size(oneshot::Sender<Option<Size>>),
    /// An action of the screen's, and its answer.
    Act(Action, oneshot::Sender<Outcome>),
}

/// The way to the desk, for the tasks that ask it something.
#[derive(Clone)]
pub struct Screen {
    jobs: mpsc::Sender<Job>,
}

/// What does the screen's actions, one at a time: rule 1.
pub struct Desk {
    jobs: mpsc::Receiver<Job>,
    /// The input device, made at the first input and made again after a
    /// failure.
    enigo: Option<Enigo>,
}

/// The screen, and the desk that serves it.
pub fn desk() -> (Screen, Desk) {
    let (jobs, asked) = mpsc::channel();
    (Screen { jobs }, Desk { jobs: asked, enigo: None })
}

impl Screen {
    /// The primary screen's size, in the pointer's units (rule 2); `None`
    /// where there is no screen to see.
    pub async fn size(&self) -> Option<Size> {
        let (answer, answered) = oneshot::channel();
        self.jobs.send(Job::Size(answer)).ok()?;
        answered.await.ok().flatten()
    }

    /// Do a screenshot or an input, and answer how it went.
    pub async fn act(&self, action: Action) -> Outcome {
        let (answer, answered) = oneshot::channel();
        if self.jobs.send(Job::Act(action, answer)).is_err() {
            return Outcome::Error("The screen is not being served, so nothing was done.".to_string());
        }
        answered.await.unwrap_or_else(|_| Outcome::Error("The screen stopped before it answered.".to_string()))
    }
}

impl Desk {
    /// Serve every job, in order, until no [`Screen`] is left.
    pub fn serve(mut self) {
        while let Ok(job) = self.jobs.recv() {
            match job {
                Job::Size(answer) => {
                    let size = std::panic::catch_unwind(AssertUnwindSafe(|| self.screen().ok().map(|screen| screen.size))).ok().flatten();
                    let _ = answer.send(size);
                }
                Job::Act(action, answer) => {
                    let outcome = match std::panic::catch_unwind(AssertUnwindSafe(|| self.act(action))) {
                        Ok(Ok(outcome)) => outcome,
                        Ok(Err(why)) => {
                            // An input device that failed may be one that
                            // went away: the next input makes it again.
                            self.enigo = None;
                            Outcome::Error(why)
                        }
                        Err(_) => {
                            self.enigo = None;
                            Outcome::Error("The screen's library failed while doing it, so it may be partly done.".to_string())
                        }
                    };
                    let _ = answer.send(outcome);
                }
            }
        }
    }

    /// The input device.
    fn enigo(&mut self) -> Result<&mut Enigo, String> {
        if self.enigo.is_none() {
            let enigo = Enigo::new(&Settings::default()).map_err(|error| format!("The mouse and keyboard could not be reached: {error}."))?;
            self.enigo = Some(enigo);
        }
        self.enigo.as_mut().ok_or_else(|| "The mouse and keyboard could not be reached.".to_string())
    }

    /// The primary screen: where it is and its size, in the pointer's units
    /// (rule 2). From the primary monitor; where none can be read, the
    /// pointer's own main display, at the origin.
    fn screen(&mut self) -> Result<Place, String> {
        match primary() {
            Ok(monitor) => {
                let (x, y) = (monitor.x().unwrap_or(0), monitor.y().unwrap_or(0));
                let size = Size { width: monitor.width().map_err(|error| format!("The screen's width could not be read: {error}."))?, height: monitor.height().map_err(|error| format!("The screen's height could not be read: {error}."))? };
                if size.width > 0 && size.height > 0 {
                    return Ok(Place { x, y, size });
                }
                self.main_display()
            }
            Err(why) => self.main_display().map_err(|_| why),
        }
    }

    /// The pointer's main display, at the origin.
    fn main_display(&mut self) -> Result<Place, String> {
        let (width, height) = self.enigo()?.main_display().map_err(|error| format!("The screen's size could not be read: {error}."))?;
        let (width, height) = (u32::try_from(width).unwrap_or(0), u32::try_from(height).unwrap_or(0));
        if width == 0 || height == 0 {
            return Err("There is no screen to see.".to_string());
        }
        Ok(Place { x: 0, y: 0, size: Size { width, height } })
    }

    /// A point of a screenshot, where the pointer goes for it.
    fn point(&mut self, x: u32, y: u32) -> Result<(i32, i32), String> {
        let place = self.screen()?;
        let (x, y) = to_screen(place.size, x, y);
        Ok((place.x.saturating_add(i32::try_from(x).unwrap_or(i32::MAX)), place.y.saturating_add(i32::try_from(y).unwrap_or(i32::MAX))))
    }

    /// The pointer moved to a point of a screenshot.
    fn move_to(&mut self, x: u32, y: u32) -> Result<(), String> {
        let (x, y) = self.point(x, y)?;
        self.enigo()?.move_mouse(x, y, Coordinate::Abs).map_err(|error| format!("The pointer could not be moved: {error}."))
    }

    /// Do one action, and answer it: an error of the system's is `Err`.
    fn act(&mut self, action: Action) -> Result<Outcome, String> {
        match action {
            Action::Shell { .. } => Ok(Outcome::Error("A shell command is not the screen's.".to_string())),
            Action::Screenshot => self.screenshot().map(Outcome::Screenshot),
            Action::Click { x, y, button, count } => {
                let count = count.clamp(1, 3);
                self.move_to(x, y)?;
                // A moment for the pointer to be seen there, as a hand's
                // would be, before the click.
                std::thread::sleep(Duration::from_millis(30));
                let which = match button {
                    Button::Left => enigo::Button::Left,
                    Button::Right => enigo::Button::Right,
                    Button::Middle => enigo::Button::Middle,
                };
                for _ in 0..count {
                    self.enigo()?.button(which, Press::Click).map_err(failed("The click could not be made"))?;
                }
                let times = ["", "clicked", "double-clicked", "triple-clicked"][usize::from(count)];
                let which = match button {
                    Button::Left => "",
                    Button::Right => " with the right button",
                    Button::Middle => " with the middle button",
                };
                Ok(Outcome::Done(format!("{times} at {x},{y}{which}")))
            }
            Action::MoveMouse { x, y } => {
                self.move_to(x, y)?;
                Ok(Outcome::Done(format!("moved the pointer to {x},{y}")))
            }
            Action::Drag { from_x, from_y, to_x, to_y } => {
                let (from, to) = (self.point(from_x, from_y)?, self.point(to_x, to_y)?);
                let enigo = self.enigo()?;
                enigo.move_mouse(from.0, from.1, Coordinate::Abs).map_err(failed("The pointer could not be moved"))?;
                std::thread::sleep(Duration::from_millis(30));
                enigo.button(enigo::Button::Left, Press::Press).map_err(failed("The button could not be pressed"))?;
                let mut moved = Ok(());
                for step in 1..=STEPS {
                    let between = |from: i32, to: i32| from + ((i64::from(to) - i64::from(from)) * i64::from(step) / i64::from(STEPS)) as i32;
                    std::thread::sleep(Duration::from_millis(15));
                    moved = enigo.move_mouse(between(from.0, to.0), between(from.1, to.1), Coordinate::Abs);
                    if moved.is_err() {
                        break;
                    }
                }
                // The button is let go wherever the pointer is, so it is not
                // left held.
                let released = enigo.button(enigo::Button::Left, Press::Release);
                moved.map_err(failed("The pointer could not be moved while dragging"))?;
                released.map_err(failed("The button could not be let go"))?;
                Ok(Outcome::Done(format!("dragged from {from_x},{from_y} to {to_x},{to_y}")))
            }
            Action::Scroll { x, y, direction, amount } => {
                let notches = if amount == 0 { NOTCHES } else { amount };
                self.move_to(x, y)?;
                let length = i32::try_from(notches).unwrap_or(i32::MAX);
                let (length, axis, said) = match direction {
                    Direction::Up => (-length, Axis::Vertical, "up"),
                    Direction::Down => (length, Axis::Vertical, "down"),
                    Direction::Left => (-length, Axis::Horizontal, "left"),
                    Direction::Right => (length, Axis::Horizontal, "right"),
                };
                self.enigo()?.scroll(length, axis).map_err(failed("The wheel could not be turned"))?;
                Ok(Outcome::Done(format!("scrolled {said} {notches} notches at {x},{y}")))
            }
            Action::TypeText { text } => {
                if text.is_empty() {
                    return Ok(Outcome::Error("The text is empty, so nothing was typed.".to_string()));
                }
                self.enigo()?.text(&text).map_err(failed("The text could not be typed"))?;
                Ok(Outcome::Done(format!("typed {} characters", text.chars().count())))
            }
            Action::PressKey { keys } => {
                let (modifiers, key) = match parse(&keys) {
                    Ok(parsed) => parsed,
                    Err(why) => return Ok(Outcome::Error(why)),
                };
                let enigo = self.enigo()?;
                let mut pressed = Vec::new();
                let mut result = Ok(());
                for modifier in &modifiers {
                    result = enigo.key(*modifier, Press::Press);
                    if result.is_err() {
                        break;
                    }
                    pressed.push(*modifier);
                }
                if result.is_ok() {
                    result = enigo.key(key, Press::Click);
                }
                let mut released = Ok(());
                for modifier in pressed.iter().rev() {
                    released = released.and(enigo.key(*modifier, Press::Release));
                }
                result.and(released).map_err(failed("The keys could not be pressed"))?;
                Ok(Outcome::Done(format!("pressed {}", keys.trim())))
            }
        }
    }

    /// The primary screen, captured and scaled: rules 2 and 3.
    fn screenshot(&mut self) -> Result<Shot, String> {
        let monitor = primary()?;
        let captured = monitor.capture_image().map_err(|error| format!("The screen could not be captured: {error}."))?;
        if captured.width() == 0 || captured.height() == 0 {
            return Err("The screen was captured empty.".to_string());
        }
        let screen = self.screen().map(|place| place.size).unwrap_or(Size { width: captured.width(), height: captured.height() });
        let size = scaled(screen);
        let image = image::DynamicImage::ImageRgba8(captured);
        let image = if (image.width(), image.height()) == (size.width, size.height) { image } else { image.resize_exact(size.width, size.height, image::imageops::FilterType::Triangle) };
        let mut png = Vec::new();
        image.to_rgb8().write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|error| format!("The screenshot could not be made a PNG: {error}."))?;
        Ok(Shot { png: base64::engine::general_purpose::STANDARD.encode(png), size })
    }
}

/// An input error, as a sentence that begins with `what`.
fn failed(what: &'static str) -> impl Fn(enigo::InputError) -> String {
    move |error| format!("{what}: {error}.")
}

/// Where the primary screen is, in the pointer's units, and its size.
#[derive(Debug, Clone, Copy)]
struct Place {
    x: i32,
    y: i32,
    size: Size,
}

/// The primary monitor; where none says it is, the first.
fn primary() -> Result<xcap::Monitor, String> {
    let monitors = xcap::Monitor::all().map_err(|error| format!("The screens could not be listed: {error}."))?;
    let first = monitors.iter().position(|monitor| monitor.is_primary().unwrap_or(false)).unwrap_or(0);
    monitors.into_iter().nth(first).ok_or_else(|| "There is no screen to see.".to_string())
}

/// Keys pressed together, as `ctrl+shift+t`, `enter`, `alt+tab` or `a`: the
/// modifiers, in order, and the key. Names are of any case, and `_`, `-` and
/// spaces in them are ignored (`page_down`, `PageDown`); a single character
/// is itself, a letter in lower case (with `shift` for an upper one).
pub fn parse(keys: &str) -> Result<(Vec<Key>, Key), String> {
    let trimmed = keys.trim();
    if trimmed.is_empty() {
        return Err("No key was named.".to_string());
    }
    // A `+` of its own is the key `+`, as in `ctrl++`. The keys are not
    // trimmed before they are split, so `ctrl+ ` is ctrl and space.
    let mut names: Vec<&str> = if trimmed == "+" {
        vec!["+"]
    } else if let Some(before) = trimmed.strip_suffix("++") {
        before.split('+').chain(["+"]).collect()
    } else {
        keys.trim_start().split('+').collect()
    };
    let Some(last) = names.pop() else {
        return Err("No key was named.".to_string());
    };
    let mut modifiers = Vec::new();
    for name in names {
        match modifier(name) {
            Some(key) => modifiers.push(key),
            None if key(name).is_some() => return Err(format!("`{}` is not a modifier, and only the last of keys pressed together may be another key; the modifiers are ctrl, shift, alt (option) and cmd (super, win, meta).", name.trim())),
            None => return Err(format!("`{}` is not a key this link knows.", name.trim())),
        }
    }
    let key = modifier(last).or_else(|| key(last)).ok_or_else(|| if last.trim().is_empty() { format!("`{trimmed}` names no key after its last `+`.") } else { format!("`{}` is not a key this link knows.", last.trim()) })?;
    Ok((modifiers, key))
}

/// A name, as it is compared: lower case, with no `_`, `-` or space.
fn normal(name: &str) -> String {
    name.trim().chars().filter(|character| !matches!(character, '_' | '-' | ' ')).flat_map(char::to_lowercase).collect()
}

/// The modifier `name` names.
fn modifier(name: &str) -> Option<Key> {
    Some(match normal(name).as_str() {
        "ctrl" | "control" => Key::Control,
        "shift" => Key::Shift,
        "alt" | "option" | "opt" => Key::Alt,
        "cmd" | "command" | "super" | "win" | "windows" | "meta" => Key::Meta,
        _ => return None,
    })
}

/// The key `name` names, other than a modifier.
fn key(name: &str) -> Option<Key> {
    let trimmed = name.trim();
    let mut characters = trimmed.chars();
    if let (Some(character), None) = (characters.next(), characters.next()) {
        return Some(Key::Unicode(character.to_ascii_lowercase()));
    }
    // A space is the one key whose name trims away.
    if trimmed.is_empty() && !name.is_empty() {
        return Some(Key::Space);
    }
    let normal = normal(name);
    if let Some(number) = normal.strip_prefix('f').and_then(|number| number.parse::<u8>().ok()) {
        return function(number);
    }
    Some(match normal.as_str() {
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "space" | "spacebar" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "escape" | "esc" => Key::Escape,
        "up" | "arrowup" | "uparrow" => Key::UpArrow,
        "down" | "arrowdown" | "downarrow" => Key::DownArrow,
        "left" | "arrowleft" | "leftarrow" => Key::LeftArrow,
        "right" | "arrowright" | "rightarrow" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "capslock" => Key::CapsLock,
        "volumeup" => Key::VolumeUp,
        "volumedown" => Key::VolumeDown,
        "volumemute" | "mute" => Key::VolumeMute,
        "plus" => Key::Unicode('+'),
        "minus" => Key::Unicode('-'),
        #[cfg(not(target_os = "macos"))]
        "insert" | "ins" => Key::Insert,
        #[cfg(not(target_os = "macos"))]
        "printscreen" | "prtsc" | "print" => Key::PrintScr,
        #[cfg(not(target_os = "macos"))]
        "pause" => Key::Pause,
        #[cfg(not(target_os = "macos"))]
        "numlock" => Key::Numlock,
        _ => return None,
    })
}

/// The function key `F<number>`, F1 to F20.
fn function(number: u8) -> Option<Key> {
    const KEYS: [Key; 20] = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12, Key::F13, Key::F14, Key::F15, Key::F16, Key::F17, Key::F18, Key::F19, Key::F20];
    KEYS.get(usize::from(number).checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_pressed_together_are_read() {
        assert_eq!(parse("ctrl+c"), Ok((vec![Key::Control], Key::Unicode('c'))));
        assert_eq!(parse("ctrl+shift+t"), Ok((vec![Key::Control, Key::Shift], Key::Unicode('t'))));
        assert_eq!(parse("Ctrl+Shift+T"), Ok((vec![Key::Control, Key::Shift], Key::Unicode('t'))));
        assert_eq!(parse("enter"), Ok((vec![], Key::Return)));
        assert_eq!(parse("Return"), Ok((vec![], Key::Return)));
        assert_eq!(parse("alt+tab"), Ok((vec![Key::Alt], Key::Tab)));
        assert_eq!(parse("option+tab"), Ok((vec![Key::Alt], Key::Tab)));
        assert_eq!(parse("cmd+space"), Ok((vec![Key::Meta], Key::Space)));
        assert_eq!(parse("win+r"), Ok((vec![Key::Meta], Key::Unicode('r'))));
        assert_eq!(parse("super+e"), Ok((vec![Key::Meta], Key::Unicode('e'))));
        assert_eq!(parse("f5"), Ok((vec![], Key::F5)));
        assert_eq!(parse("F12"), Ok((vec![], Key::F12)));
        assert_eq!(parse("page_down"), Ok((vec![], Key::PageDown)));
        assert_eq!(parse("PageUp"), Ok((vec![], Key::PageUp)));
        assert_eq!(parse("a"), Ok((vec![], Key::Unicode('a'))));
        assert_eq!(parse("/"), Ok((vec![], Key::Unicode('/'))));
        assert_eq!(parse("+"), Ok((vec![], Key::Unicode('+'))));
        assert_eq!(parse("ctrl++"), Ok((vec![Key::Control], Key::Unicode('+'))));
        assert_eq!(parse("ctrl+ "), Ok((vec![Key::Control], Key::Space)));
        assert_eq!(parse(" shift + Up "), Ok((vec![Key::Shift], Key::UpArrow)));
        // A modifier alone is a key.
        assert_eq!(parse("shift"), Ok((vec![], Key::Shift)));
    }

    #[test]
    fn an_unknown_key_is_named_in_the_error() {
        assert!(parse("ctrl+bogus").is_err_and(|why| why.contains("`bogus`")), "{:?}", parse("ctrl+bogus"));
        assert!(parse("hyper+a").is_err_and(|why| why.contains("`hyper`")));
        assert!(parse("f30").is_err_and(|why| why.contains("`f30`")));
        assert!(parse("a+b").is_err_and(|why| why.contains("`a` is not a modifier")));
        assert!(parse("").is_err());
        assert!(parse("ctrl+").is_err());
    }

    /// The screen is seen, and a screenshot is its size scaled. It needs a
    /// display.
    #[test]
    #[ignore = "needs a display"]
    fn a_screenshot_is_the_screen_scaled() {
        #[cfg(windows)]
        let _ = enigo::set_dpi_awareness();
        let (screen, desk) = desk();
        let served = std::thread::spawn(move || desk.serve());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let size = runtime.block_on(screen.size()).expect("a screen");
        let Outcome::Screenshot(shot) = runtime.block_on(screen.act(Action::Screenshot)) else { panic!("no screenshot") };
        assert_eq!(shot.size, scaled(size));
        let png = base64::engine::general_purpose::STANDARD.decode(&shot.png).expect("base64");
        let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png).expect("a PNG");
        assert_eq!((image.width(), image.height()), (shot.size.width, shot.size.height));
        // The pointer's own idea of the screen agrees with the monitor's.
        let enigo = Enigo::new(&Settings::default()).expect("the input device");
        let (width, height) = enigo.main_display().expect("the main display");
        eprintln!("monitor {size:?}, pointer's main display {width}x{height}, screenshot {:?}", shot.size);
        drop(screen);
        served.join().expect("the desk ended");
    }
}
