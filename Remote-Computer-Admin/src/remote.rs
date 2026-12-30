//! Remote-Computer, as the admin tool reaches it.
//!
//! The rules:
//!
//! 1. **It is the one the arguments name**, by its tool template, and no
//!    other: nothing is listed, and nothing is looked for.
//! 2. **Each ask is one `POST`** beneath `/api/admin`, through the civilization,
//!    with a JSON body; Remote-Computer answers JSON, `{"error": …}` on a
//!    failure.
//! 3. **No ask is made twice.** Its failure is the call's, and what the
//!    authorizer said of a refusal is in it.

use std::sync::OnceLock;

use diverge_sdk::civilization::endpoints::tools::api;
use diverge_sdk::civilization::reference;
use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::shared::containers::api::request::Head;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::sync::Mutex;

/// The most an answer may be, in bytes.
const ANSWER: usize = 4 * 1024 * 1024;

/// Why Remote-Computer's API is called: `tool` is the tool of this one's
/// that an agent called.
fn justification(tool: &str) -> String {
    format!("An agent called this Remote-Computer-Admin's `{tool}`, which is done through the API of the Remote-Computer its template names")
}

/// The authorizer refused a call of Remote-Computer's API, and what it
/// said of it, if anything.
fn unauthorized(why: Option<String>) -> String {
    let why = why.map(|why| format!(": {why}")).unwrap_or_default();
    format!("this Remote-Computer-Admin is not authorized to call Remote-Computer's API{why}")
}

/// The civilization, and Remote-Computer's template.
#[derive(Default)]
pub struct Remote {
    handle: Mutex<Option<Handle>>,
    template: OnceLock<String>,
}

impl Remote {
    /// Reach the Remote-Computer of `template`, from now on. Whether none
    /// was named before: it is named once.
    pub fn register(&self, template: String) -> bool {
        self.template.set(template).is_ok()
    }

    /// The handle held, or a new one dialled.
    async fn handle(&self, client: &Client) -> Result<Handle, String> {
        let mut held = self.handle.lock().await;
        if let Some(handle) = held.as_ref() {
            return Ok(handle.clone());
        }
        let handle = client.civilization().await.map_err(|error| format!("the civilization could not be reached: {error}"))?;
        *held = Some(handle.clone());
        Ok(handle)
    }

    /// Ask Remote-Computer `path`, beneath `/api/admin`, with `body`, for
    /// an agent's call of `tool`: its answer, or its failure in words.
    pub async fn ask(&self, client: &Client, tool: &str, path: &str, body: &Value) -> Result<Value, String> {
        let outcome = self.asked(client, tool, path, body).await;
        if outcome.as_ref().is_err_and(|(forget, _)| *forget) {
            *self.handle.lock().await = None;
        }
        outcome.map_err(|(_, error)| error)
    }

    /// One ask; its failure says whether to forget the connection.
    async fn asked(&self, client: &Client, tool: &str, path: &str, body: &Value) -> Result<Value, (bool, String)> {
        let Some(template) = self.template.get().cloned() else { return Err((false, "Remote-Computer-Admin has not been registered yet".to_string())) };
        let handle = self.handle(client).await.map_err(|error| (true, error))?;
        let body = serde_json::to_vec(body).map_err(|error| (false, error.to_string()))?;
        let missing = format!("there is no Remote-Computer of the template {template}: attach it to an agent, or make Remote-Computer-Admin's template with the id of the one your agents have");
        let frame = api::client::request::Frame {
            justification: Some(justification(tool)),
            relay: None,
            tool: reference::Tool { template, owner: reference::Owner::Template },
            head: Head { method: "POST".to_string(), path: format!("/api/admin/{path}"), headers: vec![("content-type".to_string(), "application/json".to_string()), ("content-length".to_string(), body.len().to_string())] },
        };
        let (mut answers, way) = api::client::execute::execute(&handle, &frame).await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        way.body(&body).await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        way.end().await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        let (mut status, mut answer) = (None, Vec::new());
        loop {
            use api::server::response::Frame;
            match answers.next().await {
                Some(Ok(Frame::Head(head))) => status = Some(head.status),
                Some(Ok(Frame::Body(bytes))) => {
                    if answer.len() + bytes.len() > ANSWER {
                        return Err((false, "Remote-Computer answered more than an answer is".to_string()));
                    }
                    answer.extend_from_slice(&bytes);
                }
                Some(Ok(Frame::NotFound)) => return Err((false, missing)),
                Some(Ok(Frame::Unauthorized)) => return Err((false, unauthorized(None))),
                Some(Ok(Frame::UnauthorizedWithMessage(why))) => return Err((false, unauthorized(Some(why)))),
                Some(Ok(Frame::UnauthorizedWithError(error))) => return Err((false, format!("whether this Remote-Computer-Admin may call Remote-Computer's API could not be asked of its authorizer: {}", error.0))),
                Some(Ok(Frame::NoApi)) => return Err((false, "the tool this Remote-Computer-Admin's template names has no API, so it is no Remote-Computer".to_string())),
                Some(Ok(Frame::Error(error))) => return Err((false, format!("the civilization could not reach Remote-Computer: {}", error.0))),
                Some(Err(error)) => return Err((true, format!("Remote-Computer's answer was cut short: {error}"))),
                None => break,
            }
        }
        let value: Value = serde_json::from_slice(&answer).map_err(|_| (false, format!("Remote-Computer answered {}: {}", status.unwrap_or_default(), String::from_utf8_lossy(&answer))))?;
        match status {
            Some(200) => Ok(value),
            _ => Err((false, value.get("error").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| value.to_string()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two are released as one version, so that a user can tell which
    /// belong together: Remote-Computer takes administration only from the
    /// admin whose digest it was released with.
    #[test]
    fn remote_computer_and_its_admin_are_one_version() {
        let theirs = include_str!("../../Remote-Computer/Cargo.toml");
        let version = theirs.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).expect("Remote-Computer states its version");
        assert_eq!(version, env!("CARGO_PKG_VERSION"), "raise both");
    }

    #[test]
    fn it_is_named_once() {
        let remote = Remote::default();
        assert!(remote.register("aa".to_string()));
        assert!(!remote.register("bb".to_string()));
        assert_eq!(remote.template.get().map(String::as_str), Some("aa"));
    }

    #[test]
    fn a_refusal_says_what_the_authorizer_said() {
        assert!(unauthorized(Some("not today".to_string())).ends_with("API: not today"));
        assert!(unauthorized(None).ends_with("API"));
    }
}
