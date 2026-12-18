//! How the link sees and works the screen, chosen once, as it starts.
//!
//! The rules:
//!
//! 1. **Windows and macOS are the system's own** (xcap and enigo), and so is
//!    **Linux on X11**: where `DISPLAY` is set and `WAYLAND_DISPLAY` is not,
//!    or `XDG_SESSION_TYPE` is `x11`.
//! 2. **Linux on Wayland is the desktop portal's** where its RemoteDesktop
//!    portal answers: GNOME and KDE (and COSMIC, untried). It is asked only
//!    what it offers, which asks the person nothing.
//! 3. **Any other Wayland desktop is unsupported**: the hello says so, every
//!    computer step fails with [`unsupported`]'s sentence, and the link
//!    prints it once as it starts. The shell still works.
//! 4. **Linux with neither `DISPLAY` nor `WAYLAND_DISPLAY` has no display**,
//!    a server's as a rule: the hello says `none`, every computer step fails
//!    with [`NONE`], and the link prints it once as it starts. The shell
//!    still works.

/// The choice: rules 1 to 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The system's own, said in the hello as `windows`, `macos` or `x11`.
    Os(&'static str),
    /// The desktop portal, said as `wayland`.
    Portal,
    /// None, said as `unsupported`.
    Unsupported,
    /// No display at all, said as `none`: rule 4.
    Headless,
}

/// What every computer step answers on a computer with no display: rule 4.
pub const NONE: &str = "this computer has no display, so there is no screen to see or work: only the shell works";

impl Choice {
    /// How the hello says it.
    pub fn display(self) -> &'static str {
        match self {
            Choice::Os(display) => display,
            Choice::Portal => "wayland",
            Choice::Unsupported => "unsupported",
            Choice::Headless => "none",
        }
    }
}

/// The choice on `os` (`std::env::consts::OS`), with the session's
/// `DISPLAY`, `WAYLAND_DISPLAY` and `XDG_SESSION_TYPE`, and whether the
/// RemoteDesktop portal `answers` (asked only on Wayland).
pub fn choose(os: &str, display: Option<&str>, wayland_display: Option<&str>, session_type: Option<&str>, answers: impl FnOnce() -> bool) -> Choice {
    match os {
        "windows" => Choice::Os("windows"),
        "macos" => Choice::Os("macos"),
        _ => {
            let set = |value: Option<&str>| value.is_some_and(|value| !value.trim().is_empty());
            let wayland = set(wayland_display);
            let x11 = session_type.is_some_and(|kind| kind.trim().eq_ignore_ascii_case("x11"));
            if !wayland && !set(display) {
                Choice::Headless
            } else if !wayland || x11 {
                Choice::Os("x11")
            } else if answers() {
                Choice::Portal
            } else {
                Choice::Unsupported
            }
        }
    }
}

/// What every computer step answers on an unsupported desktop, named by its
/// `XDG_CURRENT_DESKTOP`: rule 3.
pub fn unsupported(desktop: Option<&str>) -> String {
    let desktop = desktop.map(str::trim).filter(|desktop| !desktop.is_empty()).unwrap_or("unknown");
    format!("this desktop ({desktop}) is not supported yet: GNOME and KDE on Wayland, and X11, are; the shell works")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_is_chosen_from_the_session() {
        let never = || -> bool { panic!("the portal is asked only on Wayland") };
        let x = Some(":0");
        assert_eq!(choose("windows", None, Some("wayland-0"), None, never), Choice::Os("windows"));
        assert_eq!(choose("macos", None, None, None, never), Choice::Os("macos"));
        // X11: a display and no Wayland display, or a session that says it is X11.
        assert_eq!(choose("linux", x, None, Some("x11"), never), Choice::Os("x11"));
        assert_eq!(choose("linux", x, None, None, never), Choice::Os("x11"));
        assert_eq!(choose("linux", x, Some(""), Some("wayland"), never), Choice::Os("x11"));
        assert_eq!(choose("linux", x, Some("wayland-0"), Some("X11"), never), Choice::Os("x11"));
        // Wayland: the portal where it answers, and nothing where it does not.
        assert_eq!(choose("linux", None, Some("wayland-0"), Some("wayland"), || true), Choice::Portal);
        assert_eq!(choose("linux", x, Some("wayland-0"), None, || true), Choice::Portal);
        assert_eq!(choose("linux", None, Some("wayland-1"), Some("wayland"), || false), Choice::Unsupported);
        // No display at all: a server's.
        assert_eq!(choose("linux", None, None, None, never), Choice::Headless);
        assert_eq!(choose("linux", Some(" "), Some(""), Some("tty"), never), Choice::Headless);
        assert_eq!(choose("linux", None, None, Some("x11"), never), Choice::Headless, "a session that says X11 with no display has none");
        assert_eq!([Choice::Os("x11"), Choice::Portal, Choice::Unsupported, Choice::Headless].map(Choice::display), ["x11", "wayland", "unsupported", "none"]);
    }

    #[test]
    fn an_unsupported_desktop_is_named() {
        assert_eq!(unsupported(Some("Hyprland")), "this desktop (Hyprland) is not supported yet: GNOME and KDE on Wayland, and X11, are; the shell works");
        assert!(unsupported(None).contains("(unknown)"));
        assert!(unsupported(Some(" ")).contains("(unknown)"));
    }
}
