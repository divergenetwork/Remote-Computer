//! The daemon, as Remote-Computer reaches it: its users, and the address its
//! API is exposed at.
//!
//! Nothing is held open. Remote-Computer's own record is read once; every
//! list is read to its `listed` and cancelled.

use std::collections::BTreeSet;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::daemon::endpoints::{accounts, roles, tools};
use diverge_sdk::daemon::expose::Door;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use tokio::sync::Mutex;

use crate::caller::{self, User};
use crate::eligible;
use crate::failure::Failure;
use crate::register;

/// The connection to the daemon: dialled on first use, kept, and dialled
/// again when an ask finds it gone.
#[derive(Default)]
pub struct Daemon {
    handle: Mutex<Option<Handle>>,
}

impl Daemon {
    /// The handle held, or a new one dialled.
    async fn handle(&self, client: &Client) -> Result<Handle, Failure> {
        let mut held = self.handle.lock().await;
        if let Some(handle) = held.as_ref() {
            return Ok(handle.clone());
        }
        let handle = client.daemon().await.map_err(|error| Failure::Daemon(error.to_string()))?;
        *held = Some(handle.clone());
        Ok(handle)
    }

    /// Forget the held connection, so the next ask dials again.
    async fn forget(&self) {
        *self.handle.lock().await = None;
    }

    /// Remote-Computer's users: every agent that has it, every account
    /// holding a role that lets it connect, and every administrator. Its own
    /// record, the roles and the accounts are read at once; any failing
    /// fails the whole.
    pub async fn users(&self, client: &Client, registered: &Request) -> Result<BTreeSet<User>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = users(&handle, registered).await;
        if outcome.is_err() {
            self.forget().await;
        }
        outcome
    }

    /// The address Remote-Computer's API is exposed at, with no trailing
    /// `/`: what a link is started with. None where it is not exposed.
    pub async fn address(&self, client: &Client, registered: &Request) -> Result<Option<String>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = own(&handle, registered).await;
        if outcome.is_err() {
            self.forget().await;
        }
        let found = outcome?;
        Ok(found.exposures.iter().find(|exposure| exposure.door == Door::Api).and_then(|exposure| exposure.url.clone()).map(|url| url.trim_end_matches('/').to_string()))
    }
}

/// The users: the agents Remote-Computer's own record lists, the accounts
/// holding a role whose grants reach that record, and the administrators.
async fn users(handle: &Handle, registered: &Request) -> Result<BTreeSet<User>, Failure> {
    let (own, roles, admins) = tokio::try_join!(own(handle, registered), roles(handle), admins(handle))?;
    let mut users: BTreeSet<User> = own.agents.iter().map(|attached| User::Agent { template: attached.agent.template.clone(), index: attached.agent.index as i64 }).collect();
    users.extend(admins.into_iter().map(caller::account));
    for role in roles {
        if eligible::reaches(&role.grants, &own) {
            users.extend(role.accounts.into_iter().map(caller::account));
        }
    }
    Ok(users)
}

/// Remote-Computer's own record.
async fn own(handle: &Handle, registered: &Request) -> Result<tools::list::server::response::Listed, Failure> {
    let request = tools::get::client::request::Frame { tool: register::own(registered), arguments: false, relay: None };
    match tools::get::client::execute::execute(handle, &request).await {
        Ok(tools::get::server::response::Frame::Found(found)) => Ok(found),
        Ok(tools::get::server::response::Frame::NotFound) => Err(Failure::Daemon("the daemon has no record of Remote-Computer".to_string())),
        Ok(tools::get::server::response::Frame::Forbidden) => Err(Failure::Daemon("the daemon does not let Remote-Computer read its own record".to_string())),
        Ok(tools::get::server::response::Frame::Error(error)) => Err(Failure::Daemon(error.0.to_string())),
        Err(error) => Err(Failure::Daemon(error.to_string())),
    }
}

/// Every role, with its grants and the accounts holding it.
async fn roles(handle: &Handle) -> Result<Vec<roles::list::server::response::Role>, Failure> {
    use roles::list::server::response::Frame;
    let request = roles::list::client::request::Frame::default();
    let (mut stream, cancel) = roles::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Daemon(error.to_string()))?;
    let mut roles = Vec::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(role))) => roles.push(role),
            Some(Ok(Frame::Listed)) => break Ok(roles),
            Some(Ok(Frame::Forbidden)) => break Err(Failure::Daemon("the daemon does not let Remote-Computer list the roles".to_string())),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Daemon(error.0.to_string())),
            Some(Ok(Frame::Changed(_) | Frame::Removed(_))) => {}
            Some(Err(error)) => break Err(Failure::Daemon(error.to_string())),
            None => break Err(Failure::Daemon("the list of roles ended before it was whole".to_string())),
        }
    };
    let _ = cancel.cancel().await;
    outcome
}

/// Every administrator: an identity the daemon's configuration names, which
/// holds every grant.
async fn admins(handle: &Handle) -> Result<BTreeSet<diverge_sdk::shared::Identity>, Failure> {
    use accounts::list::server::response::Frame;
    let request = accounts::list::client::request::Frame::default();
    let (mut stream, cancel) = accounts::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Daemon(error.to_string()))?;
    let mut admins = BTreeSet::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(account))) => {
                if account.admin {
                    admins.insert(account.identity);
                }
            }
            Some(Ok(Frame::Listed)) => break Ok(admins),
            Some(Ok(Frame::Forbidden)) => break Err(Failure::Daemon("the daemon does not let Remote-Computer list the accounts".to_string())),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Daemon(error.0.to_string())),
            Some(Ok(Frame::Changed(_) | Frame::Removed(_))) => {}
            Some(Err(error)) => break Err(Failure::Daemon(error.to_string())),
            None => break Err(Failure::Daemon("the list of accounts ended before it was whole".to_string())),
        }
    };
    let _ = cancel.cancel().await;
    outcome
}
