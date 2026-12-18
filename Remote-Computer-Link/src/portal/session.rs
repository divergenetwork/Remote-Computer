//! The portal session: one RemoteDesktop session with every monitor's
//! screen cast in it, opened when a screen request first needs it.
//!
//! The rules:
//!
//! 1. **The link is known to the portal first** ([`probe`]): its desktop
//!    entry written, its id registered, before any other portal call; then
//!    the RemoteDesktop portal is asked only what it offers, which asks the
//!    person nothing.
//! 2. **A session is opened on the first screen request**, not at start:
//!    `CreateSession`; `SelectDevices` (keyboard and pointer, remembered
//!    until revoked, with the saved restore token); `SelectSources` (every
//!    monitor, the cursor hidden); `Start`. The approval is remembered in the
//!    token, and never asked for in `SelectSources`, which a combined session
//!    refuses.
//! 3. **A first approval is the person's**: the link prints that it is
//!    waiting for it ([`APPROVE`]) and waits [`APPROVAL`] at most. A refusal
//!    fails the request, saying so, and the next request asks again.
//! 4. **The token is saved after every start**, since each is used once.
//! 5. **A session the desktop closes is opened again** by the next request
//!    that needs it: when the person stops sharing, a stream ends, or a call
//!    fails.
//! 6. **Input is the portal's**: the pointer moved to a point of the stream
//!    that holds it (or the nearest), buttons by their evdev codes, the wheel
//!    a notch at a time, keys and characters by their X keysyms. A character
//!    the desktop's keyboard cannot type fails, named.
//! 7. **Where the pointer is cannot be read**: the portal does not say. The
//!    link answers where it last put it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ashpd::desktop::remote_desktop::{Axis as Wheel, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use enigo::{Axis, Direction as Press, Key};
use futures_util::StreamExt as _;
use image::RgbaImage;
use remote_computer_protocol::{Desktop, Shot, Size};
use tokio::runtime::Handle;

use super::frames::Frames;
use super::places::{Place, on_stream, place};
use super::{identity, keysyms, token};
use crate::print;
use crate::screen::compose;

/// What the link prints while it waits for the person's approval: rule 3.
pub const APPROVE: &str = "approve the remote-control and screen-sharing request on this computer's screen";

/// How long the link waits for the person's approval: rule 3.
const APPROVAL: Duration = Duration::from_secs(300);

/// How long a session with a saved token may take to start before the link
/// says it is waiting for an approval: rule 3.
const SILENT: Duration = Duration::from_secs(2);

/// How long any other portal call may take.
const CALL: Duration = Duration::from_secs(10);

/// The evdev codes of the mouse's buttons: rule 6.
const BTN_LEFT: i32 = 0x110;
const BTN_RIGHT: i32 = 0x111;
const BTN_MIDDLE: i32 = 0x112;

/// Make the link known to the portal, and say whether its RemoteDesktop
/// portal answers, offering a keyboard and a pointer: rule 1.
pub fn probe(runtime: &Handle) -> bool {
    let home = std::env::home_dir();
    if let (Some(path), Ok(program)) = (identity::entry_path(std::env::var("XDG_DATA_HOME").ok().as_deref(), home.as_deref()), std::env::current_exe()) {
        let _ = identity::write_entry(&path, &program);
    }
    runtime.block_on(async {
        // An older portal has no host registry; its permission is then the
        // link's process's, and nothing is lost.
        if let Ok(id) = ashpd::AppID::try_from(identity::APP_ID) {
            let _ = tokio::time::timeout(CALL, ashpd::register_host_app(id)).await;
        }
        let Ok(Ok(remote)) = tokio::time::timeout(CALL, RemoteDesktop::new()).await else { return false };
        matches!(tokio::time::timeout(CALL, remote.available_device_types()).await, Ok(Ok(types)) if types.contains(DeviceType::KEYBOARD | DeviceType::POINTER))
    })
}

/// An open session: rule 2.
struct Live {
    remote: Arc<RemoteDesktop>,
    session: Arc<Session<RemoteDesktop>>,
    places: Vec<Place>,
    frames: Frames,
    /// Whether the desktop closed it, or a stream of it ended: rule 5.
    closed: Arc<AtomicBool>,
    /// What the person shared.
    keyboard: bool,
    pointer: bool,
}

/// The portal backend: rules 2 to 7.
pub struct Portal {
    runtime: Handle,
    /// Where the restore token is kept, where there is a home for it.
    token: Option<PathBuf>,
    live: Option<Live>,
    /// Where the link last put the pointer, on the desktop: rule 7.
    last_put: Option<(i32, i32)>,
}

impl Portal {
    /// The backend, with no session open yet, its calls made on `runtime`.
    pub fn new(runtime: Handle) -> Portal {
        let token = token::path(std::env::var("XDG_STATE_HOME").ok().as_deref(), std::env::home_dir().as_deref());
        Portal { runtime, token, live: None, last_put: None }
    }

    /// The monitors' places where a session is open, asking no one.
    pub fn open_places(&mut self) -> Option<Vec<Desktop>> {
        let live = self.live.as_ref().filter(|live| !live.closed.load(Ordering::SeqCst))?;
        Some(live.places.iter().map(|stream| stream.place).collect())
    }

    /// The monitors' places, opening a session where none is: rule 2.
    pub fn places(&mut self) -> Result<Vec<Desktop>, String> {
        Ok(self.live()?.places.iter().map(|stream| stream.place).collect())
    }

    /// A picture of `region` of the desktop, of the size `size`.
    pub fn picture(&mut self, region: Desktop, size: Size) -> Result<Shot, String> {
        let live = self.live()?;
        let closed = live.closed.clone();
        let places: Vec<Desktop> = live.places.iter().map(|stream| stream.place).collect();
        let result = compose(&places, region, size, |index| -> Result<RgbaImage, String> { live.frames.frame(index) });
        if result.is_err() && closed.load(Ordering::SeqCst) {
            self.end();
        }
        result
    }

    /// Where the link last put the pointer: rule 7.
    pub fn last_put(&self) -> Option<(i32, i32)> {
        self.last_put
    }

    /// The pointer put at a point of the desktop: rule 6.
    pub fn move_to(&mut self, point: (i32, i32)) -> Result<(), String> {
        let live = self.live()?;
        if !live.pointer {
            return Err("The pointer was not shared with the link; the next screen request asks again.".to_string());
        }
        let (node, x, y) = on_stream(&live.places, point).ok_or("There is no screen to put the pointer on.")?;
        let put = live.places.iter().find(|stream| stream.node == node).map(|stream| (stream.place.x + x as i32, stream.place.y + y as i32));
        self.call("The pointer could not be moved", |remote, session| async move { remote.notify_pointer_motion_absolute(&session, node, x, y, Default::default()).await })?;
        self.last_put = put;
        Ok(())
    }

    /// A mouse button pressed, let go, or clicked: rule 6.
    pub fn button(&mut self, button: enigo::Button, press: Press) -> Result<(), String> {
        let code = match button {
            enigo::Button::Left => BTN_LEFT,
            enigo::Button::Right => BTN_RIGHT,
            enigo::Button::Middle => BTN_MIDDLE,
            _ => return Err("That mouse button cannot be pressed on Wayland.".to_string()),
        };
        if !self.live()?.pointer {
            return Err("The pointer was not shared with the link; the next screen request asks again.".to_string());
        }
        for state in states(press) {
            self.call("The mouse button could not be used", |remote, session| async move { remote.notify_pointer_button(&session, code, state, Default::default()).await })?;
        }
        Ok(())
    }

    /// The wheel turned `length` notches, down or right where positive:
    /// rule 6.
    pub fn scroll(&mut self, length: i32, axis: Axis) -> Result<(), String> {
        let wheel = match axis {
            Axis::Horizontal => Wheel::Horizontal,
            Axis::Vertical => Wheel::Vertical,
        };
        if !self.live()?.pointer {
            return Err("The pointer was not shared with the link; the next screen request asks again.".to_string());
        }
        let notch = length.signum();
        for _ in 0..length.unsigned_abs() {
            self.call("The wheel could not be turned", |remote, session| async move { remote.notify_pointer_axis_discrete(&session, wheel, notch, Default::default()).await })?;
        }
        Ok(())
    }

    /// A key pressed, let go, or clicked: rule 6.
    pub fn key(&mut self, key: Key, press: Press) -> Result<(), String> {
        let keysym = keysyms::of(key).ok_or_else(|| format!("The key {key:?} cannot be pressed on Wayland."))?;
        self.keysym(keysym, press).map_err(|why| format!("{why} (the key {key:?})"))
    }

    /// Text typed, a character at a time: rule 6.
    pub fn text(&mut self, text: &str) -> Result<(), String> {
        for character in text.chars() {
            let keysym = keysyms::of_char(character).ok_or_else(|| format!("The character {character:?} cannot be typed."))?;
            self.keysym(keysym, Press::Click).map_err(|why| format!("The character {character:?} could not be typed; this desktop's keyboard may have no key for it: {why}"))?;
        }
        Ok(())
    }

    /// A keysym pressed, let go, or clicked.
    fn keysym(&mut self, keysym: u32, press: Press) -> Result<(), String> {
        if !self.live()?.keyboard {
            return Err("The keyboard was not shared with the link; the next screen request asks again.".to_string());
        }
        let keysym = i32::try_from(keysym).map_err(|_| "That key has no keysym the portal takes.".to_string())?;
        for state in states(press) {
            self.call("A key could not be pressed", |remote, session| async move { remote.notify_keyboard_keysym(&session, keysym, state, Default::default()).await })?;
        }
        Ok(())
    }

    /// Call the portal with the open session, `what` failing, and take a
    /// session whose call failed as closed: rule 5.
    fn call<F, Fut>(&mut self, what: &str, call: F) -> Result<(), String>
    where
        F: FnOnce(Arc<RemoteDesktop>, Arc<Session<RemoteDesktop>>) -> Fut,
        Fut: Future<Output = Result<(), ashpd::Error>>,
    {
        let live = self.live()?;
        let (remote, session) = (live.remote.clone(), live.session.clone());
        let result = self.runtime.block_on(async { tokio::time::timeout(CALL, call(remote, session)).await });
        match result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => {
                self.end();
                Err(format!("{what}: {error}; the next screen request opens the screen sharing again."))
            }
            Err(_) => Err(format!("{what}: the desktop did not answer.")),
        }
    }

    /// The open session, opened where there is none, or where the desktop
    /// closed it: rules 2 and 5.
    fn live(&mut self) -> Result<&Live, String> {
        if self.live.as_ref().is_some_and(|live| live.closed.load(Ordering::SeqCst)) {
            self.end();
        }
        if self.live.is_none() {
            let saved = self.token.as_deref().and_then(token::read);
            let (live, fresh) = self.runtime.block_on(open(saved))?;
            if let (Some(path), Some(fresh)) = (&self.token, fresh)
                && let Err(error) = token::save(path, &fresh)
            {
                print::note(&format!("warning: the screen sharing's approval could not be remembered in {}: {error}; it will be asked for again", path.display()));
            }
            self.live = Some(live);
        }
        self.live.as_ref().ok_or_else(|| "The screen sharing could not be opened.".to_string())
    }

    /// End the session, where one is open.
    fn end(&mut self) {
        if let Some(live) = self.live.take() {
            let session = live.session.clone();
            drop(live.frames);
            let _ = self.runtime.block_on(async { tokio::time::timeout(CALL, session.close()).await });
        }
        self.last_put = None;
    }
}

impl Drop for Portal {
    /// The session is closed with the link.
    fn drop(&mut self) {
        self.end();
    }
}

/// The states of a press: a click is a press and a release.
fn states(press: Press) -> Vec<KeyState> {
    match press {
        Press::Press => vec![KeyState::Pressed],
        Press::Release => vec![KeyState::Released],
        Press::Click => vec![KeyState::Pressed, KeyState::Released],
    }
}

/// A portal error, as a sentence beginning with `what`.
fn failed(what: &'static str) -> impl Fn(ashpd::Error) -> String {
    move |error| match error {
        ashpd::Error::Response(ResponseError::Cancelled) => "The person at this computer turned down the request to use its screen; the next screen request asks again.".to_string(),
        error => format!("{what}: {error}."),
    }
}

/// A portal call that took too long, as a sentence beginning with `what`.
fn within(what: &'static str) -> impl Fn(tokio::time::error::Elapsed) -> String {
    move |_| format!("{what}: the desktop did not answer.")
}

/// Open a session, with the `saved` restore token: rules 2 to 4. The new
/// token, where the portal gave one.
async fn open(saved: Option<String>) -> Result<(Live, Option<String>), String> {
    let remote = tokio::time::timeout(CALL, RemoteDesktop::new()).await.map_err(within("The remote-control portal could not be reached"))?.map_err(failed("The remote-control portal could not be reached"))?;
    let cast = tokio::time::timeout(CALL, Screencast::new()).await.map_err(within("The screen-sharing portal could not be reached"))?.map_err(failed("The screen-sharing portal could not be reached"))?;
    let session = tokio::time::timeout(CALL, remote.create_session(Default::default())).await.map_err(within("The screen sharing could not be opened"))?.map_err(failed("The screen sharing could not be opened"))?;
    let devices = SelectDevicesOptions::default().set_devices(DeviceType::KEYBOARD | DeviceType::POINTER).set_persist_mode(PersistMode::ExplicitlyRevoked).set_restore_token(saved.as_deref());
    tokio::time::timeout(CALL, remote.select_devices(&session, devices)).await.map_err(within("The keyboard and pointer could not be asked for"))?.map_err(failed("The keyboard and pointer could not be asked for"))?.response().map_err(failed("The keyboard and pointer could not be asked for"))?;
    let sources = SelectSourcesOptions::default().set_sources(SourceType::MONITOR).set_multiple(true).set_cursor_mode(CursorMode::HIDDEN);
    tokio::time::timeout(CALL, cast.select_sources(&session, sources)).await.map_err(within("The monitors could not be asked for"))?.map_err(failed("The monitors could not be asked for"))?.response().map_err(failed("The monitors could not be asked for"))?;
    // Rule 3: said at once where nothing was approved before, and after a
    // moment where the saved approval did not open it.
    if saved.is_none() {
        print::note(APPROVE);
    }
    // The start, awaited in a block of its own, so that it lets go of the
    // session before the session is kept.
    let started = {
        let start = remote.start(&session, None, Default::default());
        tokio::pin!(start);
        let started = tokio::select! {
            started = &mut start => Some(started),
            () = tokio::time::sleep(SILENT) => None,
        };
        match started {
            Some(started) => started,
            None => {
                if saved.is_some() {
                    print::note(APPROVE);
                }
                match tokio::time::timeout(APPROVAL - SILENT, &mut start).await {
                    Ok(started) => started,
                    Err(_) => {
                        let _ = session.close().await;
                        return Err("No one approved the request to use this computer's screen within 5 minutes; the next screen request asks again.".to_string());
                    }
                }
            }
        }
    };
    let started = started.map_err(failed("The screen sharing could not be started"))?.response().map_err(failed("The screen sharing could not be started"))?;
    let devices = started.devices();
    let mut places = Vec::new();
    let mut nodes = Vec::new();
    for stream in started.streams() {
        let place = place(stream.pipe_wire_node_id(), stream.position(), stream.size()).ok_or("The desktop shared a monitor without saying its size.")?;
        places.push(place);
        nodes.push((stream.pipe_wire_node_id(), stream.pipewire_serial()));
    }
    if places.is_empty() {
        let _ = session.close().await;
        return Err("No monitor was shared; the next screen request asks again.".to_string());
    }
    let fd = tokio::time::timeout(CALL, cast.open_pipe_wire_remote(&session, Default::default())).await.map_err(within("The monitors' pictures could not be reached"))?.map_err(failed("The monitors' pictures could not be reached"))?;
    let closed = Arc::new(AtomicBool::new(false));
    let frames = Frames::start(fd, nodes, closed.clone())?;
    let session = Arc::new(session);
    // Rule 5: the desktop closing the session.
    tokio::spawn({
        let (session, closed) = (session.clone(), closed.clone());
        async move {
            if let Ok(mut signals) = session.receive_closed().await
                && signals.next().await.is_some()
            {
                closed.store(true, Ordering::SeqCst);
            }
        }
    });
    let live = Live { remote: Arc::new(remote), session, places, frames, closed, keyboard: devices.contains(DeviceType::KEYBOARD), pointer: devices.contains(DeviceType::POINTER) };
    Ok((live, started.restore_token().map(str::to_string)))
}
