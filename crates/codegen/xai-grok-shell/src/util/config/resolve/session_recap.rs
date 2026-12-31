use toml::Value as TomlValue;
use xai_grok_sampling_types::ReasoningEffort;

/// Env override for automatic idle `/recap` (`auto = true`): `GBX_GROK_AUTO_RECAP=0/1`.
/// Under `Distribution::GBX`, automatic idle recap defaults OFF unless explicitly enabled
/// via this env var or when a dedicated `summary` helper model is configured.
/// Manual `/recap` (`auto = false`) is never affected by this gate.
pub const ENV_AUTO_RECAP: &str = "GBX_GROK_AUTO_RECAP";

/// Pure gate deciding whether automatic idle `/recap` (`auto = true`) may fire.
///
/// Precedence:
/// 1. Explicit `GBX_GROK_AUTO_RECAP` env override (`true` enables, `false` disables).
/// 2. Under `Distribution::GBX`, enabled only when a dedicated summary helper model is configured.
/// 3. Under stock builds, defaults enabled.
pub fn resolve_auto_recap_enabled_for(
    distribution: xai_grok_config::Distribution,
    env_override: Option<bool>,
    has_helper_model: bool,
) -> bool {
    if let Some(explicit) = env_override {
        return explicit;
    }
    if distribution == xai_grok_config::Distribution::GBX {
        return has_helper_model;
    }
    true
}

/// Synchronous check for UI/pager callers (reads cached GBX helper-model state without network I/O).
pub fn auto_recap_enabled_sync() -> bool {
    let env_override = xai_grok_config::env_bool(ENV_AUTO_RECAP);
    let has_helper = crate::gbx_control::has_cached_summary_helper_model().unwrap_or(false);
    resolve_auto_recap_enabled_for(
        xai_grok_config::Distribution::current(),
        env_override,
        has_helper,
    )
}

/// Authoritative async check for shell recap handlers.
/// When `GBX_GROK_AUTO_RECAP` is unset under `Distribution::GBX`, checks cached helper-model
/// bindings and lazily fetches `/gbx/v1/helper-model` once if `gbx_control` is configured.
pub(crate) async fn auto_recap_enabled() -> bool {
    let env_override = xai_grok_config::env_bool(ENV_AUTO_RECAP);
    if let Some(explicit) = env_override {
        return explicit;
    }
    let dist = xai_grok_config::Distribution::current();
    if dist != xai_grok_config::Distribution::GBX {
        return true;
    }
    let has_helper = match crate::gbx_control::has_cached_summary_helper_model() {
        Some(v) => v,
        None if crate::gbx_control::is_configured() => crate::gbx_control::fetch_helper_model()
            .await
            .ok()
            .is_some_and(|resp| resp.has_summary_helper()),
        None => false,
    };
    resolve_auto_recap_enabled_for(dist, None, has_helper)
}

const SESSION_RECAP_MODEL_DEFAULT: &str = "grok-4.5";
const SESSION_RECAP_REASONING_EFFORT_DEFAULT: ReasoningEffort = ReasoningEffort::Low;
/// Pasted logs or files can make a user message huge; its opening carries the ask.
const SESSION_RECAP_USER_MESSAGE_MAX_CHARS_DEFAULT: usize = 2_000;
/// Conclusions come at the end of a reply, so a long reply keeps its tail.
const SESSION_RECAP_AGENT_REPLY_MAX_CHARS_DEFAULT: usize = 4_000;
const SESSION_RECAP_MESSAGE_MAX_CHARS_MIN: usize = 200;
const SESSION_RECAP_MESSAGE_MAX_CHARS_MAX: usize = 200_000;
/// About 12k tokens at the bytes/4 estimate; the most recent messages win.
const SESSION_RECAP_TRANSCRIPT_MAX_CHARS_DEFAULT: usize = 48_000;
const SESSION_RECAP_TRANSCRIPT_MAX_CHARS_MIN: usize = 1_000;
const SESSION_RECAP_TRANSCRIPT_MAX_CHARS_MAX: usize = 400_000;
const SESSION_RECAP_TIMEOUT_MS_MIN: u64 = 1_000;
const SESSION_RECAP_TIMEOUT_MS_DEFAULT: u64 = 45_000;
const SESSION_RECAP_TIMEOUT_MS_MAX: u64 = 120_000;

/// Sampling settings for the session recap.
/// Local `[session_recap]` wins per field over remote `session_recap_config`; unset fields take the defaults above.
/// The on/off gate stays the `session_recap` feature.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SessionRecapConfig {
    /// Used when the catalog serves it on the session's endpoint and auth; otherwise the session model writes the recap.
    pub model: Option<String>,
    /// Applied when the chosen model supports it; otherwise the session's effort stays.
    pub reasoning_effort: Option<ReasoningEffort>,
    pub user_message_max_chars: Option<usize>,
    pub agent_reply_max_chars: Option<usize>,
    pub transcript_max_chars: Option<usize>,
    pub timeout_ms: Option<u64>,
}

/// [`SessionRecapConfig`] with defaults applied and limits clamped.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionRecapSettings {
    pub(crate) model: String,
    pub(crate) reasoning_effort: ReasoningEffort,
    pub(crate) user_message_max_chars: usize,
    pub(crate) agent_reply_max_chars: usize,
    pub(crate) transcript_max_chars: usize,
    pub(crate) timeout: std::time::Duration,
}

impl SessionRecapConfig {
    pub(crate) fn settings(&self) -> SessionRecapSettings {
        let chars = |value: Option<usize>, default| {
            value.unwrap_or(default).clamp(
                SESSION_RECAP_MESSAGE_MAX_CHARS_MIN,
                SESSION_RECAP_MESSAGE_MAX_CHARS_MAX,
            )
        };
        SessionRecapSettings {
            model: self
                .model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| SESSION_RECAP_MODEL_DEFAULT.to_owned()),
            reasoning_effort: self
                .reasoning_effort
                .unwrap_or(SESSION_RECAP_REASONING_EFFORT_DEFAULT),
            user_message_max_chars: chars(
                self.user_message_max_chars,
                SESSION_RECAP_USER_MESSAGE_MAX_CHARS_DEFAULT,
            ),
            agent_reply_max_chars: chars(
                self.agent_reply_max_chars,
                SESSION_RECAP_AGENT_REPLY_MAX_CHARS_DEFAULT,
            ),
            transcript_max_chars: self
                .transcript_max_chars
                .unwrap_or(SESSION_RECAP_TRANSCRIPT_MAX_CHARS_DEFAULT)
                .clamp(
                    SESSION_RECAP_TRANSCRIPT_MAX_CHARS_MIN,
                    SESSION_RECAP_TRANSCRIPT_MAX_CHARS_MAX,
                ),
            timeout: std::time::Duration::from_millis(
                self.timeout_ms
                    .unwrap_or(SESSION_RECAP_TIMEOUT_MS_DEFAULT)
                    .clamp(SESSION_RECAP_TIMEOUT_MS_MIN, SESSION_RECAP_TIMEOUT_MS_MAX),
            ),
        }
    }
}

/// Malformed payloads are ignored so remote settings are applied atomically.
fn coerce_session_recap_json(value: serde_json::Value) -> Option<SessionRecapConfig> {
    match serde_json::from_value(value) {
        Ok(cfg) => Some(cfg),
        Err(e) => {
            tracing::warn!(error = %e, "[session_recap]: dropped malformed remote payload");
            None
        }
    }
}

static REMOTE_SESSION_RECAP_CONFIG: std::sync::RwLock<Option<SessionRecapConfig>> =
    std::sync::RwLock::new(None);

/// Call wherever `RemoteSettings` is applied.
pub fn cache_remote_session_recap_config(value: Option<serde_json::Value>) {
    let coerced = value.and_then(coerce_session_recap_json);
    if let Ok(mut guard) = REMOTE_SESSION_RECAP_CONFIG.write() {
        *guard = coerced;
    }
}

fn session_recap_config_from_toml(v: Option<&TomlValue>) -> Option<SessionRecapConfig> {
    let table = v?.get("session_recap")?.clone();
    table
        .try_into()
        .map_err(|e| tracing::warn!(error = %e, "[session_recap]: dropped malformed local table"))
        .ok()
}

fn merge_session_recap_config(
    config: SessionRecapConfig,
    remote: SessionRecapConfig,
) -> SessionRecapConfig {
    SessionRecapConfig {
        model: config.model.or(remote.model),
        reasoning_effort: config.reasoning_effort.or(remote.reasoning_effort),
        user_message_max_chars: config
            .user_message_max_chars
            .or(remote.user_message_max_chars),
        agent_reply_max_chars: config
            .agent_reply_max_chars
            .or(remote.agent_reply_max_chars),
        transcript_max_chars: config.transcript_max_chars.or(remote.transcript_max_chars),
        timeout_ms: config.timeout_ms.or(remote.timeout_ms),
    }
}

/// Overlay-free local config merged over the cached remote config, read at call time.
pub(crate) fn resolve_session_recap_settings_from_disk() -> SessionRecapSettings {
    let config = match crate::config::ConfigLayers::load() {
        Ok(layers) => {
            session_recap_config_from_toml(Some(&layers.effective_config_base_without_overlay()))
                .unwrap_or_default()
        }
        Err(_) => SessionRecapConfig::default(),
    };
    let remote = REMOTE_SESSION_RECAP_CONFIG
        .read()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    merge_session_recap_config(config, remote).settings()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_fields_win_over_remote_and_defaults_fill_the_rest() {
        let local: SessionRecapConfig = toml::from_str::<TomlValue>(
            "[session_recap]\nmodel = \"grok-4.20\"\ntimeout_ms = 999999\ntranscript_max_chars = 10",
        )
        .ok()
        .and_then(|v| session_recap_config_from_toml(Some(&v)))
        .unwrap();
        let remote = coerce_session_recap_json(serde_json::json!({
            "model": "remote-model",
            "reasoning_effort": "medium",
            "user_message_max_chars": 3_000,
        }))
        .unwrap();
        let settings = merge_session_recap_config(local, remote).settings();
        assert_eq!(settings.model, "grok-4.20");
        assert_eq!(settings.reasoning_effort, ReasoningEffort::Medium);
        assert_eq!(settings.user_message_max_chars, 3_000);
        assert_eq!(
            settings.agent_reply_max_chars,
            SESSION_RECAP_AGENT_REPLY_MAX_CHARS_DEFAULT
        );
        assert_eq!(
            settings.transcript_max_chars,
            SESSION_RECAP_TRANSCRIPT_MAX_CHARS_MIN
        );
        assert_eq!(
            settings.timeout,
            std::time::Duration::from_millis(SESSION_RECAP_TIMEOUT_MS_MAX)
        );
        assert_eq!(
            coerce_session_recap_json(serde_json::json!({"timeout_ms": "x"})),
            None
        );
    }

    #[test]
    fn auto_recap_gate_defaults_off_under_gbx_without_helper_model() {
        use xai_grok_config::Distribution;

        // GBX defaults off when no helper model and no explicit env override
        assert!(!resolve_auto_recap_enabled_for(
            Distribution::GBX,
            None,
            false
        ));
        // GBX enables auto recap when a dedicated summary helper model is configured
        assert!(resolve_auto_recap_enabled_for(
            Distribution::GBX,
            None,
            true
        ));
        // Explicit env overrides beat defaults and helper-model state
        assert!(resolve_auto_recap_enabled_for(
            Distribution::GBX,
            Some(true),
            false
        ));
        assert!(!resolve_auto_recap_enabled_for(
            Distribution::GBX,
            Some(false),
            true
        ));
        // Stock builds default on unless explicitly disabled via env
        assert!(resolve_auto_recap_enabled_for(
            Distribution::STOCK,
            None,
            false
        ));
        assert!(!resolve_auto_recap_enabled_for(
            Distribution::STOCK,
            Some(false),
            false
        ));
    }
}
