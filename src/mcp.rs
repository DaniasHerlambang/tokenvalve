use crate::db::{CreateKeyInput, Database};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROTOCOL_VERSION: &str = "2024-11-05";

pub fn tools_manifest() -> Value {
    json!([
        {
            "name": "tokenvalve_stats",
            "description": "Get live LLM gateway stats: total requests, cache hit rate, failovers, total spend USD, total saved USD, and average latency.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tokenvalve_list_routes",
            "description": "List all configured LLM model aliases, providers, fallback priorities, and base URLs.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tokenvalve_list_keys",
            "description": "List virtual API keys with their daily/monthly budget caps and current spend.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "tokenvalve_create_key",
            "description": "Issue a new TokenValve virtual API key with strict daily/monthly USD budget caps and RPM rate limits.",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "daily_budget_usd": { "type": "number", "default": 5.0 },
                    "monthly_budget_usd": { "type": "number", "default": 50.0 },
                    "rpm_limit": { "type": "integer", "default": 60 }
                }
            }
        },
        {
            "name": "tokenvalve_recent_logs",
            "description": "Inspect recent LLM proxy requests including provider used, cache hit, failover flag, tokens, cost, and latency.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "default": 20, "minimum": 1, "maximum": 100 }
                }
            }
        }
    ])
}

pub fn handle_rpc(db: &Database, req: Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    if method.starts_with("notifications/") {
        return None;
    }

    let resp = match method {
        "initialize" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "tokenvalve", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "tools": tools_manifest() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch(db, name, &args) {
                Ok(data) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&data).unwrap_or_default() }],
                        "isError": false
                    }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": e }],
                        "isError": true
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        }),
    };
    Some(resp)
}

fn dispatch(db: &Database, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "tokenvalve_stats" => db.stats().map(|s| json!(s)).map_err(|e| e.to_string()),
        "tokenvalve_list_routes" => db.list_routes().map(|r| json!({ "routes": r })).map_err(|e| e.to_string()),
        "tokenvalve_list_keys" => db.list_keys().map(|k| json!({ "keys": k })).map_err(|e| e.to_string()),
        "tokenvalve_create_key" => {
            let key_name = args.get("name").and_then(|v| v.as_str()).ok_or("Missing required argument: name")?;
            let input = CreateKeyInput {
                name: key_name.to_string(),
                daily_budget_usd: args.get("daily_budget_usd").and_then(|v| v.as_f64()).unwrap_or(5.0),
                monthly_budget_usd: args.get("monthly_budget_usd").and_then(|v| v.as_f64()).unwrap_or(50.0),
                rpm_limit: args.get("rpm_limit").and_then(|v| v.as_i64()).unwrap_or(60),
            };
            db.create_key(input).map(|k| json!(k)).map_err(|e| e.to_string())
        }
        "tokenvalve_recent_logs" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            db.recent_logs(limit).map(|l| json!({ "logs": l })).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unknown tool: {name}")),
    }
}

pub async fn run_stdio(db: Database) -> Result<(), Box<dyn std::error::Error>> {
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } });
                stdout.write_all(format!("{err}\n").as_bytes()).await?;
                stdout.flush().await?;
                continue;
            }
        };
        if let Some(resp) = handle_rpc(&db, parsed) {
            stdout.write_all(format!("{resp}\n").as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}
