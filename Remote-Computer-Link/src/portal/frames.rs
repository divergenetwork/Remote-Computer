//! The monitors' frames, from the screen-cast session's PipeWire streams.
//!
//! The rules:
//!
//! 1. **One PipeWire connection, on the portal's own remote**, with one input
//!    stream for each monitor, and its main loop on a thread of its own for
//!    the session's life ([`Frames::start`]); it ends when [`Frames`] is
//!    dropped.
//! 2. **Frames the CPU can read**: BGRx, RGBx, BGRA or RGBA, in shared
//!    memory (`MemPtr` or `MemFd`), never DMA-BUF, mapped; any size up to
//!    16384 on a side.
//! 3. **The newest frame is held, and nothing copied** until a picture asks
//!    for it: each stream keeps the newest buffer it was given, and gives
//!    back the one it replaces. A static screen sends no new frames, and its
//!    last is still held. A buffer the compositor sends empty (a cursor's
//!    move, say) is given back at once, and the held frame stays.
//! 4. **A picture copies out what it needs** ([`Frames::frame`]), under the
//!    stream's lock, as RGBA. It waits a little for a stream's first frame.
//! 5. **A stream that stops or fails says so**: the session is then taken as
//!    closed, and the next request opens it again.

use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use image::RgbaImage;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::format_utils;
use pipewire::spa::param::video::{VideoFormat, VideoInfoRaw};
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{self, Pod};
use pipewire::spa::utils::{Direction, Fraction, Rectangle, SpaTypes};
use pipewire::stream::{StreamFlags, StreamRc, StreamState};

/// The longest side a frame may have: rule 2.
const LARGEST: u32 = 16384;

/// How long a picture waits for a stream's first frame: rule 4.
const FIRST_FRAME: Duration = Duration::from_secs(3);

/// A buffer the stream gave, held: a pointer only the PipeWire thread gives
/// back, and any thread reads under the lock.
struct Buffer(*mut pipewire::sys::pw_buffer);

// SAFETY: the buffer is given back only on the PipeWire thread, and read on
// another only under the [`Held`] lock, which the PipeWire thread takes
// before it gives the buffer back.
unsafe impl Send for Buffer {}

/// What one stream holds: rule 3.
#[derive(Default)]
struct Hold {
    /// The newest buffer, where one came.
    buffer: Option<Buffer>,
    /// Its format and its size, in pixels, once agreed.
    format: Option<(VideoFormat, u32, u32)>,
}

/// One stream's hold, shared between its PipeWire thread and the pictures.
#[derive(Default)]
struct Held {
    hold: Mutex<Hold>,
    /// Told when a first frame comes.
    came: Condvar,
}

/// The session's frames: rule 1.
pub struct Frames {
    held: Vec<Arc<Held>>,
    /// Told to end the PipeWire thread.
    quit: pipewire::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Whether a stream stopped or failed: rule 5.
    broken: Arc<AtomicBool>,
}

impl Frames {
    /// Connect to the portal's PipeWire remote `fd`, and a stream to each of
    /// `nodes` (each a node id, and the stream's serial where the portal
    /// gave one); `broken` is told where a stream stops.
    pub fn start(fd: OwnedFd, nodes: Vec<(u32, Option<u64>)>, broken: Arc<AtomicBool>) -> Result<Frames, String> {
        let held: Vec<Arc<Held>> = nodes.iter().map(|_| Arc::default()).collect();
        let (quit, quitting) = pipewire::channel::channel::<()>();
        let (started, starting) = std::sync::mpsc::channel::<Result<(), String>>();
        let thread = {
            let held = held.clone();
            let broken = broken.clone();
            std::thread::Builder::new()
                .name("diverge-remote-computer-link pipewire".to_string())
                .spawn(move || {
                    if let Err(why) = run(fd, &nodes, &held, &broken, quitting, &started) {
                        let _ = started.send(Err(why));
                    }
                    broken.store(true, Ordering::SeqCst);
                    // No buffer outlives its stream.
                    for held in &held {
                        held.hold.lock().unwrap_or_else(PoisonError::into_inner).buffer = None;
                    }
                })
                .map_err(|error| format!("The thread for the screen's frames could not be started: {error}."))?
        };
        match starting.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Frames { held, quit, thread: Some(thread), broken }),
            Ok(Err(why)) => Err(why),
            Err(_) => Err("The screen's frames could not be connected to in time.".to_string()),
        }
    }

    /// The newest frame of stream `index`, as RGBA, its size in pixels:
    /// rule 4.
    pub fn frame(&self, index: usize) -> Result<RgbaImage, String> {
        let held = self.held.get(index).ok_or("There is no such monitor.")?;
        let hold = held.hold.lock().unwrap_or_else(PoisonError::into_inner);
        let (hold, _) = held.came.wait_timeout_while(hold, FIRST_FRAME, |hold| hold.buffer.is_none() || hold.format.is_none()).unwrap_or_else(PoisonError::into_inner);
        if self.broken.load(Ordering::SeqCst) {
            return Err("The screen sharing ended; the next request asks for it again.".to_string());
        }
        let (Some(buffer), Some((format, width, height))) = (&hold.buffer, hold.format) else {
            return Err("A monitor has sent no picture yet.".to_string());
        };
        // SAFETY: the buffer is held, under the lock, and was mapped
        // (`MAP_BUFFERS`); its first data's chunk says where the frame is in
        // it, and every read is bounded by the data's size.
        unsafe { copied(buffer.0, format, width, height) }
    }
}

impl Drop for Frames {
    /// The PipeWire thread ends, and with it every stream.
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The frame in `buffer`, of `format`, `width` by `height` pixels, as RGBA.
///
/// # Safety
///
/// `buffer` is a buffer the stream gave and has not been given back, mapped.
unsafe fn copied(buffer: *mut pipewire::sys::pw_buffer, format: VideoFormat, width: u32, height: u32) -> Result<RgbaImage, String> {
    let unreadable = || "A monitor's picture could not be read.".to_string();
    // SAFETY: as the function's.
    let (data, chunk) = unsafe {
        let spa = (*buffer).buffer;
        if spa.is_null() || (*spa).n_datas == 0 || (*spa).datas.is_null() {
            return Err(unreadable());
        }
        let data = &*(*spa).datas;
        if data.data.is_null() || data.chunk.is_null() {
            return Err(unreadable());
        }
        (data, &*data.chunk)
    };
    let stride = if chunk.stride > 0 { chunk.stride as usize } else { width as usize * 4 };
    let offset = chunk.offset as usize % (data.maxsize.max(1) as usize);
    let available = (data.maxsize as usize).saturating_sub(offset);
    let row = width as usize * 4;
    if stride < row || available < stride * (height as usize - 1) + row {
        return Err(unreadable());
    }
    // SAFETY: the mapped data is `maxsize` bytes, and `offset` plus every
    // row read is within it, as checked just above.
    let bytes = unsafe { std::slice::from_raw_parts((data.data as *const u8).add(offset), available) };
    let (swap, opaque) = match format {
        VideoFormat::BGRx => (true, true),
        VideoFormat::BGRA => (true, false),
        VideoFormat::RGBx => (false, true),
        VideoFormat::RGBA => (false, false),
        _ => return Err(format!("A monitor's picture is in a format the link cannot read ({format:?}).")),
    };
    let mut pixels = Vec::with_capacity(row * height as usize);
    for line in 0..height as usize {
        for pixel in bytes[line * stride..line * stride + row].as_chunks::<4>().0 {
            let (red, blue) = if swap { (pixel[2], pixel[0]) } else { (pixel[0], pixel[2]) };
            pixels.extend_from_slice(&[red, pixel[1], blue, if opaque { 255 } else { pixel[3] }]);
        }
    }
    RgbaImage::from_raw(width, height, pixels).ok_or_else(unreadable)
}

/// The formats a stream accepts: rule 2.
fn formats() -> Result<Vec<u8>, String> {
    let object = pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        pod::property!(FormatProperties::VideoFormat, Choice, Enum, Id, VideoFormat::BGRx, VideoFormat::BGRx, VideoFormat::RGBx, VideoFormat::BGRA, VideoFormat::RGBA),
        pod::property!(FormatProperties::VideoSize, Choice, Range, Rectangle, Rectangle { width: 1920, height: 1080 }, Rectangle { width: 1, height: 1 }, Rectangle { width: LARGEST, height: LARGEST }),
        pod::property!(FormatProperties::VideoFramerate, Choice, Range, Fraction, Fraction { num: 30, denom: 1 }, Fraction { num: 0, denom: 1 }, Fraction { num: 60, denom: 1 }),
    );
    serialized(pod::Value::Object(object))
}

/// The buffers a stream accepts: shared memory, never DMA-BUF (rule 2).
fn buffers() -> Result<Vec<u8>, String> {
    let shared = (1 << pipewire::spa::sys::SPA_DATA_MemPtr) | (1 << pipewire::spa::sys::SPA_DATA_MemFd);
    let object = pod::Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![pod::Property { key: pipewire::spa::sys::SPA_PARAM_BUFFERS_dataType, flags: pod::PropertyFlags::empty(), value: pod::Value::Int(shared) }],
    };
    serialized(pod::Value::Object(object))
}

/// A pod's bytes.
fn serialized(value: pod::Value) -> Result<Vec<u8>, String> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &value).map(|(bytes, _)| bytes.into_inner()).map_err(|error| format!("The screen's stream could not be described: {error:?}."))
}

/// A PipeWire error, as a sentence beginning with `what`.
fn failed(what: &'static str) -> impl Fn(pipewire::Error) -> String {
    move |error| format!("{what}: {error}.")
}

/// The PipeWire thread: rules 1 to 3 and 5. `started` is told once every
/// stream is connected.
fn run(fd: OwnedFd, nodes: &[(u32, Option<u64>)], held: &[Arc<Held>], broken: &Arc<AtomicBool>, quitting: pipewire::channel::Receiver<()>, started: &std::sync::mpsc::Sender<Result<(), String>>) -> Result<(), String> {
    pipewire::init();
    let main_loop = pipewire::main_loop::MainLoopRc::new(None).map_err(failed("The screen's frames could not be listened for"))?;
    let context = pipewire::context::ContextRc::new(&main_loop, None).map_err(failed("The screen's frames could not be listened for"))?;
    let core = context.connect_fd_rc(fd, None).map_err(failed("The screen's frames could not be connected to"))?;
    let formats = formats()?;
    let buffers = buffers()?;
    let mut streams = Vec::with_capacity(nodes.len());
    for ((node, serial), held) in nodes.iter().zip(held) {
        let mut properties = pipewire::properties::properties! {
            *pipewire::keys::MEDIA_TYPE => "Video",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "Screen",
        };
        if let Some(serial) = serial {
            // `PW_KEY_TARGET_OBJECT`, by its name: a PipeWire older than
            // 0.3.44 ignores it, and the node id still finds the stream.
            properties.insert("target.object", serial.to_string());
        }
        let stream = StreamRc::new(core.clone(), "diverge-remote-computer-link", properties).map_err(failed("A monitor's stream could not be made"))?;
        let (on_state, on_param, on_process) = (broken.clone(), held.clone(), held.clone());
        let buffers = buffers.clone();
        let listener = stream
            .add_local_listener_with_user_data(())
            .state_changed(move |_, _, _, state| {
                if matches!(state, StreamState::Error(_) | StreamState::Unconnected) {
                    on_state.store(true, Ordering::SeqCst);
                }
            })
            .param_changed(move |stream, _, id, param| {
                let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) else { return };
                let Ok((MediaType::Video, MediaSubtype::Raw)) = format_utils::parse_format(param) else { return };
                let mut info = VideoInfoRaw::default();
                if info.parse(param).is_err() {
                    return;
                }
                let size = info.size();
                on_param.hold.lock().unwrap_or_else(PoisonError::into_inner).format = Some((info.format(), size.width, size.height));
                // Rule 2: shared memory only.
                if let Some(buffers) = Pod::from_bytes(&buffers) {
                    let _ = stream.update_params(&mut [buffers]);
                }
            })
            .process(move |stream, _| {
                // Rule 3: the newest buffer of those waiting, and every
                // other given back.
                let mut newest: *mut pipewire::sys::pw_buffer = std::ptr::null_mut();
                loop {
                    // SAFETY: a buffer dequeued here is given back here, or
                    // held, and given back when it is replaced.
                    let buffer = unsafe { stream.dequeue_raw_buffer() };
                    if buffer.is_null() {
                        break;
                    }
                    if !newest.is_null() {
                        // SAFETY: `newest` was dequeued from this stream.
                        unsafe { stream.queue_raw_buffer(newest) };
                    }
                    newest = buffer;
                }
                if newest.is_null() {
                    return;
                }
                // SAFETY: `newest` was just dequeued, and is not given back.
                let empty = unsafe {
                    let spa = (*newest).buffer;
                    spa.is_null() || (*spa).n_datas == 0 || (*spa).datas.is_null() || (*(*spa).datas).chunk.is_null() || (*(*(*spa).datas).chunk).size == 0
                };
                if empty {
                    // SAFETY: `newest` was dequeued from this stream.
                    unsafe { stream.queue_raw_buffer(newest) };
                    return;
                }
                let mut hold = on_process.hold.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(Buffer(old)) = hold.buffer.replace(Buffer(newest)) {
                    // SAFETY: the old one was dequeued from this stream, and
                    // no picture reads it: the lock is held.
                    unsafe { stream.queue_raw_buffer(old) };
                }
                drop(hold);
                on_process.came.notify_all();
            })
            .register()
            .map_err(failed("A monitor's stream could not be listened to"))?;
        let mut params = [Pod::from_bytes(&formats).ok_or("The screen's stream could not be described.")?];
        stream.connect(Direction::Input, Some(*node), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut params).map_err(failed("A monitor's stream could not be connected"))?;
        streams.push((stream, listener));
    }
    let _quit = quitting.attach(main_loop.loop_(), {
        let main_loop = main_loop.clone();
        move |()| main_loop.quit()
    });
    let _ = started.send(Ok(()));
    main_loop.run();
    // The held buffers are let go before their streams end.
    for held in held {
        held.hold.lock().unwrap_or_else(PoisonError::into_inner).buffer = None;
    }
    for (stream, _) in &streams {
        let _ = stream.disconnect();
    }
    Ok(())
}
