//! `POST /register`: the registration, once, and what Remote-Computer asks
//! of the daemon.

use std::sync::OnceLock;

use axum::Json;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::container_proxy::inside::register::response::Response;
use diverge_sdk::daemon::{key, reference};
use diverge_sdk::shared::containers::request::Which;
use diverge_sdk::shared::permission::{Grant, Reach, accounts, agents, roles, tools};
use serde_json::{Value, json};

use crate::Arguments;

/// The registration, once it has come.
static REGISTERED: OnceLock<Request> = OnceLock::new();

/// The registration, if it has come.
pub fn registered() -> Option<&'static Request> {
    REGISTERED.get()
}

/// Remote-Computer itself, as the daemon names it: its template's, and
/// nobody's in particular.
pub fn own(registered: &Request) -> reference::Tool {
    reference::Tool { template: registered.template.clone(), owner: reference::Owner::Template }
}

/// What Remote-Computer asks of the daemon: its own record, for the agents
/// that have it and the address its API is exposed at; the roles and the
/// accounts, for the accounts that may use it; the accounts and the
/// agents that have it, for their tags; and to make requests of whom
/// `requests` reaches ([`asked`](crate::asked)).
fn permissions(requests: &[crate::arguments::Request]) -> Vec<Grant> {
    let mut grants = vec![
        Grant::Tools(tools::Permission::Over { actions: vec![tools::Over::Get], within: tools::Within::Itself }),
        Grant::Roles(roles::Permission::Over { actions: vec![roles::Over::List], within: Reach::Any }),
        Grant::Accounts(accounts::Permission::Over { actions: vec![accounts::Over::Get, accounts::Over::List], within: Reach::Any }),
        Grant::Agents(agents::Permission::Over { actions: vec![agents::Over::Get, agents::Over::List], within: agents::Within::Attached }),
    ];
    grants.extend(requests.iter().cloned().map(Grant::from));
    grants
}

/// A refusal, with its kind and why.
fn refused(kind: &str, error: &str) -> (StatusCode, Json<Value>) {
    (StatusCode::BAD_REQUEST, Json(json!({ "kind": kind, "error": error })))
}

/// `POST /register`: arguments that are not [`Arguments`] are `400`, as is
/// an owner that is not the template (Remote-Computer is one for its
/// template); a second registration is `409`. Otherwise `200`.
pub async fn register(Json(request): Json<Request>) -> Result<(StatusCode, Json<Response>), (StatusCode, Json<Value>)> {
    let arguments = serde_json::from_value::<Arguments>(request.arguments.clone()).map_err(|error| refused("arguments", &error.to_string()))?;
    let Which::Owner(key::Owner::Template) = request.which else {
        return Err(refused("owner", "Remote-Computer is its template's, and this registration says otherwise"));
    };
    if REGISTERED.set(request).is_err() {
        return Err((StatusCode::CONFLICT, Json(json!({ "kind": "registered", "error": "Remote-Computer is registered, and it never changes" }))));
    }
    Ok((StatusCode::OK, Json(Response { dependencies: Vec::new(), permissions: permissions(&arguments.requests) })))
}
