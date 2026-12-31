//! AI 用量计量、上下文构成拆分、多币种微单位预算守卫与浪费告警模块。
//!
//! 严格红线：
//! - 金额统一使用整数微单位（`i64`，`1e-6` USD/CNY）——无浮点漂移、无 BRL 硬编码、无静态汇率；
//! - 无默认 Ollama 计费行，未定价模型诚实标记 `cost_status = "unavailable"`、`cost_micro = None`；
//! - 绝不落盘原始 prompt/聊天文本（仅记录 token 计数、整型上下文构成字节/字符数与受众哈希）。

use crate::error::{Result, WeSlackError};
use chrono::{Local, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DailyTokenStatus {
    pub today_tokens_used: u64,
    pub daily_token_limit: Option<u64>,
    pub usage_ratio: f64,
    pub warning_level: String,
    pub cloud_blocked: bool,
    pub date_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CloudBudgetGate {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
    pub daily_status: DailyTokenStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiUsageInput {
    pub execution_id: String,
    pub provider: String,
    pub model: String,
    pub billing_mode: String,
    pub currency: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub explicit_cost_micro: Option<i64>,
    pub rounds_count: i64,
    pub context_breakdown: Value,
    pub session_scope_hash: String,
    pub created_at_ts: i64,
}

fn validate_currency(raw: &str) -> Result<String> {
    let up = raw.trim().to_ascii_uppercase();
    if matches!(up.as_str(), "USD" | "CNY") {
        Ok(up)
    } else {
        Err(WeSlackError::InvalidInput(format!(
            "不支持的计费币种「{raw}」，仅允许 USD 或 CNY"
        )))
    }
}

fn sanitize_scope_hash(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let looks_hex_hash =
        (16..=64).contains(&trimmed.len()) && trimmed.chars().all(|c| c.is_ascii_hexdigit());
    if looks_hex_hash {
        return trimmed.to_ascii_lowercase();
    }
    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    let d = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

fn sanitize_context_breakdown(val: &Value) -> String {
    let mut clean = serde_json::Map::new();
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            let key = k.trim();
            if key.is_empty() || key.len() > 64 {
                continue;
            }
            if let Some(n) = v.as_i64() {
                if n >= 0 {
                    clean.insert(key.to_string(), json!(n));
                }
            } else if let Some(n) = v.as_u64() {
                clean.insert(key.to_string(), json!(n.min(i64::MAX as u64) as i64));
            }
        }
    }
    Value::Object(clean).to_string()
}

/// 初始化 AI 计量表、价格表与预算表（无默认 Ollama 或静态假价格行）。
pub fn init_metering_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_usage_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            execution_id TEXT UNIQUE,
            provider TEXT NOT NULL DEFAULT '',
            model TEXT NOT NULL DEFAULT '',
            billing_mode TEXT NOT NULL DEFAULT 'api_key',
            currency TEXT NOT NULL DEFAULT 'USD',
            input_tokens INTEGER NOT NULL DEFAULT 0,
            output_tokens INTEGER NOT NULL DEFAULT 0,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0,
            cache_write_tokens INTEGER NOT NULL DEFAULT 0,
            reasoning_tokens INTEGER NOT NULL DEFAULT 0,
            cost_micro INTEGER,
            cost_status TEXT NOT NULL DEFAULT 'unavailable',
            rounds_count INTEGER NOT NULL DEFAULT 1,
            context_breakdown_json TEXT NOT NULL DEFAULT '{}',
            session_scope_hash TEXT NOT NULL DEFAULT '',
            created_at_ts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_ai_usage_created_ts
            ON ai_usage_events(created_at_ts DESC);
        CREATE INDEX IF NOT EXISTS idx_ai_usage_provider_model
            ON ai_usage_events(provider, model);

        CREATE TABLE IF NOT EXISTS ai_price_table (
            provider TEXT NOT NULL,
            model_pattern TEXT NOT NULL,
            currency TEXT NOT NULL,
            input_per_mtok_micro INTEGER NOT NULL,
            output_per_mtok_micro INTEGER NOT NULL,
            cache_read_per_mtok_micro INTEGER NOT NULL DEFAULT 0,
            cache_write_per_mtok_micro INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(provider, model_pattern)
        );

        CREATE TABLE IF NOT EXISTS ai_budgets (
            scope_type TEXT PRIMARY KEY,
            limit_micro INTEGER NOT NULL,
            currency TEXT NOT NULL,
            period TEXT NOT NULL,
            enforce_block INTEGER NOT NULL DEFAULT 0,
            updated_at_ts INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS ai_token_limits (
            scope TEXT PRIMARY KEY,
            daily_token_limit INTEGER,
            updated_at_ts INTEGER NOT NULL DEFAULT 0
        );",
    )?;
    Ok(())
}

/// 按本地自然日计算当日 `[start_ts, end_ts]` 边界与 `YYYY-MM-DD` 键。
pub fn local_day_bounds_ts(now_ts: i64) -> (i64, i64, String) {
    let dt = Local
        .timestamp_opt(now_ts, 0)
        .single()
        .unwrap_or_else(|| {
            let utc = chrono::DateTime::from_timestamp(now_ts, 0)
                .unwrap_or(chrono::DateTime::UNIX_EPOCH);
            utc.with_timezone(&Local)
        });
    let date = dt.date_naive();
    let date_key = date.format("%Y-%m-%d").to_string();
    let start_ts = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|d| d.timestamp())
        .unwrap_or(now_ts - (now_ts.rem_euclid(86_400)));
    let end_ts = start_ts + 86_400 - 1;
    (start_ts, end_ts, date_key)
}

/// 持久化每日 Token 硬上限（`None` 或 `Some(0)` 表示不限制）。
pub fn set_daily_token_limit(
    conn: &Connection,
    daily_token_limit: Option<u64>,
    now_ts: i64,
) -> Result<()> {
    init_metering_schema(conn)?;
    let normalized: Option<i64> = daily_token_limit
        .filter(|&v| v > 0)
        .map(|v| v.min(i64::MAX as u64) as i64);
    conn.execute(
        "INSERT INTO ai_token_limits(scope, daily_token_limit, updated_at_ts)
         VALUES ('global', ?1, ?2)
         ON CONFLICT(scope) DO UPDATE SET
            daily_token_limit = excluded.daily_token_limit,
            updated_at_ts = excluded.updated_at_ts",
        params![normalized, now_ts],
    )?;
    Ok(())
}

/// 读取当前全局每日 Token 硬上限。
pub fn get_daily_token_limit(conn: &Connection) -> Result<Option<u64>> {
    init_metering_schema(conn)?;
    let val: Option<Option<i64>> = conn
        .query_row(
            "SELECT daily_token_limit FROM ai_token_limits WHERE scope = 'global'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.flatten().filter(|&v| v > 0).map(|v| v as u64))
}

/// 统计本地自然日内云端/计费模型已消耗的总 Token（不含 `local_free` 本地零外泄免费调用）。
pub fn query_today_tokens_used(conn: &Connection, now_ts: i64) -> Result<u64> {
    init_metering_schema(conn)?;
    let (day_start, day_end, _) = local_day_bounds_ts(now_ts);
    let used: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)
             FROM ai_usage_events
             WHERE billing_mode != 'local_free'
               AND created_at_ts >= ?1 AND created_at_ts <= ?2",
            params![day_start, day_end],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    Ok(used.max(0) as u64)
}

/// 聚合当日 Token 消耗、限额占比与三级预警状态（`normal` / `amber_80` / `blocked_100`）。
pub fn get_daily_token_status(conn: &Connection, now_ts: i64) -> Result<DailyTokenStatus> {
    let (_, _, date_key) = local_day_bounds_ts(now_ts);
    let today_tokens_used = query_today_tokens_used(conn, now_ts)?;
    let daily_token_limit = get_daily_token_limit(conn)?;
    let (usage_ratio, warning_level, cloud_blocked) = match daily_token_limit {
        Some(limit) if limit > 0 => {
            let ratio = today_tokens_used as f64 / limit as f64;
            if today_tokens_used >= limit {
                (ratio, "blocked_100".to_string(), true)
            } else if (today_tokens_used as u128).saturating_mul(100)
                >= (limit as u128).saturating_mul(80)
            {
                (ratio, "amber_80".to_string(), false)
            } else {
                (ratio, "normal".to_string(), false)
            }
        }
        _ => (0.0, "normal".to_string(), false),
    };
    Ok(DailyTokenStatus {
        today_tokens_used,
        daily_token_limit,
        usage_ratio,
        warning_level,
        cloud_blocked,
        date_key,
    })
}

/// 写入或更新模型单价表（整数微单位/百万 token，仅 USD/CNY）。
#[allow(clippy::too_many_arguments)]
pub fn upsert_ai_price(
    conn: &Connection,
    provider: &str,
    model_pattern: &str,
    currency: &str,
    input_per_mtok_micro: i64,
    output_per_mtok_micro: i64,
    cache_read_per_mtok_micro: i64,
    cache_write_per_mtok_micro: i64,
) -> Result<()> {
    init_metering_schema(conn)?;
    let prov = provider.trim().to_ascii_lowercase();
    let pat = model_pattern.trim().to_ascii_lowercase();
    if prov.is_empty() || pat.is_empty() {
        return Err(WeSlackError::InvalidInput("provider 与 model_pattern 不能为空".to_string()));
    }
    let cur = validate_currency(currency)?;
    if input_per_mtok_micro < 0
        || output_per_mtok_micro < 0
        || cache_read_per_mtok_micro < 0
        || cache_write_per_mtok_micro < 0
    {
        return Err(WeSlackError::InvalidInput("模型单价不能为负数".to_string()));
    }
    conn.execute(
        "INSERT INTO ai_price_table(
            provider, model_pattern, currency,
            input_per_mtok_micro, output_per_mtok_micro,
            cache_read_per_mtok_micro, cache_write_per_mtok_micro
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(provider, model_pattern) DO UPDATE SET
            currency = excluded.currency,
            input_per_mtok_micro = excluded.input_per_mtok_micro,
            output_per_mtok_micro = excluded.output_per_mtok_micro,
            cache_read_per_mtok_micro = excluded.cache_read_per_mtok_micro,
            cache_write_per_mtok_micro = excluded.cache_write_per_mtok_micro",
        params![
            prov,
            pat,
            cur,
            input_per_mtok_micro,
            output_per_mtok_micro,
            cache_read_per_mtok_micro,
            cache_write_per_mtok_micro
        ],
    )?;
    Ok(())
}

/// 写入或更新 AI 预算阈值（整数微单位，仅 USD/CNY）。
pub fn save_ai_budget(
    conn: &Connection,
    scope_type: &str,
    limit_micro: i64,
    currency: &str,
    period: &str,
    enforce_block: bool,
    now_ts: i64,
) -> Result<()> {
    init_metering_schema(conn)?;
    let scope = scope_type.trim().to_ascii_lowercase();
    if scope.is_empty() {
        return Err(WeSlackError::InvalidInput("scope_type 不能为空".to_string()));
    }
    let cur = validate_currency(currency)?;
    if limit_micro <= 0 {
        return Err(WeSlackError::InvalidInput("预算上限必须大于 0".to_string()));
    }
    let per = match period.trim().to_ascii_lowercase().as_str() {
        "day" | "daily" => "daily",
        "week" | "weekly" => "weekly",
        "month" | "monthly" => "monthly",
        other => {
            return Err(WeSlackError::InvalidInput(format!(
                "不支持的预算周期「{other}」，仅允许 daily / weekly / monthly"
            )))
        }
    };
    conn.execute(
        "INSERT INTO ai_budgets(scope_type, limit_micro, currency, period, enforce_block, updated_at_ts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(scope_type) DO UPDATE SET
            limit_micro = excluded.limit_micro,
            currency = excluded.currency,
            period = excluded.period,
            enforce_block = excluded.enforce_block,
            updated_at_ts = excluded.updated_at_ts",
        params![scope, limit_micro, cur, per, i32::from(enforce_block), now_ts],
    )?;
    Ok(())
}

fn match_price_row(
    conn: &Connection,
    provider: &str,
    model: &str,
) -> Result<Option<(String, i64, i64, i64, i64)>> {
    let prov = provider.trim().to_ascii_lowercase();
    let model_l = model.trim().to_ascii_lowercase();
    let mut stmt = conn.prepare(
        "SELECT model_pattern, currency,
                input_per_mtok_micro, output_per_mtok_micro,
                cache_read_per_mtok_micro, cache_write_per_mtok_micro
         FROM ai_price_table
         WHERE provider = ?1",
    )?;
    let rows = stmt.query_map(params![prov], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })?;
    let mut best: Option<(usize, (String, i64, i64, i64, i64))> = None;
    for row in rows {
        let (pat, cur, inp, outp, cr, cw) = row?;
        let pat_l = pat.trim().to_ascii_lowercase();
        let matched = if let Some(prefix) = pat_l.strip_suffix('*') {
            model_l.starts_with(prefix)
        } else {
            model_l == pat_l
        };
        if matched {
            let score = pat_l.len();
            if best.as_ref().map(|(b, _)| score > *b).unwrap_or(true) {
                best = Some((score, (cur, inp, outp, cr, cw)));
            }
        }
    }
    Ok(best.map(|(_, data)| data))
}

fn compute_cost_micro_i64(
    provider: &str,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    in_rate: i64,
    out_rate: i64,
    cr_rate: i64,
    cw_rate: i64,
) -> i64 {
    let prov = provider.trim().to_ascii_lowercase();
    let anthropic_separate = prov.contains("anthropic") || prov.contains("claude");
    let billable_input = if anthropic_separate {
        input_tokens.max(0) as i128
    } else {
        // OpenAI / DeepSeek / Gemini 的 prompt_tokens 通常已含 cached_tokens，扣除以免重复计费
        input_tokens.saturating_sub(cache_read_tokens).max(0) as i128
    };
    let total_numerator = billable_input * (in_rate.max(0) as i128)
        + (output_tokens.max(0) as i128) * (out_rate.max(0) as i128)
        + (cache_read_tokens.max(0) as i128) * (cr_rate.max(0) as i128)
        + (cache_write_tokens.max(0) as i128) * (cw_rate.max(0) as i128);
    let micros = total_numerator / 1_000_000i128;
    micros.clamp(0, i64::MAX as i128) as i64
}

/// 幂等记录一条 AI 用量事件（按 `execution_id` 去重，未定价模型标记 `unavailable` 且 `cost_micro = None`）。
pub fn record_ai_usage(conn: &Connection, input: &AiUsageInput) -> Result<bool> {
    init_metering_schema(conn)?;
    let exec_id = input.execution_id.trim();
    if exec_id.is_empty() {
        return Err(WeSlackError::InvalidInput("execution_id 不能为空".to_string()));
    }
    let provider = input.provider.trim().to_ascii_lowercase();
    let model = input.model.trim().to_string();
    let billing_mode = if input.billing_mode.trim().is_empty() {
        "api_key".to_string()
    } else {
        input.billing_mode.trim().to_ascii_lowercase()
    };

    let (currency, cost_micro, cost_status) = if let Some(explicit) = input.explicit_cost_micro {
        if explicit >= 0 {
            let cur = if input.currency.trim().is_empty() {
                "USD".to_string()
            } else {
                validate_currency(&input.currency)?
            };
            (cur, Some(explicit), "measured".to_string())
        } else {
            return Err(WeSlackError::InvalidInput("explicit_cost_micro 不能为负数".to_string()));
        }
    } else if let Some((matched_cur, in_r, out_r, cr_r, cw_r)) =
        match_price_row(conn, &provider, &model)?
    {
        let est = compute_cost_micro_i64(
            &provider,
            input.input_tokens,
            input.output_tokens,
            input.cache_read_tokens,
            input.cache_write_tokens,
            in_r,
            out_r,
            cr_r,
            cw_r,
        );
        (matched_cur, Some(est), "estimated".to_string())
    } else {
        let cur = if input.currency.trim().is_empty() {
            "USD".to_string()
        } else {
            validate_currency(&input.currency)?
        };
        (cur, None, "unavailable".to_string())
    };

    let breakdown_json = sanitize_context_breakdown(&input.context_breakdown);
    let scope_hash = sanitize_scope_hash(&input.session_scope_hash);
    let changed = conn.execute(
        "INSERT OR IGNORE INTO ai_usage_events(
            execution_id, provider, model, billing_mode, currency,
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
            reasoning_tokens, cost_micro, cost_status, rounds_count,
            context_breakdown_json, session_scope_hash, created_at_ts
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            exec_id,
            provider,
            model,
            billing_mode,
            currency,
            input.input_tokens.max(0),
            input.output_tokens.max(0),
            input.cache_read_tokens.max(0),
            input.cache_write_tokens.max(0),
            input.reasoning_tokens.max(0),
            cost_micro,
            cost_status,
            input.rounds_count.max(1),
            breakdown_json,
            scope_hash,
            input.created_at_ts
        ],
    )?;
    Ok(changed > 0)
}

/// 预检 AI 预算与每日 Token 硬上限：超额时返回 `Ok(false)` 触发硬熔断并自动降级 Tier 1/0 本地逻辑。
/// 严守多币种红线（绝不引入静态汇率换算）：USD 预算累加 `estimated_usd`，CNY 预算按已入账真实微单位判断。
pub fn check_budget_allowed(conn: &Connection, estimated_usd: f64) -> Result<bool> {
    let now_ts = chrono::Utc::now().timestamp();
    check_budget_allowed_at(conn, estimated_usd, now_ts)
}

/// 指定时间戳的预算与每日 Token 硬熔断综合闸门，返回详细降级信号供上层决策与测试校验。
pub fn check_cloud_budget_gate(
    conn: &Connection,
    estimated_usd: f64,
    now_ts: i64,
) -> Result<CloudBudgetGate> {
    init_metering_schema(conn)?;
    let daily_status = get_daily_token_status(conn, now_ts)?;
    if daily_status.cloud_blocked {
        return Ok(CloudBudgetGate {
            allowed: false,
            degraded_reason: Some(format!(
                "今日已用 {} / {} token，已触达每日上限并自动切换为本地模式",
                daily_status.today_tokens_used,
                daily_status.daily_token_limit.unwrap_or(0)
            )),
            daily_status,
        });
    }

    let mut stmt = conn.prepare(
        "SELECT limit_micro, currency, period
         FROM ai_budgets
         WHERE enforce_block = 1",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut active_blocks = Vec::new();
    for row in rows {
        active_blocks.push(row?);
    }
    if active_blocks.is_empty() {
        return Ok(CloudBudgetGate {
            allowed: true,
            degraded_reason: None,
            daily_status,
        });
    }

    let est_usd_clamped = if estimated_usd.is_finite() && estimated_usd > 0.0 {
        estimated_usd
    } else {
        0.0
    };
    let est_micro_usd = (est_usd_clamped * 1_000_000.0).round().clamp(0.0, i64::MAX as f64) as i64;

    for (limit_micro, cur, period) in active_blocks {
        if limit_micro <= 0 {
            continue;
        }
        let pstart = period_start_ts(&period, now_ts);
        let spent: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(cost_micro), 0)
                 FROM ai_usage_events
                 WHERE currency = ?1 AND cost_micro IS NOT NULL
                   AND created_at_ts >= ?2 AND created_at_ts <= ?3",
                params![cur, pstart, now_ts],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if spent >= limit_micro {
            return Ok(CloudBudgetGate {
                allowed: false,
                degraded_reason: Some(format!("已达 {cur} 预算上限，已自动切换为本地模式")),
                daily_status,
            });
        }
        if cur.eq_ignore_ascii_case("USD") && spent.saturating_add(est_micro_usd) > limit_micro {
            return Ok(CloudBudgetGate {
                allowed: false,
                degraded_reason: Some("预计超出 USD 预算上限，已自动切换为本地模式".to_string()),
                daily_status,
            });
        }
    }
    Ok(CloudBudgetGate {
        allowed: true,
        degraded_reason: None,
        daily_status,
    })
}

pub fn check_budget_allowed_at(conn: &Connection, estimated_usd: f64, now_ts: i64) -> Result<bool> {
    Ok(check_cloud_budget_gate(conn, estimated_usd, now_ts)?.allowed)
}

fn period_start_ts(period: &str, now_ts: i64) -> i64 {
    match period {
        "daily" => now_ts - 86_400,
        "weekly" => now_ts - 7 * 86_400,
        _ => now_ts - 30 * 86_400,
    }
}

fn is_expensive_model(model: &str, cost_micro: Option<i64>) -> bool {
    if cost_micro.unwrap_or(0) >= 50_000 {
        return true;
    }
    let m = model.to_ascii_lowercase();
    ["opus", "reasoner", "o1", "o3", "gpt-4o", "claude-3-7", "pro"]
        .iter()
        .any(|k| m.contains(k))
}

/// 汇总 AI token/费用用量、平均上下文构成、预算状态（50/80/100%）与 6 条确定性浪费告警。
pub fn get_ai_usage_summary(conn: &Connection, days: i64, now_ts: i64) -> Result<Value> {
    init_metering_schema(conn)?;
    let window_days = days.clamp(1, 365);
    let since_ts = now_ts - window_days * 86_400;

    let mut stmt = conn.prepare(
        "SELECT provider, model, currency,
                input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                reasoning_tokens, cost_micro, cost_status, rounds_count,
                context_breakdown_json, created_at_ts
         FROM ai_usage_events
         WHERE created_at_ts >= ?1 AND created_at_ts <= ?2
         ORDER BY created_at_ts DESC",
    )?;
    let rows = stmt.query_map(params![since_ts, now_ts], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, Option<i64>>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, i64>(10)?,
            r.get::<_, String>(11)?,
            r.get::<_, i64>(12)?,
        ))
    })?;

    let mut event_count = 0i64;
    let mut sum_in = 0i64;
    let mut sum_out = 0i64;
    let mut sum_cr = 0i64;
    let mut sum_cw = 0i64;
    let mut sum_reason = 0i64;
    let mut unpriced_events = 0i64;
    let mut cost_by_currency: BTreeMap<String, i64> = BTreeMap::new();
    let mut by_pm: BTreeMap<(String, String, String), (i64, i64, i64, i64, i64)> = BTreeMap::new();
    let mut ctx_sums: BTreeMap<String, (i64, i64)> = BTreeMap::new();

    let mut huge_ctx_count = 0i64;
    let mut retry_count = 0i64;
    let mut expensive_short_count = 0i64;
    let mut costly_investigation_count = 0i64;

    for row in rows {
        let (prov, model, cur, inp, outp, cr, cw, reas, cost_opt, cost_status, rounds, ctx_json, _ts) =
            row?;
        event_count += 1;
        sum_in += inp;
        sum_out += outp;
        sum_cr += cr;
        sum_cw += cw;
        sum_reason += reas;
        if cost_status == "unavailable" || cost_opt.is_none() {
            unpriced_events += 1;
        } else if let Some(c) = cost_opt {
            *cost_by_currency.entry(cur.clone()).or_insert(0) += c;
        }
        let entry = by_pm
            .entry((prov.clone(), model.clone(), cur))
            .or_insert((0, 0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += inp;
        entry.2 += outp;
        entry.3 += cost_opt.unwrap_or(0);
        if cost_opt.is_none() {
            entry.4 += 1;
        }

        if let Ok(val) = serde_json::from_str::<Value>(&ctx_json) {
            if let Some(obj) = val.as_object() {
                for (k, v) in obj {
                    if let Some(n) = v.as_i64() {
                        let slot = ctx_sums.entry(k.clone()).or_insert((0, 0));
                        slot.0 += n;
                        slot.1 += 1;
                    }
                }
            }
        }

        if inp >= 8_000 {
            huge_ctx_count += 1;
        }
        if rounds >= 2 {
            retry_count += 1;
        }
        if rounds >= 4 {
            costly_investigation_count += 1;
        }
        if is_expensive_model(&model, cost_opt) && outp > 0 && outp <= 150 && inp >= 1_000 {
            expensive_short_count += 1;
        }
    }

    let mut by_provider_model: Vec<Value> = by_pm
        .into_iter()
        .map(|((prov, model, cur), (cnt, inp, outp, cost_sum, unpriced))| {
            json!({
                "provider": prov,
                "model": model,
                "currency": cur,
                "events": cnt,
                "input_tokens": inp,
                "output_tokens": outp,
                "total_tokens": inp + outp,
                "cost_micro": if unpriced == cnt { Value::Null } else { json!(cost_sum) },
                "unpriced_events": unpriced
            })
        })
        .collect();
    by_provider_model.sort_by(|a, b| {
        let ta = a.get("total_tokens").and_then(Value::as_i64).unwrap_or(0);
        let tb = b.get("total_tokens").and_then(Value::as_i64).unwrap_or(0);
        tb.cmp(&ta)
    });

    let mut ctx_avg = serde_json::Map::new();
    for (k, (sum, cnt)) in ctx_sums {
        if cnt > 0 {
            ctx_avg.insert(k, json!(sum / cnt));
        }
    }

    // 预算利用率评估（50 / 80 / 100%）
    let mut budgets_out = Vec::new();
    let mut bstmt = conn.prepare(
        "SELECT scope_type, limit_micro, currency, period, enforce_block
         FROM ai_budgets
         ORDER BY scope_type ASC",
    )?;
    let brows = bstmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)? != 0,
        ))
    })?;
    for row in brows {
        let (scope, limit_micro, cur, period, enforce_block) = row?;
        let pstart = period_start_ts(&period, now_ts);
        let spent: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(cost_micro), 0)
                 FROM ai_usage_events
                 WHERE currency = ?1 AND cost_micro IS NOT NULL
                   AND created_at_ts >= ?2 AND created_at_ts <= ?3",
                params![cur, pstart, now_ts],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let util_pct = if limit_micro > 0 {
            ((spent as f64 / limit_micro as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        let status = if util_pct >= 100.0 {
            "exceeded_100"
        } else if util_pct >= 80.0 {
            "warning_80"
        } else if util_pct >= 50.0 {
            "notice_50"
        } else {
            "ok"
        };
        budgets_out.push(json!({
            "scope_type": scope,
            "currency": cur,
            "period": period,
            "limit_micro": limit_micro,
            "spent_micro": spent,
            "utilization_pct": util_pct,
            "status": status,
            "enforce_block": enforce_block
        }));
    }

    // 6 条确定性浪费告警规则
    let mut waste_alerts: Vec<Value> = Vec::new();
    if huge_ctx_count > 0 {
        waste_alerts.push(json!({
            "rule": "huge_context",
            "severity": "medium",
            "count": huge_ctx_count,
            "message": format!("检测到 {huge_ctx_count} 次超大上下文调用（input_tokens ≥ 8,000）")
        }));
    }
    if retry_count > 0 {
        waste_alerts.push(json!({
            "rule": "retries",
            "severity": "low",
            "count": retry_count,
            "message": format!("检测到 {retry_count} 次多轮/重试调用（rounds_count ≥ 2）")
        }));
    }
    if expensive_short_count > 0 {
        waste_alerts.push(json!({
            "rule": "expensive_model_short_task",
            "severity": "medium",
            "count": expensive_short_count,
            "message": format!("检测到 {expensive_short_count} 次高价模型处理短输出任务")
        }));
    }
    if costly_investigation_count > 0 {
        waste_alerts.push(json!({
            "rule": "costly_investigation",
            "severity": "high",
            "count": costly_investigation_count,
            "message": format!("检测到 {costly_investigation_count} 次高轮次取证调用（rounds_count ≥ 4）")
        }));
    }
    if unpriced_events > 0 {
        waste_alerts.push(json!({
            "rule": "unpriced_models",
            "severity": "info",
            "count": unpriced_events,
            "message": format!("有 {unpriced_events} 次调用未配置单价，费用诚实标记为 unavailable")
        }));
    }

    // 规则 6：近 24 小时 token 用量相对前 7 天日均飙升 > 1.5x
    let day_ago = now_ts - 86_400;
    let eight_days_ago = now_ts - 8 * 86_400;
    let last_24h_tokens: i64 = conn.query_row(
        "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)
         FROM ai_usage_events
         WHERE created_at_ts >= ?1 AND created_at_ts <= ?2",
        params![day_ago, now_ts],
        |r| r.get(0),
    )?;
    let prior_7d_tokens: i64 = conn.query_row(
        "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)
         FROM ai_usage_events
         WHERE created_at_ts >= ?1 AND created_at_ts < ?2",
        params![eight_days_ago, day_ago],
        |r| r.get(0),
    )?;
    let prior_daily_avg = prior_7d_tokens as f64 / 7.0;
    if prior_daily_avg > 0.0 && (last_24h_tokens as f64) > prior_daily_avg * 1.5 {
        let ratio = ((last_24h_tokens as f64 / prior_daily_avg) * 100.0).round() / 100.0;
        waste_alerts.push(json!({
            "rule": "seven_day_spike",
            "severity": "high",
            "count": 1,
            "ratio": ratio,
            "message": format!("近 24 小时 token 消耗为前 7 天日均的 {ratio:.2} 倍（超过 1.5x 阈值）")
        }));
    }

    let daily_token_meter = get_daily_token_status(conn, now_ts)?;
    Ok(json!({
        "window_days": window_days,
        "since_ts": since_ts,
        "now_ts": now_ts,
        "totals": {
            "event_count": event_count,
            "input_tokens": sum_in,
            "output_tokens": sum_out,
            "cache_read_tokens": sum_cr,
            "cache_write_tokens": sum_cw,
            "reasoning_tokens": sum_reason,
            "total_tokens": sum_in + sum_out,
            "cost_micro_by_currency": cost_by_currency,
            "unpriced_events": unpriced_events
        },
        "by_provider_model": by_provider_model,
        "context_breakdown_avg": Value::Object(ctx_avg),
        "budgets": budgets_out,
        "waste_alerts": waste_alerts,
        "daily_token_meter": daily_token_meter
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn metering_dedups_avoids_double_counting_and_flags_all_six_waste_rules() {
        let conn = Connection::open_in_memory().unwrap();
        init_metering_schema(&conn).unwrap();

        // Reject BRL and allow USD/CNY only
        assert!(upsert_ai_price(&conn, "openai", "gpt-4o", "BRL", 100, 100, 0, 0).is_err());

        // Price table starts empty (zero Ollama defaults)
        let price_cnt: i64 = conn
            .query_row("SELECT COUNT(1) FROM ai_price_table", [], |r| r.get(0))
            .unwrap();
        assert_eq!(price_cnt, 0);

        upsert_ai_price(&conn, "openai", "gpt-4o*", "USD", 2_500_000, 10_000_000, 1_250_000, 0).unwrap();
        save_ai_budget(&conn, "global", 200_000, "USD", "monthly", false, 1_000_000).unwrap();

        let now = 1_800_000_000i64;
        // Baseline 7d prior: 700 tokens total -> daily avg 100
        record_ai_usage(
            &conn,
            &AiUsageInput {
                execution_id: "exec-base".into(),
                provider: "openai".into(),
                model: "gpt-4o-mini".into(),
                billing_mode: "api_key".into(),
                currency: "USD".into(),
                input_tokens: 600,
                output_tokens: 100,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                explicit_cost_micro: None,
                rounds_count: 1,
                context_breakdown: json!({ "persona": 200, "raw_prompt_must_drop": "SECRET" }),
                session_scope_hash: "相亲相爱一家人".into(),
                created_at_ts: now - 3 * 86_400,
            },
        )
        .unwrap();

        // Idempotent duplicate execution_id ignored
        assert!(!record_ai_usage(
            &conn,
            &AiUsageInput {
                execution_id: "exec-base".into(),
                provider: "openai".into(),
                model: "gpt-4o-mini".into(),
                created_at_ts: now - 3 * 86_400,
                ..AiUsageInput::default()
            }
        )
        .unwrap());

        // Event triggering huge_context, retries, expensive_model_short_task, costly_investigation, spike
        record_ai_usage(
            &conn,
            &AiUsageInput {
                execution_id: "exec-heavy".into(),
                provider: "openai".into(),
                model: "gpt-4o".into(),
                billing_mode: "api_key".into(),
                currency: "USD".into(),
                input_tokens: 10_000,
                output_tokens: 100,
                cache_read_tokens: 4_000, // non-anthropic: deducted from input_tokens!
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                explicit_cost_micro: None,
                rounds_count: 4,
                context_breakdown: json!({ "persona": 400, "wechat_raw": 9600 }),
                session_scope_hash: "chief".into(),
                created_at_ts: now - 600,
            },
        )
        .unwrap();

        // Unpriced model -> cost_status = "unavailable", cost_micro = None
        record_ai_usage(
            &conn,
            &AiUsageInput {
                execution_id: "exec-unpriced".into(),
                provider: "local_agent".into(),
                model: "acp-claude".into(),
                billing_mode: "local_agent".into(),
                currency: "USD".into(),
                input_tokens: 500,
                output_tokens: 200,
                rounds_count: 1,
                created_at_ts: now - 100,
                ..AiUsageInput::default()
            },
        )
        .unwrap();

        // Verify zero raw prompt text persisted and scope hash is hashed hex
        let raw_dump: String = conn
            .query_row(
                "SELECT context_breakdown_json || '|' || session_scope_hash FROM ai_usage_events WHERE execution_id = 'exec-base'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!raw_dump.contains("SECRET"));
        assert!(!raw_dump.contains("相亲相爱一家人"));

        // OpenAI cache dedup math: (10000-4000)*2.5 + 4000*1.25 + 100*10 = 15000 + 5000 + 1000 = 21000 micro
        let heavy_cost: Option<i64> = conn
            .query_row(
                "SELECT cost_micro FROM ai_usage_events WHERE execution_id = 'exec-heavy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(heavy_cost, Some(21_000));

        let unpriced_cost: (Option<i64>, String) = conn
            .query_row(
                "SELECT cost_micro, cost_status FROM ai_usage_events WHERE execution_id = 'exec-unpriced'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(unpriced_cost, (None, "unavailable".to_string()));

        let summary = get_ai_usage_summary(&conn, 30, now).unwrap();
        let rules: HashSet<&str> = summary["waste_alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["rule"].as_str())
            .collect();
        for expected in [
            "huge_context",
            "retries",
            "expensive_model_short_task",
            "costly_investigation",
            "unpriced_models",
            "seven_day_spike",
        ] {
            assert!(rules.contains(expected), "missing waste rule {expected}: {rules:?}");
        }
    }
}
