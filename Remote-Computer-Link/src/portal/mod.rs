//! The desktop portal (xdg-desktop-portal): how the link sees and works the
//! screen on GNOME's and KDE's Wayland, where nothing else may.
//!
//! The rules:
//!
//! 1. **One combined session**: RemoteDesktop for the keyboard and the
//!    pointer, with every monitor's ScreenCast in it ([`session`]).
//! 2. **The person approves it once**, on the computer's own screen, and the
//!    approval is remembered in a restore token ([`token`]), under the link's
//!    own application id ([`identity`]).
//! 3. **Pictures come from the session's PipeWire streams**, a monitor each
//!    ([`frames`]), placed where the portal says the monitors are
//!    ([`places`]).
//! 4. **Input is the portal's own**, keys as X keysyms ([`keysyms`]).
//!
//! What can be checked anywhere is compiled everywhere, and tested; what
//! talks to the desktop is Linux's alone.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

pub mod identity;
pub mod keysyms;
pub mod places;
pub mod token;

#[cfg(target_os = "linux")]
mod frames;
#[cfg(target_os = "linux")]
mod session;

#[cfg(target_os = "linux")]
pub use session::{Portal, probe};
