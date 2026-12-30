//! The civilization, as Remote-Computer reaches it: its users and their tags, and
//! the address its API is exposed at, and the requests it makes.
//!
//! Its users are the agents that have it, as its own record lists them:
//! only an agent with the tool uses it.
//!
//! Nothing is held open but its requests. Every list is of the agents that
//! have it and no other, is read to its `listed`, and is cancelled.
//!
//! What the authorizer refuses is a [`Failure::Unauthorized`], with what it
//! said of it; where it gave no answer, a [`Failure::Civilization`].

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::client::Cancel;
use diverge_sdk::civilization::endpoints::requests::create;
use diverge_sdk::civilization::endpoints::requests::create::client::request::{Only, To};
use diverge_sdk::civilization::endpoints::{agents, tools};
use diverge_sdk::civilization::key::exact;
use diverge_sdk::civilization::reference;
use diverge_sdk::civilization::expose::Door;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use rmcp::model::ContentBlock;
use tokio::sync::Mutex;

use crate::caller::User;
use crate::failure::{Failure, refused};
use crate::register;

/// Why each request is made.
const ASKING: &str = "Asking those this Remote-Computer's template names to start a computer's link, which is not running";
const ADDRESS: &str = "Reading its own record, for the address its API is exposed at, which a computer's link connects to";
const USERS: &str = "Reading its own record, for the agents that have it, which are its users";
const TAGS: &str = "Reading the tags of the agents that have this Remote-Computer: who may use a computer can be said by tag";

/// What each is, as a refusal names it.
const RECORD: &str = "read its own record";
const READING: &str = "read the agents that have it";
const REQUEST: &str = "ask for a computer's link to be started";

/// That the authorizer gave no answer about `what`, and why.
fn unanswered(what: &str, why: impl Display) -> Failure {
    Failure::Civilization(format!("whether this Remote-Computer may {what} could not be asked of its authorizer: {why}"))
}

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
    /// it, as its own record lists them.
    pub async fn users(&self, client: &Client, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = users(&handle, registered).await;
        if matches!(outcome, Err(Failure::Civilization(_))) {
            self.forget().await;
        }
        outcome
    }

    /// One user's tags, as the civilization has them now: none for one it no
    /// longer has.
    pub async fn tags(&self, client: &Client, user: &User) -> Result<Vec<String>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = tags(&handle, user).await;
        if matches!(outcome, Err(Failure::Civilization(_))) {
            self.forget().await;
        }
        outcome
    }

    /// A request of `to`, whom the arguments' `requests` name, saying
    /// `text` and taking no answer, made and held open: what it says after,
    /// and what withdraws it. One that does not open on the held connection
    /// is opened on a new one.
    pub async fn ask(&self, client: &Client, to: &Only, text: &str) -> Result<(create::client::execute::ExecuteStream, Cancel), Failure> {
        use create::server::response::Frame;
        let request = create::client::request::Frame { justification: Some(ASKING.to_string()), relay: None, request: vec![ContentBlock::text(text)], respondable: false, to: To::Only(to.clone()) };
        let handle = self.handle(client).await?;
        let (mut said, cancel) = match create::client::execute::execute(&handle, &request).await {
            Ok(opened) => opened,
            Err(_) => {
                self.forget().await;
                let handle = self.handle(client).await?;
                create::client::execute::execute(&handle, &request).await.map_err(|error| Failure::Civilization(error.to_string()))?
            }
        };
        // Made, or why it is not, is what is said first.
        match said.next().await {
            Some(Ok(Frame::Created(_))) => Ok((said, cancel)),
            Some(Ok(Frame::Unauthorized)) => Err(Failure::Unauthorized(REQUEST, None)),
            Some(Ok(Frame::UnauthorizedWithMessage(why))) => Err(Failure::Unauthorized(REQUEST, Some(why))),
            Some(Ok(Frame::UnauthorizedWithError(error))) => Err(unanswered(REQUEST, error.0)),
            Some(Ok(Frame::NoRecipient)) => Err(refused!("nobody its template's `requests` name is there to be asked")),
            Some(Ok(Frame::Error(error))) => Err(Failure::Civilization(error.0.to_string())),
            Some(Ok(Frame::Responded(_))) => Err(Failure::Civilization("a request was answered before it was made".to_string())),
            Some(Err(error)) => Err(Failure::Civilization(error.to_string())),
            None => Err(Failure::Civilization("a request ended before it was made".to_string())),
        }
    }

    /// The address Remote-Computer's API is exposed at, with no trailing
    /// `/`: what a link is started with. None where it is not exposed.
    pub async fn address(&self, client: &Client, registered: &Request) -> Result<Option<String>, Failure> {
        let handle = self.handle(client).await?;
        let outcome = own(&handle, registered, ADDRESS).await;
        if matches!(outcome, Err(Failure::Civilization(_))) {
            self.forget().await;
        }
        let found = outcome?;
        Ok(found.exposures.iter().find(|exposure| exposure.door == Door::Api).and_then(|exposure| exposure.url.clone()).map(|url| url.trim_end_matches('/').to_string()))
    }
}

/// The users, with their tags: the agents Remote-Computer's own record
/// lists.
async fn users(handle: &Handle, registered: &Request) -> Result<BTreeMap<User, Vec<String>>, Failure> {
    let having: Vec<exact::Agent> = own(handle, registered, USERS).await?.agents.into_iter().map(exact::Agent::from).collect();
    let mut tags = agents(handle, &having).await?;
    Ok(having.into_iter().map(|agent| (User::Agent { template: agent.template.clone(), index: agent.index as i64 }, tags.remove(&agent).unwrap_or_default())).collect())
}

/// One user's tags: rule 4 of [`rules`](crate::rules).
async fn tags(handle: &Handle, user: &User) -> Result<Vec<String>, Failure> {
    let User::Agent { template, index } = user;
    let request = agents::get::client::request::Frame { justification: Some(TAGS.to_string()), agent: reference::Agent::TemplateIndex { template: template.clone(), index: *index as u64 }, relay: None };
    match agents::get::client::execute::execute(handle, &request).await {
        Ok(agents::get::server::response::Frame::Found(agent)) => Ok(agent.tags),
        Ok(agents::get::server::response::Frame::NotFound) => Ok(Vec::new()),
        Ok(agents::get::server::response::Frame::Unauthorized) => Err(Failure::Unauthorized(READING, None)),
        Ok(agents::get::server::response::Frame::UnauthorizedWithMessage(why)) => Err(Failure::Unauthorized(READING, Some(why))),
        Ok(agents::get::server::response::Frame::UnauthorizedWithError(error)) => Err(unanswered(READING, error.0)),
        Ok(agents::get::server::response::Frame::Error(error)) => Err(Failure::Civilization(error.0.to_string())),
        Err(error) => Err(Failure::Civilization(error.to_string())),
    }
}

/// Remote-Computer's own record, read to do what `justification` says.
async fn own(handle: &Handle, registered: &Request, justification: &str) -> Result<tools::list::server::response::Listed, Failure> {
    let request = tools::get::client::request::Frame { justification: Some(justification.to_string()), tool: register::own(registered), arguments: false, relay: None };
    match tools::get::client::execute::execute(handle, &request).await {
        Ok(tools::get::server::response::Frame::Found(found)) => Ok(found),
        Ok(tools::get::server::response::Frame::NotFound) => Err(Failure::Civilization("the civilization has no record of Remote-Computer".to_string())),
        Ok(tools::get::server::response::Frame::Unauthorized) => Err(Failure::Unauthorized(RECORD, None)),
        Ok(tools::get::server::response::Frame::UnauthorizedWithMessage(why)) => Err(Failure::Unauthorized(RECORD, Some(why))),
        Ok(tools::get::server::response::Frame::UnauthorizedWithError(error)) => Err(unanswered(RECORD, error.0)),
        Ok(tools::get::server::response::Frame::Error(error)) => Err(Failure::Civilization(error.0.to_string())),
        Err(error) => Err(Failure::Civilization(error.to_string())),
    }
}

/// The tags of each of `having`, the agents that have Remote-Computer. With
/// none, nothing is asked: a list that names no agent is of every one.
async fn agents(handle: &Handle, having: &[exact::Agent]) -> Result<HashMap<exact::Agent, Vec<String>>, Failure> {
    use agents::list::server::response::Frame;
    if having.is_empty() {
        return Ok(HashMap::new());
    }
    let request = agents::list::client::request::Frame {
        justification: Some(TAGS.to_string()),
        filter: agents::list::client::request::Filter { agents: having.to_vec(), ..Default::default() },
        ..Default::default()
    };
    let (mut stream, cancel) = agents::list::client::execute::execute(handle, &request).await.map_err(|error| Failure::Civilization(error.to_string()))?;
    let mut agents = HashMap::new();
    let outcome = loop {
        match stream.next().await {
            Some(Ok(Frame::Added(agent))) => {
                agents.insert(exact::Agent { template: agent.template, index: agent.index }, agent.tags);
            }
            Some(Ok(Frame::Listed)) => break Ok(agents),
            Some(Ok(Frame::Unauthorized)) => break Err(Failure::Unauthorized(READING, None)),
            Some(Ok(Frame::UnauthorizedWithMessage(why))) => break Err(Failure::Unauthorized(READING, Some(why))),
            Some(Ok(Frame::UnauthorizedWithError(error))) => break Err(unanswered(READING, error.0)),
            Some(Ok(Frame::Error(error))) => break Err(Failure::Civilization(error.0.to_string())),
            Some(Ok(_)) => {}
            Some(Err(error)) => break Err(Failure::Civilization(error.to_string())),
            None => break Err(Failure::Civilization("the list of agents ended before it was whole".to_string())),
        }
    };
    let _ = cancel.cancel().await;
    outcome
}
