//! The computers linked now: each computer's one open link, and the
//! requests waiting on its answers.
//!
//! The rules:
//!
//! 1. **A computer has one link.** A new link of the same computer replaces
//!    the old, which is closed, and whatever waited on it fails.
//! 2. **A request waits for its answer** by its id, for as long as its
//!    action may take ([`wait`]), and no longer.
//! 3. **A link that closes fails every request still waiting on it**:
//!    "the computer went offline".

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use remote_computer_protocol::{Action, Answer, Hello, Outcome, Request, Step};
use tokio::sync::{mpsc, oneshot, watch};

use crate::failure::Failure;

/// The longest anything waits for its answer, beyond what it holds the
/// computer for.
const ACTION_WAIT: Duration = Duration::from_secs(60);

/// What each of the computer's actions adds to the wait.
const STEP_WAIT: Duration = Duration::from_secs(5);

/// How long `action` may wait for its answer: rule 2. A command waits for
/// its channel, then for its own timeout, and a minute more, for the link
/// to kill it and answer. The computer's actions wait for each `wait` and
/// `hold_key`, [`STEP_WAIT`] for each action, and a minute more.
pub fn wait(action: &Action) -> Duration {
    match action {
        Action::Shell { timeout_seconds, lock_timeout_seconds, .. } => Duration::from_secs(*lock_timeout_seconds + *timeout_seconds) + ACTION_WAIT,
        Action::Computer { steps } => Duration::from_secs_f64(steps.iter().map(Step::holds).sum::<f64>()) + STEP_WAIT * steps.len() as u32 + ACTION_WAIT,
    }
}

/// One computer's open link.
pub struct Link {
    /// Which link of the computer this is, so a link that ends forgets only
    /// itself (rule 1).
    serial: u64,
    /// What the link said of the computer when it opened.
    pub hello: Hello,
    /// The requests to send it, as JSON text.
    out: mpsc::UnboundedSender<String>,
    /// Each request waiting, by its id.
    waiting: Mutex<HashMap<u64, oneshot::Sender<Outcome>>>,
    /// The next request's id.
    next: AtomicU64,
    /// Whether it was closed: replaced, or its computer removed. Its socket
    /// is closed on it.
    shut: watch::Sender<bool>,
}

impl Link {
    /// Close it: everything waiting fails (rule 3), and the socket's writer,
    /// whose requests end, closes the socket.
    fn close(&self) {
        self.shut.send_replace(true);
        if let Ok(mut waiting) = self.waiting.lock() {
            waiting.clear();
        }
    }

    /// Resolves once the link is closed.
    pub async fn closed(&self) {
        let _ = self.shut.subscribe().wait_for(|shut| *shut).await;
    }
}

/// Every computer's open link, by the computer's id.
#[derive(Default)]
pub struct Links {
    open: Mutex<HashMap<i64, Arc<Link>>>,
    serials: AtomicU64,
}

impl Links {
    /// A link of `computer` opened, replacing any other (rule 1): it, and
    /// the requests to write to its socket.
    pub fn open(&self, computer: i64, hello: Hello) -> (Arc<Link>, mpsc::UnboundedReceiver<String>) {
        let (out, requests) = mpsc::unbounded_channel();
        let link = Arc::new(Link { serial: self.serials.fetch_add(1, Ordering::Relaxed), hello, out, waiting: Mutex::new(HashMap::new()), next: AtomicU64::new(1), shut: watch::Sender::new(false) });
        let replaced = self.open.lock().ok().and_then(|mut open| open.insert(computer, link.clone()));
        if let Some(replaced) = replaced {
            replaced.close();
        }
        (link, requests)
    }

    /// The link of `computer` ended: forgotten if it is still the one open
    /// (rule 1), and everything waiting on it fails (rule 3).
    pub fn ended(&self, computer: i64, link: &Link) {
        if let Ok(mut open) = self.open.lock()
            && open.get(&computer).is_some_and(|open| open.serial == link.serial)
        {
            open.remove(&computer);
        }
        link.close();
    }

    /// The computer removed: its link, if open, closed.
    pub fn remove(&self, computer: i64) {
        let removed = self.open.lock().ok().and_then(|mut open| open.remove(&computer));
        if let Some(removed) = removed {
            removed.close();
        }
    }

    /// The link of `computer`, if one is open.
    pub fn get(&self, computer: i64) -> Option<Arc<Link>> {
        self.open.lock().ok().and_then(|open| open.get(&computer).cloned())
    }

    /// Ask `computer`, named `name`, to do `action` for `user`, and wait for
    /// its answer (rule 2).
    pub async fn ask(&self, computer: i64, name: &str, user: String, action: Action) -> Result<Outcome, Failure> {
        let Some(link) = self.get(computer) else {
            return Err(Failure::Offline(format!("the computer {name:?} is not linked now: its link program is not running")));
        };
        let wait = wait(&action);
        let id = link.next.fetch_add(1, Ordering::Relaxed);
        let (answered, answer) = oneshot::channel();
        link.waiting.lock().map_err(|_| Failure::Offline(format!("the computer {name:?} went offline")))?.insert(id, answered);
        let text = serde_json::to_string(&Request { id, user, action }).map_err(|error| Failure::Parameters(error.to_string()))?;
        if link.out.send(text).is_err() {
            return Err(Failure::Offline(format!("the computer {name:?} went offline")));
        }
        match tokio::time::timeout(wait, answer).await {
            Ok(Ok(outcome)) => Ok(outcome),
            Ok(Err(_)) => Err(Failure::Offline(format!("the computer {name:?} went offline before it answered"))),
            Err(_) => {
                if let Ok(mut waiting) = link.waiting.lock() {
                    waiting.remove(&id);
                }
                Err(Failure::Offline(format!("the computer {name:?} did not answer within {} seconds", wait.as_secs())))
            }
        }
    }
}

/// An answer from a link, to the request waiting on it. An answer nothing
/// waits for (it came too late) is dropped.
pub fn answered(link: &Link, answer: Answer) {
    let waiting = link.waiting.lock().ok().and_then(|mut waiting| waiting.remove(&answer.id));
    if let Some(waiting) = waiting {
        let _ = waiting.send(answer.outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> Hello {
        Hello { protocol: remote_computer_protocol::VERSION, link: "1.0.0".into(), os: "linux".into(), arch: "x86_64".into(), host: "box".into(), desktop: None, monitors: 0 }
    }

    #[tokio::test]
    async fn a_request_is_answered_by_its_id() {
        let links = Arc::new(Links::default());
        let (link, mut requests) = links.open(1, hello());
        let asking = tokio::spawn({
            let links = links.clone();
            async move { links.ask(1, "box", "agent t#0".into(), Action::Computer { steps: vec![Step::Screenshot] }).await }
        });
        let request: Request = serde_json::from_str(&requests.recv().await.expect("a request")).expect("a request");
        assert_eq!(request.user, "agent t#0");
        answered(&link, Answer { id: request.id, outcome: Outcome::Error("ok".into()) });
        assert_eq!(asking.await.expect("joined").expect("answered"), Outcome::Error("ok".into()));
    }

    #[tokio::test]
    async fn a_computer_not_linked_is_offline() {
        let links = Links::default();
        assert!(matches!(links.ask(1, "box", "u".into(), Action::Computer { steps: vec![Step::Screenshot] }).await, Err(Failure::Offline(_))));
    }

    #[tokio::test]
    async fn a_new_link_replaces_the_old_and_fails_what_waited() {
        let links = Arc::new(Links::default());
        let (old, mut requests) = links.open(1, hello());
        let asking = tokio::spawn({
            let links = links.clone();
            async move { links.ask(1, "box", "u".into(), Action::Computer { steps: vec![Step::Screenshot] }).await }
        });
        requests.recv().await.expect("a request");
        let (new, _requests) = links.open(1, hello());
        assert!(matches!(asking.await.expect("joined"), Err(Failure::Offline(_))));
        // The old link ending does not forget the new.
        links.ended(1, &old);
        assert!(links.get(1).is_some_and(|open| open.serial == new.serial));
        links.ended(1, &new);
        assert!(links.get(1).is_none());
    }

    #[test]
    fn a_command_waits_for_its_channel_its_own_timeout_and_a_minute() {
        assert_eq!(wait(&Action::Shell { channel: 0, command: "x".into(), timeout_seconds: 120, lock_timeout_seconds: 30 }), Duration::from_secs(210));
        assert_eq!(wait(&Action::Computer { steps: vec![Step::Screenshot] }), Duration::from_secs(65));
        assert_eq!(wait(&Action::Computer { steps: vec![Step::Wait { duration: 10.0 }, Step::Screenshot] }), Duration::from_secs(80));
    }
}
