//! The link's connection to Remote-Computer: made, kept, and made again.
//!
//! The rules:
//!
//! 1. **The link dials out**, to the tool's WebSocket (`<address>/link`),
//!    with its key as `Authorization: Bearer <key>`, and says its hello
//!    first (the protocol's rule 1).
//! 2. **A key that is refused ends the link**: an answer of `401` or `403`
//!    to the connection is said, and the program exits with `1`, since
//!    trying again would be refused again.
//! 3. **Anything else that ends a connection is tried again**, after 1
//!    second, then 2, 4 and so on, to 30 at most; a connection that was made
//!    starts the wait at 1 second again.
//! 4. **The connection is watched**: a ping is sent every [`PING`], the
//!    tool's pings are answered (tungstenite does it as it reads), and a
//!    connection heard nothing from for [`SILENCE`] is taken as dropped.
//! 5. **Requests run beside each other**, each in a task of its own; their
//!    answers go back through the connection's one writer. A request that
//!    does not read is said, and ignored. The computer's lists of steps are
//!    done one list at a time ([`crate::screen`]), and shell commands as
//!    [`crate::shell`] says.
//! 6. **Every request is answered**, even where what does it fails or
//!    panics, unless the connection it came on is gone.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use remote_computer_protocol::{Action, Answer, FromLink, Hello, Outcome, Request, VERSION};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode, header};
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::print;
use crate::screen::Screen;
use crate::shell::Shells;

/// How often the link pings the tool: rule 4.
const PING: Duration = Duration::from_secs(20);

/// How long the link waits to hear anything before it takes the connection
/// as dropped: rule 4.
const SILENCE: Duration = Duration::from_secs(60);

/// How long a connection may take to be made.
const CONNECTING: Duration = Duration::from_secs(30);

/// The first wait before trying again, and the longest: rule 3.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// Where and how the link connects.
pub struct Options {
    /// The address the person gave: the tool's API URL.
    pub address: String,
    /// The WebSocket the link connects to: `<address>/link`, as `ws` or
    /// `wss`.
    pub socket: String,
    /// The key, which is never printed.
    pub key: String,
}

/// How a connection ended.
enum Ended {
    /// The key was refused, with this status: rule 2.
    Refused(StatusCode),
    /// It could not be made, and why.
    Unmade(String),
    /// It was made, and then lost, and why.
    Lost(String),
}

/// Keep the link connected for as long as it may be, and answer the
/// requests that come; the exit code of the program, where it must end.
pub async fn run(options: Options, screen: Screen, shells: Shells) -> i32 {
    let shells = Arc::new(shells);
    let mut wait = FIRST_WAIT;
    loop {
        match session(&options, &screen, &shells).await {
            Ended::Refused(status) => {
                print::note(&format!("the key was refused by {} ({status}): check the key, and start the link again", options.address));
                return 1;
            }
            Ended::Unmade(why) => print::note(&format!("could not connect to {} ({why}); trying again in {}s", options.address, wait.as_secs())),
            Ended::Lost(why) => {
                wait = FIRST_WAIT;
                print::note(&format!("lost the connection ({why}); reconnecting in {}s", wait.as_secs()));
            }
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

/// What the link says of itself and the computer: the protocol's rule 1.
async fn hello(screen: &Screen) -> Hello {
    let (desktop, monitors) = screen.desktop().await;
    Hello { protocol: VERSION, link: env!("CARGO_PKG_VERSION").to_string(), os: std::env::consts::OS.to_string(), arch: std::env::consts::ARCH.to_string(), host: host(), desktop, monitors, display: Some(screen.display().to_string()) }
}

/// The computer's name for itself.
fn host() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(unix)]
    let name = {
        let mut buffer = [0u8; 256];
        // SAFETY: the buffer is writable for its whole length, which is the
        // length given, and outlives the call.
        let written = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
        (written == 0).then(|| String::from_utf8_lossy(buffer.split(|byte| *byte == 0).next().unwrap_or_default()).into_owned())
    };
    #[cfg(not(any(windows, unix)))]
    let name: Option<String> = None;
    name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| "unknown".to_string())
}

/// One connection, from its making to its end.
async fn session(options: &Options, screen: &Screen, shells: &Arc<Shells>) -> Ended {
    let mut request = match options.socket.as_str().into_client_request() {
        Ok(request) => request,
        Err(error) => return Ended::Unmade(error.to_string()),
    };
    match HeaderValue::from_str(&format!("Bearer {}", options.key)) {
        Ok(value) => request.headers_mut().insert(header::AUTHORIZATION, value),
        Err(_) => return Ended::Unmade("the key cannot be sent in a header".to_string()),
    };
    let socket = match tokio::time::timeout(CONNECTING, tokio_tungstenite::connect_async(request)).await {
        Err(_) => return Ended::Unmade(format!("no answer in {}s", CONNECTING.as_secs())),
        Ok(Err(Error::Http(response))) if matches!(response.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => return Ended::Refused(response.status()),
        Ok(Err(Error::Http(response))) => return Ended::Unmade(format!("the server answered {}", response.status())),
        Ok(Err(error)) => return Ended::Unmade(error.to_string()),
        Ok(Ok((socket, _))) => socket,
    };
    let (mut sink, mut stream) = socket.split();
    // Rule 1: the hello, before anything else.
    let hello = FromLink::Hello(hello(screen).await);
    let text = match serde_json::to_string(&hello) {
        Ok(text) => text,
        Err(error) => return Ended::Unmade(format!("the hello could not be written: {error}")),
    };
    if let Err(error) = sink.send(Message::text(text)).await {
        return Ended::Unmade(format!("the hello could not be sent: {error}"));
    }
    print::note(&format!("connected to {}", options.address));
    let (answers, mut answered) = mpsc::unbounded_channel::<Answer>();
    let mut pings = tokio::time::interval_at(Instant::now() + PING, PING);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            // Rule 4.
            () = tokio::time::sleep_until(heard + SILENCE) => return Ended::Lost(format!("nothing heard for {}s", SILENCE.as_secs())),
            _ = pings.tick() => {
                if let Err(error) = sink.send(Message::Ping(Vec::new().into())).await {
                    return Ended::Lost(error.to_string());
                }
            }
            // Rule 5: the one writer.
            Some(answer) = answered.recv() => {
                let text = match serde_json::to_string(&FromLink::Answer(answer)) {
                    Ok(text) => text,
                    Err(error) => {
                        print::note(&format!("warning: an answer could not be written, and was not sent: {error}"));
                        continue;
                    }
                };
                if let Err(error) = sink.send(Message::text(text)).await {
                    return Ended::Lost(error.to_string());
                }
            }
            frame = stream.next() => {
                heard = Instant::now();
                match frame {
                    None => return Ended::Lost("the connection was closed".to_string()),
                    Some(Err(error)) => return Ended::Lost(error.to_string()),
                    Some(Ok(Message::Close(frame))) => {
                        let why = frame.map(|frame| frame.reason.to_string()).filter(|reason| !reason.is_empty());
                        return Ended::Lost(why.map_or_else(|| "the tool closed the connection".to_string(), |why| format!("the tool closed the connection: {}", print::clean(&why))));
                    }
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<Request>(&text) {
                        Ok(request) => answer(request, screen.clone(), shells.clone(), answers.clone()),
                        Err(error) => print::note(&format!("warning: a request could not be read, and was ignored: {error}")),
                    },
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

/// Do what `request` asks, in a task of its own, and send its answer to
/// `answers`: rules 5 and 6. A shell command is printed here; the steps of
/// the computer are printed by the desk, each as it begins.
fn answer(request: Request, screen: Screen, shells: Arc<Shells>, answers: mpsc::UnboundedSender<Answer>) {
    let shell = matches!(request.action, Action::Shell { .. });
    if let Action::Shell { command, .. } = &request.action {
        print::shell(&request.user, command);
    }
    tokio::spawn(async move {
        let Request { id, user, action } = request;
        let asker = user.clone();
        let work = tokio::spawn(async move {
            match action {
                Action::Shell { command, timeout_seconds, directory, environment } => shells.run(&command, timeout_seconds, directory.as_deref(), &environment).await,
                Action::Computer { steps } => screen.computer(&user, steps).await.map_or_else(Outcome::Error, Outcome::Computer),
            }
        });
        let outcome = work.await.unwrap_or_else(|_| Outcome::Error("The link failed while doing it.".to_string()));
        if let Outcome::Error(why) = &outcome {
            if shell {
                print::shell_failed(&asker, why);
            } else {
                print::note(&format!("{} · the computer's steps failed: {}", print::clean(&asker), print::clean(why)));
            }
        }
        let _ = answers.send(Answer { id, outcome });
    });
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request as Asked, Response};

    use super::*;

    /// Options for a link to a test's own server, on `port`.
    fn options(port: u16, key: &str) -> Options {
        Options { address: format!("http://127.0.0.1:{port}/tool"), socket: format!("ws://127.0.0.1:{port}/tool/link"), key: key.to_string() }
    }

    /// The screen, served on a thread of its own, and the shells, for a
    /// link under test.
    fn parts(name: &str) -> (Screen, Shells, std::path::PathBuf) {
        let (screen, desk) = crate::screen::desk(crate::screen::Backend::Unsupported("no screen in this test".to_string()), "unsupported");
        std::thread::spawn(move || desk.serve());
        let folder = std::env::temp_dir().join(format!("diverge-remote-computer-link-connection-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        (screen, Shells::new(folder.clone()), folder)
    }

    #[tokio::test]
    async fn the_link_says_hello_and_answers_what_it_is_asked() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("the port").port();
        let (screen, shells, folder) = parts("answers");
        let link = tokio::spawn(run(options(port, "the-key"), screen, shells));
        let (stream, _) = listener.accept().await.expect("the link connects");
        let checked = |request: &Asked, response: Response| -> Result<Response, ErrorResponse> {
            assert_eq!(request.uri().path(), "/tool/link");
            assert_eq!(request.headers().get("authorization").and_then(|value| value.to_str().ok()), Some("Bearer the-key"));
            Ok(response)
        };
        let mut socket = tokio_tungstenite::accept_hdr_async(stream, checked).await.expect("the handshake");
        let Some(Ok(Message::Text(hello))) = socket.next().await else { panic!("no hello") };
        let FromLink::Hello(hello) = serde_json::from_str::<FromLink>(&hello).expect("a hello") else { panic!("not a hello: {hello}") };
        assert_eq!((hello.protocol, hello.link.as_str(), hello.os.as_str()), (VERSION, env!("CARGO_PKG_VERSION"), std::env::consts::OS));
        // A request that does not read is ignored; the next is answered.
        socket.send(Message::text("{\"not\": \"a request\"}")).await.expect("sent");
        let request = Request { id: 7, user: "agent Test".into(), action: Action::Shell { command: "echo linked".into(), timeout_seconds: 60, directory: None, environment: Default::default() } };
        socket.send(Message::text(serde_json::to_string(&request).expect("JSON"))).await.expect("sent");
        let answer = loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => break serde_json::from_str::<FromLink>(&text).expect("an answer"),
                Some(Ok(_)) => continue,
                other => panic!("no answer: {other:?}"),
            }
        };
        let FromLink::Answer(Answer { id: 7, outcome: Outcome::Shell(shelled) }) = answer else { panic!("{answer:?}") };
        assert_eq!((shelled.output.trim(), shelled.exit_code), ("linked", Some(0)));
        link.abort();
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[tokio::test]
    async fn a_refused_key_ends_the_link() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("the port").port();
        let (screen, shells, folder) = parts("refused");
        let link = tokio::spawn(run(options(port, "a-wrong-key"), screen, shells));
        let (stream, _) = listener.accept().await.expect("the link connects");
        let refuse = |_: &Asked, _: Response| -> Result<Response, ErrorResponse> {
            let mut refused = ErrorResponse::new(None);
            *refused.status_mut() = StatusCode::UNAUTHORIZED;
            Err(refused)
        };
        let _ = tokio_tungstenite::accept_hdr_async(stream, refuse).await;
        let code = tokio::time::timeout(Duration::from_secs(10), link).await.expect("the link ends").expect("it ran");
        assert_eq!(code, 1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
