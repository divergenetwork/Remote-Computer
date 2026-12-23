//! `POST /register`: the registration, once, and what the tool asks of the
//! civilization.

use axum::Json;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::container_proxy::inside::register::response::Response;
use diverge_sdk::shared::permission::{Grant, tools};
use serde_json::{Value, json};

use crate::Arguments;

/// What the admin tool asks of the civilization: to find Remote-Computer among
/// the tools, and to call its API.
fn permissions() -> Vec<Grant> {
    vec![Grant::Tools(tools::Permission::Over { actions: vec![tools::Over::List, tools::Over::Api], within: tools::Within::Any })]
}

/// `POST /register`: arguments that are not [`Arguments`] are `400`, with
/// why; otherwise `200`. A tool declares no tools.
pub async fn register(Json(request): Json<Request>) -> Result<(StatusCode, Json<Response>), (StatusCode, Json<Value>)> {
    serde_json::from_value::<Arguments>(request.arguments.clone()).map_err(|error| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "arguments", "error": error.to_string() }))))?;
    Ok((StatusCode::OK, Json(Response { dependencies: Vec::new(), permissions: permissions() })))
}
