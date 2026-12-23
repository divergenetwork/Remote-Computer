//! Each computer's desktop lock: one user at a time works a computer's
//! screen, mouse and keyboard. Its shell is everyone's at once.
//!
//! The rules:
//!
//! 1. **A desktop has one holder at most.** A user acquires it, waiting up
//!    to their timeout while another holds it; waiters get it in the order
//!    they asked. A holder that acquires again keeps it, refreshed.
//! 2. **A lock lasts [`HOLD`]** from its acquiring, and from the end of each
//!    of its holder's `use_computer` calls. While a call is under way the
//!    clock is stopped, and it starts again from the top once the call ends.
//! 3. **A lock that lasts out is let go**, and the next waiter has it.
//! 4. **Only the holder works the desktop or releases the lock.** Anyone
//!    else is refused, told who holds it and for how much longer.
//! 5. **A holder its computer's rules no longer allow loses the lock** at
//!    once, the moment the rules change ([`Desktops::holder`] and
//!    [`Desktops::evict`]).
//! 6. Locks are kept for the tool's life, in memory; a computer removed
//!    takes its lock with it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as Plain, PoisonError};
use std::time::Duration;

use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::Instant;

use crate::caller::User;
use crate::failure::{Failure, refused};

/// How long a lock lasts: rule 2.
pub const HOLD: Duration = Duration::from_secs(10 * 60);

/// How often a lock in use is looked at again, to see whether it has ended.
const RECHECK: Duration = Duration::from_secs(1);

/// A lock's holder, and its clock.
struct Held {
    user: User,
    /// Its turn of the queue: dropped, the next waiter has the lock.
    _turn: OwnedMutexGuard<()>,
    /// Which acquiring this is, so a clock left over from an earlier one
    /// lets nothing go.
    serial: u64,
    /// The holder's `use_computer` calls under way: rule 2.
    using: u32,
    /// When it lasts out, while no call is under way.
    until: Instant,
}

/// One computer's desktop lock.
#[derive(Default)]
struct Lock {
    /// The queue: rule 1. Tokio's mutex is granted in the order asked.
    queue: Arc<Mutex<()>>,
    held: Plain<Option<Held>>,
}

/// Every computer's desktop lock, by the computer's id.
#[derive(Default)]
pub struct Desktops {
    locks: Plain<HashMap<i64, Arc<Lock>>>,
    serials: std::sync::atomic::AtomicU64,
}

/// Who holds a lock, and for how long yet, in words: rule 4.
fn holder(name: &str, held: &Held) -> Failure {
    let who = match &held.user {
        User::Agent { template, index } => format!("the agent of template {template}, index {index}"),
        User::AccountAgent { issuer, subject, civilization_subject, template, index, .. } => {
            format!("the agent of template {template}, index {index} of the civilization {civilization_subject}, held by the account of issuer {issuer}, subject {subject}")
        }
    };
    let left = if held.using > 0 {
        format!("it is working the desktop now, and its lock lasts {} after that", minutes(HOLD))
    } else {
        format!("its lock lasts {} more, unless it uses the computer or releases it", minutes(held.until.saturating_duration_since(Instant::now())))
    };
    refused!("the desktop of {name:?} is held by {who}: {left}")
}

/// A duration, in minutes and seconds.
fn minutes(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} seconds"),
        (minutes, 0) => format!("{minutes} minutes"),
        (minutes, seconds) => format!("{minutes} minutes {seconds} seconds"),
    }
}

impl Desktops {
    /// The lock of `computer`, made on first use.
    fn lock(&self, computer: i64) -> Arc<Lock> {
        self.locks.lock().unwrap_or_else(PoisonError::into_inner).entry(computer).or_default().clone()
    }

    /// `user` acquires the desktop of `computer`, named `name`, waiting up
    /// to `wait` for it: rule 1.
    pub async fn acquire(&self, computer: i64, name: &str, user: &User, wait: Duration) -> Result<(), Failure> {
        let lock = self.lock(computer);
        {
            let mut held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(held) = held.as_mut().filter(|held| held.user == *user) {
                held.until = Instant::now() + HOLD;
                return Ok(());
            }
        }
        let Ok(turn) = tokio::time::timeout(wait, lock.queue.clone().lock_owned()).await else {
            let held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
            return Err(match held.as_ref() {
                Some(held) => holder(name, held),
                None => refused!("the desktop of {name:?} was not free within the wait; try again"),
            });
        };
        let serial = self.serials.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *lock.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Held { user: user.clone(), _turn: turn, serial, using: 0, until: Instant::now() + HOLD });
        tokio::spawn(clock(lock, serial));
        Ok(())
    }

    /// `user` releases the desktop of `computer`: rule 4.
    pub fn release(&self, computer: i64, name: &str, user: &User) -> Result<(), Failure> {
        let lock = self.lock(computer);
        let mut held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_ref() {
            Some(holding) if holding.user == *user => {
                *held = None;
                Ok(())
            }
            Some(holding) => Err(holder(name, holding)),
            None => Err(refused!("no one holds the desktop of {name:?}")),
        }
    }

    /// `user` begins working the desktop of `computer`: refused unless they
    /// hold its lock (rule 4); its clock stopped until the use ends (rule 2).
    pub fn begin(&self, computer: i64, name: &str, user: &User) -> Result<Using, Failure> {
        let lock = self.lock(computer);
        let mut held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_mut() {
            Some(holding) if holding.user == *user => {
                holding.using += 1;
                let serial = holding.serial;
                drop(held);
                Ok(Using { lock, serial })
            }
            Some(holding) => Err(holder(name, holding)),
            None => Err(refused!("you do not hold the desktop of {name:?}: acquire it first, with `acquire_use_computer_lock`")),
        }
    }

    /// Whether `user` holds the desktop of `computer`, its clock untouched.
    #[cfg(test)]
    fn holds(&self, computer: i64, user: &User) -> bool {
        self.lock(computer).held.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(|held| held.user == *user)
    }

    /// The lock of `computer`, as a listing shows it: who holds it, whether
    /// they are working the desktop now, and how many seconds it lasts yet
    /// (none while they are); `null` when no one holds it. `you` says
    /// whether the holder is `viewer`.
    pub fn listed(&self, computer: i64, viewer: Option<&User>) -> serde_json::Value {
        let lock = self.locks.lock().unwrap_or_else(PoisonError::into_inner).get(&computer).cloned();
        let Some(lock) = lock else {
            return serde_json::Value::Null;
        };
        let held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(held) = held.as_ref() else {
            return serde_json::Value::Null;
        };
        let in_use = held.using > 0;
        let seconds_left = (!in_use).then(|| held.until.saturating_duration_since(Instant::now()).as_secs());
        let mut listed = serde_json::json!({ "holder": held.user, "in_use": in_use, "seconds_left": seconds_left });
        if let Some(viewer) = viewer {
            listed["you"] = serde_json::json!(held.user == *viewer);
        }
        listed
    }

    /// Who holds the desktop of `computer`, if anyone.
    pub fn holder(&self, computer: i64) -> Option<User> {
        self.lock(computer).held.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|held| held.user.clone())
    }

    /// `user` loses the desktop of `computer`, if they hold it: rule 5.
    pub fn evict(&self, computer: i64, user: &User) {
        let lock = self.lock(computer);
        let mut held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().is_some_and(|held| held.user == *user) {
            *held = None;
        }
    }

    /// The computer removed: its lock with it (rule 6).
    pub fn remove(&self, computer: i64) {
        let removed = self.locks.lock().unwrap_or_else(PoisonError::into_inner).remove(&computer);
        if let Some(removed) = removed {
            *removed.held.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }
}

/// A use of a desktop under way: ended when dropped, however the call went,
/// and the lock's clock started again from the top (rule 2).
pub struct Using {
    lock: Arc<Lock>,
    serial: u64,
}

impl Drop for Using {
    fn drop(&mut self) {
        let mut held = self.lock.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(holding) = held.as_mut().filter(|holding| holding.serial == self.serial) {
            holding.using = holding.using.saturating_sub(1);
            if holding.using == 0 {
                holding.until = Instant::now() + HOLD;
            }
        }
    }
}

/// An acquiring's clock: lets the lock go once it lasts out (rule 3), and
/// ends when the lock is released or acquired anew.
async fn clock(lock: Arc<Lock>, serial: u64) {
    loop {
        let wake = {
            let mut held = lock.held.lock().unwrap_or_else(PoisonError::into_inner);
            match held.as_ref() {
                Some(holding) if holding.serial == serial => {
                    if holding.using > 0 {
                        Instant::now() + RECHECK
                    } else if Instant::now() >= holding.until {
                        *held = None;
                        return;
                    } else {
                        holding.until
                    }
                }
                _ => return,
            }
        };
        tokio::time::sleep_until(wake).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(index: i64) -> User {
        User::Agent { template: "t".into(), index }
    }

    fn said(failure: Failure) -> String {
        failure.to_string()
    }

    #[tokio::test(start_paused = true)]
    async fn one_holder_and_the_rest_are_told_who() {
        let desktops = Desktops::default();
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("acquired");
        let refused = said(desktops.acquire(1, "desk", &agent(1), Duration::from_secs(5)).await.expect_err("held"));
        assert!(refused.contains("template t, index 0") && refused.contains("9 minutes 55 seconds"), "{refused}");
        let refused = said(desktops.begin(1, "desk", &agent(1)).err().expect("held"));
        assert!(refused.contains("index 0"), "{refused}");
        assert!(desktops.release(1, "desk", &agent(1)).is_err());
        // The holder acquires again, and keeps it.
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("kept");
        assert!(desktops.begin(1, "desk", &agent(0)).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiter_has_it_once_it_is_released() {
        let desktops = Arc::new(Desktops::default());
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("acquired");
        let waiting = tokio::spawn({
            let desktops = desktops.clone();
            async move { desktops.acquire(1, "desk", &agent(1), Duration::from_secs(60)).await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        desktops.release(1, "desk", &agent(0)).expect("released");
        waiting.await.expect("joined").expect("acquired");
        assert!(desktops.begin(1, "desk", &agent(1)).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_lasts_out_unless_used_and_a_use_stops_the_clock() {
        let desktops = Desktops::default();
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("acquired");
        // Nine minutes on, a use begins and lasts an hour: the lock holds.
        tokio::time::sleep(Duration::from_secs(9 * 60)).await;
        let using = desktops.begin(1, "desk", &agent(0)).expect("held");
        tokio::time::sleep(Duration::from_secs(60 * 60)).await;
        assert!(desktops.holds(1, &agent(0)), "the clock stopped");
        drop(using);
        // The clock starts again from the top: nine minutes on it holds,
        // eleven on it has lasted out, and another may have it.
        tokio::time::sleep(Duration::from_secs(9 * 60)).await;
        assert!(desktops.holds(1, &agent(0)));
        tokio::time::sleep(Duration::from_secs(2 * 60 + 2)).await;
        assert!(!desktops.holds(1, &agent(0)), "lasted out");
        assert!(desktops.begin(1, "desk", &agent(0)).is_err());
        desktops.acquire(1, "desk", &agent(1), Duration::from_secs(1)).await.expect("free");
    }

    #[tokio::test(start_paused = true)]
    async fn an_evicted_holder_loses_it_and_the_next_waiter_has_it() {
        let desktops = Arc::new(Desktops::default());
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("acquired");
        let waiting = tokio::spawn({
            let desktops = desktops.clone();
            async move { desktops.acquire(1, "desk", &agent(1), Duration::from_secs(60)).await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        desktops.evict(1, &agent(2));
        assert_eq!(desktops.holder(1), Some(agent(0)), "another is not the holder");
        desktops.evict(1, &agent(0));
        waiting.await.expect("joined").expect("acquired");
        assert_eq!(desktops.holder(1), Some(agent(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_listing_shows_the_holder_and_the_time_left() {
        let desktops = Desktops::default();
        assert_eq!(desktops.listed(1, None), serde_json::Value::Null);
        desktops.acquire(1, "desk", &agent(0), Duration::ZERO).await.expect("acquired");
        tokio::time::sleep(Duration::from_secs(60)).await;
        let listed = desktops.listed(1, Some(&agent(1)));
        assert_eq!(listed, serde_json::json!({"holder": {"agent": {"template": "t", "index": 0}}, "in_use": false, "seconds_left": 540, "you": false}));
        let _using = desktops.begin(1, "desk", &agent(0)).expect("held");
        let listed = desktops.listed(1, Some(&agent(0)));
        assert_eq!((listed["in_use"].clone(), listed["seconds_left"].clone(), listed["you"].clone()), (serde_json::json!(true), serde_json::Value::Null, serde_json::json!(true)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_that_runs_out_says_who_holds_it() {
        let desktops = Desktops::default();
        let held = User::AccountAgent { issuer: "https://i".into(), subject: "ronald.civilization-b".into(), civilization_issuer: "https://i".into(), civilization_subject: "ronald.civilization-b".into(), template: "9f2c".into(), index: 4 };
        desktops.acquire(1, "desk", &held, Duration::ZERO).await.expect("acquired");
        let refused = said(desktops.acquire(1, "desk", &agent(1), Duration::from_secs(30)).await.expect_err("held"));
        assert!(refused.contains("template 9f2c, index 4 of the civilization ronald.civilization-b") && refused.contains("9 minutes 30 seconds"), "{refused}");
        // Another agent of the same account is a user of its own, and waits as any other does.
        let sibling = User::AccountAgent { issuer: "https://i".into(), subject: "ronald.civilization-b".into(), civilization_issuer: "https://i".into(), civilization_subject: "ronald.civilization-b".into(), template: "9f2c".into(), index: 5 };
        assert!(desktops.acquire(1, "desk", &sibling, Duration::ZERO).await.is_err());
    }
}
