//! Remote-Computer, as the admin tool reaches it: found, and asked.
//!
//! The rules:
//!
//! 1. **Remote-Computer is [`VERSION`] of `diverge/remote-computer`**, the
//!    admin's own version, by its digest: among the tools nobody owns in
//!    particular, the one whose image it is. Of several, the newest is
//!    asked.
//! 2. **The digest is looked up once**, by the version's tag at the
//!    registry, and kept in the template compartment, schema
//!    `remote_computer_admin`. From then on the kept digest is the only one
//!    trusted, and the registry is never asked again, so a tag moved later
//!    changes nothing.
//! 3. **The tool found is kept**, and found again when asking it finds it
//!    gone.
//! 4. **Each ask is one `POST`** beneath `/api/admin`, through the civilization,
//!    with a JSON body; Remote-Computer answers JSON, `{"error": …}` on a
//!    failure.

use diverge_sdk::container_proxy::inside::{self, Client};
use diverge_sdk::civilization::endpoints::tools;
use diverge_sdk::civilization::endpoints::tools::api;
use diverge_sdk::civilization::{key, reference};
use diverge_sdk::shared::containers::api::request::Head;
use diverge_sdk::shared::containers::info::Scope;
use diverge_sdk::wire::client::handle::Handle;
use futures_util::StreamExt as _;
use serde_json::Value;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::{Mutex, OnceCell};

/// Remote-Computer's repository at the registry.
const REPOSITORY: &str = "https://registry.diverge.network/v2/diverge/remote-computer/manifests";

/// Remote-Computer's version trusted: rule 1. It is the admin's own:
/// the two are released as one version, `version` in both their
/// `Cargo.toml`s, and a test fails where the two differ.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The table the trusted digest is kept in: rule 2.
const DDL: &str = "
CREATE SCHEMA IF NOT EXISTS remote_computer_admin;
CREATE TABLE IF NOT EXISTS remote_computer_admin.trusted (
    version TEXT PRIMARY KEY,
    digest  TEXT NOT NULL
);
";

/// What the registry is asked to answer with: any image.
const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

/// The most an answer may be, in bytes.
const ANSWER: usize = 4 * 1024 * 1024;

/// The civilization, the compartment, the digest trusted, and Remote-Computer
/// once found.
#[derive(Default)]
pub struct Remote {
    handle: Mutex<Option<Handle>>,
    pool: OnceCell<PgPool>,
    trusted: Mutex<Option<String>>,
    found: Mutex<Option<String>>,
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
        let handle = client.civilization().await.map_err(|error| format!("the civilization could not be reached: {error}"))?;
        *held = Some(handle.clone());
        Ok(handle)
    }

    /// Forget the connection and Remote-Computer, so the next ask finds both
    /// again.
    async fn forget(&self) {
        *self.handle.lock().await = None;
        *self.found.lock().await = None;
    }

    /// The compartment, made, and its table with it, on first use.
    async fn pool(&self, client: &Client) -> Result<&PgPool, String> {
        self.pool
            .get_or_try_init(|| async {
                let pool = PgPoolOptions::new().max_connections(2).connect(&client.postgres_url(inside::Scope::Template)).await?;
                sqlx::raw_sql(DDL).execute(&pool).await?;
                Ok::<_, sqlx::Error>(pool)
            })
            .await
            .map_err(|error| format!("the compartment could not be reached: {error}"))
    }

    /// The trusted digest: held, else kept, else looked up and kept (rule 2).
    async fn trusted(&self, client: &Client) -> Result<String, String> {
        let mut held = self.trusted.lock().await;
        if let Some(digest) = held.as_ref() {
            return Ok(digest.clone());
        }
        let pool = self.pool(client).await?;
        let stored = |error: sqlx::Error| format!("the compartment: {error}");
        let kept: Option<String> = sqlx::query_scalar("SELECT digest FROM remote_computer_admin.trusted WHERE version = $1").bind(VERSION).fetch_optional(pool).await.map_err(stored)?;
        let digest = match kept {
            Some(digest) => digest,
            None => {
                let digest = self.looked_up().await?;
                // Of two lookups at once, the first kept wins.
                sqlx::query("INSERT INTO remote_computer_admin.trusted (version, digest) VALUES ($1, $2) ON CONFLICT (version) DO NOTHING").bind(VERSION).bind(&digest).execute(pool).await.map_err(stored)?;
                sqlx::query_scalar("SELECT digest FROM remote_computer_admin.trusted WHERE version = $1").bind(VERSION).fetch_one(pool).await.map_err(stored)?
            }
        };
        *held = Some(digest.clone());
        Ok(digest)
    }

    /// The digest the registry's tag of [`VERSION`] names.
    async fn looked_up(&self) -> Result<String, String> {
        let answer = self.http.head(format!("{REPOSITORY}/{VERSION}")).header(reqwest::header::ACCEPT, ACCEPT).send().await.map_err(|error| format!("the registry could not be asked for Remote-Computer {VERSION}: {error}"))?;
        match answer.status().as_u16() {
            200 => {}
            401 | 404 => return Err(format!("Remote-Computer {VERSION} is not published yet")),
            status => return Err(format!("the registry answered {status} for Remote-Computer {VERSION}")),
        }
        let digest = answer.headers().get("docker-content-digest").and_then(|value| value.to_str().ok()).unwrap_or_default();
        if well_formed(digest) { Ok(digest.to_string()) } else { Err(format!("the registry named no digest for Remote-Computer {VERSION}")) }
    }

    /// Remote-Computer's template: rules 1 and 3.
    async fn find(&self, client: &Client, handle: &Handle) -> Result<String, String> {
        if let Some(found) = self.found.lock().await.clone() {
            return Ok(found);
        }
        let trusted = self.trusted(client).await?;
        let request = tools::list::client::request::Frame {
            filter: tools::list::client::request::Filter { owners: vec![reference::Owner::Template], scopes: vec![Scope::Template], ..Default::default() },
            arguments: false,
            count: None,
            relay: None,
            
        };
        let (mut stream, cancel) = tools::list::client::execute::execute(handle, &request).await.map_err(|error| format!("the civilization could not be asked for its tools: {error}"))?;
        let mut listed = Vec::new();
        let outcome = loop {
            match stream.next().await {
                Some(Ok(tools::list::server::response::Frame::Added(tool))) => listed.push(tool),
                Some(Ok(tools::list::server::response::Frame::Listed)) => break Ok(()),
                Some(Ok(tools::list::server::response::Frame::Forbidden)) => break Err("the civilization does not let Remote-Computer-Admin list the tools".to_string()),
                Some(Ok(tools::list::server::response::Frame::Error(error))) => break Err(format!("the civilization: {}", error.0)),
                Some(Ok(_)) => {}
                Some(Err(error)) => break Err(format!("the civilization: {error}")),
                None => break Err("the list of tools ended before it was whole".to_string()),
            }
        };
        let _ = cancel.cancel().await;
        outcome?;
        listed.sort_by_key(|tool| std::cmp::Reverse(tool.created));
        for tool in listed {
            let Some(template) = tool.template.as_ref() else { continue };
            if matches!(tool.owner, key::Owner::Template) && template.image.digest == trusted {
                *self.found.lock().await = Some(tool.id.clone());
                return Ok(tool.id);
            }
        }
        Err(format!("there is no Remote-Computer {VERSION} running: give Remote-Computer {VERSION}, as released at registry.diverge.network/diverge/remote-computer, to an agent first"))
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
        let template = self.find(client, &handle).await.map_err(|error| (true, error))?;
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
                Some(Ok(api::server::response::Frame::Forbidden)) => return Err((false, "the civilization does not let Remote-Computer-Admin reach Remote-Computer".to_string())),
                Some(Ok(api::server::response::Frame::NoApi)) => return Err((true, "the tool found has no API, so it is no Remote-Computer".to_string())),
                Some(Ok(api::server::response::Frame::Error(error))) => return Err((true, format!("the civilization could not reach Remote-Computer: {}", error.0))),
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
    fn the_admin_trusts_the_remote_computer_of_its_own_version() {
        let theirs = include_str!("../../Remote-Computer/Cargo.toml");
        let version = theirs.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).expect("Remote-Computer states its version");
        assert_eq!(version, VERSION, "Remote-Computer and Remote-Computer-Admin are released as one version: raise both");
    }

    #[test]
    fn only_a_sha256_digest_is_asked() {
        assert!(well_formed(&format!("sha256:{}", "0f".repeat(32))));
        assert!(!well_formed("sha256:0f"));
        assert!(!well_formed(&format!("sha256:{}?x", "0f".repeat(32))));
    }
}
