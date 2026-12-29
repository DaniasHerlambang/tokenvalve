use crate::db::{CreateKeyInput, CreateRouteInput};
use crate::mcp;
use crate::proxy::ProxyEngine;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use tower_http::cors::{Any, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;

const INDEX_HTML: &str = include_str!("../ui/index.html");

#[derive(Clone)]
pub struct AppState {
    pub engine: ProxyEngine,
    pub admin_key: Option<String>,
}

pub fn build_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/", get(ui_index))
        .route("/health", get(health))
        .route("/openapi.json", get(openapi_spec))
        // Drop-in OpenAI-compatible endpoints
        .route("/v1/models", get(list_openai_models))
        .route("/v1/chat/completions", post(chat_completions))
        // Admin & Telemetry API
        .route("/api/stats", get(get_stats))
        .route("/api/routes", get(list_routes).post(create_route))
        .route("/api/routes/{id}", delete(delete_route))
        .route("/api/keys", get(list_keys).post(create_key))
        .route("/api/keys/{id}", delete(delete_key))
        .route("/api/logs", get(list_logs))
        // Native MCP HTTP endpoint
        .route("/mcp", post(mcp_http))
        .layer(RequestBodyLimitLayer::new(16 * 1024 * 1024))
        .layer(cors)
        .with_state(state)
}

fn check_admin(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    let Some(expected) = state.admin_key.as_deref() else {
        return Ok(());
    };
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    let xkey = headers.get("x-admin-key").and_then(|v| v.to_str().ok());
    if bearer == Some(expected) || xkey == Some(expected) {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, Json(json!({ "error": "Invalid admin key" }))).into_response())
    }
}

async fn ui_index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    match state.engine.db.stats() {
        Ok(s) => (StatusCode::OK, Json(json!({ "status": "ok", "service": "tokenvalve", "version": env!("CARGO_PKG_VERSION"), "stats": s }))).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "status": "error", "error": e.to_string() }))).into_response(),
    }
}

async fn list_openai_models(State(state): State<AppState>) -> Response {
    match state.engine.db.list_routes() {
        Ok(routes) => {
            let aliases: BTreeSet<String> = routes.into_iter().filter(|r| r.enabled).map(|r| r.alias).collect();
            let data: Vec<Value> = aliases
                .into_iter()
                .map(|id| json!({ "id": id, "object": "model", "owned_by": "tokenvalve" }))
                .collect();
            Json(json!({ "object": "list", "data": data })).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    state.engine.handle_chat_completions(headers, body).await
}

async fn get_stats(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.stats() {
        Ok(s) => Json(s).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn list_routes(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.list_routes() {
        Ok(routes) => Json(json!({ "routes": routes })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn create_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CreateRouteInput>,
) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.create_route(input) {
        Ok(r) => (StatusCode::CREATED, Json(r)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_route(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.delete_route(&id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Route not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn list_keys(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.list_keys() {
        Ok(keys) => Json(json!({ "keys": keys })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn create_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CreateKeyInput>,
) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.create_key(input) {
        Ok(k) => (StatusCode::CREATED, Json(k)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_key(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.delete_key(&id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Key not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct LogQuery { limit: Option<usize> }

async fn list_logs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LogQuery>,
) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match state.engine.db.recent_logs(q.limit.unwrap_or(50)) {
        Ok(logs) => Json(json!({ "logs": logs })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn mcp_http(State(state): State<AppState>, headers: HeaderMap, Json(payload): Json<Value>) -> Response {
    if let Err(r) = check_admin(&state, &headers) { return r; }
    match mcp::handle_rpc(&state.engine.db, payload) {
        Some(resp) => Json(resp).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn openapi_spec() -> Json<Value> {
    Json(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "TokenValve LLM Gateway API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Drop-in OpenAI-compatible Rust LLM proxy with auto-failover, prompt cache, virtual keys, hard budget caps, and native MCP."
        },
        "paths": {
            "/v1/models": { "get": { "summary": "OpenAI-compatible models list" } },
            "/v1/chat/completions": { "post": { "summary": "OpenAI-compatible chat completions with caching, failover & budget caps" } },
            "/api/stats": { "get": { "summary": "Live cost, cache, failover & token telemetry" } },
            "/api/routes": { "get": { "summary": "List provider routes" }, "post": { "summary": "Create provider route" } },
            "/api/keys": { "get": { "summary": "List virtual API keys & spend" }, "post": { "summary": "Issue virtual API key with budget cap" } },
            "/api/logs": { "get": { "summary": "Recent request telemetry logs" } },
            "/mcp": { "post": { "summary": "Native MCP JSON-RPC 2.0 endpoint" } }
        }
    }))
}
