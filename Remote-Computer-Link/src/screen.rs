//! The screen: the whole desktop, seen and used by the steps of Claude's
//! computer toolset (the protocol's [`Step`]).
//!
//! The rules:
//!
//! 1. **One list of steps at a time**: every [`Action::Computer`] is done by
//!    the one desk ([`Desk::serve`]), its steps in order, holding the screen
//!    for the whole list, on the program's main thread, where macOS wants
//!    its keyboard and display calls made. Shell commands run beside it.
//! 2. **The screen is the whole desktop** (the protocol's rule 3): every
//!    monitor, at its place, in the pointer's own coordinates, composed into
//!    one picture, and the gaps between monitors black. Its geometry is read
//!    again at every step that needs it, since monitors come and go. How the
//!    desk sees and works it is its [`Backend`], chosen as the link starts
//!    ([`crate::backend`]):
//!    - **Windows** (the system's own, through xcap and enigo): the link
//!      makes itself per-monitor DPI aware before anything else
//!      ([`crate::main`]), so the pointer's coordinates, each monitor's
//!      place and size (`dmPosition`, `dmPelsWidth`) and its capture are all
//!      physical pixels, whatever each monitor's scaling. The pointer is put
//!      with `SetCursorPos`, which reaches every monitor.
//!    - **macOS** (the system's own): the pointer's coordinates are points,
//!      as each monitor's place and size are (`CGDisplayBounds`); each
//!      monitor's capture is in pixels (twice as wide on a Retina display)
//!      and is scaled to its size in points before it is placed, so monitors
//!      of mixed scaling compose into one space of points.
//!    - **Linux on X11** (the system's own): the X screen's pixels
//!      throughout; where xcap divides a monitor's place by the desktop's
//!      scaling (`Xft.dpi`), it is multiplied back.
//!    - **Linux on Wayland** (GNOME and KDE, through the desktop portal:
//!      [`crate::portal`]): the compositor's logical coordinates, each
//!      monitor a screen-cast stream at its place, its frames (physical
//!      pixels) scaled to its logical size, as on macOS.
//!    - **Any other Wayland desktop**: unsupported; every step fails, saying
//!      so, and the shell still works.
//!
//!    In each, a capture of any size is scaled to its monitor's size in the
//!    pointer's units, so the picture and the pointer always agree.
//! 3. **A screenshot is the desktop scaled** with [`scaled`]; a **zoom** is a
//!    region of the screenshot, taken from the desktop at its own resolution
//!    and scaled to the same limits. Both are PNGs, alpha dropped, scaled
//!    with a triangle filter, in base64. Coordinates are the screenshot's,
//!    mapped with [`to_desktop`] and back with [`to_screenshot`].
//! 4. **The first step that fails ends the list**: its answer is
//!    [`Stepped::Error`], after an answer for each step before it.
//! 5. **Keys held stay held only for their step**: a click's or a scroll's
//!    modifiers (its `text`), a key combination's, a `hold_key`'s, are let go
//!    in reverse order of pressing, even where a step fails.
//! 6. **A failure is an answer, never a crash**: an error of the system's is
//!    a sentence, and a panic in a platform library is caught, and answered
//!    as one.

use std::io::Cursor;
use std::panic::AssertUnwindSafe;
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine as _;
use enigo::{Axis, Coordinate as Units, Direction as Press, Enigo, Key, Keyboard as _, Mouse as _, Settings};
use image::{Rgba, RgbaImage};
use remote_computer_protocol::{Coordinate, Desktop, Direction, LONGEST_HOLD, Shot, Size, Step, Stepped, scaled, to_desktop, to_screenshot};
use tokio::sync::oneshot;

use crate::print;

/// How many steps a drag moves in, between its two points.
const STEPS: u32 = 12;

/// The most notches a scroll turns, and the most times a key is pressed.
const MOST: u32 = 100;

/// What the desk is asked.
enum Job {
    /// The desktop, where there is one, and how many monitors make it.
    Desktop(oneshot::Sender<(Option<Desktop>, u32)>),
    /// A list of steps, for a user, and their answers.
    Computer(String, Vec<Step>, oneshot::Sender<Vec<Stepped>>),
}

/// The way to the desk, for the tasks that ask it something.
#[derive(Clone)]
pub struct Screen {
    jobs: mpsc::Sender<Job>,
    /// How the desk sees the screen, as the hello says it.
    display: &'static str,
}

/// How the desk sees and works the screen: rule 2.
pub enum Backend {
    /// The system's own, through xcap and enigo: Windows, macOS, and Linux
    /// on X11. The input device is made at the first input, and made again
    /// after a failure.
    Os { enigo: Option<Box<Enigo>> },
    /// The desktop portal, on GNOME's or KDE's Wayland.
    #[cfg(target_os = "linux")]
    Portal(Box<crate::portal::Portal>),
    /// None: why, as every step answers.
    Unsupported(String),
}

/// What does the steps, one list at a time: rule 1.
pub struct Desk {
    jobs: mpsc::Receiver<Job>,
    backend: Backend,
}

/// The screen, seen through `backend` and said in the hello as `display`,
/// and the desk that serves it.
pub fn desk(backend: Backend, display: &'static str) -> (Screen, Desk) {
    let (jobs, asked) = mpsc::channel();
    (Screen { jobs, display }, Desk { jobs: asked, backend })
}

impl Screen {
    /// How the desk sees the screen: `windows`, `macos`, `x11`, `wayland` or
    /// `unsupported`.
    pub fn display(&self) -> &'static str {
        self.display
    }

    /// The desktop, where the link can see one, and how many monitors make
    /// it (rule 2).
    pub async fn desktop(&self) -> (Option<Desktop>, u32) {
        let (answer, answered) = oneshot::channel();
        if self.jobs.send(Job::Desktop(answer)).is_err() {
            return (None, 0);
        }
        answered.await.unwrap_or((None, 0))
    }

    /// Do `steps` for `user`, in order, and answer each that ran; `Err`
    /// where the screen is not served at all.
    pub async fn computer(&self, user: &str, steps: Vec<Step>) -> Result<Vec<Stepped>, String> {
        let (answer, answered) = oneshot::channel();
        self.jobs.send(Job::Computer(user.to_string(), steps, answer)).map_err(|_| "The screen is not being served, so nothing was done.".to_string())?;
        answered.await.map_err(|_| "The screen stopped before it answered.".to_string())
    }
}

impl Desk {
    /// Serve every job, in order, until no [`Screen`] is left.
    pub fn serve(mut self) {
        while let Ok(job) = self.jobs.recv() {
            match job {
                Job::Desktop(answer) => {
                    let seen = std::panic::catch_unwind(AssertUnwindSafe(|| self.seen())).unwrap_or((None, 0));
                    let _ = answer.send(seen);
                }
                Job::Computer(user, steps, answer) => {
                    let _ = answer.send(self.computer(&user, &steps));
                }
            }
        }
    }

    /// The desktop and its monitors as they can be seen without asking the
    /// person anything: on the portal, only once its session is open.
    fn seen(&mut self) -> (Option<Desktop>, u32) {
        let places = match &mut self.backend {
            Backend::Os { .. } => monitors().ok().map(|monitors| monitors.into_iter().map(|(_, place)| place).collect::<Vec<_>>()),
            #[cfg(target_os = "linux")]
            Backend::Portal(portal) => portal.open_places(),
            Backend::Unsupported(_) => None,
        };
        places.map_or((None, 0), |places| (bounds(&places), places.len() as u32))
    }

    /// Every step, in order, until one fails: rule 4.
    fn computer(&mut self, user: &str, steps: &[Step]) -> Vec<Stepped> {
        let mut answers = Vec::with_capacity(steps.len());
        for step in steps {
            print::step(user, step);
            let stepped = match std::panic::catch_unwind(AssertUnwindSafe(|| self.step(step))) {
                Ok(Ok(stepped)) => stepped,
                Ok(Err(why)) => {
                    self.failed();
                    Stepped::Error(why)
                }
                Err(_) => {
                    self.failed();
                    Stepped::Error("The screen's library failed while doing it, so it may be partly done.".to_string())
                }
            };
            let failed = matches!(stepped, Stepped::Error(_));
            if let Stepped::Error(why) = &stepped {
                print::step_failed(user, step, why);
            }
            answers.push(stepped);
            if failed {
                break;
            }
        }
        answers
    }

    /// After a step failed: an input device that failed may be one that went
    /// away, so the next input makes it again.
    fn failed(&mut self) {
        if let Backend::Os { enigo } = &mut self.backend {
            *enigo = None;
        }
    }

    /// The system's input device: the `Os` backend's alone.
    fn enigo(&mut self) -> Result<&mut Enigo, String> {
        let Backend::Os { enigo } = &mut self.backend else {
            return Err("The system's mouse and keyboard are not this desktop's.".to_string());
        };
        if enigo.is_none() {
            // On Windows, a relative move is then sent as one, and not
            // turned into an absolute move measured on the primary monitor
            // alone, which would miss every other: see `put`.
            let settings = Settings { windows_subject_to_mouse_speed_and_acceleration_level: true, ..Settings::default() };
            *enigo = Some(Box::new(Enigo::new(&settings).map_err(|error| format!("The mouse and keyboard could not be reached: {error}."))?));
        }
        enigo.as_deref_mut().ok_or_else(|| "The mouse and keyboard could not be reached.".to_string())
    }

    /// Every monitor's place, in the pointer's units: rule 2.
    fn places(&mut self) -> Result<Vec<Desktop>, String> {
        match &mut self.backend {
            Backend::Os { .. } => Ok(monitors()?.into_iter().map(|(_, place)| place).collect()),
            #[cfg(target_os = "linux")]
            Backend::Portal(portal) => portal.places(),
            Backend::Unsupported(why) => Err(why.clone()),
        }
    }

    /// The desktop as it is now: rule 2.
    fn desktop(&mut self) -> Result<Desktop, String> {
        bounds(&self.places()?).ok_or_else(|| "There is no screen to see.".to_string())
    }

    /// A picture of `region` of the desktop, of the size `size`: rules 2 and
    /// 3.
    fn picture(&mut self, region: Desktop, size: Size) -> Result<Shot, String> {
        match &mut self.backend {
            Backend::Os { .. } => {
                let monitors = monitors()?;
                let places: Vec<Desktop> = monitors.iter().map(|(_, place)| *place).collect();
                compose(&places, region, size, |index| monitors[index].0.capture_image().map_err(|error| format!("A monitor could not be captured: {error}.")))
            }
            #[cfg(target_os = "linux")]
            Backend::Portal(portal) => portal.picture(region, size),
            Backend::Unsupported(why) => Err(why.clone()),
        }
    }

    /// A point of a screenshot, on the desktop as it is now.
    fn point(&mut self, [x, y]: Coordinate) -> Result<(i32, i32), String> {
        Ok(to_desktop(self.desktop()?, x, y))
    }

    /// The pointer put at a point of the desktop.
    fn put(&mut self, (x, y): (i32, i32)) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            return portal.move_to((x, y));
        }
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn SetCursorPos(x: i32, y: i32) -> i32;
            }
            let enigo = self.enigo()?;
            // SAFETY: `SetCursorPos` takes two integers and touches no
            // memory of the program's.
            if unsafe { SetCursorPos(x, y) } == 0 {
                return Err(format!("The pointer could not be put at {x},{y}: {}.", std::io::Error::last_os_error()));
            }
            // An input event too, a move of nothing, so that what watches
            // the mouse's input sees it move, as with a button held for a
            // drag. A move of nothing is not sped up by the mouse's speed.
            let _ = enigo.move_mouse(0, 0, Units::Rel);
            Ok(())
        }
        #[cfg(not(windows))]
        self.enigo()?.move_mouse(x, y, Units::Abs).map_err(failed("The pointer could not be moved"))
    }

    /// A mouse button pressed, let go, or clicked.
    fn button(&mut self, button: enigo::Button, press: Press) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            return portal.button(button, press);
        }
        self.enigo()?.button(button, press).map_err(failed("The mouse button could not be used"))
    }

    /// A key pressed, let go, or clicked.
    fn key(&mut self, key: Key, press: Press) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            return portal.key(key, press);
        }
        self.enigo()?.key(key, press).map_err(failed("A key could not be pressed"))
    }

    /// The wheel turned `length` notches: down or right where positive.
    fn scroll(&mut self, length: i32, axis: Axis) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            return portal.scroll(length, axis);
        }
        self.enigo()?.scroll(length, axis).map_err(failed("The wheel could not be turned"))
    }

    /// Text typed.
    fn text(&mut self, text: &str) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            return portal.text(text);
        }
        self.enigo()?.text(text).map_err(failed("The text could not be typed"))
    }

    /// Where the pointer is, as a pixel of the screenshot, said as
    /// `cursor_position` answers it.
    fn cursor(&mut self) -> Result<String, String> {
        #[cfg(target_os = "linux")]
        if let Backend::Portal(portal) = &mut self.backend {
            let (x, y) = portal.last_put().ok_or("Where the pointer is cannot be read on Wayland, and the link has not moved it yet: move it first, with mouse_move.")?;
            let (x, y) = to_screenshot(self.desktop()?, x, y);
            return Ok(format!("X={x}, Y={y} (where the link last put the pointer: on Wayland, where it is cannot be read)"));
        }
        let (x, y) = self.enigo()?.location().map_err(failed("Where the pointer is could not be read"))?;
        let (x, y) = to_screenshot(self.desktop()?, x, y);
        Ok(format!("X={x}, Y={y}"))
    }

    /// The pointer moved to a point of a screenshot, where one is given.
    fn go(&mut self, coordinate: Option<Coordinate>) -> Result<(), String> {
        if let Some(coordinate) = coordinate {
            let point = self.point(coordinate)?;
            self.put(point)?;
            // A moment for the pointer to be seen there, as a hand's would
            // be, before what it does there.
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    /// `keys` pressed in order, then `then` done, then the keys let go in
    /// reverse, whatever `then` came to: rule 5.
    fn holding<T>(&mut self, keys: &[Key], then: impl FnOnce(&mut Desk) -> Result<T, String>) -> Result<T, String> {
        let mut pressed = Vec::new();
        let mut result = Ok(());
        for key in keys {
            match self.key(*key, Press::Press) {
                Ok(()) => pressed.push(*key),
                Err(why) => {
                    result = Err(why);
                    break;
                }
            }
        }
        let done = result.and_then(|()| then(self));
        let mut released = Ok(());
        for key in pressed.iter().rev() {
            let release = self.key(*key, Press::Release);
            released = released.and(release);
        }
        let done = done?;
        released?;
        Ok(done)
    }

    /// A click of `button`, `count` times, at `coordinate` or where the
    /// pointer is, with the modifiers in `text` held.
    fn click(&mut self, button: enigo::Button, count: u32, coordinate: Option<Coordinate>, text: Option<&str>) -> Result<Stepped, String> {
        let modifiers = modifiers(text)?;
        self.go(coordinate)?;
        self.holding(&modifiers, |desk| {
            for _ in 0..count {
                desk.button(button, Press::Click)?;
            }
            Ok(())
        })?;
        Ok(ok())
    }

    /// Do one step: rules 3 to 5. An error of the system's is `Err`.
    fn step(&mut self, step: &Step) -> Result<Stepped, String> {
        if let Backend::Unsupported(why) = &self.backend {
            return Err(why.clone());
        }
        match step {
            Step::Screenshot => {
                let desktop = self.desktop()?;
                Ok(Stepped::Image(self.picture(desktop, scaled(desktop.size()))?))
            }
            Step::Zoom { region } => {
                let region = zoomed(self.desktop()?, *region)?;
                Ok(Stepped::Image(self.picture(region, scaled(region.size()))?))
            }
            Step::LeftClick { coordinate, text } => self.click(enigo::Button::Left, 1, *coordinate, text.as_deref()),
            Step::RightClick { coordinate, text } => self.click(enigo::Button::Right, 1, *coordinate, text.as_deref()),
            Step::MiddleClick { coordinate, text } => self.click(enigo::Button::Middle, 1, *coordinate, text.as_deref()),
            Step::DoubleClick { coordinate, text } => self.click(enigo::Button::Left, 2, *coordinate, text.as_deref()),
            Step::TripleClick { coordinate, text } => self.click(enigo::Button::Left, 3, *coordinate, text.as_deref()),
            Step::LeftClickDrag { start_coordinate, coordinate, text } => {
                let modifiers = modifiers(text.as_deref())?;
                let (from, to) = (self.point(*start_coordinate)?, self.point(*coordinate)?);
                self.put(from)?;
                std::thread::sleep(Duration::from_millis(30));
                self.holding(&modifiers, |desk| {
                    desk.button(enigo::Button::Left, Press::Press)?;
                    let mut moved = Ok(());
                    for step in 1..=STEPS {
                        std::thread::sleep(Duration::from_millis(15));
                        moved = desk.put(between(from, to, step, STEPS));
                        if moved.is_err() {
                            break;
                        }
                    }
                    // The button is let go wherever the pointer is, so it is
                    // not left held.
                    let released = desk.button(enigo::Button::Left, Press::Release);
                    moved?;
                    released
                })?;
                Ok(ok())
            }
            Step::MouseMove { coordinate } => {
                let point = self.point(*coordinate)?;
                self.put(point)?;
                Ok(ok())
            }
            Step::LeftMouseDown => {
                self.button(enigo::Button::Left, Press::Press)?;
                Ok(ok())
            }
            Step::LeftMouseUp => {
                self.button(enigo::Button::Left, Press::Release)?;
                Ok(ok())
            }
            Step::CursorPosition => Ok(Stepped::Done(self.cursor()?)),
            Step::Scroll { scroll_direction, scroll_amount, coordinate, text } => {
                let modifiers = modifiers(text.as_deref())?;
                let notches = i32::try_from((*scroll_amount).clamp(1, MOST)).unwrap_or(1);
                let (length, axis) = match scroll_direction {
                    Direction::Up => (-notches, Axis::Vertical),
                    Direction::Down => (notches, Axis::Vertical),
                    Direction::Left => (-notches, Axis::Horizontal),
                    Direction::Right => (notches, Axis::Horizontal),
                };
                self.go(*coordinate)?;
                self.holding(&modifiers, |desk| desk.scroll(length, axis))?;
                Ok(ok())
            }
            Step::Type { text } => {
                if text.is_empty() {
                    return Err("The text is empty, so nothing was typed.".to_string());
                }
                self.text(text)?;
                Ok(ok())
            }
            Step::Key { text, repeat } => {
                let (held, key) = parse(text)?;
                for _ in 0..repeat.unwrap_or(1).clamp(1, MOST) {
                    self.holding(&held, |desk| desk.key(key, Press::Click))?;
                }
                Ok(ok())
            }
            Step::HoldKey { text, duration } => {
                let (mut keys, key) = parse(text)?;
                keys.push(key);
                let duration = seconds(*duration);
                self.holding(&keys, |_| {
                    std::thread::sleep(duration);
                    Ok(())
                })?;
                Ok(ok())
            }
            Step::Wait { duration } => {
                std::thread::sleep(seconds(*duration));
                Ok(ok())
            }
        }
    }
}

/// A step's answer where it was done and has nothing to say.
fn ok() -> Stepped {
    Stepped::Done("OK".to_string())
}

/// An input error, as a sentence that begins with `what`.
fn failed(what: &'static str) -> impl Fn(enigo::InputError) -> String {
    move |error| format!("{what}: {error}.")
}

/// A `wait`'s or a `hold_key`'s seconds, as a duration: from none to
/// [`LONGEST_HOLD`], and none for one that is not a number.
fn seconds(duration: f64) -> Duration {
    Duration::from_secs_f64(if duration.is_finite() { duration.clamp(0.0, LONGEST_HOLD) } else { 0.0 })
}

/// The point `step` of `steps` of the way from `from` to `to`.
fn between(from: (i32, i32), to: (i32, i32), step: u32, steps: u32) -> (i32, i32) {
    let at = |from: i32, to: i32| (i64::from(from) + (i64::from(to) - i64::from(from)) * i64::from(step) / i64::from(steps)) as i32;
    (at(from.0, to.0), at(from.1, to.1))
}

/// Every monitor, and its place on the desktop, in the pointer's units, as
/// the system's own backend sees them: rule 2.
fn monitors() -> Result<Vec<(xcap::Monitor, Desktop)>, String> {
    let monitors = xcap::Monitor::all().map_err(|error| format!("The monitors could not be listed: {error}."))?;
    let mut placed = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        let place = (|| Some(Desktop { x: monitor.x().ok()?, y: monitor.y().ok()?, width: monitor.width().ok()?, height: monitor.height().ok()? }))();
        // On X11, the system's own backend's only Linux, xcap divides a
        // monitor's place by the desktop's scaling (`Xft.dpi`), and the
        // pointer's coordinates are the X screen's pixels, undivided.
        #[cfg(all(unix, not(target_os = "macos")))]
        let place = place.map(|place| undivided(place, monitor.scale_factor().unwrap_or(1.0)));
        if let Some(place) = place.filter(|place| place.width > 0 && place.height > 0) {
            placed.push((monitor, place));
        }
    }
    if placed.is_empty() {
        return Err("There is no screen to see.".to_string());
    }
    Ok(placed)
}

/// A monitor's place as xcap says it on X11, divided by the desktop's
/// scaling `factor`, as the X screen's pixels again.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn undivided(place: Desktop, factor: f32) -> Desktop {
    if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() < f32::EPSILON {
        return place;
    }
    let times = |value: f64| (value * f64::from(factor)).round();
    Desktop { x: times(f64::from(place.x)) as i32, y: times(f64::from(place.y)) as i32, width: times(f64::from(place.width)) as u32, height: times(f64::from(place.height)) as u32 }
}

/// The smallest rectangle holding every one of `places`; `None` for none.
pub fn bounds(places: &[Desktop]) -> Option<Desktop> {
    let left = places.iter().map(|place| i64::from(place.x)).min()?;
    let top = places.iter().map(|place| i64::from(place.y)).min()?;
    let right = places.iter().map(|place| i64::from(place.x) + i64::from(place.width)).max()?;
    let bottom = places.iter().map(|place| i64::from(place.y) + i64::from(place.height)).max()?;
    Some(Desktop { x: i32::try_from(left).ok()?, y: i32::try_from(top).ok()?, width: u32::try_from(right - left).ok()?, height: u32::try_from(bottom - top).ok()? })
}

/// Where a part of one monitor goes in a picture of a region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Which monitor, of those given.
    pub monitor: usize,
    /// The part of the monitor, from its own top left corner, in the
    /// pointer's units.
    pub part: Desktop,
    /// Where it goes in the picture, in the picture's pixels.
    pub into: Desktop,
}

/// Where each monitor of `places` that `region` shows goes, in a picture of
/// `region` of the size `picture`. Two monitors that touch on the desktop
/// touch in the picture, and the parts no monitor covers are left out.
pub fn placements(places: &[Desktop], region: Desktop, picture: Size) -> Vec<Placement> {
    if region.width == 0 || region.height == 0 || picture.width == 0 || picture.height == 0 {
        return Vec::new();
    }
    // A coordinate of the desktop, as one of the picture: the same rounding
    // for a monitor's end as for its neighbour's start.
    let across = |value: i64, origin: i32, from: u32, to: u32| ((value - i64::from(origin)) * i64::from(to) / i64::from(from)) as i32;
    let mut placed = Vec::new();
    for (monitor, place) in places.iter().enumerate() {
        let left = i64::from(place.x).max(i64::from(region.x));
        let top = i64::from(place.y).max(i64::from(region.y));
        let right = (i64::from(place.x) + i64::from(place.width)).min(i64::from(region.x) + i64::from(region.width));
        let bottom = (i64::from(place.y) + i64::from(place.height)).min(i64::from(region.y) + i64::from(region.height));
        if left >= right || top >= bottom {
            continue;
        }
        let (into_left, into_top) = (across(left, region.x, region.width, picture.width), across(top, region.y, region.height, picture.height));
        let (into_right, into_bottom) = (across(right, region.x, region.width, picture.width), across(bottom, region.y, region.height, picture.height));
        if into_left >= into_right || into_top >= into_bottom {
            continue;
        }
        placed.push(Placement {
            monitor,
            part: Desktop { x: (left - i64::from(place.x)) as i32, y: (top - i64::from(place.y)) as i32, width: (right - left) as u32, height: (bottom - top) as u32 },
            into: Desktop { x: into_left, y: into_top, width: (into_right - into_left) as u32, height: (into_bottom - into_top) as u32 },
        });
    }
    placed
}

/// A `part` of a monitor of `size`, in the pointer's units, as pixels of its
/// capture of `captured` (which may be larger, as on a Retina display): its
/// left, top, width and height, never empty, never past the capture.
pub fn in_capture(part: Desktop, size: Size, captured: Size) -> (u32, u32, u32, u32) {
    let along = |value: i64, from: u32, to: u32| -> u32 { if from == 0 { 0 } else { ((value.max(0) as u64 * u64::from(to)) / u64::from(from)).min(u64::from(to)) as u32 } };
    let left = along(i64::from(part.x), size.width, captured.width).min(captured.width.saturating_sub(1));
    let top = along(i64::from(part.y), size.height, captured.height).min(captured.height.saturating_sub(1));
    let right = along(i64::from(part.x) + i64::from(part.width), size.width, captured.width).max(left + 1);
    let bottom = along(i64::from(part.y) + i64::from(part.height), size.height, captured.height).max(top + 1);
    (left, top, right - left, bottom - top)
}

/// The region of the desktop a zoom's `[x0, y0, x1, y1]` of the screenshot
/// shows: rule 3. Its corners in order, and on the screenshot.
pub fn zoomed(desktop: Desktop, [x0, y0, x1, y1]: [u32; 4]) -> Result<Desktop, String> {
    if x0 >= x1 || y0 >= y1 {
        return Err(format!("The region [{x0}, {y0}, {x1}, {y1}] is its top left corner and then its bottom right, so x0 is less than x1 and y0 less than y1."));
    }
    let shot = scaled(desktop.size());
    if x0 >= shot.width || y0 >= shot.height {
        return Err(format!("The region [{x0}, {y0}, {x1}, {y1}] is past the screenshot, which is {}×{}.", shot.width, shot.height));
    }
    let (x1, y1) = (x1.min(shot.width), y1.min(shot.height));
    let along = |value: u32, from: u32, to: u32| (u64::from(value) * u64::from(to) / u64::from(from)) as i64;
    let (left, right) = (along(x0, shot.width, desktop.width), along(x1, shot.width, desktop.width).max(along(x0, shot.width, desktop.width) + 1));
    let (top, bottom) = (along(y0, shot.height, desktop.height), along(y1, shot.height, desktop.height).max(along(y0, shot.height, desktop.height) + 1));
    Ok(Desktop { x: (i64::from(desktop.x) + left) as i32, y: (i64::from(desktop.y) + top) as i32, width: (right - left) as u32, height: (bottom - top) as u32 })
}

/// A picture of `region` of the desktop, of the size `size`, from monitors
/// at `places`, each captured by `capture` (of its index) at whatever size:
/// every monitor the region shows captured, scaled and placed, the rest
/// black. Rules 2 and 3.
pub(crate) fn compose(places: &[Desktop], region: Desktop, size: Size, mut capture: impl FnMut(usize) -> Result<RgbaImage, String>) -> Result<Shot, String> {
    let mut canvas = RgbaImage::from_pixel(size.width, size.height, Rgba([0, 0, 0, 255]));
    let mut captures: Vec<Option<RgbaImage>> = vec![None; places.len()];
    for placement in placements(places, region, size) {
        if captures[placement.monitor].is_none() {
            let captured = capture(placement.monitor)?;
            if captured.width() == 0 || captured.height() == 0 {
                return Err("A monitor was captured empty.".to_string());
            }
            captures[placement.monitor] = Some(captured);
        }
        let Some(captured) = &captures[placement.monitor] else { continue };
        let (left, top, width, height) = in_capture(placement.part, places[placement.monitor].size(), Size { width: captured.width(), height: captured.height() });
        let part = image::imageops::crop_imm(captured, left, top, width, height).to_image();
        let part = if (width, height) == (placement.into.width, placement.into.height) { part } else { image::imageops::resize(&part, placement.into.width, placement.into.height, image::imageops::FilterType::Triangle) };
        image::imageops::replace(&mut canvas, &part, i64::from(placement.into.x), i64::from(placement.into.y));
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(canvas).to_rgb8().write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|error| format!("The picture could not be made a PNG: {error}."))?;
    Ok(Shot { png: base64::engine::general_purpose::STANDARD.encode(png), size })
}

/// The modifier keys a click's or a scroll's `text` names, such as `shift`
/// or `ctrl+shift`: rule 5. None for no text.
pub fn modifiers(text: Option<&str>) -> Result<Vec<Key>, String> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(Vec::new());
    };
    text.split('+')
        .map(|name| modifier(name).ok_or_else(|| format!("`{}` is not a modifier key; the text beside a click or a scroll is the keys held for it: shift, ctrl, alt (option) and super (cmd, win, meta), joined by `+`.", name.trim())))
        .collect()
}

/// Keys pressed together, such as `ctrl+shift+t`, `Return`, `alt+Tab` or
/// `a`: the keys held, in order, and the key pressed. Names are of any case,
/// and `_`, `-` and spaces in them are ignored (`Page_Down`, `pagedown`),
/// with xdotool's names as Claude's computer toolset writes them; a single
/// character is itself, a letter in lower case.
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
    let mut held = Vec::new();
    for name in names {
        match modifier(name) {
            Some(key) => held.push(key),
            None if key(name).is_some() => return Err(format!("`{}` is not a modifier, and only the last of keys pressed together may be another key; the modifiers are ctrl, shift, alt (option) and super (cmd, win, meta).", name.trim())),
            None => return Err(format!("`{}` is not a key this link knows.", name.trim())),
        }
    }
    // xdotool's ISO_Left_Tab is shift and tab.
    if normal(last) == "isolefttab" {
        held.push(Key::Shift);
        return Ok((held, Key::Tab));
    }
    let key = modifier(last).or_else(|| key(last)).ok_or_else(|| if last.trim().is_empty() { format!("`{trimmed}` names no key after its last `+`.") } else { format!("`{}` is not a key this link knows.", last.trim()) })?;
    Ok((held, key))
}

/// A name, as it is compared: lower case, with no `_`, `-` or space.
fn normal(name: &str) -> String {
    name.trim().chars().filter(|character| !matches!(character, '_' | '-' | ' ')).flat_map(char::to_lowercase).collect()
}

/// The modifier `name` names: of either hand, as xdotool says (`Shift_L`,
/// `Control_R`).
fn modifier(name: &str) -> Option<Key> {
    Some(match normal(name).as_str() {
        "ctrl" | "control" | "controll" | "controlr" | "ctrll" | "ctrlr" => Key::Control,
        "shift" | "shiftl" | "shiftr" => Key::Shift,
        "alt" | "altl" | "altr" | "option" | "opt" => Key::Alt,
        "super" | "superl" | "superr" | "cmd" | "command" | "win" | "windows" | "meta" | "metal" | "metar" => Key::Meta,
        _ => return None,
    })
}

/// The character a symbol's name names, as xdotool names them.
fn symbol(normal: &str) -> Option<char> {
    Some(match normal {
        "plus" | "kpadd" => '+',
        "minus" | "kpsubtract" => '-',
        "equal" | "equals" => '=',
        "comma" => ',',
        "period" | "kpdecimal" => '.',
        "slash" | "kpdivide" => '/',
        "backslash" => '\\',
        "semicolon" => ';',
        "colon" => ':',
        "apostrophe" | "quoteright" => '\'',
        "quotedbl" => '"',
        "grave" | "quoteleft" => '`',
        "bracketleft" => '[',
        "bracketright" => ']',
        "braceleft" => '{',
        "braceright" => '}',
        "parenleft" => '(',
        "parenright" => ')',
        "less" => '<',
        "greater" => '>',
        "question" => '?',
        "exclam" => '!',
        "at" => '@',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "asciicircum" => '^',
        "ampersand" => '&',
        "asterisk" | "kpmultiply" => '*',
        "underscore" => '_',
        "bar" => '|',
        "asciitilde" => '~',
        _ => {
            // The keypad's digits, `KP_0` to `KP_9`.
            let digit = normal.strip_prefix("kp")?;
            let mut characters = digit.chars();
            match (characters.next(), characters.next()) {
                (Some(digit @ '0'..='9'), None) => digit,
                _ => return None,
            }
        }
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
    if let Some(character) = symbol(&normal) {
        return Some(Key::Unicode(character));
    }
    Some(match normal.as_str() {
        "enter" | "return" | "kpenter" => Key::Return,
        "tab" => Key::Tab,
        "space" | "spacebar" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" | "kpdelete" => Key::Delete,
        "escape" | "esc" => Key::Escape,
        "up" | "arrowup" | "uparrow" | "kpup" => Key::UpArrow,
        "down" | "arrowdown" | "downarrow" | "kpdown" => Key::DownArrow,
        "left" | "arrowleft" | "leftarrow" | "kpleft" => Key::LeftArrow,
        "right" | "arrowright" | "rightarrow" | "kpright" => Key::RightArrow,
        "home" | "kphome" => Key::Home,
        "end" | "kpend" => Key::End,
        "pageup" | "prior" | "pgup" | "kppageup" | "kpprior" => Key::PageUp,
        "pagedown" | "next" | "pgdn" | "kppagedown" | "kpnext" => Key::PageDown,
        "capslock" => Key::CapsLock,
        "volumeup" | "xf86audioraisevolume" => Key::VolumeUp,
        "volumedown" | "xf86audiolowervolume" => Key::VolumeDown,
        "volumemute" | "mute" | "xf86audiomute" => Key::VolumeMute,
        #[cfg(not(target_os = "macos"))]
        "insert" | "ins" | "kpinsert" => Key::Insert,
        #[cfg(not(target_os = "macos"))]
        "print" | "printscreen" | "prtsc" | "sysreq" => Key::PrintScr,
        #[cfg(not(target_os = "macos"))]
        "pause" => Key::Pause,
        #[cfg(not(target_os = "macos"))]
        "numlock" => Key::Numlock,
        #[cfg(windows)]
        "menu" | "apps" => Key::Apps,
        // X's keysym for the menu key.
        #[cfg(all(unix, not(target_os = "macos")))]
        "menu" => Key::Other(0xff67),
        _ => return None,
    })
}

/// The function key `F<number>`: F1 to F24, or F20 on macOS, which has no
/// more.
fn function(number: u8) -> Option<Key> {
    #[cfg(not(target_os = "macos"))]
    const KEYS: &[Key] = &[
        Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12, Key::F13, Key::F14, Key::F15, Key::F16, Key::F17, Key::F18, Key::F19, Key::F20, Key::F21, Key::F22, Key::F23, Key::F24,
    ];
    #[cfg(target_os = "macos")]
    const KEYS: &[Key] = &[Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12, Key::F13, Key::F14, Key::F15, Key::F16, Key::F17, Key::F18, Key::F19, Key::F20];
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
        assert_eq!(parse("alt+tab"), Ok((vec![Key::Alt], Key::Tab)));
        assert_eq!(parse("option+tab"), Ok((vec![Key::Alt], Key::Tab)));
        assert_eq!(parse("cmd+space"), Ok((vec![Key::Meta], Key::Space)));
        assert_eq!(parse("win+r"), Ok((vec![Key::Meta], Key::Unicode('r'))));
        assert_eq!(parse("f5"), Ok((vec![], Key::F5)));
        assert_eq!(parse("a"), Ok((vec![], Key::Unicode('a'))));
        assert_eq!(parse("/"), Ok((vec![], Key::Unicode('/'))));
        assert_eq!(parse("+"), Ok((vec![], Key::Unicode('+'))));
        assert_eq!(parse("ctrl++"), Ok((vec![Key::Control], Key::Unicode('+'))));
        assert_eq!(parse("ctrl+plus"), Ok((vec![Key::Control], Key::Unicode('+'))));
        assert_eq!(parse("ctrl+minus"), Ok((vec![Key::Control], Key::Unicode('-'))));
        assert_eq!(parse("ctrl+equal"), Ok((vec![Key::Control], Key::Unicode('='))));
        assert_eq!(parse("ctrl+-"), Ok((vec![Key::Control], Key::Unicode('-'))));
        assert_eq!(parse("ctrl+ "), Ok((vec![Key::Control], Key::Space)));
        assert_eq!(parse(" shift + Up "), Ok((vec![Key::Shift], Key::UpArrow)));
        // A modifier alone is a key.
        assert_eq!(parse("shift"), Ok((vec![], Key::Shift)));
    }

    #[test]
    fn xdotools_names_are_read() {
        for (name, key) in [
            ("Return", Key::Return),
            ("Enter", Key::Return),
            ("KP_Enter", Key::Return),
            ("Escape", Key::Escape),
            ("Esc", Key::Escape),
            ("BackSpace", Key::Backspace),
            ("Tab", Key::Tab),
            ("space", Key::Space),
            ("Delete", Key::Delete),
            ("Home", Key::Home),
            ("End", Key::End),
            ("Page_Up", Key::PageUp),
            ("Prior", Key::PageUp),
            ("Page_Down", Key::PageDown),
            ("Next", Key::PageDown),
            ("Up", Key::UpArrow),
            ("Down", Key::DownArrow),
            ("Left", Key::LeftArrow),
            ("Right", Key::RightArrow),
            ("F1", Key::F1),
            ("F20", Key::F20),
            ("Caps_Lock", Key::CapsLock),
            ("Super_L", Key::Meta),
            ("Control_L", Key::Control),
            ("Alt_L", Key::Alt),
            ("Shift_L", Key::Shift),
            ("Shift_R", Key::Shift),
            ("KP_5", Key::Unicode('5')),
            ("comma", Key::Unicode(',')),
            ("period", Key::Unicode('.')),
            ("bracketleft", Key::Unicode('[')),
        ] {
            assert_eq!(parse(name), Ok((vec![], key)), "{name}");
            assert_eq!(parse(&name.to_uppercase()), Ok((vec![], key)), "{name}, in capitals");
        }
        assert_eq!(parse("ISO_Left_Tab"), Ok((vec![Key::Shift], Key::Tab)));
        assert_eq!(parse("ctrl+ISO_Left_Tab"), Ok((vec![Key::Control, Key::Shift], Key::Tab)));
        assert_eq!(parse("super+Return"), Ok((vec![Key::Meta], Key::Return)));
        assert_eq!(parse("Control_L+Shift_L+t"), Ok((vec![Key::Control, Key::Shift], Key::Unicode('t'))));
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(parse("Insert"), Ok((vec![], Key::Insert)));
            assert_eq!(parse("Print"), Ok((vec![], Key::PrintScr)));
            assert_eq!(parse("F24"), Ok((vec![], Key::F24)));
        }
        #[cfg(windows)]
        assert_eq!(parse("Menu"), Ok((vec![], Key::Apps)));
    }

    #[test]
    fn an_unknown_key_is_named_in_the_error() {
        assert!(parse("ctrl+bogus").is_err_and(|why| why.contains("`bogus`")), "{:?}", parse("ctrl+bogus"));
        assert!(parse("hyper+a").is_err_and(|why| why.contains("`hyper`")));
        assert!(parse("F30").is_err_and(|why| why.contains("`F30`")));
        assert!(parse("a+b").is_err_and(|why| why.contains("`a` is not a modifier")));
        assert!(parse("").is_err());
        assert!(parse("ctrl+").is_err());
    }

    #[test]
    fn the_keys_held_for_a_click_are_modifiers() {
        assert_eq!(modifiers(None), Ok(vec![]));
        assert_eq!(modifiers(Some("  ")), Ok(vec![]));
        assert_eq!(modifiers(Some("shift")), Ok(vec![Key::Shift]));
        assert_eq!(modifiers(Some("ctrl+shift")), Ok(vec![Key::Control, Key::Shift]));
        assert_eq!(modifiers(Some("Control_L+Alt_R")), Ok(vec![Key::Control, Key::Alt]));
        assert_eq!(modifiers(Some("cmd")), Ok(vec![Key::Meta]));
        assert!(modifiers(Some("ctrl+a")).is_err_and(|why| why.contains("`a`")));
        assert!(modifiers(Some("Return")).is_err_and(|why| why.contains("`Return`")));
    }

    #[test]
    fn a_zoom_region_is_in_order_and_on_the_screenshot() {
        let desktop = Desktop { x: -1920, y: 0, width: 3840, height: 1080 };
        let shot = scaled(desktop.size());
        assert!(zoomed(desktop, [10, 10, 10, 20]).is_err_and(|why| why.contains("x0 is less than x1")));
        assert!(zoomed(desktop, [10, 30, 20, 20]).is_err());
        assert!(zoomed(desktop, [shot.width, 0, shot.width + 5, 5]).is_err_and(|why| why.contains("past the screenshot")));
        // The left half of the screenshot is the left monitor, at its own
        // resolution.
        assert_eq!(zoomed(desktop, [0, 0, shot.width / 2, shot.height]), Ok(Desktop { x: -1920, y: 0, width: 1920, height: 1080 }));
        // A region running past the edge stops at it.
        assert_eq!(zoomed(desktop, [shot.width / 2, 0, shot.width + 100, shot.height + 100]), Ok(Desktop { x: 0, y: 0, width: 1920, height: 1080 }));
        // A small desktop is its own screenshot.
        let small = Desktop { x: 0, y: 0, width: 1024, height: 768 };
        assert_eq!(zoomed(small, [100, 200, 400, 350]), Ok(Desktop { x: 100, y: 200, width: 300, height: 150 }));
    }

    #[test]
    fn monitors_are_composed_where_they_are() {
        // A monitor left of and above the primary, the primary, and one to
        // its right lower down, leaving gaps.
        let places = [Desktop { x: -1920, y: -200, width: 1920, height: 1080 }, Desktop { x: 0, y: 0, width: 2560, height: 1440 }, Desktop { x: 2560, y: 400, width: 1280, height: 1024 }];
        let desktop = bounds(&places).expect("a desktop");
        assert_eq!(desktop, Desktop { x: -1920, y: -200, width: 1920 + 2560 + 1280, height: 1640 });
        assert_eq!(bounds(&[]), None);
        // At the desktop's own size, each is where it is, from the top left.
        let whole = placements(&places, desktop, desktop.size());
        assert_eq!(whole.iter().map(|placement| placement.into).collect::<Vec<_>>(), [Desktop { x: 0, y: 0, width: 1920, height: 1080 }, Desktop { x: 1920, y: 200, width: 2560, height: 1440 }, Desktop { x: 4480, y: 600, width: 1280, height: 1024 }]);
        assert!(whole.iter().zip(&places).all(|(placement, place)| placement.part == Desktop { x: 0, y: 0, width: place.width, height: place.height }));
        // Scaled, neighbours still touch, and nothing is past the picture.
        let size = scaled(desktop.size());
        let small = placements(&places, desktop, size);
        assert_eq!(small.len(), 3);
        assert_eq!(small[0].into.x + small[0].into.width as i32, small[1].into.x);
        assert_eq!(small[1].into.x + small[1].into.width as i32, small[2].into.x);
        assert!(small.iter().all(|placement| placement.into.x >= 0 && placement.into.y >= 0 && placement.into.x as u32 + placement.into.width <= size.width && placement.into.y as u32 + placement.into.height <= size.height), "{small:?}");
        // A region across two monitors shows the part of each it covers.
        let region = Desktop { x: -100, y: 100, width: 300, height: 50 };
        let parts = placements(&places, region, region.size());
        assert_eq!(parts, [
            Placement { monitor: 0, part: Desktop { x: 1820, y: 300, width: 100, height: 50 }, into: Desktop { x: 0, y: 0, width: 100, height: 50 } },
            Placement { monitor: 1, part: Desktop { x: 0, y: 100, width: 200, height: 50 }, into: Desktop { x: 100, y: 0, width: 200, height: 50 } },
        ]);
        // A region in a gap shows nothing: it is black.
        assert_eq!(placements(&places, Desktop { x: 2600, y: 0, width: 100, height: 100 }, Size { width: 100, height: 100 }), []);
    }

    #[test]
    fn a_part_of_a_monitor_is_found_in_its_capture() {
        // A Retina display: its capture is twice its size in points.
        assert_eq!(in_capture(Desktop { x: 100, y: 50, width: 200, height: 100 }, Size { width: 1440, height: 900 }, Size { width: 2880, height: 1800 }), (200, 100, 400, 200));
        // The same units: as it is.
        assert_eq!(in_capture(Desktop { x: 0, y: 0, width: 1920, height: 1080 }, Size { width: 1920, height: 1080 }, Size { width: 1920, height: 1080 }), (0, 0, 1920, 1080));
        // Never empty, never past the capture.
        let (left, top, width, height) = in_capture(Desktop { x: 1919, y: 1079, width: 1, height: 1 }, Size { width: 1920, height: 1080 }, Size { width: 960, height: 540 });
        assert!(width >= 1 && height >= 1 && left + width <= 960 && top + height <= 540);
    }

    #[test]
    fn an_x11_monitor_is_in_the_x_screens_pixels() {
        let place = Desktop { x: 1280, y: 0, width: 1280, height: 720 };
        assert_eq!(undivided(place, 2.0), Desktop { x: 2560, y: 0, width: 2560, height: 1440 });
        assert_eq!(undivided(place, 1.0), place);
        assert_eq!(undivided(place, f32::NAN), place);
        // A fractional scaling is a pixel off at most.
        let back = undivided(Desktop { x: 1706, y: 0, width: 1706, height: 960 }, 1.5);
        assert!(back.x.abs_diff(2560) <= 1 && back.width.abs_diff(2560) <= 1 && back.height == 1440, "{back:?}");
    }

    #[test]
    fn a_wait_is_five_minutes_at_most() {
        assert_eq!(seconds(1.5), Duration::from_millis(1500));
        assert_eq!(seconds(-3.0), Duration::ZERO);
        assert_eq!(seconds(9_999.0), Duration::from_secs(300));
        assert_eq!(seconds(f64::NAN), Duration::ZERO);
        assert_eq!(seconds(f64::INFINITY), Duration::ZERO);
    }

    #[test]
    fn a_drag_moves_in_steps_to_its_end() {
        assert_eq!(between((0, 0), (120, -60), 6, 12), (60, -30));
        assert_eq!(between((-1920, 10), (100, 10), 12, 12), (100, 10));
    }

    /// The desktop is seen, and a screenshot is it scaled. It needs a
    /// display, and is not run unless asked for.
    #[test]
    #[ignore = "needs a display"]
    fn a_screenshot_is_the_desktop_scaled() {
        #[cfg(windows)]
        let _ = enigo::set_dpi_awareness();
        let (screen, desk) = desk(Backend::Os { enigo: None }, "test");
        let served = std::thread::spawn(move || desk.serve());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        let (desktop, monitors) = runtime.block_on(screen.desktop());
        let desktop = desktop.expect("a desktop");
        assert!(monitors >= 1);
        let answers = runtime.block_on(screen.computer("test", vec![Step::Screenshot])).expect("served");
        let [Stepped::Image(shot)] = answers.as_slice() else { panic!("{answers:?}") };
        assert_eq!(shot.size, scaled(desktop.size()));
        let png = base64::engine::general_purpose::STANDARD.decode(&shot.png).expect("base64");
        let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png).expect("a PNG");
        assert_eq!((image.width(), image.height()), (shot.size.width, shot.size.height));
        drop(screen);
        served.join().expect("the desk ended");
    }
}
