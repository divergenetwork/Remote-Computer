//! Each user's shell channels: Remote-Computer's, never the link's.
//!
//! The rules:
//!
//! 1. **A channel is a user's, on a computer**: the same number of two
//!    users, or on two computers, is two channels.
//! 2. **A channel keeps its working directory and its environment** (as
//!    changes from the link's own), in the store, from one command to the
//!    next; each command is sent with them, and what it answers is kept
//!    for the next. A command killed past its timeout changes neither.
//! 3. **A channel runs one command at a time**, in the order they came; a
//!    command waits for its turn at most its `lock_timeout_seconds`, and is
//!    not run past that. Channels run beside each other.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as Plain, PoisonError};
use std::time::Duration;

use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::caller::User;
use crate::failure::{Failure, refused};

/// A channel: its computer, its user's name, and its number.
type Key = (i64, String, u16);

/// Each channel's queue, by its [`Key`]: rule 3.
#[derive(Default)]
pub struct Channels {
    queues: Plain<HashMap<Key, Arc<Mutex<()>>>>,
}

impl Channels {
    /// `user`'s turn on channel `channel` of `computer`, waiting for it at
    /// most `wait`: rule 3.
    pub async fn turn(&self, computer: i64, user: &User, channel: u16, wait: Duration) -> Result<OwnedMutexGuard<()>, Failure> {
        let queue = self.queues.lock().unwrap_or_else(PoisonError::into_inner).entry((computer, user.named(), channel)).or_default().clone();
        tokio::time::timeout(wait, queue.lock_owned()).await.map_err(|_| {
            refused!(
                "channel {channel} was still running another command after {} seconds, so this one was not run: wait longer with `lock_timeout_seconds`, or run it on another channel",
                wait.as_secs()
            )
        })
    }

    /// The computer removed: its channels' queues with it.
    pub fn remove(&self, computer: i64) {
        self.queues.lock().unwrap_or_else(PoisonError::into_inner).retain(|(of, _, _), _| *of != computer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(index: i64) -> User {
        User::Agent { template: "t".into(), index }
    }

    #[tokio::test(start_paused = true)]
    async fn a_busy_channel_turns_a_command_away_and_another_users_is_free() {
        let channels = Channels::default();
        let _turn = channels.turn(1, &agent(0), 4, Duration::ZERO).await.expect("free");
        let refused = channels.turn(1, &agent(0), 4, Duration::from_secs(2)).await.expect_err("busy").to_string();
        assert!(refused.contains("channel 4") && refused.contains("after 2 seconds") && refused.contains("lock_timeout_seconds"), "{refused}");
        channels.turn(1, &agent(1), 4, Duration::ZERO).await.expect("another user's channel 4");
        channels.turn(1, &agent(0), 5, Duration::ZERO).await.expect("another channel");
        channels.turn(2, &agent(0), 4, Duration::ZERO).await.expect("another computer's");
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_command_has_its_turn_once_the_last_ends() {
        let channels = Arc::new(Channels::default());
        let turn = channels.turn(1, &agent(0), 0, Duration::ZERO).await.expect("free");
        let waiting = tokio::spawn({
            let channels = channels.clone();
            async move { channels.turn(1, &agent(0), 0, Duration::from_secs(60)).await.map(drop) }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        drop(turn);
        waiting.await.expect("joined").expect("its turn");
    }
}
