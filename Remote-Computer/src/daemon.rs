//! The daemon, as Remote-Computer reaches it: its users and their tags, and
//! the address its API is exposed at, and the requests it makes.
//!
//! Nothing is held open. Remote-Computer's own record is read once; every
//! list is read to its `listed` and cancelled.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::daemon::client::Cancel;
use diverge_sdk::daemon::endpoints::requests::create;
use diverge_sdk::daemon::endpoints::{accounts, agents, roles, tools};
use diverge_sdk::daemon::reference;
use diverge_sdk::daemon::expose::Door;
use diverge_sdk::shared::Identity;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use rmcp::model::ContentBlock;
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

    /// Remote-Computer's users, each with their tags: every agent that has
    /// it, every account holding a role that lets it connect, and every
    /// administrator. Its own record, the roles, the accounts and the agents
    /// are read at once; any failing fails the whole.
    pub async fn users(&self, client: &Client, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = users(&handle, registered).await;
        if outcome.is_err() {
            self.forget().await;
        }
        outcome
    }

    /// One user's tags, as the daemon has them now. An administrator that
    /// is no account has none.
    pub async fn tags(&self, client: &Client, user: &User) -> Result<Vec<String>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = tags(&handle, user).await;
        if outcome.is_err() {
            self.forget().await;
        }
        outcome
    }

    /// A request of whom the arguments' `requests` reach, saying `text`
    /// and taking no answer, made and held open: its answers, and what
    /// withdraws it. One that cannot be made on the held connection is made
    /// on a new one.
    pub async fn ask(&self, client: &Client, text: &str) -> Result<(create::client::execute::ExecuteStream, Cancel), Failure> {
        let request = create::client::request::Frame { request: vec![ContentBlock::text(text)], respondable: false, to: create::client::request::To::All, relay: None, via: None };
        let handle = self.handle(client).await?;
        if let Ok(opened) = create::client::execute::execute(&handle, &request).await {
            return Ok(opened);
        }
        self.forget().await;
        let handle = self.handle(client).await?;
        create::client::execute::execute(&handle, &request).await.map_err(|error| Failure::Daemon(error.to_string()))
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

/// The users, with their tags: the agents Remote-Computer's own record
/// lists, the accounts holding a role whose grants reach that record, and
/// the administrators.
async fn users(handle: &Handle, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
    let (own, roles, accounts, agents) = tokio::try_join!(own(handle, registered), roles(handle), accounts(handle), agents(handle))?;
    let mut users = BTreeMap::new();
    for attached in &own.agents {
        let tags = agents.get(&(attached.agent.template.clone(), attached.agent.index)).cloned().unwrap_or_default();
        users.insert(User::Agent { template: attached.agent.template.clone(), index: attached.agent.index as i64 }, tags);
    }
    let mut identities: BTreeSet<Identity> = accounts.iter().filter(|(_, (admin, _))| *admin).map(|(identity, _)| identity.clone()).collect();
    for role in roles {
        if eligible::reaches(&role.grants, &own) {
            identities.extend(role.accounts);
        }
    }
    for identity in identities {
        let tags = accounts.get(&identity).map(|(_, tags)| tags.clone()).unwrap_or_default();
        users.insert(caller::account(identity), tags);
    }
    Ok(users)
}

/// One user's tags: rule 4 of [`rules`](crate::rules).
async fn tags(handle: &Handle, user: &User) -> Result<Vec<String>, Failure> {
    match user {
        User::Agent { template, index } => {
            let request = agents::get::client::request::Frame { agent: reference::Agent::TemplateIndex { template: template.clone(), index: *index as u64 }, relay: None, via: None };
            match agents::get::client::execute::execute(handle, &request).await {
                Ok(agents::get::server::response::Frame::Found(agent)) => Ok(agent.tags),
                Ok(agents::get::server::response::Frame::NotFound) => Ok(Vec::new()),
                Ok(agents::get::server::response::Frame::Forbidden) => Err(Failure::Daemon("the daemon does not let Remote-Computer read that agent".to_string())),
                Ok(agents::get::server::response::Frame::Error(error)) => Err(Failure::Daemon(error.0.to_string())),
                Err(error) => Err(Failure::Daemon(error.to_string())),
            }
        }
        User::Account { issuer, subject } => {
            let request = accounts::get::client::request::Frame { account: Identity { issuer: issuer.clone(), subject: subject.clone() }, relay: None, via: None };
            match accounts::get::client::execute::execute(handle, &request).await {
                Ok(accounts::get::server::response::Frame::Found(account)) => Ok(account.tags),
                Ok(accounts::get::server::response::Frame::NotFound) => Ok(Vec::new()),
                Ok(accounts::get::server::response::Frame::Forbidden) => Err(Failure::Daemon("the daemon does not let Remote-Computer read that account".to_string())),
                Ok(accounts::get::server::response::Frame::Error(error)) => Err(Failure::Daemon(error.0.to_string())),
                Err(error) => Err(Failure::Daemon(error.to_string())),
            }
        }
    }
}

/// Remote-Computer's own record.
async fn own(handle: &Handle, registered: &Request) -> Result<tools::list::server::response::Listed, Failure> {
    let request = tools::get::client::request::Frame { tool: register::own(registered), arguments: false, relay: None, via: None };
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

/// Every account, and every administrator (an identity the daemon's
/// configuration names, which holds every grant): whether it is an
/// administrator, and its tags.
async fn accounts(handle: &Handle) -> Result<HashMap<Identity, (bool, Vec<String>)>, Failure> {
    use accounts::list::server::response::Frame;
    let request = accounts::list::client::request::Frame::default();
    let (mut stream, cancel) = accounts::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Daemon(error.to_string()))?;
    let mut accounts = HashMap::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(account))) => {
                accounts.insert(account.identity, (account.admin, account.tags));
            }
            Some(Ok(Frame::Listed)) => break Ok(accounts),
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

/// The tags of every agent that has Remote-Computer, by its template and
/// index.
async fn agents(handle: &Handle) -> Result<HashMap<(String, u64), Vec<String>>, Failure> {
    use agents::list::server::response::Frame;
    let request = agents::list::client::request::Frame::default();
    let (mut stream, cancel) = agents::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Daemon(error.to_string()))?;
    let mut agents = HashMap::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(agent))) => {
                agents.insert((agent.template, agent.index), agent.tags);
            }
            Some(Ok(Frame::Listed)) => break Ok(agents),
            Some(Ok(Frame::Forbidden)) => break Err(Failure::Daemon("the daemon does not let Remote-Computer list its agents".to_string())),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Daemon(error.0.to_string())),
            Some(Ok(_)) => {}
            Some(Err(error)) => break Err(Failure::Daemon(error.to_string())),
            None => break Err(Failure::Daemon("the list of agents ended before it was whole".to_string())),
        }
    };
    let _ = cancel.cancel().await;
    outcome
}
