//! `POST /register`: the registration, once.

use std::sync::Arc;

use axum::Json;
use axum::extract::State as Shared;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use serde_json::{Value, json};

use crate::Arguments;
use crate::server::State;

/// `POST /register`: arguments that are not [`Arguments`] are `400`, with
/// why; a second registration is `409`. Otherwise `204`, and the
/// Remote-Computer they name is the one every call reaches.
pub async fn register(Shared(state): Shared<Arc<State>>, Json(request): Json<Request>) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    let Arguments { remote_computer } = serde_json::from_value::<Arguments>(request.arguments).map_err(|error| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "arguments", "error": error.to_string() }))))?;
    if !state.remote.register(remote_computer) {
        return Err((StatusCode::CONFLICT, Json(json!({ "kind": "registered", "error": "Remote-Computer-Admin is registered, and it never changes" }))));
    }
    Ok(StatusCode::NO_CONTENT)
}
