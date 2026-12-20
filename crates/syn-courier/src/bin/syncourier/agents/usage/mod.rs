use std::sync::Mutex;
use std::time::Duration;

use syn_courier::{AgyConfig, ClaudeConfig, LocalResourceUsage, UsageBucket, UsageReport};

const CACHE_TTL_MS: u64 = 180_000;
const FORCE_COOLDOWN_MS: u64 = 30_000;

pub struct UsageCache {
    http: reqwest::Client,
    last: Mutex<Option<UsageReport>>,
}

impl Default for UsageCache {
    fn default() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .build()
                .unwrap_or_default(),
            last: Mutex::new(None),
        }
    }
}

impl UsageCache {
    pub fn cached(&self) -> Option<UsageReport> {
        self.last.lock().unwrap().clone()
    }

    pub async fn fetch(
        &self,
        agy_cfg: &AgyConfig,
        claude_cfg: &ClaudeConfig,
        force: bool,
    ) -> UsageReport {
        let now = crate::hub::now_ms();
        if let Some(prev) = self.cached() {
            let age = now.saturating_sub(prev.fetched_ms);
            if (!force && age < CACHE_TTL_MS) || (force && age < FORCE_COOLDOWN_MS) {
                return prev;
            }
        }
        let agy_fut = fetch_agy_usage(agy_cfg);
        let claude_fut = fetch_claude_usage(&self.http, claude_cfg);
        let local_fut = tokio::task::spawn_blocking(fetch_local_usage);
        let (agy_res, claude_res, local_res) = tokio::join!(agy_fut, claude_fut, local_fut);
        let (agy, agy_error) = match agy_res {
            Ok(v) => (v, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let (claude, claude_error) = match claude_res {
            Ok(v) => (v, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let local = local_res.unwrap_or_default();
        let report = UsageReport {
            fetched_ms: now,
            agy,
            agy_error,
            claude,
            claude_error,
            local,
        };
        *self.last.lock().unwrap() = Some(report.clone());
        report
    }
}

pub fn strip_to_json(raw: &str) -> &str {
    raw.find('{').map(|i| &raw[i..]).unwrap_or(raw)
}

pub fn parse_agy_usage_json(raw: &str) -> Result<Vec<UsageBucket>, String> {
    let slice = strip_to_json(raw);
    let v: serde_json::Value = serde_json::from_str(slice).map_err(|e| format!("JSON agy usage: {e}"))?;
    let groups = v
        .pointer("/command/data/groups")
        .and_then(|g| g.as_array())
        .ok_or_else(|| "нет groups в ответе agy usage".to_string())?;
    let mut out = Vec::new();
    for g in groups {
        let gname = g.get("name").and_then(|x| x.as_str()).unwrap_or("AGY").to_string();
        let Some(buckets) = g.get("buckets").and_then(|b| b.as_array()) else {
            continue;
        };
        for b in buckets {
            let rem_frac = b
                .get("remaining_fraction")
                .and_then(|x| x.as_f64())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            let remaining_pct = (rem_frac * 100.0 * 10.0).round() / 10.0;
            let used_pct = ((100.0 - remaining_pct) * 10.0).round() / 10.0;
            let window = b.get("window").and_then(|x| x.as_str()).unwrap_or("");
            let label = match window {
                "5h" => "5 часов".to_string(),
                "weekly" => "Неделя".to_string(),
                _ => b.get("name").and_then(|x| x.as_str()).unwrap_or("Лимит").to_string(),
            };
            let resets_at = b
                .get("reset_time")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let detail = b
                .get("description")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            out.push(UsageBucket {
                group: gname.clone(),
                label,
                used_pct,
                remaining_pct,
                resets_at,
                detail,
            });
        }
    }
    Ok(out)
}

async fn fetch_agy_usage(cfg: &AgyConfig) -> Result<Vec<UsageBucket>, String> {
    if !cfg.enabled {
        return Err("AGY выключен".into());
    }
    let out = crate::agents::agy::command(cfg)
        .args(["usage", "--json"])
        .output()
        .await
        .map_err(|e| format!("agy usage: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() && stdout.trim().is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_agy_usage_json(&stdout)
}

pub fn parse_claude_usage_json(raw: &str) -> Result<Vec<UsageBucket>, String> {
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("JSON claude usage: {e}"))?;
    let mut out = Vec::new();
    let push_window = |out: &mut Vec<UsageBucket>, key: &str, label: &str| {
        let Some(w) = v.get(key).filter(|x| x.is_object()) else {
            return;
        };
        let used = w
            .get("utilization_precise")
            .and_then(|x| x.as_f64())
            .or_else(|| w.get("utilization").and_then(|x| x.as_f64()))
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let used_pct = (used * 10.0).round() / 10.0;
        let remaining_pct = ((100.0 - used_pct) * 10.0).round() / 10.0;
        let resets_at = w
            .get("resets_at")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push(UsageBucket {
            group: "Claude Code".into(),
            label: label.into(),
            used_pct,
            remaining_pct,
            resets_at,
            detail: String::new(),
        });
    };
    push_window(&mut out, "five_hour", "5 часов");
    push_window(&mut out, "seven_day", "7 дней");
    if let Some(limits) = v.get("limits").and_then(|l| l.as_array()) {
        for lim in limits {
            if lim.get("kind").and_then(|k| k.as_str()) != Some("weekly_scoped") {
                continue;
            }
            let model_name = lim
                .pointer("/scope/model/display_name")
                .and_then(|x| x.as_str())
                .or_else(|| lim.get("scope_key").and_then(|x| x.as_str()))
                .unwrap_or("Модель");
            let used = lim
                .get("percent_precise")
                .and_then(|x| x.as_f64())
                .or_else(|| lim.get("percent").and_then(|x| x.as_f64()))
                .unwrap_or(0.0)
                .clamp(0.0, 100.0);
            let used_pct = (used * 10.0).round() / 10.0;
            let remaining_pct = ((100.0 - used_pct) * 10.0).round() / 10.0;
            let resets_at = lim
                .get("resets_at")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            out.push(UsageBucket {
                group: "Claude Code".into(),
                label: format!("7 дней ({model_name})"),
                used_pct,
                remaining_pct,
                resets_at,
                detail: String::new(),
            });
        }
    }
    if out.is_empty() {
        return Err("нет данных лимитов в ответе Claude".into());
    }
    Ok(out)
}

fn claude_access_token(cfg: &ClaudeConfig) -> Result<String, String> {
    let dir = if cfg.config_dir.trim().is_empty() {
        syn_courier::expand_home("~/.claude")
    } else {
        syn_courier::expand_home(cfg.config_dir.trim())
    };
    let path = dir.join(".credentials.json");
    let raw = std::fs::read_to_string(&path).map_err(|_| "нет .credentials.json Claude Code".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("credentials.json: {e}"))?;
    v.pointer("/claudeAiOauth/accessToken")
        .and_then(|t| t.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "нет OAuth accessToken Claude Code".to_string())
}

async fn fetch_claude_usage(http: &reqwest::Client, cfg: &ClaudeConfig) -> Result<Vec<UsageBucket>, String> {
    if !cfg.enabled {
        return Err("Claude Code выключен".into());
    }
    let token = claude_access_token(cfg)?;
    let resp = http
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", "claude-code/2.1.353")
        .header("Content-Type", "application/json")
        .send()
        .await
        .map_err(|e| format!("запрос Claude usage: {e}"))?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| format!("ответ Claude usage: {e}"))?;
    if status.as_u16() == 429 {
        return Err("лимит запросов к API usage (429), попробуйте через пару минут".into());
    }
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    parse_claude_usage_json(&body)
}

fn fetch_local_usage() -> LocalResourceUsage {
    let Ok(mut client) = synaptixd::Client::connect() else {
        return LocalResourceUsage::default();
    };
    let status = client.status().ok();
    let list = client.list().unwrap_or_default();
    let metrics = client.metrics(false).ok();
    let loaded_models: Vec<String> = list
        .iter()
        .filter(|m| m.state == synaptixd::LoadState::Loaded)
        .map(|m| if m.title.is_empty() { m.id.clone() } else { m.title.clone() })
        .collect();
    let vram_used_bytes: u64 = list
        .iter()
        .filter(|m| m.state == synaptixd::LoadState::Loaded)
        .map(|m| m.vram_bytes)
        .sum();
    let (ram_used_bytes, ram_total_bytes) = status
        .map(|s| (s.models_bytes, s.mem_total))
        .unwrap_or((0, 0));
    let (kv_sessions, kv_tokens, kv_capacity) = metrics
        .map(|m| {
            let n = m.kv.len() as u32;
            let t: u32 = m.kv.iter().map(|k| k.tokens).sum();
            let c: u32 = m.kv.iter().map(|k| k.capacity).sum();
            (n, t, c)
        })
        .unwrap_or((0, 0, 0));
    LocalResourceUsage {
        available: true,
        loaded_models,
        vram_used_bytes,
        ram_used_bytes,
        ram_total_bytes,
        kv_sessions,
        kv_tokens,
        kv_capacity,
    }
}

pub fn format_reset_short(iso: Option<&str>) -> String {
    let Some(iso) = iso else {
        return String::new();
    };
    let Some(ts) = parse_iso_unix(iso) else {
        return String::new();
    };
    let now = crate::hub::now_ms() / 1000;
    let diff = ts.saturating_sub(now);
    if diff < 60 {
        return "скоро".into();
    }
    let days = diff / 86400;
    let hours = (diff % 86400) / 3600;
    let mins = (diff % 3600) / 60;
    if days > 0 {
        format!("{days}д {hours}ч")
    } else if hours > 0 {
        format!("{hours}ч {mins}м")
    } else {
        format!("{mins}м")
    }
}

pub fn parse_iso_unix(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let mo: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let mi: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;
    let days = days_from_civil(y, mo, d);
    let mut epoch = days * 86400 + h * 3600 + mi * 60 + sec;
    let tz = &s[19..];
    let tz = tz
        .find(['Z', '+', '-'])
        .map(|i| &tz[i..])
        .unwrap_or("Z");
    if tz.len() >= 6 && (tz.starts_with('+') || tz.starts_with('-')) {
        let sign = if tz.starts_with('+') { 1 } else { -1 };
        let th: i64 = tz.get(1..3)?.parse().ok()?;
        let tm: i64 = tz.get(4..6)?.parse().ok()?;
        epoch -= sign * (th * 3600 + tm * 60);
    }
    (epoch >= 0).then_some(epoch as u64)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_usage_parsing() {
        let sample = "\r⠋ Fetching...\r{\"command\":{\"data\":{\"groups\":[{\"name\":\"Gemini Models\",\"buckets\":[{\"window\":\"5h\",\"remaining_fraction\":0.93,\"reset_time\":\"2026-12-20T09:18:33Z\"},{\"window\":\"weekly\",\"remaining_fraction\":0.97,\"reset_time\":\"2026-12-26T22:23:46Z\"}]}]}}}";
        let b = parse_agy_usage_json(sample).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].group, "Gemini Models");
        assert_eq!(b[0].label, "5 часов");
        assert_eq!(b[0].remaining_pct, 93.0);
        assert_eq!(b[0].used_pct, 7.0);
        assert_eq!(b[1].remaining_pct, 97.0);
        assert_eq!(b[1].used_pct, 3.0);
    }

    #[test]
    fn claude_usage_parsing() {
        let sample = r#"{"five_hour":{"utilization":20.0,"utilization_precise":19.3,"resets_at":"2026-12-20T09:00:00+00:00"},"seven_day":{"utilization":22.0,"utilization_precise":21.7,"resets_at":"2026-12-23T18:00:00+00:00"},"limits":[{"kind":"weekly_scoped","percent":15,"percent_precise":14.3,"resets_at":"2026-12-23T18:00:00+00:00","scope":{"model":{"display_name":"Fable"}}}]}"#;
        let b = parse_claude_usage_json(sample).unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].used_pct, 19.3);
        assert_eq!(b[0].remaining_pct, 80.7);
        assert_eq!(b[1].used_pct, 21.7);
        assert_eq!(b[1].remaining_pct, 78.3);
        assert_eq!(b[2].label, "7 дней (Fable)");
        assert_eq!(b[2].used_pct, 14.3);
        assert_eq!(b[2].remaining_pct, 85.7);
    }

    #[test]
    fn iso_parsing() {
        assert_eq!(parse_iso_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_unix("2026-12-20T09:00:00+00:00"), Some(1797757200));
    }
}
