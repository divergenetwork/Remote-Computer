//! `POST /register`: the registration, once.

use axum::Json;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::{key, reference};
use diverge_sdk::shared::containers::request::Which;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::Arguments;

/// The registration, once it has come.
static REGISTERED: OnceCell<Request> = OnceCell::const_new();

/// The registration, if it has come.
pub fn registered() -> Option<&'static Request> {
    REGISTERED.get()
}

/// Remote-Computer itself, as the civilization names it: its template's, and
/// nobody's in particular.
pub fn own(registered: &Request) -> reference::Tool {
    reference::Tool { template: registered.template.clone(), owner: reference::Owner::Template }
}

/// A refusal, with its kind and why.
fn refused(kind: &str, error: &str) -> (StatusCode, Json<Value>) {
    (StatusCode::BAD_REQUEST, Json(json!({ "kind": kind, "error": error })))
}

/// `POST /register`: arguments that are not [`Arguments`] are `400`, as is
/// an owner that is not the template (Remote-Computer is one for its
/// template); a second registration is `409`. Otherwise `204`.
pub async fn register(Json(request): Json<Request>) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    serde_json::from_value::<Arguments>(request.arguments.clone()).map_err(|error| refused("arguments", &error.to_string()))?;
    let Which::Owner(key::Owner::Template) = request.which else {
        return Err(refused("owner", "Remote-Computer is its template's, and this registration says otherwise"));
    };
    if REGISTERED.set(request).is_err() {
        return Err((StatusCode::CONFLICT, Json(json!({ "kind": "registered", "error": "Remote-Computer is registered, and it never changes" }))));
    }
    Ok(StatusCode::NO_CONTENT)
}
