//! The request for a computer's link: asking whom the arguments' `requests`
//! reach to start it, while it is not running.
//!
//! The rules:
//!
//! 1. **Asked of whom `requests` reaches**, and of nobody where it reaches
//!    nobody. It takes no answer.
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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::client::Cancel;
use diverge_sdk::civilization::endpoints::requests::create::server::response::Frame;
use diverge_sdk::civilization::link::{Agent, Link, Tab, Target};
use diverge_sdk::shared::Identity;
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
    if arguments.requests.is_empty() {
        return;
    }
    loop {
        let wait = match look(&state, registered).await {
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
async fn look(state: &State, registered: &Request) -> Result<Duration, Failure> {
    let pool = state.store.pool(&state.client).await?;
    let computers = store::unlinked(pool).await?;
    let address = state.civilization.address(&state.client, registered).await?;
    let now = Instant::now();
    let mut next = MINUTE;
    let mut wanted: HashMap<i64, String> = HashMap::new();
    {
        let mut inner = state.asks.inner.lock().await;
        let ids: HashSet<i64> = computers.iter().map(|computer| computer.id).collect();
        inner.down.retain(|id, _| ids.contains(id));
        for computer in &computers {
            if state.links.get(computer.id).is_some() {
                inner.down.remove(&computer.id);
                continue;
            }
            let waited = now.duration_since(*inner.down.entry(computer.id).or_insert(now));
            if waited < GRACE {
                next = next.min(GRACE - waited);
                continue;
            }
            // A computer is added only where the API is exposed; where it
            // is not now, there is no address to say, and nothing is asked.
            if let Some(address) = &address {
                wanted.insert(computer.id, text(computer, address));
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
        if state.asks.inner.lock().await.held.contains_key(&id) {
            continue;
        }
        match state.civilization.ask(&state.client, &text).await {
            Ok((mut said, cancel)) => {
                let gone = Arc::new(AtomicBool::new(false));
                let flag = gone.clone();
                tokio::spawn(async move {
                    while let Some(Ok(Frame::Created(_) | Frame::Responded(_))) = said.next().await {}
                    flag.store(true, Ordering::Relaxed);
                });
                state.asks.inner.lock().await.held.insert(id, Held { text, cancel, gone });
            }
            Err(failure) => eprintln!("asked: the request for a computer's link could not be made: {failure}"),
        }
    }
    Ok(next)
}

/// Whoever added a computer, as a link names them: an agent by its log,
/// and an account's agent by its account's, which is the log this civilization
/// keeps of it.
fn adder(user: &User) -> Target {
    match user {
        User::Agent { template, index } => Target::Agent(Agent { template: template.clone(), index: u64::try_from(*index).unwrap_or_default() }),
        User::AccountAgent { issuer, subject, .. } => Target::Account(Identity { issuer: issuer.clone(), subject: subject.clone() }),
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

    #[test]
    fn an_account_agent_that_added_it_is_linked_by_its_accounts_log() {
        let mut unlinked = computer(None);
        unlinked.added_by = User::AccountAgent {
            issuer: "https://identity.diverge.network".into(),
            subject: "ronald.admin".into(),
            civilization_issuer: "https://identity.diverge.network".into(),
            civilization_subject: "ronald.civilization-b".into(),
            template: "9f2c".into(),
            index: 0,
        };
        assert!(text(&unlinked, "https://x.example").contains("diverge://accounts/https%3A%2F%2Fidentity.diverge.network/ronald.admin/logs"));
    }
}
