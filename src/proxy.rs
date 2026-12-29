use crate::db::{Database, ProviderRoute};
use crate::pricing::calculate_cost_usd;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct ProxyEngine {
    pub db: Database,
    pub client: reqwest::Client,
    pub cache_ttl_secs: i64,
    pub require_key: bool,
}

impl ProxyEngine {
    pub fn new(db: Database, cache_ttl_secs: i64, require_key: bool) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!("TokenValve/", env!("CARGO_PKG_VERSION")))
            .pool_max_idle_per_host(64)
            .build()
            .expect("build reqwest client");
        Self {
            db,
            client,
            cache_ttl_secs,
            require_key,
        }
    }

    pub async fn handle_chat_completions(
        &self,
        headers: HeaderMap,
        mut body: Value,
    ) -> Response {
        let started = Instant::now();

        // 1. Virtual API Key validation + Hard Budget & RPM Guard
        let bearer = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(str::trim);

        let (key_id, key_name) = match bearer {
            Some(tok) if tok.starts_with("tv_") => match self.db.lookup_key(tok) {
                Ok(Some((vk, rpm_used))) => {
                    if !vk.enabled {
                        return error_json(StatusCode::UNAUTHORIZED, "Virtual API key is disabled");
                    }
                    if vk.daily_budget_usd > 0.0 && vk.spent_today_usd >= vk.daily_budget_usd {
                        return error_json(
                            StatusCode::PAYMENT_REQUIRED,
                            &format!(
                                "Daily budget cap exceeded (${:.4} / ${:.2})",
                                vk.spent_today_usd, vk.daily_budget_usd
                            ),
                        );
                    }
                    if vk.monthly_budget_usd > 0.0 && vk.spent_month_usd >= vk.monthly_budget_usd {
                        return error_json(
                            StatusCode::PAYMENT_REQUIRED,
                            &format!(
                                "Monthly budget cap exceeded (${:.4} / ${:.2})",
                                vk.spent_month_usd, vk.monthly_budget_usd
                            ),
                        );
                    }
                    if rpm_used >= vk.rpm_limit {
                        return error_json(
                            StatusCode::TOO_MANY_REQUESTS,
                            &format!("Rate limit exceeded ({} RPM)", vk.rpm_limit),
                        );
                    }
                    (vk.id, vk.name)
                }
                Ok(None) => return error_json(StatusCode::UNAUTHORIZED, "Unknown TokenValve virtual key"),
                Err(e) => return error_json(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            },
            _ => {
                if self.require_key {
                    return error_json(StatusCode::UNAUTHORIZED, "Missing TokenValve virtual key (Bearer tv_...)");
                }
                ("anonymous".to_string(), "anonymous".to_string())
            }
        };

        let requested_model = body
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("local-demo")
            .to_string();

        let is_stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
        let cache_header = headers
            .get("x-tokenvalve-cache")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("auto");
        let allow_cache = !is_stream
            && cache_header != "bypass"
            && (cache_header == "force"
                || body.get("temperature").and_then(|v| v.as_f64()).unwrap_or(0.0) <= 0.01);

        let cache_key = compute_cache_key(&requested_model, &body);

        // 2. Prompt Cache lookup (sub-ms, $0.00 cost)
        if allow_cache {
            if let Ok(Some((cached_json, pt, ct, orig_cost))) = self.db.get_cache(&cache_key) {
                let lat = started.elapsed().as_millis() as i64;
                let _ = self.db.log_request(
                    &key_id,
                    &key_name,
                    &requested_model,
                    "cache",
                    &requested_model,
                    200,
                    true,
                    false,
                    pt,
                    ct,
                    0.0,
                    orig_cost,
                    lat,
                    None,
                );
                if let Ok(val) = serde_json::from_str::<Value>(&cached_json) {
                    let mut resp = Json(val).into_response();
                    resp.headers_mut().insert("x-tokenvalve-cache", HeaderValue::from_static("HIT"));
                    resp.headers_mut().insert("x-tokenvalve-provider", HeaderValue::from_static("cache"));
                    return resp;
                }
            }
        }

        // 3. Resolve ordered routes (primary + fallbacks)
        let routes = match self.db.routes_for_alias(&requested_model) {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => {
                return error_json(
                    StatusCode::NOT_FOUND,
                    &format!("No active TokenValve route configured for model '{requested_model}'"),
                );
            }
            Err(e) => return error_json(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        };

        let mut last_err = String::from("All upstream routes failed");
        for (idx, route) in routes.iter().enumerate() {
            let failover_used = idx > 0;

            // Built-in deterministic mock provider for instant zero-key local testing & benchmarks
            if route.provider == "mock" {
                let resp_val = build_mock_completion(&requested_model, &route.upstream_model, &body);
                let pt = resp_val["usage"]["prompt_tokens"].as_i64().unwrap_or(12);
                let ct = resp_val["usage"]["completion_tokens"].as_i64().unwrap_or(18);
                let cost = calculate_cost_usd(&requested_model, pt, ct);
                let lat = started.elapsed().as_millis() as i64;

                if allow_cache {
                    if let Ok(s) = serde_json::to_string(&resp_val) {
                        let _ = self.db.set_cache(&cache_key, &requested_model, &s, pt, ct, cost, self.cache_ttl_secs);
                    }
                }
                let _ = self.db.log_request(
                    &key_id, &key_name, &requested_model, "mock", &route.upstream_model,
                    200, false, failover_used, pt, ct, cost, 0.0, lat, None,
                );
                let mut resp = Json(resp_val).into_response();
                resp.headers_mut().insert("x-tokenvalve-cache", HeaderValue::from_static("MISS"));
                resp.headers_mut().insert("x-tokenvalve-provider", HeaderValue::from_static("mock"));
                return resp;
            }

            let upstream_key = resolve_upstream_key(route);
            body["model"] = json!(route.upstream_model);
            let url = format!("{}/chat/completions", route.base_url);

            let mut req_builder = self
                .client
                .post(&url)
                .timeout(Duration::from_millis(route.timeout_ms as u64))
                .json(&body);

            if !upstream_key.is_empty() {
                req_builder = req_builder.bearer_auth(&upstream_key);
            }

            match req_builder.send().await {
                Ok(up_resp) => {
                    let status = up_resp.status();
                    if status.is_success() {
                        let text = up_resp.text().await.unwrap_or_default();
                        let val: Value = serde_json::from_str(&text)
                            .unwrap_or_else(|_| json!({ "raw": text }));
                        let pt = val["usage"]["prompt_tokens"].as_i64().unwrap_or(0);
                        let ct = val["usage"]["completion_tokens"].as_i64().unwrap_or(0);
                        let cost = calculate_cost_usd(&route.upstream_model, pt, ct);
                        let lat = started.elapsed().as_millis() as i64;

                        if allow_cache {
                            let _ = self.db.set_cache(&cache_key, &requested_model, &text, pt, ct, cost, self.cache_ttl_secs);
                        }
                        let _ = self.db.log_request(
                            &key_id, &key_name, &requested_model, &route.provider, &route.upstream_model,
                            status.as_u16() as i64, false, failover_used, pt, ct, cost, 0.0, lat, None,
                        );
                        let mut resp = Json(val).into_response();
                        resp.headers_mut().insert("x-tokenvalve-cache", HeaderValue::from_static("MISS"));
                        if let Ok(pv) = HeaderValue::from_str(&route.provider) {
                            resp.headers_mut().insert("x-tokenvalve-provider", pv);
                        }
                        if failover_used {
                            resp.headers_mut().insert("x-tokenvalve-failover", HeaderValue::from_static("true"));
                        }
                        return resp;
                    } else {
                        let status_u16 = status.as_u16();
                        let err_body = up_resp.text().await.unwrap_or_default();
                        last_err = format!("{} HTTP {}: {}", route.provider, status_u16, err_body.chars().take(200).collect::<String>());
                        // Failover on 429 or 5xx or missing auth for primary when fallback exists
                        let can_failover = status_u16 == 429 || status_u16 >= 500 || status_u16 == 401;
                        if !can_failover || idx + 1 >= routes.len() {
                            let lat = started.elapsed().as_millis() as i64;
                            let _ = self.db.log_request(
                                &key_id, &key_name, &requested_model, &route.provider, &route.upstream_model,
                                status_u16 as i64, false, failover_used, 0, 0, 0.0, 0.0, lat, Some(&last_err),
                            );
                            return error_json(StatusCode::BAD_GATEWAY, &last_err);
                        }
                    }
                }
                Err(e) => {
                    last_err = format!("{} connection error: {e}", route.provider);
                    if idx + 1 >= routes.len() {
                        let lat = started.elapsed().as_millis() as i64;
                        let _ = self.db.log_request(
                            &key_id, &key_name, &requested_model, &route.provider, &route.upstream_model,
                            502, false, failover_used, 0, 0, 0.0, 0.0, lat, Some(&last_err),
                        );
                        return error_json(StatusCode::BAD_GATEWAY, &last_err);
                    }
                }
            }
        }

        error_json(StatusCode::BAD_GATEWAY, &last_err)
    }
}

fn resolve_upstream_key(route: &ProviderRoute) -> String {
    if route.api_key_env.is_empty() {
        return String::new();
    }
    std::env::var(&route.api_key_env).unwrap_or_else(|_| route.api_key_env.clone())
}

pub fn compute_cache_key(model: &str, body: &Value) -> String {
    let mut h = Sha256::new();
    h.update(model.as_bytes());
    h.update(b"::");
    if let Some(msgs) = body.get("messages") {
        h.update(msgs.to_string().as_bytes());
    }
    hex::encode(h.finalize())
}

fn build_mock_completion(requested_model: &str, upstream_model: &str, body: &Value) -> Value {
    let last_msg = body
        .get("messages")
        .and_then(|m| m.as_array())
        .and_then(|a| a.last())
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("Hello from TokenValve!");
    let prompt_tokens = ((last_msg.len() + 3) / 4).max(8) as i64;
    let reply = format!(
        "[TokenValve Mock · {upstream_model}] Received your prompt ({} chars): \"{}\". Configure an OpenAI/Gemini/Claude/Ollama route in the dashboard to proxy live LLM traffic.",
        last_msg.len(),
        last_msg.chars().take(120).collect::<String>()
    );
    let completion_tokens = ((reply.len() + 3) / 4) as i64;
    json!({
        "id": format!("chatcmpl-tv-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
        "object": "chat.completion",
        "created": chrono::Utc::now().timestamp(),
        "model": requested_model,
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": reply },
            "finish_reason": "stop"
        }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens
        }
    })
}

fn error_json(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": msg,
                "type": "tokenvalve_error",
                "code": status.as_u16()
            }
        })),
    )
        .into_response()
}
