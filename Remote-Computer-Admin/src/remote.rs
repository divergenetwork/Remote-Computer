//! Remote-Computer, as the admin tool reaches it: found, and asked.
//!
//! The rules:
//!
//! 1. **Remote-Computer is the tool whose image the registry serves** as a
//!    manifest of `diverge/remote-computer`, among the tools nobody owns in
//!    particular. Of several, the newest is asked.
//! 2. **The one found is kept**, and found again when asking it finds it
//!    gone.
//! 3. **Each ask is one `POST`** beneath `/api/admin`, through the daemon,
//!    with a JSON body; Remote-Computer answers JSON, `{"error": …}` on a
//!    failure.

use std::collections::HashSet;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::daemon::endpoints::tools;
use diverge_sdk::daemon::endpoints::tools::api;
use diverge_sdk::daemon::{key, reference};
use diverge_sdk::shared::containers::api::request::Head;
use diverge_sdk::shared::containers::info::Scope;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::sync::Mutex;

/// Where Remote-Computer's images are published: rule 1.
const REPOSITORY: &str = "https://registry.diverge.network/v2/diverge/remote-computer/manifests";

/// What the registry is asked to answer with: any image.
const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

/// The most an answer may be, in bytes.
const ANSWER: usize = 4 * 1024 * 1024;

/// The daemon, Remote-Computer once found, and the digests found published.
#[derive(Default)]
pub struct Remote {
    handle: Mutex<Option<Handle>>,
    found: Mutex<Option<String>>,
    published: Mutex<HashSet<String>>,
    http: reqwest::Client,
}

/// Whether `digest` may be asked of the registry: `sha256:` and 64 hex
/// digits.
fn well_formed(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

impl Remote {
    /// The handle held, or a new one dialled.
    async fn handle(&self, client: &Client) -> Result<Handle, String> {
        let mut held = self.handle.lock().await;
        if let Some(handle) = held.as_ref() {
            return Ok(handle.clone());
        }
        let handle = client.daemon().await.map_err(|error| format!("the daemon could not be reached: {error}"))?;
        *held = Some(handle.clone());
        Ok(handle)
    }

    /// Forget the connection and Remote-Computer, so the next ask finds both
    /// again.
    async fn forget(&self) {
        *self.handle.lock().await = None;
        *self.found.lock().await = None;
    }

    /// Whether the registry serves `digest` as Remote-Computer's: rule 1.
    async fn published(&self, digest: &str) -> Result<bool, String> {
        if !well_formed(digest) {
            return Ok(false);
        }
        if self.published.lock().await.contains(digest) {
            return Ok(true);
        }
        let answer = self.http.head(format!("{REPOSITORY}/{digest}")).header(reqwest::header::ACCEPT, ACCEPT).send().await.map_err(|error| format!("the registry could not be asked: {error}"))?;
        match answer.status().as_u16() {
            200 => {
                self.published.lock().await.insert(digest.to_string());
                Ok(true)
            }
            401 | 403 | 404 => Ok(false),
            status => Err(format!("the registry answered {status}")),
        }
    }

    /// Remote-Computer's template: rules 1 and 2.
    async fn find(&self, handle: &Handle) -> Result<String, String> {
        if let Some(found) = self.found.lock().await.clone() {
            return Ok(found);
        }
        let request = tools::list::client::request::Frame {
            filter: tools::list::client::request::Filter { owners: vec![reference::Owner::Template], scopes: vec![Scope::Template], ..Default::default() },
            arguments: false,
            count: None,
            relay: None,
        };
        let (mut stream, cancel) = tools::list::client::execute::execute(handle, &request).await.map_err(|error| format!("the daemon could not be asked for its tools: {error}"))?;
        let mut listed = Vec::new();
        let outcome = loop {
            match stream.next().await {
                Some(Ok(tools::list::server::response::Frame::Added(tool))) => listed.push(tool),
                Some(Ok(tools::list::server::response::Frame::Listed)) => break Ok(()),
                Some(Ok(tools::list::server::response::Frame::Forbidden)) => break Err("the daemon does not let Remote-Computer-Admin list the tools".to_string()),
                Some(Ok(tools::list::server::response::Frame::Error(error))) => break Err(format!("the daemon: {}", error.0)),
                Some(Ok(_)) => {}
                Some(Err(error)) => break Err(format!("the daemon: {error}")),
                None => break Err("the list of tools ended before it was whole".to_string()),
            }
        };
        let _ = cancel.cancel().await;
        outcome?;
        listed.sort_by_key(|tool| std::cmp::Reverse(tool.created));
        for tool in listed {
            let Some(template) = tool.template.as_ref() else { continue };
            if matches!(tool.owner, key::Owner::Template) && self.published(&template.image.digest).await? {
                *self.found.lock().await = Some(tool.id.clone());
                return Ok(tool.id);
            }
        }
        Err("there is no Remote-Computer running: give Remote-Computer, released at registry.diverge.network/diverge/remote-computer, to an agent first".to_string())
    }

    /// Ask Remote-Computer `path`, beneath `/api/admin`, with `body`: its
    /// answer, or its failure in words (rule 3).
    pub async fn ask(&self, client: &Client, path: &str, body: &Value) -> Result<Value, String> {
        let outcome = self.asked(client, path, body).await;
        if outcome.as_ref().is_err_and(|(forget, _)| *forget) {
            self.forget().await;
        }
        outcome.map_err(|(_, error)| error)
    }

    /// One ask; its failure says whether to forget what is held.
    async fn asked(&self, client: &Client, path: &str, body: &Value) -> Result<Value, (bool, String)> {
        let handle = self.handle(client).await.map_err(|error| (true, error))?;
        let template = self.find(&handle).await.map_err(|error| (true, error))?;
        let body = serde_json::to_vec(body).map_err(|error| (false, error.to_string()))?;
        let frame = api::client::request::Frame {
            tool: reference::Tool { template, owner: reference::Owner::Template },
            head: Head { method: "POST".to_string(), path: format!("/api/admin/{path}"), headers: vec![("content-type".to_string(), "application/json".to_string()), ("content-length".to_string(), body.len().to_string())] },
            relay: None,
        };
        let (mut answers, way) = api::client::execute::execute(&handle, &frame).await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        way.body(&body).await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        way.end().await.map_err(|error| (true, format!("Remote-Computer could not be asked: {error}")))?;
        let (mut status, mut answer) = (None, Vec::new());
        loop {
            match answers.next().await {
                Some(Ok(api::server::response::Frame::Head(head))) => status = Some(head.status),
                Some(Ok(api::server::response::Frame::Body(bytes))) => {
                    if answer.len() + bytes.len() > ANSWER {
                        return Err((false, "Remote-Computer answered more than an answer is".to_string()));
                    }
                    answer.extend_from_slice(&bytes);
                }
                Some(Ok(api::server::response::Frame::NotFound)) => return Err((true, "Remote-Computer is no longer running: give it to an agent again".to_string())),
                Some(Ok(api::server::response::Frame::Forbidden)) => return Err((false, "the daemon does not let Remote-Computer-Admin reach Remote-Computer".to_string())),
                Some(Ok(api::server::response::Frame::NoApi)) => return Err((true, "the tool found has no API, so it is no Remote-Computer".to_string())),
                Some(Ok(api::server::response::Frame::Error(error))) => return Err((true, format!("the daemon could not reach Remote-Computer: {}", error.0))),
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

    #[test]
    fn only_a_sha256_digest_is_asked() {
        assert!(well_formed(&format!("sha256:{}", "0f".repeat(32))));
        assert!(!well_formed("sha256:0f"));
        assert!(!well_formed(&format!("sha256:{}?x", "0f".repeat(32))));
    }
}
