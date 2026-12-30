//! The request for a computer's link: asking whom the arguments' `requests`
//! name to start it, while it is not running.
//!
//! The rules:
//!
//! 1. **Asked of whom `requests` names, and of nobody else**, since it holds
//!    the computer's key; and of nobody where it names nobody. It takes no
//!    answer.
//! 2. **One request per computer whose link is not connected**, once it has
//!    not been for [`GRACE`]: a link that connects again within it asks
//!    nothing. A computer is not connected from when its link ended, or from
//!    when Remote-Computer first looked at it and found no link.
//! 3. **Withdrawn when its link connects**, and when the computer is
//!    removed.
//! 4. **It says how to link the computer**: when its link was last
//!    connected, or that it never was; the command that starts the link,
//!    with the address and the computer's key; the downloads of the link
//!    this release hands out; how to set the link up as a service; and a
//!    link to the log of whoever added the computer, to ask them to remove
//!    it where it is no longer used.
//! 5. **It stays true.** The computers are looked at each [`MINUTE`], and
//!    at once when a link connects or ends and when a computer is renamed or
//!    removed. A request whose text changed (the computer renamed, the
//!    address moved) is made again, and so is one the civilization let go.
//! 6. **What the authorizer refuses is not asked again** until the container
//!    next starts: no request is made after, and those standing stay as they
//!    are. Any other failure is tried again at the next look. Either way
//!    [`Asks::not_asked`] says why, which the admin's `list_computers`
//!    answers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::client::Cancel;
use diverge_sdk::civilization::endpoints::requests::create::client::request::Only;
use diverge_sdk::civilization::endpoints::requests::create::server::response::Frame;
use diverge_sdk::civilization::link::{Agent, Link, Tab, Target};
use futures_util::StreamExt as _;
use remote_computer_protocol as protocol;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

use crate::Arguments;
use crate::caller::User;
use crate::failure::Failure;
use crate::register;
use crate::server::State;
use crate::store::{self, Unlinked};

/// How long a link may be gone before its computer's request is made:
/// rule 2.
pub const GRACE: Duration = Duration::from_secs(60);

/// How long between looks: rule 5.
pub const MINUTE: Duration = Duration::from_secs(60);

/// The requests standing, and since when each computer has had no link.
#[derive(Default)]
pub struct Asks {
    inner: Mutex<Inner>,
    changed: Notify,
}

#[derive(Default)]
struct Inner {
    /// Each request standing, by its computer's id.
    held: HashMap<i64, Held>,
    /// Since when each computer has had no link: rule 2.
    down: HashMap<i64, Instant>,
    /// Why the last request that was wanted was not made: rule 6.
    not_asked: Option<String>,
    /// Whether that was the authorizer's refusal.
    refused: bool,
}

impl Inner {
    /// A request that was wanted was not made, for `failure`: rule 6.
    fn failed(&mut self, failure: &Failure) {
        self.not_asked = Some(failure.to_string());
        self.refused |= matches!(failure, Failure::Unauthorized(..));
    }
}

/// One request standing: what it says, what withdraws it, and whether the
/// civilization let it go.
struct Held {
    text: String,
    cancel: Cancel,
    gone: Arc<AtomicBool>,
}

impl Asks {
    /// The link of `computer` connected: its request is withdrawn (rule 3).
    pub async fn up(&self, computer: i64) {
        self.inner.lock().await.down.remove(&computer);
        self.changed.notify_one();
    }

    /// The link of `computer` ended: its request is made once [`GRACE`]
    /// has passed (rule 2).
    pub async fn down(&self, computer: i64) {
        self.inner.lock().await.down.insert(computer, Instant::now());
        self.changed.notify_one();
    }

    /// Why nobody could be asked to start a link that is not running,
    /// where that is so: rule 6.
    pub async fn not_asked(&self) -> Option<String> {
        self.inner.lock().await.not_asked.clone()
    }

    /// A computer was renamed or removed: rule 5.
    pub fn changed(&self) {
        self.changed.notify_one();
    }
}

/// Rules 1 to 5, from the registration on, for the container's life.
pub async fn run(state: Arc<State>) {
    let registered = loop {
        if let Some(registered) = register::registered() {
            break registered;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    // Rule 1.
    let Ok(arguments) = serde_json::from_value::<Arguments>(registered.arguments.clone()) else { return };
    let Some(to) = arguments.requests.to() else { return };
    loop {
        let wait = match look(&state, registered, &to).await {
            Ok(next) => next,
            Err(failure) => {
                eprintln!("asked: the computers could not be looked at: {failure}");
                MINUTE
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = state.asks.changed.notified() => {}
        }
    }
}

/// One look at every computer: each request made, kept, made again or
/// withdrawn, as rules 2 to 5 say. How long until the next look is due.
async fn look(state: &State, registered: &Request, to: &Only) -> Result<Duration, Failure> {
    let pool = state.store.pool(&state.client).await?;
    let computers = store::unlinked(pool).await?;
    let now = Instant::now();
    let mut next = MINUTE;
    let mut unlinked: Vec<&Unlinked> = Vec::new();
    let refused = {
        let mut inner = state.asks.inner.lock().await;
        let ids: HashSet<i64> = computers.iter().map(|computer| computer.id).collect();
        inner.down.retain(|id, _| ids.contains(id));
        for computer in &computers {
            if state.links.get(computer.id).await.is_some() {
                inner.down.remove(&computer.id);
                continue;
            }
            let waited = now.duration_since(*inner.down.entry(computer.id).or_insert(now));
            if waited < GRACE {
                next = next.min(GRACE - waited);
                continue;
            }
            unlinked.push(computer);
        }
        if unlinked.is_empty() && !inner.refused {
            inner.not_asked = None;
        }
        inner.refused
    };
    // What stands already, for the computers still not linked.
    let mut wanted: HashMap<i64, String> = {
        let inner = state.asks.inner.lock().await;
        unlinked.iter().filter_map(|computer| Some((computer.id, inner.held.get(&computer.id)?.text.clone()))).collect()
    };
    // Rule 6: once refused, it stays so, and nothing is asked.
    if !refused && !unlinked.is_empty() {
        // The address is asked for only where it is to be said.
        match state.civilization.address(&state.client, registered).await {
            Ok(Some(address)) => wanted = unlinked.iter().map(|computer| (computer.id, text(computer, &address))).collect(),
            // A computer is added only where the API is exposed; where it
            // is not now, there is no address to say, and nothing is asked.
            Ok(None) => {
                wanted.clear();
                state.asks.inner.lock().await.not_asked = Some("Remote-Computer's API is not exposed now, so there is no address to link a computer to".to_string());
            }
            Err(failure) => {
                eprintln!("asked: the address could not be read: {failure}");
                state.asks.inner.lock().await.failed(&failure);
            }
        }
    }
    // Rules 3 and 5: withdrawn where not wanted, let go, or changed.
    let stale: Vec<Held> = {
        let mut inner = state.asks.inner.lock().await;
        let ids: Vec<i64> = inner.held.iter().filter(|(id, held)| held.gone.load(Ordering::Relaxed) || wanted.get(id) != Some(&held.text)).map(|(id, _)| *id).collect();
        ids.into_iter().filter_map(|id| inner.held.remove(&id)).collect()
    };
    for held in stale {
        let _ = held.cancel.cancel().await;
    }
    // Rule 2: made where wanted and not standing.
    for (id, text) in wanted {
        {
            let inner = state.asks.inner.lock().await;
            if inner.refused {
                break;
            }
            if inner.held.contains_key(&id) {
                continue;
            }
        }
        match state.civilization.ask(&state.client, to, &text).await {
            Ok((mut said, cancel)) => {
                let gone = Arc::new(AtomicBool::new(false));
                let flag = gone.clone();
                tokio::spawn(async move {
                    while let Some(Ok(Frame::Created(_) | Frame::Responded(_))) = said.next().await {}
                    flag.store(true, Ordering::Relaxed);
                });
                let mut inner = state.asks.inner.lock().await;
                inner.held.insert(id, Held { text, cancel, gone });
                inner.not_asked = None;
            }
            Err(failure) => {
                eprintln!("asked: the request for a computer's link could not be made: {failure}");
                state.asks.inner.lock().await.failed(&failure);
            }
        }
    }
    Ok(next)
}

/// Whoever added a computer, as a link names them: an agent, by its log.
fn adder(user: &User) -> Target {
    match user {
        User::Agent { template, index } => Target::Agent(Agent { template: template.clone(), index: u64::try_from(*index).unwrap_or_default() }),
    }
}

/// What the request for `computer`'s link says: rule 4.
pub fn text(computer: &Unlinked, address: &str) -> String {
    let when = match computer.last_seen {
        Some(seen) => format!("Its link was last connected {}.", seen.format("%Y-%m-%d %H:%M UTC")),
        None => format!("Its link has never connected since the computer was added, {}.", computer.created_at.format("%Y-%m-%d %H:%M UTC")),
    };
    let remove = match Link::new(adder(&computer.added_by), Tab::Logs) {
        Some(link) => format!("If this computer is no longer used, ask [whoever added it]({link}) to remove it."),
        None => "If this computer is no longer used, ask whoever added it to remove it.".to_string(),
    };
    format!(
        "The computer `{name}` is not linked to Remote-Computer, so no one can use it: its link is not running. {when}\n\n\
         To link it, download the link {link} for its system and unpack it:\n\n{downloads}\n\n\
         Then start it with this, and keep it running (`.\\diverge-remote-computer-link.exe` on Windows):\n\n\
         ```text\n{command}\n```\n\n\
         To have it start by itself with the computer, set it up as a service: [setting up the link]({setup}).\n\n\
         Whoever has this key can link a computer in this one's place: keep it to yourself.\n\n\
         {remove}",
        name = computer.name,
        link = protocol::LINK,
        downloads = protocol::downloads(),
        command = protocol::command(address, &computer.key),
        setup = protocol::SETUP,
    )
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone as _, Utc};

    use super::*;

    fn computer(last_seen: Option<chrono::DateTime<Utc>>) -> Unlinked {
        Unlinked {
            id: 1,
            name: "desk".into(),
            key: "k3y".into(),
            added_by: User::Agent { template: "9f2c".into(), index: 2 },
            created_at: Utc.with_ymd_and_hms(2026, 12, 18, 9, 30, 0).unwrap(),
            last_seen,
        }
    }

    #[test]
    fn the_request_says_how_to_link_the_computer() {
        let text = text(&computer(None), "https://x.example/a/b");
        assert!(text.contains("```text\ndiverge-remote-computer-link --url https://x.example/a/b --key k3y\n```"), "{text}");
        assert!(text.contains("never connected since the computer was added, 2026-12-18 09:30 UTC"), "{text}");
        assert_eq!(text.matches(protocol::DOWNLOADS).count(), protocol::ASSETS.len());
        assert!(text.contains(protocol::SETUP));
        assert!(text.contains("[whoever added it](diverge://agents/9f2c/2/logs)"), "{text}");
        assert!(text.contains("keep it to yourself"));
    }

    #[test]
    fn the_request_says_when_the_link_was_last_connected() {
        let text = text(&computer(Some(Utc.with_ymd_and_hms(2026, 12, 18, 14, 5, 0).unwrap())), "https://x.example/a/b");
        assert!(text.contains("Its link was last connected 2026-12-18 14:05 UTC."), "{text}");
        assert!(!text.contains("never connected"));
    }

    #[tokio::test]
    async fn only_a_refusal_ends_the_asking() {
        let asks = Asks::default();
        assert_eq!(asks.not_asked().await, None);
        asks.inner.lock().await.failed(&Failure::Civilization("it is gone".into()));
        assert_eq!(asks.not_asked().await.as_deref(), Some("the civilization: it is gone"));
        assert!(!asks.inner.lock().await.refused);
        asks.inner.lock().await.failed(&Failure::Unauthorized("ask", Some("not today".into())));
        assert_eq!(asks.not_asked().await.as_deref(), Some("this Remote-Computer is not authorized to ask: not today"));
        assert!(asks.inner.lock().await.refused);
    }
}
