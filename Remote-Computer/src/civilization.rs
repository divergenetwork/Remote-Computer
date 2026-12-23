//! The civilization, as Remote-Computer reaches it: its users and their tags, and
//! the address its API is exposed at, and the requests it makes.
//!
//! Its users are the agents that have it, as its own record lists them, and
//! the agents accounts hold with it attached: the same rule for both, that
//! only an agent with the tool uses it.
//!
//! Nothing is held open. Remote-Computer's own record is read once; every
//! list is read to its `listed` and cancelled.

use std::collections::{BTreeMap, HashMap};

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::client::Cancel;
use diverge_sdk::civilization::endpoints::requests::create;
use diverge_sdk::civilization::endpoints::{accounts, agents, tools};
use diverge_sdk::civilization::reference;
use diverge_sdk::civilization::expose::Door;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use rmcp::model::ContentBlock;
use tokio::sync::Mutex;

use crate::caller::User;
use crate::failure::Failure;
use crate::register;

/// The connection to the civilization: dialled on first use, kept, and dialled
/// again when an ask finds it gone.
#[derive(Default)]
pub struct Civilization {
    handle: Mutex<Option<Handle>>,
}

impl Civilization {
    /// The handle held, or a new one dialled.
    async fn handle(&self, client: &Client) -> Result<Handle, Failure> {
        let mut held = self.handle.lock().await;
        if let Some(handle) = held.as_ref() {
            return Ok(handle.clone());
        }
        let handle = client.civilization().await.map_err(|error| Failure::Civilization(error.to_string()))?;
        *held = Some(handle.clone());
        Ok(handle)
    }

    /// Forget the held connection, so the next ask dials again.
    async fn forget(&self) {
        *self.handle.lock().await = None;
    }

    /// Remote-Computer's users, each with their tags: every agent that has
    /// it, and every agent an account holds with it attached. Its own
    /// record, the agents and the accounts' agents are read at once; any
    /// failing fails the whole.
    pub async fn users(&self, client: &Client, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = users(&handle, registered).await;
        if outcome.is_err() {
            self.forget().await;
        }
        outcome
    }

    /// One user's tags, as the civilization has them now: none for one it no
    /// longer has.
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
        let request = create::client::request::Frame { request: vec![ContentBlock::text(text)], respondable: false, to: create::client::request::To::All, relay: None };
        let handle = self.handle(client).await?;
        if let Ok(opened) = create::client::execute::execute(&handle, &request).await {
            return Ok(opened);
        }
        self.forget().await;
        let handle = self.handle(client).await?;
        create::client::execute::execute(&handle, &request).await.map_err(|error| Failure::Civilization(error.to_string()))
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
/// lists, and the agents accounts hold with it attached.
async fn users(handle: &Handle, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
    let (own, agents, held) = tokio::try_join!(own(handle, registered), agents(handle), held(handle, &registered.template))?;
    let mut users = BTreeMap::new();
    for attached in &own.agents {
        let tags = agents.get(&(attached.agent.template.clone(), attached.agent.index)).cloned().unwrap_or_default();
        users.insert(User::Agent { template: attached.agent.template.clone(), index: attached.agent.index as i64 }, tags);
    }
    for agent in held {
        users.insert(User::account_agent(agent.identity, agent.agent), agent.tags);
    }
    Ok(users)
}

/// One user's tags: rule 4 of [`rules`](crate::rules).
async fn tags(handle: &Handle, user: &User) -> Result<Vec<String>, Failure> {
    if let Some((account, agent)) = user.held() {
        let request = accounts::agents::get::client::request::Frame { account: Some(account), agent, relay: None };
        return match accounts::agents::get::client::execute::execute(handle, &request).await {
            Ok(accounts::agents::get::server::response::Frame::Found(agent)) => Ok(agent.tags),
            Ok(accounts::agents::get::server::response::Frame::NotFound) => Ok(Vec::new()),
            Ok(accounts::agents::get::server::response::Frame::Forbidden) => Err(Failure::Civilization("the civilization does not let Remote-Computer read that account's agent".to_string())),
            Ok(accounts::agents::get::server::response::Frame::Error(error)) => Err(Failure::Civilization(error.0.to_string())),
            Err(error) => Err(Failure::Civilization(error.to_string())),
        };
    }
    let User::Agent { template, index } = user else { return Ok(Vec::new()) };
    let request = agents::get::client::request::Frame { agent: reference::Agent::TemplateIndex { template: template.clone(), index: *index as u64 }, relay: None };
    match agents::get::client::execute::execute(handle, &request).await {
        // An agent deleted, still held elsewhere, has no tags here.
        Ok(agents::get::server::response::Frame::Found(item)) => Ok(item.agent().map(|agent| agent.tags.clone()).unwrap_or_default()),
        Ok(agents::get::server::response::Frame::NotFound) => Ok(Vec::new()),
        Ok(agents::get::server::response::Frame::Forbidden) => Err(Failure::Civilization("the civilization does not let Remote-Computer read that agent".to_string())),
        Ok(agents::get::server::response::Frame::Error(error)) => Err(Failure::Civilization(error.0.to_string())),
        Err(error) => Err(Failure::Civilization(error.to_string())),
    }
}

/// Remote-Computer's own record.
async fn own(handle: &Handle, registered: &Request) -> Result<tools::list::server::response::Listed, Failure> {
    let request = tools::get::client::request::Frame { tool: register::own(registered), arguments: false, relay: None };
    match tools::get::client::execute::execute(handle, &request).await {
        Ok(tools::get::server::response::Frame::Found(found)) => Ok(found),
        Ok(tools::get::server::response::Frame::NotFound) => Err(Failure::Civilization("the civilization has no record of Remote-Computer".to_string())),
        Ok(tools::get::server::response::Frame::Forbidden) => Err(Failure::Civilization("the civilization does not let Remote-Computer read its own record".to_string())),
        Ok(tools::get::server::response::Frame::Error(error)) => Err(Failure::Civilization(error.0.to_string())),
        Err(error) => Err(Failure::Civilization(error.to_string())),
    }
}

/// Every agent an account holds with Remote-Computer, of `template`,
/// attached.
async fn held(handle: &Handle, template: &str) -> Result<Vec<accounts::agents::list::server::response::Agent>, Failure> {
    use accounts::agents::list::server::response::Frame;
    let request = accounts::agents::list::client::request::Frame {
        filter: accounts::agents::list::client::request::Filter { tools: vec![template.to_string()], ..Default::default() },
        count: None,
        relay: None,
    };
    let (mut stream, cancel) = accounts::agents::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Civilization(error.to_string()))?;
    let mut held = Vec::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(agent))) => held.push(agent),
            Some(Ok(Frame::Listed)) => break Ok(held),
            Some(Ok(Frame::Forbidden)) => break Err(Failure::Civilization("the civilization does not let Remote-Computer list the agents accounts hold".to_string())),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Civilization(error.0.to_string())),
            Some(Ok(Frame::Changed(_) | Frame::Removed(_))) => {}
            Some(Err(error)) => break Err(Failure::Civilization(error.to_string())),
            None => break Err(Failure::Civilization("the list of the agents accounts hold ended before it was whole".to_string())),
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
    let (mut stream, cancel) = agents::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Civilization(error.to_string()))?;
    let mut agents = HashMap::new();
    let outcome = loop {
        match stream.next().await {
            // An agent deleted, still held elsewhere, has the tool no more.
            Some(Ok(Frame::Added(agents::list::server::response::Item::Agent(agent)))) => {
                agents.insert((agent.template, agent.index), agent.tags);
            }
            Some(Ok(Frame::Listed)) => break Ok(agents),
            Some(Ok(Frame::Forbidden)) => break Err(Failure::Civilization("the civilization does not let Remote-Computer list its agents".to_string())),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Civilization(error.0.to_string())),
            Some(Ok(_)) => {}
            Some(Err(error)) => break Err(Failure::Civilization(error.to_string())),
            None => break Err(Failure::Civilization("the list of agents ended before it was whole".to_string())),
        }
    };
    let _ = cancel.cancel().await;
    outcome
}
