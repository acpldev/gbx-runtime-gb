//! Loopback control client talking to the parent `gbx` process (`GBX_CONTROL_BASE_URL`).
//!
//! Endpoints served by `gbx` (`internal/groklaunch/control.go`):
//! - `GET  /gbx/v1/usage[?refresh=1]`
//! - `GET  /gbx/v1/providers`
//! - `POST /gbx/v1/provider/switch`
//!
//! All requests carry `Authorization: Bearer <GBX_XAI_API_KEY>` (per-session
//! ephemeral loopback key — never a real upstream credential).

use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const CONTROL_BASE_URL_ENV: &str = "GBX_CONTROL_BASE_URL";
pub const CONTROL_API_KEY_ENV: &str = "GBX_XAI_API_KEY";

const CONTROL_GET_TIMEOUT: Duration = Duration::from_secs(6);
const CONTROL_SWITCH_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageProviderInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub default_model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub used_pct: f64,
    #[serde(default)]
    pub reset_at: String,
    #[serde(default)]
    pub used: Option<f64>,
    #[serde(default)]
    pub total: Option<f64>,
    #[serde(default)]
    pub remaining: Option<f64>,
    #[serde(default)]
    pub unit: String,
}

impl QuotaWindow {
    /// Effective percentage used in `0.0..=100.0`, falling back to `used / total * 100`
    /// when `used_pct` was not populated explicitly.
    pub fn effective_used_pct(&self) -> f64 {
        if self.used_pct > 0.0 {
            return self.used_pct.clamp(0.0, 100.0);
        }
        if let (Some(used), Some(total)) = (self.used, self.total)
            && total > 0.0
            && used > 0.0
        {
            return ((used / total) * 100.0).clamp(0.0, 100.0);
        }
        0.0
    }

    /// Effective remaining amount when `remaining` or (`used` + `total`) is populated.
    pub fn effective_remaining(&self) -> Option<f64> {
        self.remaining.or_else(|| {
            let (used, total) = (self.used?, self.total?);
            Some((total - used).max(0.0))
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CreditsInfo {
    #[serde(default)]
    pub balance_usd: Option<f64>,
    #[serde(default)]
    pub used_usd: Option<f64>,
    #[serde(default)]
    pub cap_usd: Option<f64>,
    #[serde(default)]
    pub currency: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionModelUsage {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub requests: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUsage {
    #[serde(default)]
    pub models: Vec<SessionModelUsage>,
    #[serde(default)]
    pub total_input_tokens: i64,
    #[serde(default)]
    pub total_output_tokens: i64,
    #[serde(default)]
    pub total_cache_read_tokens: i64,
    #[serde(default)]
    pub total_cache_write_tokens: i64,
    #[serde(default)]
    pub total_requests: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageResponse {
    #[serde(default)]
    pub provider: UsageProviderInfo,
    #[serde(default)]
    pub quotas: Vec<QuotaWindow>,
    #[serde(default)]
    pub credits: Option<CreditsInfo>,
    #[serde(default)]
    pub session: SessionUsage,
    #[serde(default)]
    pub proxy_log_path: String,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelOption {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub supports_effort: bool,
    #[serde(default)]
    pub effort_levels: Vec<String>,
    #[serde(default)]
    pub default_effort: String,
    #[serde(default)]
    pub rate_multiplier: Option<f64>,
    #[serde(default)]
    pub rate_unit: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderSummary {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub model_options: Vec<ModelOption>,
    #[serde(default)]
    pub effort_level: String,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProvidersResponse {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub providers: Vec<ProviderSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SwitchProviderRequest {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub persist: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwitchProviderResponse {
    #[serde(default)]
    pub provider: UsageProviderInfo,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub default_model_name: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub model_options: Vec<ModelOption>,
    #[serde(default)]
    pub persisted: bool,
}

impl SwitchProviderResponse {
    /// Human-facing display name for the active default model after switching:
    /// prefers `default_model_name`, then looks up `default_model` in `model_options`,
    /// and finally falls back to raw `default_model`.
    pub fn display_default_model(&self) -> Option<&str> {
        let explicit = self.default_model_name.trim();
        if !explicit.is_empty() {
            return Some(explicit);
        }
        let raw = self.default_model.trim();
        if raw.is_empty() {
            return None;
        }
        self.model_options
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(raw))
            .map(|m| m.name.trim())
            .filter(|s| !s.is_empty())
            .or(Some(raw))
    }
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

static CACHED_PROVIDERS: OnceLock<RwLock<Option<ProvidersResponse>>> = OnceLock::new();

fn providers_cache() -> &'static RwLock<Option<ProvidersResponse>> {
    CACHED_PROVIDERS.get_or_init(|| RwLock::new(None))
}

/// Return the most recently fetched `ProvidersResponse` snapshot for synchronous UI pickers.
pub fn cached_providers() -> Option<ProvidersResponse> {
    providers_cache()
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Update the in-memory `ProvidersResponse` snapshot.
pub fn set_cached_providers(resp: ProvidersResponse) {
    if let Ok(mut guard) = providers_cache().write() {
        *guard = Some(resp);
    }
}

/// Clear the in-memory `ProvidersResponse` snapshot (tests only).
#[cfg(test)]
pub fn clear_cached_providers() {
    if let Ok(mut guard) = providers_cache().write() {
        *guard = None;
    }
}

/// Update cached active provider & models immediately after a successful switch.
fn update_cached_after_switch(switched: &SwitchProviderResponse) {
    if let Ok(mut guard) = providers_cache().write()
        && let Some(cache) = guard.as_mut()
    {
        cache.active = switched.provider.name.clone();
        for p in &mut cache.providers {
            p.active = p.name == switched.provider.name;
            if p.active {
                if !switched.default_model.is_empty() {
                    p.default_model = switched.default_model.clone();
                }
                if !switched.model_options.is_empty() {
                    p.model_options = switched.model_options.clone();
                }
                if !switched.models.is_empty() {
                    let mut deduped = Vec::new();
                    let mut seen = std::collections::HashSet::new();
                    for m in std::iter::once(&switched.default_model).chain(switched.models.iter())
                    {
                        let trimmed = m.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if seen.insert(trimmed.to_ascii_lowercase()) {
                            deduped.push(trimmed.to_string());
                        }
                    }
                    if !deduped.is_empty() {
                        p.models = deduped;
                    }
                }
            }
        }
    }
}

/// Returns the configured loopback `gbx` control base URL (trailing `/` trimmed).
pub fn control_base_url() -> Option<String> {
    std::env::var(CONTROL_BASE_URL_ENV)
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
}

/// True when the runtime was launched by `gbx` with an active loopback control gateway.
pub fn is_configured() -> bool {
    control_base_url().is_some()
}

fn control_api_key() -> Option<String> {
    std::env::var(CONTROL_API_KEY_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn apply_auth(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match control_api_key() {
        Some(key) => builder.header("Authorization", format!("Bearer {key}")),
        None => builder,
    }
}

fn decode_http_error(status: reqwest::StatusCode, body: &[u8]) -> String {
    if let Ok(parsed) = serde_json::from_slice::<ErrorBody>(body)
        && let Some(msg) = parsed.error.map(|s| s.trim().to_string())
        && !msg.is_empty()
    {
        return msg;
    }
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        format!("gbx control returned HTTP {}", status.as_u16())
    } else {
        format!("gbx control HTTP {}: {trimmed}", status.as_u16())
    }
}

/// Fetch active provider plan/quota and authoritative proxy session token totals.
pub async fn fetch_usage(force_refresh: bool) -> Result<UsageResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    fetch_usage_from(&base, control_api_key().as_deref(), force_refresh).await
}

pub async fn fetch_usage_from(
    base_url: &str,
    api_key: Option<&str>,
    force_refresh: bool,
) -> Result<UsageResponse, String> {
    let base = base_url.trim_end_matches('/');
    let url = if force_refresh {
        format!("{base}/usage?refresh=1")
    } else {
        format!("{base}/usage")
    };
    let mut req = crate::http::shared_client()
        .get(&url)
        .timeout(CONTROL_GET_TIMEOUT);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed to contact gbx control: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed to read gbx usage response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("failed to decode gbx usage response: {e}"))
}

/// List configured providers (sanitized, without secrets).
pub async fn fetch_providers() -> Result<ProvidersResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    let resp = fetch_providers_from(&base, control_api_key().as_deref()).await?;
    set_cached_providers(resp.clone());
    Ok(resp)
}

pub async fn fetch_providers_from(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<ProvidersResponse, String> {
    let url = format!("{}/providers", base_url.trim_end_matches('/'));
    let mut req = crate::http::shared_client()
        .get(&url)
        .timeout(CONTROL_GET_TIMEOUT);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed to contact gbx control: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed to read gbx providers response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to decode gbx providers response: {e}"))
}

/// Hot-switch the active provider (and optional target model + reasoning effort) in `gbx`.
pub async fn switch_provider(
    provider: &str,
    model: Option<&str>,
    effort: Option<&str>,
    persist: bool,
) -> Result<SwitchProviderResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    let resp = switch_provider_at(
        &base,
        control_api_key().as_deref(),
        provider,
        model,
        effort,
        persist,
    )
    .await?;
    update_cached_after_switch(&resp);
    Ok(resp)
}

pub async fn switch_provider_at(
    base_url: &str,
    api_key: Option<&str>,
    provider: &str,
    model: Option<&str>,
    effort: Option<&str>,
    persist: bool,
) -> Result<SwitchProviderResponse, String> {
    let url = format!("{}/provider/switch", base_url.trim_end_matches('/'));
    let payload = SwitchProviderRequest {
        provider: provider.trim().to_string(),
        model: model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        effort: effort
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        persist,
    };
    let mut req = crate::http::shared_client()
        .post(&url)
        .timeout(CONTROL_SWITCH_TIMEOUT)
        .json(&payload);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed to contact gbx control: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed to read gbx provider switch response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to decode gbx provider switch response: {e}"))
}

/// Format a model usage multiplier cleanly (`0× (free)`, `2×`, `0.3×`, `0.29×`).
pub fn format_rate_multiplier(rate: f64) -> String {
    if !rate.is_finite() {
        return String::new();
    }
    if rate.abs() < 1e-9 {
        return "0× (free)".to_string();
    }
    let formatted = format!("{rate:.3}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "0" || trimmed == "-0" {
        return "0× (free)".to_string();
    }
    format!("{trimmed}×")
}

/// Format a credit count with comma grouping (`2,997`, `3,000`, `1,500`, `12.5`).
pub fn format_credit_count(n: f64) -> String {
    if !n.is_finite() {
        return "0".to_string();
    }
    let negative = n < 0.0;
    let abs = n.abs();
    let scaled = (abs * 100.0).round() as u128;
    let int_part = scaled / 100;
    let frac_part = scaled % 100;

    let int_str = format_u128_commas(int_part);
    let sign = if negative && scaled > 0 { "-" } else { "" };
    if frac_part == 0 {
        format!("{sign}{int_str}")
    } else {
        let frac_raw = format!("{frac_part:02}");
        let frac = frac_raw.trim_end_matches('0');
        format!("{sign}{int_str}.{frac}")
    }
}

fn format_u128_commas(n: u128) -> String {
    let s = n.to_string();
    let len = s.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Format a token count compactly (e.g. `12.4K`, `1.2M`, `842`).
pub fn format_tokens(n: i64) -> String {
    let abs = n.unsigned_abs();
    if abs >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if abs >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Format provider plan, quotas, credits, and proxy session token totals for minimal scrollback.
pub fn format_usage_summary_text(resp: &UsageResponse) -> String {
    let mut lines = Vec::new();
    let mut header = format!("Provider: {}", resp.provider.name);
    if !resp.provider.protocol.is_empty() {
        header.push_str(&format!(" ({})", resp.provider.protocol));
    }
    if !resp.provider.plan.is_empty() {
        header.push_str(&format!(" — {}", resp.provider.plan));
    }
    lines.push(header);

    for q in &resp.quotas {
        let label = if q.label.is_empty() {
            "Quota"
        } else {
            &q.label
        };
        let pct = q.effective_used_pct().floor() as i64;
        let mut row = match (q.used, q.total, q.effective_remaining()) {
            (Some(used), Some(total), Some(rem)) => format!(
                "  {label}: {} / {} ({pct}% used) · {} left",
                format_credit_count(used),
                format_credit_count(total),
                format_credit_count(rem),
            ),
            (Some(used), Some(total), None) => format!(
                "  {label}: {} / {} ({pct}% used)",
                format_credit_count(used),
                format_credit_count(total),
            ),
            (_, _, Some(rem)) => {
                format!("  {label}: {} left ({pct}% used)", format_credit_count(rem),)
            }
            _ => format!("  {label}: {pct}%"),
        };
        if !q.reset_at.is_empty() {
            row.push_str(&format!(" (resets {})", q.reset_at));
        }
        lines.push(row);
    }

    if let Some(c) = &resp.credits {
        let cur = if c.currency.is_empty() || c.currency.eq_ignore_ascii_case("USD") {
            "$"
        } else {
            c.currency.as_str()
        };
        if let Some(bal) = c.balance_usd {
            lines.push(format!("  Balance: {cur}{bal:.2}"));
        }
        match (c.used_usd, c.cap_usd) {
            (Some(used), Some(cap)) if cap > 0.0 => {
                lines.push(format!("  Spend: {cur}{used:.2} / {cur}{cap:.2}"));
            }
            (Some(used), _) => {
                lines.push(format!("  Used: {cur}{used:.2}"));
            }
            (None, Some(cap)) if cap > 0.0 => {
                lines.push(format!("  Monthly budget: {cur}{cap:.2}"));
            }
            _ => {}
        }
    }

    if !resp.error.is_empty() {
        lines.push(format!("  Quota note: {}", resp.error));
    } else if resp.quotas.is_empty() && resp.credits.is_none() {
        lines.push("  No provider quota configured.".to_string());
    }

    if let Some(session_text) = format_session_usage_text(resp) {
        lines.push(String::new());
        lines.push(session_text);
    }

    if !resp.proxy_log_path.is_empty() {
        lines.push(format!("Proxy log: {}", resp.proxy_log_path));
    }

    lines.join("\n")
}

/// Format cumulative proxy-measured token usage for this session, if any requests ran.
pub fn format_session_usage_text(resp: &UsageResponse) -> Option<String> {
    let s = &resp.session;
    if s.total_requests <= 0 && s.models.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "GBX proxy usage ({} reqs): {} in · {} out · {} cache read · {} cache write",
        s.total_requests,
        format_tokens(s.total_input_tokens),
        format_tokens(s.total_output_tokens),
        format_tokens(s.total_cache_read_tokens),
        format_tokens(s.total_cache_write_tokens),
    )];
    for m in &s.models {
        lines.push(format!(
            "  {} ({} reqs): {} in / {} out (cache r:{} w:{})",
            m.model,
            m.requests,
            format_tokens(m.input_tokens),
            format_tokens(m.output_tokens),
            format_tokens(m.cache_read_tokens),
            format_tokens(m.cache_write_tokens),
        ));
    }
    Some(lines.join("\n"))
}

/// Format the provider list returned by `GET /gbx/v1/providers` for scrollback output.
pub fn format_providers_table(resp: &ProvidersResponse) -> String {
    if resp.providers.is_empty() {
        return "No providers configured in gbx.".to_string();
    }
    let mut lines = vec!["Configured gbx providers:".to_string()];
    for p in &resp.providers {
        let marker = if p.active { "●" } else { " " };
        let mut detail = Vec::new();
        if !p.protocol.is_empty() {
            detail.push(p.protocol.clone());
        }
        if !p.plan.is_empty() {
            detail.push(p.plan.clone());
        }
        if !p.default_model.is_empty() {
            let display_default = p
                .model_options
                .iter()
                .find(|m| m.id.eq_ignore_ascii_case(&p.default_model))
                .map(|m| m.name.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(p.default_model.as_str());
            detail.push(format!("default: {display_default}"));
        }
        let suffix = if detail.is_empty() {
            String::new()
        } else {
            format!("  [{}]", detail.join(" · "))
        };
        lines.push(format!("  {marker} {}{suffix}", p.name));
    }
    lines.push(String::new());
    lines.push("Switch with: /provider <name> [--save]".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_response_deserializes_go_payload() {
        let raw = r#"{
            "provider": {
                "name": "openrouter",
                "kind": "api",
                "protocol": "OpenAI",
                "plan": "OpenRouter",
                "default_model": "gpt-5.4"
            },
            "quotas": [
                {"label": "Credit limit", "used_pct": 42.5, "reset_at": "Apr 1, 00:00"}
            ],
            "credits": {
                "balance_usd": 11.5,
                "used_usd": 8.5,
                "cap_usd": 20.0,
                "currency": "USD"
            },
            "session": {
                "models": [
                    {
                        "model": "gpt-5.4",
                        "input_tokens": 12000,
                        "output_tokens": 2500,
                        "cache_read_tokens": 4000,
                        "cache_write_tokens": 0,
                        "requests": 3
                    }
                ],
                "total_input_tokens": 12000,
                "total_output_tokens": 2500,
                "total_cache_read_tokens": 4000,
                "total_cache_write_tokens": 0,
                "total_requests": 3
            },
            "proxy_log_path": "/tmp/gbx-proxy.log"
        }"#;
        let parsed: UsageResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.provider.name, "openrouter");
        assert_eq!(parsed.quotas.len(), 1);
        assert_eq!(parsed.quotas[0].used_pct, 42.5);
        assert_eq!(parsed.credits.as_ref().unwrap().balance_usd, Some(11.5));
        assert_eq!(parsed.session.total_requests, 3);
        assert_eq!(parsed.proxy_log_path, "/tmp/gbx-proxy.log");

        let summary = format_usage_summary_text(&parsed);
        assert!(summary.contains("Provider: openrouter (OpenAI) — OpenRouter"));
        assert!(summary.contains("Credit limit: 42% (resets Apr 1, 00:00)"));
        assert!(summary.contains("Balance: $11.50"));
        assert!(summary.contains("Spend: $8.50 / $20.00"));
        assert!(summary.contains("GBX proxy usage (3 reqs): 12.0K in"));
        assert!(summary.contains("Proxy log: /tmp/gbx-proxy.log"));
    }

    #[test]
    fn providers_table_marks_active_provider() {
        let resp = ProvidersResponse {
            active: "claude".to_string(),
            providers: vec![
                ProviderSummary {
                    name: "claude".to_string(),
                    kind: "oauth".to_string(),
                    protocol: "Anthropic".to_string(),
                    plan: "Claude Max".to_string(),
                    default_model: "claude-sonnet-4-6".to_string(),
                    models: vec!["claude-sonnet-4-6".to_string()],
                    model_options: vec![],
                    effort_level: "high".to_string(),
                    active: true,
                },
                ProviderSummary {
                    name: "codex".to_string(),
                    kind: "oauth".to_string(),
                    protocol: "OpenAI".to_string(),
                    plan: "ChatGPT Plus".to_string(),
                    default_model: "gpt-5.4".to_string(),
                    models: vec!["gpt-5.4".to_string()],
                    model_options: vec![],
                    effort_level: String::new(),
                    active: false,
                },
            ],
        };
        let rendered = format_providers_table(&resp);
        assert!(
            rendered.contains("  ● claude  [Anthropic · Claude Max · default: claude-sonnet-4-6]")
        );
        assert!(rendered.contains("    codex  [OpenAI · ChatGPT Plus · default: gpt-5.4]"));
        assert!(rendered.contains("/provider <name> [--save]"));
    }

    #[test]
    fn format_rate_multiplier_formats_free_integers_and_decimals() {
        assert_eq!(format_rate_multiplier(0.0), "0× (free)");
        assert_eq!(format_rate_multiplier(-0.0), "0× (free)");
        assert_eq!(format_rate_multiplier(2.0), "2×");
        assert_eq!(format_rate_multiplier(4.0), "4×");
        assert_eq!(format_rate_multiplier(8.0), "8×");
        assert_eq!(format_rate_multiplier(0.3), "0.3×");
        assert_eq!(format_rate_multiplier(0.4), "0.4×");
        assert_eq!(format_rate_multiplier(0.6), "0.6×");
        assert_eq!(format_rate_multiplier(0.29), "0.29×");
        assert_eq!(format_rate_multiplier(1.5), "1.5×");
        assert_eq!(format_rate_multiplier(0.30000000000000004), "0.3×");
    }

    #[test]
    fn format_credit_count_groups_thousands_and_trims_trailing_zeros() {
        assert_eq!(format_credit_count(0.0), "0");
        assert_eq!(format_credit_count(3.0), "3");
        assert_eq!(format_credit_count(999.0), "999");
        assert_eq!(format_credit_count(1500.0), "1,500");
        assert_eq!(format_credit_count(2997.0), "2,997");
        assert_eq!(format_credit_count(3000.0), "3,000");
        assert_eq!(format_credit_count(1_234_567.0), "1,234,567");
        assert_eq!(format_credit_count(2997.5), "2,997.5");
        assert_eq!(format_credit_count(2997.999), "2,998");
    }

    #[test]
    fn usage_summary_formats_credit_quota_window() {
        let raw = r#"{
            "provider": {
                "name": "qoder",
                "kind": "oauth",
                "protocol": "Qoder",
                "plan": "Team Plan",
                "default_model": "auto"
            },
            "quotas": [
                {
                    "label": "Team Plan",
                    "used_pct": 1.0,
                    "reset_at": "May 1, 00:00",
                    "used": 3,
                    "total": 3000,
                    "remaining": 2997,
                    "unit": "credits"
                },
                {
                    "label": "Add-on Credits",
                    "used_pct": 0.0,
                    "used": 0,
                    "total": 1500,
                    "remaining": 1500,
                    "unit": "credits"
                }
            ],
            "session": {}
        }"#;
        let parsed: UsageResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.quotas.len(), 2);
        assert_eq!(parsed.quotas[0].used, Some(3.0));
        assert_eq!(parsed.quotas[0].total, Some(3000.0));
        assert_eq!(parsed.quotas[0].remaining, Some(2997.0));
        assert_eq!(parsed.quotas[0].unit, "credits");

        let summary = format_usage_summary_text(&parsed);
        assert!(
            summary.contains("Team Plan: 3 / 3,000 (1% used) · 2,997 left (resets May 1, 00:00)"),
            "summary was:\n{summary}"
        );
        assert!(
            summary.contains("Add-on Credits: 0 / 1,500 (0% used) · 1,500 left"),
            "summary was:\n{summary}"
        );
    }

    #[test]
    fn model_option_deserializes_optional_rate_multiplier() {
        let raw = r#"{
            "active": "qoder",
            "providers": [
                {
                    "name": "qoder",
                    "model_options": [
                        {"id": "lite", "name": "Lite", "rate_multiplier": 0.3, "rate_unit": "credits"},
                        {"id": "free", "name": "Free", "rate_multiplier": 0, "rate_unit": "credits"},
                        {"id": "plain", "name": "Plain"}
                    ]
                }
            ]
        }"#;
        let parsed: ProvidersResponse = serde_json::from_str(raw).unwrap();
        let opts = &parsed.providers[0].model_options;
        assert_eq!(opts[0].rate_multiplier, Some(0.3));
        assert_eq!(opts[0].rate_unit, "credits");
        assert_eq!(opts[1].rate_multiplier, Some(0.0));
        assert_eq!(opts[2].rate_multiplier, None);
        assert_eq!(opts[2].rate_unit, "");
    }

    #[test]
    fn switch_provider_response_prefers_wrapped_display_model_name() {
        let raw = r#"{
            "provider": {"name": "qoder", "protocol": "Qoder"},
            "default_model": "dfmodel",
            "default_model_name": "DeepSeek-V4-Flash",
            "model_options": [
                {"id": "dfmodel", "name": "DeepSeek-V4-Flash"}
            ],
            "persisted": false
        }"#;
        let parsed: SwitchProviderResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.display_default_model(), Some("DeepSeek-V4-Flash"));

        // Falls back to model_options lookup when default_model_name is absent.
        let without_explicit = SwitchProviderResponse {
            default_model: "cmodel".into(),
            default_model_name: String::new(),
            model_options: vec![ModelOption {
                id: "cmodel".into(),
                name: "Sonus".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(without_explicit.display_default_model(), Some("Sonus"));

        // Falls back to raw default_model when neither explicit name nor option match exists.
        let raw_only = SwitchProviderResponse {
            default_model: "gpt-5.4".into(),
            ..Default::default()
        };
        assert_eq!(raw_only.display_default_model(), Some("gpt-5.4"));
    }
}
