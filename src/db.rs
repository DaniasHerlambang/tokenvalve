use chrono::{Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderRoute {
    pub id: String,
    pub alias: String,          // e.g. "gpt-4o-mini" or "smart-default"
    pub provider: String,       // openai | groq | openrouter | gemini | ollama | custom | mock
    pub base_url: String,       // e.g. "https://api.openai.com/v1"
    pub upstream_model: String, // e.g. "gpt-4o-mini"
    pub api_key_env: String,    // env var name OR literal api key
    pub priority: i64,          // lower = tried first
    pub timeout_ms: i64,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRouteInput {
    pub alias: String,
    pub provider: String,
    pub base_url: String,
    pub upstream_model: String,
    #[serde(default)]
    pub api_key_env: String,
    #[serde(default = "default_prio")]
    pub priority: i64,
    #[serde(default = "default_timeout")]
    pub timeout_ms: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}
fn default_prio() -> i64 { 10 }
fn default_timeout() -> i64 { 30_000 }
fn default_true() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualKey {
    pub id: String,
    pub key_value: String,
    pub name: String,
    pub daily_budget_usd: f64,
    pub monthly_budget_usd: f64,
    pub rpm_limit: i64,
    pub enabled: bool,
    pub spent_today_usd: f64,
    pub spent_month_usd: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateKeyInput {
    pub name: String,
    #[serde(default = "default_daily")]
    pub daily_budget_usd: f64,
    #[serde(default = "default_monthly")]
    pub monthly_budget_usd: f64,
    #[serde(default = "default_rpm")]
    pub rpm_limit: i64,
}
fn default_daily() -> f64 { 5.0 }
fn default_monthly() -> f64 { 50.0 }
fn default_rpm() -> i64 { 60 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestLog {
    pub id: String,
    pub key_name: String,
    pub requested_model: String,
    pub provider_used: String,
    pub upstream_model: String,
    pub status_code: i64,
    pub cache_hit: bool,
    pub failover_used: bool,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cost_usd: f64,
    pub saved_usd: f64,
    pub latency_ms: i64,
    pub error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayStats {
    pub total_requests: i64,
    pub cache_hits: i64,
    pub cache_hit_rate_pct: f64,
    pub failovers: i64,
    pub total_prompt_tokens: i64,
    pub total_completion_tokens: i64,
    pub total_spend_usd: f64,
    pub total_saved_usd: f64,
    pub avg_latency_ms: f64,
    pub active_routes: i64,
    pub active_keys: i64,
}

impl Database {
    pub fn open(path: &str) -> Result<Self, rusqlite::Error> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            Connection::open(path)?
        };
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS routes (
                id TEXT PRIMARY KEY,
                alias TEXT NOT NULL,
                provider TEXT NOT NULL,
                base_url TEXT NOT NULL,
                upstream_model TEXT NOT NULL,
                api_key_env TEXT NOT NULL DEFAULT '',
                priority INTEGER NOT NULL DEFAULT 10,
                timeout_ms INTEGER NOT NULL DEFAULT 30000,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_routes_alias ON routes(alias, priority);

            CREATE TABLE IF NOT EXISTS virtual_keys (
                id TEXT PRIMARY KEY,
                key_value TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                daily_budget_usd REAL NOT NULL DEFAULT 5.0,
                monthly_budget_usd REAL NOT NULL DEFAULT 50.0,
                rpm_limit INTEGER NOT NULL DEFAULT 60,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS request_logs (
                id TEXT PRIMARY KEY,
                key_id TEXT NOT NULL DEFAULT 'anonymous',
                key_name TEXT NOT NULL DEFAULT 'anonymous',
                requested_model TEXT NOT NULL,
                provider_used TEXT NOT NULL,
                upstream_model TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                cache_hit INTEGER NOT NULL DEFAULT 0,
                failover_used INTEGER NOT NULL DEFAULT 0,
                prompt_tokens INTEGER NOT NULL DEFAULT 0,
                completion_tokens INTEGER NOT NULL DEFAULT 0,
                cost_usd REAL NOT NULL DEFAULT 0.0,
                saved_usd REAL NOT NULL DEFAULT 0.0,
                latency_ms INTEGER NOT NULL DEFAULT 0,
                error TEXT,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_logs_created ON request_logs(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_logs_key_created ON request_logs(key_id, created_at);

            CREATE TABLE IF NOT EXISTS response_cache (
                cache_key TEXT PRIMARY KEY,
                model TEXT NOT NULL,
                response_json TEXT NOT NULL,
                prompt_tokens INTEGER NOT NULL,
                completion_tokens INTEGER NOT NULL,
                original_cost_usd REAL NOT NULL,
                expires_at TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    pub fn seed_defaults_if_empty(&self) -> Result<(), rusqlite::Error> {
        let count: i64 = {
            let conn = self.conn.lock().unwrap();
            conn.query_row("SELECT COUNT(*) FROM routes", [], |r| r.get(0))?
        };
        if count == 0 {
            let _ = self.create_route(CreateRouteInput {
                alias: "gpt-4o-mini".into(),
                provider: "openai".into(),
                base_url: "https://api.openai.com/v1".into(),
                upstream_model: "gpt-4o-mini".into(),
                api_key_env: "OPENAI_API_KEY".into(),
                priority: 10,
                timeout_ms: 30_000,
                enabled: true,
            });
            let _ = self.create_route(CreateRouteInput {
                alias: "gpt-4o-mini".into(),
                provider: "openrouter".into(),
                base_url: "https://openrouter.ai/api/v1".into(),
                upstream_model: "openai/gpt-4o-mini".into(),
                api_key_env: "OPENROUTER_API_KEY".into(),
                priority: 20,
                timeout_ms: 30_000,
                enabled: true,
            });
            let _ = self.create_route(CreateRouteInput {
                alias: "local-demo".into(),
                provider: "mock".into(),
                base_url: "mock://local".into(),
                upstream_model: "tokenvalve-echo-v1".into(),
                api_key_env: "".into(),
                priority: 1,
                timeout_ms: 5_000,
                enabled: true,
            });
            let _ = self.create_key(CreateKeyInput {
                name: "Demo App Key".into(),
                daily_budget_usd: 10.0,
                monthly_budget_usd: 100.0,
                rpm_limit: 120,
            });
        }
        Ok(())
    }

    pub fn create_route(&self, input: CreateRouteInput) -> Result<ProviderRoute, rusqlite::Error> {
        let r = ProviderRoute {
            id: format!("rt_{}", &Uuid::new_v4().simple().to_string()[..12]),
            alias: input.alias.trim().to_string(),
            provider: input.provider.trim().to_ascii_lowercase(),
            base_url: input.base_url.trim().trim_end_matches('/').to_string(),
            upstream_model: input.upstream_model.trim().to_string(),
            api_key_env: input.api_key_env.trim().to_string(),
            priority: input.priority,
            timeout_ms: input.timeout_ms.clamp(1000, 120_000),
            enabled: input.enabled,
            created_at: Utc::now().to_rfc3339(),
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO routes (id, alias, provider, base_url, upstream_model, api_key_env, priority, timeout_ms, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                r.id, r.alias, r.provider, r.base_url, r.upstream_model, r.api_key_env,
                r.priority, r.timeout_ms, if r.enabled { 1 } else { 0 }, r.created_at
            ],
        )?;
        Ok(r)
    }

    pub fn list_routes(&self) -> Result<Vec<ProviderRoute>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, alias, provider, base_url, upstream_model, api_key_env, priority, timeout_ms, enabled, created_at
             FROM routes ORDER BY alias ASC, priority ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ProviderRoute {
                id: r.get(0)?,
                alias: r.get(1)?,
                provider: r.get(2)?,
                base_url: r.get(3)?,
                upstream_model: r.get(4)?,
                api_key_env: r.get(5)?,
                priority: r.get(6)?,
                timeout_ms: r.get(7)?,
                enabled: r.get::<_, i64>(8)? != 0,
                created_at: r.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub fn routes_for_alias(&self, alias: &str) -> Result<Vec<ProviderRoute>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, alias, provider, base_url, upstream_model, api_key_env, priority, timeout_ms, enabled, created_at
             FROM routes WHERE alias = ?1 AND enabled = 1 ORDER BY priority ASC",
        )?;
        let rows = stmt.query_map(params![alias], |r| {
            Ok(ProviderRoute {
                id: r.get(0)?,
                alias: r.get(1)?,
                provider: r.get(2)?,
                base_url: r.get(3)?,
                upstream_model: r.get(4)?,
                api_key_env: r.get(5)?,
                priority: r.get(6)?,
                timeout_ms: r.get(7)?,
                enabled: r.get::<_, i64>(8)? != 0,
                created_at: r.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub fn delete_route(&self, id: &str) -> Result<bool, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM routes WHERE id = ?1", params![id])? > 0)
    }

    pub fn create_key(&self, input: CreateKeyInput) -> Result<VirtualKey, rusqlite::Error> {
        let id = format!("key_{}", &Uuid::new_v4().simple().to_string()[..10]);
        let key_value = format!("tv_{}", &Uuid::new_v4().simple().to_string()[..24]);
        let created_at = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO virtual_keys (id, key_value, name, daily_budget_usd, monthly_budget_usd, rpm_limit, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)",
            params![id, key_value, input.name.trim(), input.daily_budget_usd.max(0.0), input.monthly_budget_usd.max(0.0), input.rpm_limit.max(1), created_at],
        )?;
        Ok(VirtualKey {
            id,
            key_value,
            name: input.name.trim().to_string(),
            daily_budget_usd: input.daily_budget_usd.max(0.0),
            monthly_budget_usd: input.monthly_budget_usd.max(0.0),
            rpm_limit: input.rpm_limit.max(1),
            enabled: true,
            spent_today_usd: 0.0,
            spent_month_usd: 0.0,
            created_at,
        })
    }

    pub fn list_keys(&self) -> Result<Vec<VirtualKey>, rusqlite::Error> {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let month = Utc::now().format("%Y-%m").to_string();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT k.id, k.key_value, k.name, k.daily_budget_usd, k.monthly_budget_usd, k.rpm_limit, k.enabled, k.created_at,
                    COALESCE((SELECT SUM(cost_usd) FROM request_logs l WHERE l.key_id = k.id AND substr(l.created_at,1,10) = ?1), 0.0),
                    COALESCE((SELECT SUM(cost_usd) FROM request_logs l WHERE l.key_id = k.id AND substr(l.created_at,1,7) = ?2), 0.0)
             FROM virtual_keys k ORDER BY k.created_at DESC",
        )?;
        let rows = stmt.query_map(params![today, month], |r| {
            Ok(VirtualKey {
                id: r.get(0)?,
                key_value: r.get(1)?,
                name: r.get(2)?,
                daily_budget_usd: r.get(3)?,
                monthly_budget_usd: r.get(4)?,
                rpm_limit: r.get(5)?,
                enabled: r.get::<_, i64>(6)? != 0,
                created_at: r.get(7)?,
                spent_today_usd: r.get(8)?,
                spent_month_usd: r.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub fn lookup_key(&self, key_value: &str) -> Result<Option<(VirtualKey, i64)>, rusqlite::Error> {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let month = Utc::now().format("%Y-%m").to_string();
        let one_min_ago = (Utc::now() - Duration::minutes(1)).to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT k.id, k.key_value, k.name, k.daily_budget_usd, k.monthly_budget_usd, k.rpm_limit, k.enabled, k.created_at,
                    COALESCE((SELECT SUM(cost_usd) FROM request_logs l WHERE l.key_id = k.id AND substr(l.created_at,1,10) = ?2), 0.0),
                    COALESCE((SELECT SUM(cost_usd) FROM request_logs l WHERE l.key_id = k.id AND substr(l.created_at,1,7) = ?3), 0.0),
                    (SELECT COUNT(*) FROM request_logs l WHERE l.key_id = k.id AND l.created_at >= ?4)
             FROM virtual_keys k WHERE k.key_value = ?1",
            params![key_value, today, month, one_min_ago],
            |r| {
                Ok((
                    VirtualKey {
                        id: r.get(0)?,
                        key_value: r.get(1)?,
                        name: r.get(2)?,
                        daily_budget_usd: r.get(3)?,
                        monthly_budget_usd: r.get(4)?,
                        rpm_limit: r.get(5)?,
                        enabled: r.get::<_, i64>(6)? != 0,
                        created_at: r.get(7)?,
                        spent_today_usd: r.get(8)?,
                        spent_month_usd: r.get(9)?,
                    },
                    r.get::<_, i64>(10)?,
                ))
            },
        )
        .optional()
    }

    pub fn delete_key(&self, id: &str) -> Result<bool, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM virtual_keys WHERE id = ?1", params![id])? > 0)
    }

    pub fn get_cache(&self, cache_key: &str) -> Result<Option<(String, i64, i64, f64)>, rusqlite::Error> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT response_json, prompt_tokens, completion_tokens, original_cost_usd
             FROM response_cache WHERE cache_key = ?1 AND expires_at > ?2",
            params![cache_key, now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
    }

    pub fn set_cache(
        &self,
        cache_key: &str,
        model: &str,
        response_json: &str,
        prompt_tokens: i64,
        completion_tokens: i64,
        original_cost_usd: f64,
        ttl_secs: i64,
    ) -> Result<(), rusqlite::Error> {
        let now = Utc::now();
        let expires = (now + Duration::seconds(ttl_secs.max(10))).to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO response_cache
             (cache_key, model, response_json, prompt_tokens, completion_tokens, original_cost_usd, expires_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![cache_key, model, response_json, prompt_tokens, completion_tokens, original_cost_usd, expires, now.to_rfc3339()],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn log_request(
        &self,
        key_id: &str,
        key_name: &str,
        requested_model: &str,
        provider_used: &str,
        upstream_model: &str,
        status_code: i64,
        cache_hit: bool,
        failover_used: bool,
        prompt_tokens: i64,
        completion_tokens: i64,
        cost_usd: f64,
        saved_usd: f64,
        latency_ms: i64,
        error: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        let id = format!("req_{}", &Uuid::new_v4().simple().to_string()[..14]);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO request_logs
             (id, key_id, key_name, requested_model, provider_used, upstream_model, status_code,
              cache_hit, failover_used, prompt_tokens, completion_tokens, cost_usd, saved_usd, latency_ms, error, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                id, key_id, key_name, requested_model, provider_used, upstream_model, status_code,
                if cache_hit { 1 } else { 0 },
                if failover_used { 1 } else { 0 },
                prompt_tokens, completion_tokens, cost_usd, saved_usd, latency_ms, error,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn recent_logs(&self, limit: usize) -> Result<Vec<RequestLog>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, key_name, requested_model, provider_used, upstream_model, status_code,
                    cache_hit, failover_used, prompt_tokens, completion_tokens, cost_usd, saved_usd, latency_ms, error, created_at
             FROM request_logs ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 200) as i64], |r| {
            Ok(RequestLog {
                id: r.get(0)?,
                key_name: r.get(1)?,
                requested_model: r.get(2)?,
                provider_used: r.get(3)?,
                upstream_model: r.get(4)?,
                status_code: r.get(5)?,
                cache_hit: r.get::<_, i64>(6)? != 0,
                failover_used: r.get::<_, i64>(7)? != 0,
                prompt_tokens: r.get(8)?,
                completion_tokens: r.get(9)?,
                cost_usd: r.get(10)?,
                saved_usd: r.get(11)?,
                latency_ms: r.get(12)?,
                error: r.get(13)?,
                created_at: r.get(14)?,
            })
        })?;
        rows.collect()
    }

    pub fn stats(&self) -> Result<GatewayStats, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let total_requests: i64 = conn.query_row("SELECT COUNT(*) FROM request_logs", [], |r| r.get(0))?;
        let cache_hits: i64 = conn.query_row("SELECT COUNT(*) FROM request_logs WHERE cache_hit = 1", [], |r| r.get(0))?;
        let failovers: i64 = conn.query_row("SELECT COUNT(*) FROM request_logs WHERE failover_used = 1", [], |r| r.get(0))?;
        let total_prompt_tokens: i64 = conn.query_row("SELECT COALESCE(SUM(prompt_tokens),0) FROM request_logs", [], |r| r.get(0))?;
        let total_completion_tokens: i64 = conn.query_row("SELECT COALESCE(SUM(completion_tokens),0) FROM request_logs", [], |r| r.get(0))?;
        let total_spend_usd: f64 = conn.query_row("SELECT COALESCE(SUM(cost_usd),0.0) FROM request_logs", [], |r| r.get(0))?;
        let total_saved_usd: f64 = conn.query_row("SELECT COALESCE(SUM(saved_usd),0.0) FROM request_logs", [], |r| r.get(0))?;
        let avg_latency_ms: f64 = conn.query_row("SELECT COALESCE(AVG(latency_ms),0.0) FROM request_logs", [], |r| r.get(0))?;
        let active_routes: i64 = conn.query_row("SELECT COUNT(*) FROM routes WHERE enabled = 1", [], |r| r.get(0))?;
        let active_keys: i64 = conn.query_row("SELECT COUNT(*) FROM virtual_keys WHERE enabled = 1", [], |r| r.get(0))?;

        let cache_hit_rate_pct = if total_requests == 0 {
            0.0
        } else {
            ((cache_hits as f64 / total_requests as f64) * 10000.0).round() / 100.0
        };

        Ok(GatewayStats {
            total_requests,
            cache_hits,
            cache_hit_rate_pct,
            failovers,
            total_prompt_tokens,
            total_completion_tokens,
            total_spend_usd: (total_spend_usd * 1_000_000.0).round() / 1_000_000.0,
            total_saved_usd: (total_saved_usd * 1_000_000.0).round() / 1_000_000.0,
            avg_latency_ms: (avg_latency_ms * 10.0).round() / 10.0,
            active_routes,
            active_keys,
        })
    }
}
