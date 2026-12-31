//! Loopback control client talking to the parent `gbx` process (`GBX_CONTROL_BASE_URL`).
//!
//! Endpoints served by `gbx` (`internal/groklaunch/control.go`):
//! - `GET  /gbx/v1/usage[?refresh=1]`
//! - `GET  /gbx/v1/providers`
//! - `POST /gbx/v1/provider/switch`
//! - `GET  /gbx/v1/helper-model`
//! - `POST /gbx/v1/helper-model`
//! - `GET  /gbx/v1/status`
//! - `GET  /gbx/v1/log`
//! - `POST /gbx/v1/log`
//!
//! All requests carry `Authorization: Bearer <GBX_XAI_API_KEY>` (per-session
//! ephemeral loopback key — never a real upstream credential).

use std::collections::{BTreeMap, HashMap};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
pub use xai_grok_env::{GBX_LANG_ENV, GBX_SKILLS_DIRS_ENV, is_zh, skills_dirs};

pub const CONTROL_BASE_URL_ENV: &str = "GBX_CONTROL_BASE_URL";
pub const CONTROL_API_KEY_ENV: &str = "GBX_XAI_API_KEY";
pub const PROVIDER_NAME_ENV: &str = "GBX_PROVIDER_NAME";
pub const ROLE_HEADER: &str = "x-gbx-role";

const CONTROL_GET_TIMEOUT: Duration = Duration::from_secs(6);
const CONTROL_STATUS_TIMEOUT: Duration = Duration::from_secs(2);
const CONTROL_SWITCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Inference request role attached via `x-gbx-role` so `gbx`'s `ControlGateway`
/// can route auxiliary tasks to configured helper models without affecting primary turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InferenceRole {
    Main,
    Subagent,
    Compact,
    Summary,
    Classifier,
}

impl InferenceRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Subagent => "subagent",
            Self::Compact => "compact",
            Self::Summary => "summary",
            Self::Classifier => "classifier",
        }
    }
}

fn is_loopback_base_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// True when `x-gbx-role` should be attached to an inference request targeting `base_url`:
/// either `GBX_CONTROL_BASE_URL` is configured, or `base_url` targets a loopback proxy.
pub fn should_attach_role_header(base_url: &str) -> bool {
    is_configured() || is_loopback_base_url(base_url)
}

/// Stamp `x-gbx-role: <role>` onto `extra_headers` when `gbx` control or loopback proxy is active,
/// replacing any prior `x-gbx-role` value case-insensitively.
pub fn apply_inference_role_header(
    extra_headers: &mut indexmap::IndexMap<String, String>,
    base_url: &str,
    role: InferenceRole,
) {
    if !should_attach_role_header(base_url) {
        return;
    }
    extra_headers.retain(|k, _| !k.eq_ignore_ascii_case(ROLE_HEADER));
    extra_headers.insert(ROLE_HEADER.to_string(), role.as_str().to_string());
}

/// Convenience wrapper stamping `x-gbx-role` directly on a `SamplerConfig`.
pub fn tag_sampler_role(cfg: &mut xai_grok_sampler::SamplerConfig, role: InferenceRole) {
    apply_inference_role_header(&mut cfg.extra_headers, &cfg.base_url, role);
}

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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProxyStatus {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub max_attempts: u32,
    #[serde(default)]
    pub retry_after_sec: u32,
    #[serde(default)]
    pub status_code: u16,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub last_error_kind: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProxyStatusResponse {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub status: ProxyStatus,
    #[serde(default)]
    pub suggested_providers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperRoleBinding {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub inherited: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperModelResponse {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub helper_model: String,
    #[serde(default)]
    pub helper_model_name: String,
    #[serde(default)]
    pub roles: BTreeMap<String, HelperRoleBinding>,
    #[serde(default)]
    pub persisted: bool,
}

impl HelperModelResponse {
    /// True when a dedicated helper model is configured for `summary` (either an
    /// explicit `summary` role binding or a global provider `helper_model`).
    pub fn has_summary_helper(&self) -> bool {
        if let Some(binding) = self.roles.get(InferenceRole::Summary.as_str())
            && !binding.model.trim().is_empty()
        {
            return true;
        }
        !self.helper_model.trim().is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetHelperModelRequest {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub persist: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogStateResponse {
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetLogLevelRequest {
    pub level: String,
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
    pub proxy_log_path: String,
    #[serde(default)]
    pub proxy_status: Option<ProxyStatus>,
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
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub compact_threshold_pct: Option<f64>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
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
static CACHED_HELPER_MODEL: OnceLock<RwLock<Option<HelperModelResponse>>> = OnceLock::new();
static ACTIVE_PROVIDER: OnceLock<RwLock<Option<String>>> = OnceLock::new();
static PROVIDER_MODEL_NAMES: OnceLock<RwLock<HashMap<String, HashMap<String, String>>>> =
    OnceLock::new();

fn providers_cache() -> &'static RwLock<Option<ProvidersResponse>> {
    CACHED_PROVIDERS.get_or_init(|| RwLock::new(None))
}

fn helper_model_cache() -> &'static RwLock<Option<HelperModelResponse>> {
    CACHED_HELPER_MODEL.get_or_init(|| RwLock::new(None))
}

fn active_provider_store() -> &'static RwLock<Option<String>> {
    ACTIVE_PROVIDER.get_or_init(|| RwLock::new(None))
}

fn provider_model_names_store() -> &'static RwLock<HashMap<String, HashMap<String, String>>> {
    PROVIDER_MODEL_NAMES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Active GBX provider name for runtime token attribution: checks in-memory
/// `ACTIVE_PROVIDER`, then `cached_providers().active`, then `GBX_PROVIDER_NAME`.
pub fn active_provider_name() -> Option<String> {
    if let Ok(guard) = active_provider_store().read()
        && let Some(name) = guard.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        return Some(name.to_string());
    }
    if let Some(cached) = cached_providers() {
        let active = cached.active.trim();
        if !active.is_empty() {
            return Some(active.to_string());
        }
    }
    std::env::var(PROVIDER_NAME_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Update the in-memory active GBX provider name (ignores blank values).
pub fn set_active_provider_name(name: impl Into<String>) {
    let trimmed = name.into().trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(mut guard) = active_provider_store().write() {
        *guard = Some(trimmed);
    }
}

/// Register `(raw_id, display_name)` mappings for a specific provider (case-insensitive on
/// both provider and raw model ID; ignores entries with blank ID or blank display name).
pub fn register_provider_model_names(provider: &str, entries: &[(String, String)]) {
    let prov_key = provider.trim().to_ascii_lowercase();
    if prov_key.is_empty() || entries.is_empty() {
        return;
    }
    if let Ok(mut guard) = provider_model_names_store().write() {
        let table = guard.entry(prov_key).or_default();
        for (raw_id, display_name) in entries {
            let id_key = raw_id.trim().to_ascii_lowercase();
            let display = display_name.trim();
            if !id_key.is_empty() && !display.is_empty() {
                table.insert(id_key, display.to_string());
            }
        }
    }
}

/// Look up a registered wrapped human-facing display model name for `(provider, raw_id)`,
/// returning `None` when no display name is known.
pub fn lookup_display_model_name_for_provider(
    provider: Option<&str>,
    raw_id: &str,
) -> Option<String> {
    let trimmed_id = raw_id.trim();
    if trimmed_id.is_empty() {
        return None;
    }
    let id_key = trimmed_id.to_ascii_lowercase();
    let prov = provider.map(str::trim).filter(|s| !s.is_empty())?;
    let prov_key = prov.to_ascii_lowercase();
    if let Ok(guard) = provider_model_names_store().read()
        && let Some(found) = guard.get(&prov_key).and_then(|m| m.get(&id_key))
        && !found.trim().is_empty()
    {
        return Some(found.clone());
    }
    if let Some(cached) = cached_providers()
        && let Some(summary) = cached
            .providers
            .iter()
            .find(|p| p.name.trim().eq_ignore_ascii_case(prov))
        && let Some(opt) = summary
            .model_options
            .iter()
            .find(|m| m.id.trim().eq_ignore_ascii_case(trimmed_id))
    {
        let name = opt.name.trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
}

/// Resolve a wrapped human-facing display model name for `(provider, raw_id)`,
/// falling back to `raw_id.trim().to_string()` when unknown.
pub fn display_model_name_for_provider(provider: Option<&str>, raw_id: &str) -> String {
    lookup_display_model_name_for_provider(provider, raw_id)
        .unwrap_or_else(|| raw_id.trim().to_string())
}

fn register_model_options(provider: &str, options: &[ModelOption]) {
    if provider.trim().is_empty() || options.is_empty() {
        return;
    }
    let entries: Vec<(String, String)> = options
        .iter()
        .filter_map(|m| {
            let id = m.id.trim();
            let name = m.name.trim();
            if id.is_empty() || name.is_empty() {
                None
            } else {
                Some((id.to_string(), name.to_string()))
            }
        })
        .collect();
    register_provider_model_names(provider, &entries);
}

/// Return the most recently fetched `ProvidersResponse` snapshot for synchronous UI pickers.
pub fn cached_providers() -> Option<ProvidersResponse> {
    providers_cache()
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Update the in-memory `ProvidersResponse` snapshot and refresh provider attribution maps.
pub fn set_cached_providers(resp: ProvidersResponse) {
    if !resp.active.trim().is_empty() {
        set_active_provider_name(&resp.active);
    }
    for p in &resp.providers {
        register_model_options(&p.name, &p.model_options);
    }
    if let Ok(mut guard) = providers_cache().write() {
        *guard = Some(resp);
    }
}

/// Return the most recently fetched `HelperModelResponse` snapshot.
pub fn cached_helper_model() -> Option<HelperModelResponse> {
    helper_model_cache()
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Update the in-memory `HelperModelResponse` snapshot.
pub fn set_cached_helper_model(resp: HelperModelResponse) {
    if let Ok(mut guard) = helper_model_cache().write() {
        *guard = Some(resp);
    }
}

/// Clear the in-memory `HelperModelResponse` snapshot (e.g. after switching provider).
pub fn clear_cached_helper_model() {
    if let Ok(mut guard) = helper_model_cache().write() {
        *guard = None;
    }
}

/// Cached answer for whether a dedicated `summary` helper model is configured.
/// `None` when helper-model state has not been fetched yet.
pub fn has_cached_summary_helper_model() -> Option<bool> {
    cached_helper_model().map(|resp| resp.has_summary_helper())
}

/// Reset all in-memory provider/model attribution and cache state (tests only).
#[cfg(test)]
pub fn reset_attribution_state_for_tests() {
    if let Ok(mut guard) = providers_cache().write() {
        *guard = None;
    }
    clear_cached_helper_model();
    if let Ok(mut guard) = active_provider_store().write() {
        *guard = None;
    }
    if let Ok(mut guard) = provider_model_names_store().write() {
        guard.clear();
    }
}

/// Clear the in-memory `ProvidersResponse` snapshot and attribution state (tests only).
#[cfg(test)]
pub fn clear_cached_providers() {
    reset_attribution_state_for_tests();
}

/// Update cached active provider & models immediately after a successful switch.
fn update_cached_after_switch(switched: &SwitchProviderResponse) {
    if !switched.provider.name.trim().is_empty() {
        set_active_provider_name(&switched.provider.name);
        register_model_options(&switched.provider.name, &switched.model_options);
        let default_id = switched.default_model.trim();
        let default_name = switched.default_model_name.trim();
        if !default_id.is_empty() && !default_name.is_empty() {
            register_provider_model_names(
                &switched.provider.name,
                &[(default_id.to_string(), default_name.to_string())],
            );
        }
    }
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

/// Fetch active provider plan/quota and transport proxy status.
pub async fn fetch_usage(force_refresh: bool) -> Result<UsageResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    let resp = fetch_usage_from(&base, control_api_key().as_deref(), force_refresh).await?;
    if !resp.provider.name.trim().is_empty() {
        set_active_provider_name(&resp.provider.name);
    }
    Ok(resp)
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
    clear_cached_helper_model();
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

/// Fetch active helper-model bindings (`GET /gbx/v1/helper-model`).
pub async fn fetch_helper_model() -> Result<HelperModelResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    let resp = fetch_helper_model_from(&base, control_api_key().as_deref()).await?;
    set_cached_helper_model(resp.clone());
    Ok(resp)
}

pub async fn fetch_helper_model_from(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<HelperModelResponse, String> {
    let url = format!("{}/helper-model", base_url.trim_end_matches('/'));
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
        .map_err(|e| format!("failed to read gbx helper-model response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to decode gbx helper-model response: {e}"))
}

/// Update or clear global/per-role helper-model routing (`POST /gbx/v1/helper-model`).
pub async fn set_helper_model(req: &SetHelperModelRequest) -> Result<HelperModelResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    let resp = set_helper_model_at(&base, control_api_key().as_deref(), req).await?;
    set_cached_helper_model(resp.clone());
    Ok(resp)
}

pub async fn set_helper_model_at(
    base_url: &str,
    api_key: Option<&str>,
    req: &SetHelperModelRequest,
) -> Result<HelperModelResponse, String> {
    let url = format!("{}/helper-model", base_url.trim_end_matches('/'));
    let mut http_req = crate::http::shared_client()
        .post(&url)
        .timeout(CONTROL_GET_TIMEOUT)
        .json(req);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        http_req = http_req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = http_req
        .send()
        .await
        .map_err(|e| format!("failed to contact gbx control: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed to read gbx helper-model response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to decode gbx helper-model response: {e}"))
}

/// Fetch live proxy status (retries, failover, cache hit rate, recovery suggestions)
/// with a short 2s timeout (`GET /gbx/v1/status`).
pub async fn fetch_status() -> Result<ProxyStatusResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    fetch_status_from(&base, control_api_key().as_deref()).await
}

pub async fn fetch_status_from(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<ProxyStatusResponse, String> {
    let url = format!("{}/status", base_url.trim_end_matches('/'));
    let mut req = crate::http::shared_client()
        .get(&url)
        .timeout(CONTROL_STATUS_TIMEOUT);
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
        .map_err(|e| format!("failed to read gbx status response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("failed to decode gbx status response: {e}"))
}

/// Fetch active session proxy logging level and file path (`GET /gbx/v1/log`).
pub async fn fetch_log_state() -> Result<LogStateResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    fetch_log_state_from(&base, control_api_key().as_deref()).await
}

pub async fn fetch_log_state_from(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<LogStateResponse, String> {
    let url = format!("{}/log", base_url.trim_end_matches('/'));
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
        .map_err(|e| format!("failed to read gbx log response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("failed to decode gbx log response: {e}"))
}

/// Dynamically update live proxy session log level (`POST /gbx/v1/log`).
pub async fn set_log_level(level: &str) -> Result<LogStateResponse, String> {
    let base =
        control_base_url().ok_or_else(|| "GBX control gateway is not configured".to_string())?;
    set_log_level_at(&base, control_api_key().as_deref(), level).await
}

pub async fn set_log_level_at(
    base_url: &str,
    api_key: Option<&str>,
    level: &str,
) -> Result<LogStateResponse, String> {
    let url = format!("{}/log", base_url.trim_end_matches('/'));
    let payload = SetLogLevelRequest {
        level: level.trim().to_string(),
    };
    let mut req = crate::http::shared_client()
        .post(&url)
        .timeout(CONTROL_GET_TIMEOUT)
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
        .map_err(|e| format!("failed to read gbx log response: {e}"))?;
    if !status.is_success() {
        return Err(decode_http_error(status, &bytes));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("failed to decode gbx log response: {e}"))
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

    if !resp.proxy_log_path.is_empty() {
        lines.push(format!("Proxy log: {}", resp.proxy_log_path));
    }

    lines.join("\n")
}

/// Format a token count compactly (`1.5M`, `63.5K`, `850`).
pub fn format_tokens_compact(n: i64) -> String {
    format_tokens(n)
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
            "proxy_log_path": "/tmp/gbx-proxy.log"
        }"#;
        let parsed: UsageResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.provider.name, "openrouter");
        assert_eq!(parsed.quotas.len(), 1);
        assert_eq!(parsed.quotas[0].used_pct, 42.5);
        assert_eq!(parsed.credits.as_ref().unwrap().balance_usd, Some(11.5));
        assert_eq!(parsed.proxy_log_path, "/tmp/gbx-proxy.log");

        let summary = format_usage_summary_text(&parsed);
        assert!(summary.contains("Provider: openrouter (OpenAI) — OpenRouter"));
        assert!(summary.contains("Credit limit: 42% (resets Apr 1, 00:00)"));
        assert!(summary.contains("Balance: $11.50"));
        assert!(summary.contains("Spend: $8.50 / $20.00"));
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
    #[serial_test::serial]
    fn provider_attribution_tracks_env_cache_switch_and_isolated_model_names() {
        reset_attribution_state_for_tests();
        {
            let _env = xai_grok_env::EnvVarGuard::remove(PROVIDER_NAME_ENV);
            assert_eq!(active_provider_name(), None);
        }
        {
            let _env = xai_grok_env::EnvVarGuard::set(PROVIDER_NAME_ENV, "qoder");
            assert_eq!(active_provider_name().as_deref(), Some("qoder"));

            // In-memory active provider takes precedence over env fallback.
            set_active_provider_name("cc");
            assert_eq!(active_provider_name().as_deref(), Some("cc"));
        }

        // set_cached_providers populates active provider and per-provider model display maps.
        reset_attribution_state_for_tests();
        set_cached_providers(ProvidersResponse {
            active: "qoder".into(),
            providers: vec![
                ProviderSummary {
                    name: "qoder".into(),
                    default_model: "auto".into(),
                    model_options: vec![
                        ModelOption {
                            id: "dfmodel".into(),
                            name: "DeepSeek-Flash".into(),
                            ..Default::default()
                        },
                        ModelOption {
                            id: "auto".into(),
                            name: "Auto".into(),
                            ..Default::default()
                        },
                    ],
                    active: true,
                    ..Default::default()
                },
                ProviderSummary {
                    name: "cc".into(),
                    default_model: "deepseek-v4.1-flash".into(),
                    model_options: vec![ModelOption {
                        id: "auto".into(),
                        name: "Auto".into(),
                        ..Default::default()
                    }],
                    active: false,
                    ..Default::default()
                },
            ],
        });
        assert_eq!(active_provider_name().as_deref(), Some("qoder"));
        assert_eq!(
            display_model_name_for_provider(Some("qoder"), "DFMODEL"),
            "DeepSeek-Flash"
        );
        assert_eq!(
            display_model_name_for_provider(Some("qoder"), "auto"),
            "Auto"
        );
        // Provider maps stay isolated: qoder's `dfmodel` does not bleed into `cc`.
        assert_eq!(
            display_model_name_for_provider(Some("cc"), "dfmodel"),
            "dfmodel"
        );

        // Hot-switch updates active provider and registers its model options even for new names.
        update_cached_after_switch(&SwitchProviderResponse {
            provider: UsageProviderInfo {
                name: "cc".into(),
                ..Default::default()
            },
            default_model: "deepseek-v4.1-flash".into(),
            default_model_name: "DeepSeek V4.1 Flash".into(),
            model_options: vec![ModelOption {
                id: "deepseek-v4.1-flash".into(),
                name: "DeepSeek V4.1 Flash".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(active_provider_name().as_deref(), Some("cc"));
        assert_eq!(
            display_model_name_for_provider(Some("cc"), "deepseek-v4.1-flash"),
            "DeepSeek V4.1 Flash"
        );
        // Previous provider's mapping remains intact for historical lookups.
        assert_eq!(
            display_model_name_for_provider(Some("qoder"), "dfmodel"),
            "DeepSeek-Flash"
        );

        // Manual registration ignores empty display names.
        register_provider_model_names(
            "cc",
            &[
                ("empty-name".into(), "   ".into()),
                ("custom-id".into(), "Custom Display".into()),
            ],
        );
        assert_eq!(
            display_model_name_for_provider(Some("cc"), "empty-name"),
            "empty-name"
        );
        assert_eq!(
            display_model_name_for_provider(Some("cc"), "custom-id"),
            "Custom Display"
        );

        reset_attribution_state_for_tests();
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

    #[test]
    fn inference_role_header_attaches_on_loopback_and_replaces_existing_case_insensitively() {
        let _guard = xai_grok_env::EnvVarGuard::remove(CONTROL_BASE_URL_ENV);
        let mut headers = indexmap::IndexMap::new();
        headers.insert("X-GBX-Role".to_string(), "main".to_string());

        apply_inference_role_header(
            &mut headers,
            "http://127.0.0.1:43210/v1",
            InferenceRole::Compact,
        );
        assert_eq!(headers.len(), 1);
        assert_eq!(
            headers.get(ROLE_HEADER).map(String::as_str),
            Some("compact")
        );

        // Non-loopback without GBX_CONTROL_BASE_URL does not inject the header.
        let mut external = indexmap::IndexMap::new();
        apply_inference_role_header(
            &mut external,
            "https://api.openai.com/v1",
            InferenceRole::Summary,
        );
        assert!(external.is_empty());

        // With GBX_CONTROL_BASE_URL configured, tags all 5 roles cleanly.
        drop(_guard);
        let _guard =
            xai_grok_env::EnvVarGuard::set(CONTROL_BASE_URL_ENV, "http://127.0.0.1:43210/gbx/v1");
        for (role, expected) in [
            (InferenceRole::Main, "main"),
            (InferenceRole::Subagent, "subagent"),
            (InferenceRole::Compact, "compact"),
            (InferenceRole::Summary, "summary"),
            (InferenceRole::Classifier, "classifier"),
        ] {
            let mut cfg = xai_grok_sampler::SamplerConfig {
                base_url: "https://example.invalid/v1".to_string(),
                ..Default::default()
            };
            tag_sampler_role(&mut cfg, role);
            assert_eq!(
                cfg.extra_headers.get(ROLE_HEADER).map(String::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn model_option_deserializes_context_window_threshold_and_modalities() {
        let raw = r#"{
            "id": "claude-opus-4-6[1m]",
            "name": "Claude Opus 4.6 (1M)",
            "context_window": 1000000,
            "compact_threshold_pct": 0.85,
            "input_modalities": ["text", "image"]
        }"#;
        let opt: ModelOption = serde_json::from_str(raw).unwrap();
        assert_eq!(opt.context_window, Some(1_000_000));
        assert_eq!(opt.compact_threshold_pct, Some(0.85));
        assert_eq!(opt.input_modalities, vec!["text", "image"]);
    }

    #[test]
    fn usage_response_deserializes_embedded_proxy_status() {
        let raw = r#"{
            "provider": {"name": "codex"},
            "proxy_status": {
                "state": "retrying",
                "attempt": 2,
                "max_attempts": 3,
                "retry_after_sec": 4,
                "status_code": 429,
                "message": "Retrying 2/3 (HTTP 429)",
                "last_error_kind": "rate_limit",
                "updated_at": "2026-12-31T00:00:00Z"
            }
        }"#;
        let parsed: UsageResponse = serde_json::from_str(raw).unwrap();
        let st = parsed.proxy_status.expect("proxy_status present");
        assert_eq!(st.state, "retrying");
        assert_eq!(st.attempt, 2);
        assert_eq!(st.max_attempts, 3);
        assert_eq!(st.retry_after_sec, 4);
        assert_eq!(st.status_code, 429);
        assert_eq!(st.last_error_kind, "rate_limit");
    }

    #[tokio::test]
    async fn gbx_control_helper_model_status_and_log_roundtrip() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..5 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.contains("authorization: Bearer test-token")
                        || req.contains("Authorization: Bearer test-token"),
                    "missing auth header in request:\n{req}"
                );
                let first_line = req.lines().next().unwrap_or("");
                let body = match first_line {
                    l if l.starts_with("GET /gbx/v1/helper-model ") => {
                        r#"{
                        "provider": "qoder",
                        "helper_model": "lite",
                        "helper_model_name": "Lite",
                        "roles": {
                            "summary": {"model": "lite", "model_name": "Lite", "inherited": true},
                            "compact": {"model": "efficient", "model_name": "Efficient", "inherited": false}
                        }
                    }"#
                    }
                    l if l.starts_with("POST /gbx/v1/helper-model ") => {
                        assert!(req.contains("\"role\":\"compact\""));
                        assert!(req.contains("\"model\":\"lite\""));
                        assert!(req.contains("\"persist\":true"));
                        r#"{
                            "provider": "qoder",
                            "helper_model": "lite",
                            "helper_model_name": "Lite",
                            "roles": {
                                "compact": {"model": "lite", "model_name": "Lite", "inherited": false}
                            },
                            "persisted": true
                        }"#
                    }
                    l if l.starts_with("GET /gbx/v1/status ") => {
                        r#"{
                        "provider": "codex",
                        "status": {
                            "state": "rate_limited",
                            "status_code": 429,
                            "last_error_kind": "rate_limit"
                        },
                        "suggested_providers": ["claude", "openrouter"]
                    }"#
                    }
                    l if l.starts_with("GET /gbx/v1/log ") => r#"{"level":"off","path":""}"#,
                    l if l.starts_with("POST /gbx/v1/log ") => {
                        assert!(req.contains("\"level\":\"debug\""));
                        r#"{"level":"debug","path":"/tmp/session.log"}"#
                    }
                    other => panic!("unexpected request: {other}"),
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let base = format!("http://{addr}/gbx/v1");
        let hm = fetch_helper_model_from(&base, Some("test-token"))
            .await
            .unwrap();
        assert_eq!(hm.provider, "qoder");
        assert_eq!(hm.helper_model, "lite");
        assert!(hm.roles["summary"].inherited);
        assert_eq!(hm.roles["compact"].model, "efficient");

        let updated = set_helper_model_at(
            &base,
            Some("test-token"),
            &SetHelperModelRequest {
                role: "compact".into(),
                model: "lite".into(),
                clear: false,
                persist: true,
            },
        )
        .await
        .unwrap();
        assert!(updated.persisted);
        assert_eq!(updated.roles["compact"].model, "lite");

        let st = fetch_status_from(&base, Some("test-token")).await.unwrap();
        assert_eq!(st.provider, "codex");
        assert_eq!(st.status.state, "rate_limited");
        assert_eq!(st.status.last_error_kind, "rate_limit");
        assert_eq!(st.suggested_providers, vec!["claude", "openrouter"]);

        let log_off = fetch_log_state_from(&base, Some("test-token"))
            .await
            .unwrap();
        assert_eq!(log_off.level, "off");

        let log_dbg = set_log_level_at(&base, Some("test-token"), "debug")
            .await
            .unwrap();
        assert_eq!(log_dbg.level, "debug");
        assert_eq!(log_dbg.path, "/tmp/session.log");

        server.await.unwrap();
    }
}
