//! The program run on a computer: it links the computer to Remote-Computer,
//! and does what its users ask of it, by shell and by screen.
//!
//! The person who runs it allows this: it does what it is asked without
//! asking, and prints each thing as it does it ([`print`]). Closing it ends
//! the access.
//!
//! The rules:
//!
//! 1. **It is started with an address and a key**:
//!    `diverge-remote-computer-link --url <address> --key <key>`, or the variables
//!    `REMOTE_COMPUTER_URL` and `REMOTE_COMPUTER_KEY`; a flag wins over its
//!    variable. `--help` says so. Arguments that are not these are said, and
//!    the program exits with `2`.
//! 2. **The address is the tool's API URL**, `http` or `https`; the link's
//!    WebSocket is `<address>/link`, as `ws` or `wss`.
//! 3. **It connects, and stays connected** ([`connection`]), until it is
//!    closed or its key is refused (exit `1`).
//! 4. **The screen is served on the main thread** ([`screen`]), seen and
//!    worked as [`backend`] chooses, and everything else on a runtime beside
//!    it.
//! 5. **It ends cleanly**: on Ctrl+C, its window closed, a shutdown or a
//!    logoff, a `SIGTERM` or a `SIGHUP`, and a key refused, it removes its
//!    temporary folder ([`files`]) and exits.

mod backend;
mod connection;
mod files;
mod portal;
mod print;
mod screen;
mod shell;

use std::io::Write as _;

use connection::Options;

/// What `--help` prints.
const USAGE: &str = "\
diverge-remote-computer-link: link this computer to Remote-Computer, so that its users
(agents and people) can use it by its shell and its screen.

usage: diverge-remote-computer-link --url <address> --key <key>

  --url <address>  the tool's API address, such as https://host/...;
                   or the variable REMOTE_COMPUTER_URL
  --key <key>      the key the tool gave for this computer;
                   or the variable REMOTE_COMPUTER_KEY
  --help           print this

While it runs, anything its users ask is done without asking you, and printed
here as it is done: shell commands, screenshots, the mouse and the keyboard.
Close it to end their access.
";

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// `--help`.
    Help,
    /// The link, at this address with this key.
    Link { address: String, key: String },
}

/// Read the arguments, with `variable` the environment: rule 1. The error is
/// what to say.
fn asked(arguments: &[String], variable: impl Fn(&str) -> Option<String>) -> Result<Asked, String> {
    let (mut url, mut key) = (None, None);
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (argument.as_str(), None),
        };
        let slot = match name {
            "--help" | "-h" if inline.is_none() => return Ok(Asked::Help),
            "--url" => &mut url,
            "--key" => &mut key,
            _ => return Err(format!("`{}` is not an argument this program takes", print::clean(argument))),
        };
        let value = match inline {
            Some(value) => value,
            None => arguments.next().cloned().ok_or_else(|| format!("`{name}` is followed by its value"))?,
        };
        *slot = Some(value);
    }
    let url = url.or_else(|| variable("REMOTE_COMPUTER_URL")).filter(|url| !url.trim().is_empty()).ok_or("the address is missing: give `--url <address>`, or set REMOTE_COMPUTER_URL")?;
    let key = key.or_else(|| variable("REMOTE_COMPUTER_KEY")).filter(|key| !key.trim().is_empty()).ok_or("the key is missing: give `--key <key>`, or set REMOTE_COMPUTER_KEY")?;
    Ok(Asked::Link { address: url.trim().to_string(), key: key.trim().to_string() })
}

/// The link's WebSocket for the tool at `address`: rule 2.
fn socket(address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    let (scheme, rest) = address.split_once("://").ok_or_else(|| format!("`{}` is not an address: it starts with https:// or http://", print::clean(address)))?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        _ => return Err(format!("`{}` is not an address this program connects to: it starts with https:// or http://", print::clean(address))),
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || rest.contains(['?', '#']) || rest.chars().any(char::is_whitespace) {
        return Err(format!("`{}` is not an address: it is the tool's API address, with no query", print::clean(address)));
    }
    let socket = format!("{scheme}://{rest}/link");
    socket.parse::<tokio_tungstenite::tungstenite::http::Uri>().map_err(|error| format!("`{}` is not an address: {error}", print::clean(address)))?;
    Ok(socket)
}

/// The program: rules 1 to 4.
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (address, key) = match asked(&arguments, |name| std::env::var(name).ok()) {
        Ok(Asked::Help) => {
            let _ = write!(std::io::stdout(), "{USAGE}");
            return;
        }
        Ok(Asked::Link { address, key }) => (address, key),
        Err(why) => {
            let _ = writeln!(std::io::stderr(), "diverge-remote-computer-link: {why}\nusage: diverge-remote-computer-link --url <address> --key <key> (or --help)");
            std::process::exit(2);
        }
    };
    let socket = match socket(&address) {
        Ok(socket) => socket,
        Err(why) => {
            let _ = writeln!(std::io::stderr(), "diverge-remote-computer-link: {why}");
            std::process::exit(2);
        }
    };
    if key.chars().any(|character| character.is_control() || !character.is_ascii()) {
        let _ = writeln!(std::io::stderr(), "diverge-remote-computer-link: the key is letters, digits and punctuation, with no spaces or other characters");
        std::process::exit(2);
    }
    // Before anything measures the screen: see `screen`'s rule 2.
    #[cfg(windows)]
    let _ = enigo::set_dpi_awareness();
    // One cryptography for TLS, whatever else the build has: ring, which
    // builds for every platform with no tools beyond a C compiler. rustls
    // marks it deprecated for having no post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "diverge-remote-computer-link: the runtime could not be started: {error}");
            std::process::exit(1);
        }
    };
    print::note(&format!("diverge-remote-computer-link {}: every action its users take on this computer is printed here; close this window or press Ctrl+C to end their access", env!("CARGO_PKG_VERSION")));
    // How the screen is seen and worked: see `backend`.
    let choice = backend::choose(
        std::env::consts::OS,
        std::env::var("DISPLAY").ok().as_deref(),
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
        std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
        || portal_answers(runtime.handle()),
    );
    let seen = match choice {
        backend::Choice::Os(_) => screen::Backend::Os { enigo: None },
        #[cfg(target_os = "linux")]
        backend::Choice::Portal => screen::Backend::Portal(Box::new(portal::Portal::new(runtime.handle().clone()))),
        #[cfg(not(target_os = "linux"))]
        backend::Choice::Portal => screen::Backend::Unsupported(backend::unsupported(None)),
        backend::Choice::Unsupported => {
            let why = backend::unsupported(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref());
            print::note(&why);
            screen::Backend::Unsupported(why)
        }
        backend::Choice::Headless => {
            print::note(backend::NONE);
            screen::Backend::Unsupported(backend::NONE.to_string())
        }
    };
    let (screen, desk) = screen::desk(seen, choice.display());
    let (folder, held) = match files::own() {
        Ok(own) => own,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "diverge-remote-computer-link: the folder for shell commands' files could not be made in {}: {error}", std::env::temp_dir().display());
            std::process::exit(1);
        }
    };
    let shells = shell::Shells::new(folder.clone());
    // Rule 5.
    let ended = folder.clone();
    runtime.spawn(async move {
        stopped().await;
        print::note("stopped: no one has access to this computer through the link now");
        files::remove(&ended);
        std::process::exit(0);
    });
    runtime.spawn(async move {
        let code = connection::run(Options { address, socket, key }, screen, shells).await;
        files::remove(&folder);
        std::process::exit(code);
    });
    // Rule 4: until no one is left to ask it. The folder's lock is held as
    // long.
    desk.serve();
    drop(held);
}

/// Whether the desktop portal answers, offering what the link needs: on
/// Linux alone.
fn portal_answers(runtime: &tokio::runtime::Handle) -> bool {
    #[cfg(target_os = "linux")]
    return portal::probe(runtime);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = runtime;
        false
    }
}

/// Until the person, or the system, ends the link: rule 5. A signal that
/// cannot be listened for is not waited on; where none can, never.
async fn stopped() {
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
        let (mut c, mut broken, mut closed) = (ctrl_c().ok(), ctrl_break().ok(), ctrl_close().ok());
        let (mut logged_off, mut shut_down) = (ctrl_logoff().ok(), ctrl_shutdown().ok());
        tokio::select! {
            Some(()) = async { c.as_mut()?.recv().await } => {}
            Some(()) = async { broken.as_mut()?.recv().await } => {}
            Some(()) = async { closed.as_mut()?.recv().await } => {}
            Some(()) = async { logged_off.as_mut()?.recv().await } => {}
            Some(()) = async { shut_down.as_mut()?.recv().await } => {}
            else => std::future::pending::<()>().await,
        }
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (mut interrupted, mut terminated, mut hung_up) = (signal(SignalKind::interrupt()).ok(), signal(SignalKind::terminate()).ok(), signal(SignalKind::hangup()).ok());
        tokio::select! {
            Some(()) = async { interrupted.as_mut()?.recv().await } => {}
            Some(()) = async { terminated.as_mut()?.recv().await } => {}
            Some(()) = async { hung_up.as_mut()?.recv().await } => {}
            else => std::future::pending::<()>().await,
        }
    }
    #[cfg(not(any(windows, unix)))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(arguments: &[&str]) -> Vec<String> {
        arguments.iter().map(|argument| argument.to_string()).collect()
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn the_arguments_are_read_and_a_flag_wins_over_its_variable() {
        let link = |address: &str, key: &str| Ok(Asked::Link { address: address.into(), key: key.into() });
        assert_eq!(asked(&strings(&["--url", "https://a/b", "--key", "k"]), none), link("https://a/b", "k"));
        assert_eq!(asked(&strings(&["--url=https://a/b", "--key=k=1"]), none), link("https://a/b", "k=1"));
        let variables = |name: &str| Some(if name == "REMOTE_COMPUTER_URL" { "https://env/x".to_string() } else { "env-key".to_string() });
        assert_eq!(asked(&[], variables), link("https://env/x", "env-key"));
        assert_eq!(asked(&strings(&["--key", "flag-key"]), variables), link("https://env/x", "flag-key"));
        assert_eq!(asked(&strings(&["--help"]), none), Ok(Asked::Help));
        assert_eq!(asked(&strings(&["--url", "https://a", "-h"]), none), Ok(Asked::Help));
        assert!(asked(&strings(&["--url", "https://a"]), none).is_err_and(|why| why.contains("key is missing")));
        assert!(asked(&strings(&["--key", "k"]), none).is_err_and(|why| why.contains("address is missing")));
        assert!(asked(&strings(&["--url"]), none).is_err_and(|why| why.contains("followed by its value")));
        assert!(asked(&strings(&["--bogus"]), none).is_err_and(|why| why.contains("--bogus")));
    }

    #[test]
    fn the_socket_is_the_address_link() {
        assert_eq!(socket("https://ns3067896.ip-217-182-174.eu/23c8/775b/0b57").as_deref(), Ok("wss://ns3067896.ip-217-182-174.eu/23c8/775b/0b57/link"));
        assert_eq!(socket("http://localhost:8080/a/").as_deref(), Ok("ws://localhost:8080/a/link"));
        assert_eq!(socket("HTTPS://host").as_deref(), Ok("wss://host/link"));
        for bad in ["host/path", "ftp://host", "https://", "https:///path", "https://host/a?b=c", "https://ho st/"] {
            assert!(socket(bad).is_err(), "{bad}");
        }
    }
}
