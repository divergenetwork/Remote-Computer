//! Remote-Computer's API, beneath `/api`, at the address it is exposed at:
//! the links' WebSocket, and what the admin tool asks.
//!
//! The rules:
//!
//! 1. **`GET /api/link`** is a link's WebSocket. It presents its
//!    computer's key as `Authorization: Bearer <key>`; a key that is no
//!    computer's is `401`. The link's first message is its hello, within
//!    [`HELLO_WAIT`]; a hello of another protocol is closed, saying why.
//! 2. **A link is pinged** every [`PING`], and one heard nothing from for
//!    [`SILENCE`] is closed.
//! 3. **`POST /api/admin/...`** is the admin tool's alone: the caller the
//!    civilization attests must be a tool whose image is the Remote-Computer-Admin
//!    trusted ([`trust`](crate::trust)); anything else is `403`. Each takes and answers JSON; a failure is `{"error": …}`.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State as Shared;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::{SinkExt as _, StreamExt as _};
use remote_computer_protocol::{FromLink, VERSION};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caller::{self, User};
use crate::failure::{Failure, refused};
use crate::links;
use crate::paging;
use crate::register;
use crate::rules::{self, List, Who};
use crate::server::State;
use crate::store;
use crate::trust;

/// How long a link has to say its hello: rule 1.
const HELLO_WAIT: Duration = Duration::from_secs(30);

/// How often a link is pinged: rule 2.
const PING: Duration = Duration::from_secs(20);

/// How long a link may say nothing before it is closed: rule 2.
const SILENCE: Duration = Duration::from_secs(60);

/// The API's routes.
pub fn routes() -> axum::Router<Arc<State>> {
    axum::Router::new()
        .route("/api/link", get(link))
        .route("/api/admin/computers", post(computers))
        .route("/api/admin/add", post(add))
        .route("/api/admin/rename", post(rename))
        .route("/api/admin/remove", post(remove))
        .route("/api/admin/permit", post(permit))
        .route("/api/admin/forbid", post(forbid))
        .route("/api/admin/clear", post(clear))
        .route("/api/admin/users", post(users))
}

/// A failure, as the API answers it.
fn failed(failure: Failure) -> Response {
    let status = match &failure {
        Failure::Caller(_) => StatusCode::FORBIDDEN,
        Failure::Refused(_) | Failure::Parameters(_) => StatusCode::BAD_REQUEST,
        Failure::Offline(_) => StatusCode::CONFLICT,
        Failure::Unregistered | Failure::Unauthorized(..) | Failure::Civilization(_) | Failure::Store(_) => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, Json(json!({ "error": failure.to_string() }))).into_response()
}

/// `GET /api/link`: rule 1.
async fn link(Shared(state): Shared<Arc<State>>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let key = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer ")).map(str::trim);
    let Some(key) = key.filter(|key| !key.is_empty()) else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "a link presents its computer's key, as `Authorization: Bearer <key>`" }))).into_response();
    };
    let pool = match state.store.pool(&state.client).await {
        Ok(pool) => pool,
        Err(failure) => return failed(failure),
    };
    match store::by_key(pool, key).await {
        Ok(Some(computer)) => upgrade.on_upgrade(move |socket| linked(state, computer, socket)),
        Ok(None) => (StatusCode::UNAUTHORIZED, Json(json!({ "error": "the key is no computer's: it was mistyped, or its computer was removed" }))).into_response(),
        Err(failure) => failed(failure),
    }
}

/// A link's socket, for as long as it is open: its hello, then its answers.
async fn linked(state: Arc<State>, computer: i64, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let hello = match tokio::time::timeout(HELLO_WAIT, stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<FromLink>(&text) {
            Ok(FromLink::Hello(hello)) => hello,
            _ => return,
        },
        _ => return,
    };
    if hello.protocol != VERSION {
        let reason = format!("this link speaks protocol {}, and Remote-Computer {VERSION}: download the link again", hello.protocol);
        let _ = sink.send(Message::Close(Some(CloseFrame { code: 4000, reason: reason.into() }))).await;
        return;
    }
    if let Ok(pool) = state.store.pool(&state.client).await {
        let _ = store::seen(pool, computer, &hello).await;
    }
    let (link, mut requests) = state.links.open(computer, hello).await;
    state.asks.up(computer).await;
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(PING);
        ping.tick().await;
        loop {
            tokio::select! {
                request = requests.recv() => match request {
                    Some(text) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = ping.tick() => {
                    if sink.send(Message::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = sink.close().await;
    });
    loop {
        tokio::select! {
            heard = tokio::time::timeout(SILENCE, stream.next()) => match heard {
                Ok(Some(Ok(Message::Text(text)))) => {
                    if let Ok(FromLink::Answer(answer)) = serde_json::from_str::<FromLink>(&text) {
                        links::answered(&link, answer).await;
                    }
                }
                Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) | Err(_) => break,
                Ok(Some(Ok(_))) => {}
            },
            () = link.closed() => break,
        }
    }
    state.links.ended(computer, &link).await;
    writer.abort();
    if state.links.get(computer).await.is_none() {
        state.asks.down(computer).await;
    }
    if let Ok(pool) = state.store.pool(&state.client).await {
        let _ = store::seen(pool, computer, &link.hello).await;
    }
}

/// Rule 3: the caller is the Remote-Computer-Admin trusted.
fn admitted(headers: &HeaderMap) -> Result<(), Failure> {
    let tool = caller::tool(headers)?;
    trust::admin(&tool.image.digest).map_err(|failure| match failure {
        Failure::Refused(why) => Failure::Caller(why),
        other => other,
    })
}

/// An admin request's answer: `200` with the JSON, or the failure.
fn answered(outcome: Result<Value, Failure>) -> Response {
    match outcome {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(failure) => failed(failure),
    }
}

/// A page of a list, by the key it is in the order of: [`paging`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "K: Deserialize<'de>"))]
struct Paged<K> {
    #[serde(default)]
    count: Option<usize>,
    #[serde(default)]
    after: Option<K>,
    #[serde(default)]
    before: Option<K>,
}

/// `POST /api/admin/computers`: a page of the computers, by name, each with
/// whether it is linked now, and its rules; and why nobody could be asked to
/// start a link that is not running, where that is so.
async fn computers(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(asked): Json<Paged<String>>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let count = paging::count(asked.count)?;
            let pool = state.store.pool(&state.client).await?;
            let mut listed = Vec::new();
            let mut rules = store::rules(pool).await?;
            let mut computers = store::computers(pool).await?;
            computers.sort_by(|one, other| one.name.cmp(&other.name));
            let page = paging::page(computers, |computer| computer.name.clone(), asked.after.as_ref(), asked.before.as_ref(), count);
            for computer in page.items {
                let rules = rules.remove(&computer.id).unwrap_or_default();
                let list = |of: List| rules.iter().filter(|(list, _)| *list == of).map(|(_, who)| who.clone()).collect::<Vec<Who>>();
                let online = state.links.get(computer.id).await.is_some();
                listed.push(json!({ "computer": computer, "online": online, "use_computer_lock": state.desktops.listed(computer.id, None).await, "permit": list(List::Permit), "forbid": list(List::Forbid) }));
            }
            let mut answer = json!({ "computers": listed, "more_before": page.more_before, "more_after": page.more_after });
            if let Some(why) = state.asks.not_asked().await {
                answer["not_asked"] = json!(why);
            }
            Ok(answer)
        }
        .await,
    )
}

/// A computer, by name.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    computer: String,
}

/// A computer to add, and who is adding it, as the admin tool's caller.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Add {
    computer: String,
    added_by: User,
}

/// `POST /api/admin/add`: a computer added; its key, and the address its
/// link is started with.
async fn add(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Add>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let registered = register::registered().ok_or(Failure::Unregistered)?;
            let pool = state.store.pool(&state.client).await?;
            let Some(address) = state.civilization.address(&state.client, registered).await? else {
                return Err(refused!(
                    "Remote-Computer's API is not exposed, so no computer could link to it: create its template with an `expose` of its `api` door, on a provider that exposes"
                ));
            };
            let (computer, key) = store::add(pool, &body.computer, &body.added_by).await?;
            Ok(json!({ "computer": computer.name, "key": key, "address": address }))
        }
        .await,
    )
}

/// A computer to rename, and its new name.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    computer: String,
    to: String,
}

/// `POST /api/admin/rename`.
async fn rename(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Rename>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let pool = state.store.pool(&state.client).await?;
            store::rename(pool, &body.computer, &body.to).await?;
            state.asks.changed();
            Ok(json!({ "renamed": body.to.trim() }))
        }
        .await,
    )
}

/// `POST /api/admin/remove`: the computer, and its link closed.
async fn remove(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Named>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let pool = state.store.pool(&state.client).await?;
            let id = store::remove(pool, &body.computer).await?;
            state.links.remove(id).await;
            state.desktops.remove(id).await;
            state.channels.remove(id).await;
            state.asks.changed();
            Ok(json!({ "removed": body.computer }))
        }
        .await,
    )
}

/// The rules of the computer named `name` changed: the holder of its
/// desktop, if its rules no longer allow them, loses it at once (rule 5 of
/// [`desktop`](crate::desktop)).
async fn unseated(state: &State, name: &str) -> Result<(), Failure> {
    let pool = state.store.pool(&state.client).await?;
    let Some(computer) = store::named_computer(pool, name).await? else {
        return Ok(());
    };
    let Some(holder) = state.desktops.holder(computer.id).await else {
        return Ok(());
    };
    let rules = store::rules_of(pool, computer.id).await?;
    let tags = if rules::needs_tags(&rules, &holder) { state.civilization.tags(&state.client, &holder).await? } else { Vec::new() };
    if !rules::may(&rules, &holder, &tags) {
        state.desktops.evict(computer.id, &holder).await;
    }
    Ok(())
}

/// A computer, and a rule.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ruled {
    computer: String,
    who: Who,
}

/// `POST /api/admin/permit`: the rule put in the permit list, and out of the
/// forbid list. A rule for one agent is taken only for one of
/// Remote-Computer's users, so a mistyped one is caught.
async fn permit(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Ruled>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let registered = register::registered().ok_or(Failure::Unregistered)?;
            if let Some(user) = body.who.user()
                && !state.civilization.users(&state.client, registered).await?.contains_key(&user)
            {
                return Err(refused!(
                    "{user} is not one of Remote-Computer's users: give the agent Remote-Computer first"
                ));
            }
            let pool = state.store.pool(&state.client).await?;
            store::add_rule(pool, &body.computer, List::Permit, &body.who).await?;
            unseated(&state, &body.computer).await?;
            Ok(json!({ "permitted": body.who, "computer": body.computer }))
        }
        .await,
    )
}

/// `POST /api/admin/forbid`: the rule put in the forbid list, and out
/// of the permit list.
async fn forbid(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Ruled>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let pool = state.store.pool(&state.client).await?;
            store::add_rule(pool, &body.computer, List::Forbid, &body.who).await?;
            unseated(&state, &body.computer).await?;
            Ok(json!({ "forbidden": body.who, "computer": body.computer }))
        }
        .await,
    )
}

/// A computer, a list, and a rule in it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    computer: String,
    list: List,
    who: Who,
}

/// `POST /api/admin/clear`: the rule taken out of its list.
async fn clear(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(body): Json<Listed>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let pool = state.store.pool(&state.client).await?;
            store::clear_rule(pool, &body.computer, body.list, &body.who).await?;
            unseated(&state, &body.computer).await?;
            Ok(json!({ "cleared": body.who, "list": body.list, "computer": body.computer }))
        }
        .await,
    )
}

/// `POST /api/admin/users`: a page of Remote-Computer's users, each with
/// their tags and the computers they may use.
async fn users(Shared(state): Shared<Arc<State>>, headers: HeaderMap, Json(asked): Json<Paged<User>>) -> Response {
    answered(
        async {
            admitted(&headers)?;
            let count = paging::count(asked.count)?;
            let registered = register::registered().ok_or(Failure::Unregistered)?;
            let pool = state.store.pool(&state.client).await?;
            let (computers, rules) = (store::computers(pool).await?, store::rules(pool).await?);
            let mut listed = Vec::new();
            let users: Vec<(User, Vec<String>)> = state.civilization.users(&state.client, registered).await?.into_iter().collect();
            let page = paging::page(users, |(user, _)| user.clone(), asked.after.as_ref(), asked.before.as_ref(), count);
            for (user, tags) in page.items {
                let usable: Vec<&str> = computers.iter().filter(|computer| rules.get(&computer.id).is_some_and(|rules| rules::may(rules, &user, &tags))).map(|computer| computer.name.as_str()).collect();
                listed.push(json!({ "user": user, "tags": tags, "computers": usable }));
            }
            Ok(json!({ "users": listed, "more_before": page.more_before, "more_after": page.more_after }))
        }
        .await,
    )
}
