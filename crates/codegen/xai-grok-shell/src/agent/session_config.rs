use agent_client_protocol as acp;
use serde::Serialize;
use xai_grok_sampling_types::{ReasoningEffort, ReasoningEffortOption, effort_label};

use crate::session::unified_list::SessionKind;

pub(crate) const SELECTABLE_REASONING_EFFORTS: [ReasoningEffort; 5] = [
    ReasoningEffort::Minimal,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
    ReasoningEffort::Xhigh,
];

pub(crate) const CONFIG_ID_MODE: &str = "mode";
pub(crate) const CONFIG_ID_PROVIDER: &str = "provider";
pub(crate) const CONFIG_ID_MODEL: &str = "model";
pub(crate) const CONFIG_ID_REASONING_EFFORT: &str = "reasoning_effort";

pub(crate) const ACP_MODE_DEFAULT: &str = "default";
pub(crate) const ACP_MODE_AUTO: &str = "auto";
pub(crate) const ACP_MODE_PLAN: &str = "plan";
pub(crate) const ACP_MODE_BYPASS_PERMISSIONS: &str = "bypassPermissions";

/// Standard ACP permission/session modes advertised natively on `session/new` and `session/load`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StandardAcpMode {
    Default,
    Auto,
    Plan,
    BypassPermissions,
}

impl StandardAcpMode {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" | "normal" => Some(Self::Default),
            "auto" | "auto-edit" | "auto_edit" | "autoedit" | "acceptedits" | "accept-edits"
            | "accept_edits" => Some(Self::Auto),
            "plan" => Some(Self::Plan),
            "bypasspermissions" | "bypass_permissions" | "bypass-permissions" | "bypass"
            | "yolo" | "always-approve" | "always_approve" | "alwaysapprove" => {
                Some(Self::BypassPermissions)
            }
            _ => None,
        }
    }

    pub(crate) fn as_id(self) -> &'static str {
        match self {
            Self::Default => ACP_MODE_DEFAULT,
            Self::Auto => ACP_MODE_AUTO,
            Self::Plan => ACP_MODE_PLAN,
            Self::BypassPermissions => ACP_MODE_BYPASS_PERMISSIONS,
        }
    }
}

const STANDARD_ACP_MODES: [(&str, &str, &str); 4] = [
    (
        ACP_MODE_DEFAULT,
        "Default mode",
        "Ask before edits and shell commands",
    ),
    (
        ACP_MODE_AUTO,
        "Auto Edit",
        "Automatically approve file edits while asking for shell commands",
    ),
    (
        ACP_MODE_PLAN,
        "Plan",
        "Read-only planning mode until you approve",
    ),
    (
        ACP_MODE_BYPASS_PERMISSIONS,
        "YOLO",
        "Automatically approve all tool calls",
    ),
];

/// Build the standard 4-mode ACP `SessionModeState` (`default`, `auto`, `plan`, `bypassPermissions`).
pub(crate) fn build_standard_acp_modes(current_mode_id: &str) -> acp::SessionModeState {
    let available_modes = STANDARD_ACP_MODES
        .iter()
        .map(|(id, name, desc)| acp::SessionMode::new(*id, *name).description(*desc))
        .collect();
    acp::SessionModeState::new(current_mode_id.to_owned(), available_modes)
}

/// Build the ACP `mode` `SessionConfigOption` mirroring the 4 standard ACP modes.
pub(crate) fn build_mode_config_option(current_mode_id: &str) -> acp::SessionConfigOption {
    let values: Vec<acp::SessionConfigSelectOption> = STANDARD_ACP_MODES
        .iter()
        .map(|(id, name, desc)| acp::SessionConfigSelectOption::new(*id, *name).description(*desc))
        .collect();
    acp::SessionConfigOption::select(
        CONFIG_ID_MODE,
        "Session Mode",
        current_mode_id.to_owned(),
        values,
    )
    .description("Controls how the agent requests permission before edits and tool execution")
    .category(acp::SessionConfigOptionCategory::Mode)
}

/// Build the ACP `provider` `SessionConfigOption` from a `gbx_control::ProvidersResponse`.
/// Returns `None` when no providers are available.
pub(crate) fn build_provider_config_option(
    resp: &crate::gbx_control::ProvidersResponse,
) -> Option<acp::SessionConfigOption> {
    if resp.providers.is_empty() {
        return None;
    }
    let values: Vec<acp::SessionConfigSelectOption> = resp
        .providers
        .iter()
        .map(|provider| {
            let mut detail = Vec::new();
            if !provider.protocol.trim().is_empty() {
                detail.push(provider.protocol.trim().to_string());
            }
            if !provider.plan.trim().is_empty() {
                detail.push(provider.plan.trim().to_string());
            }
            if !provider.default_model.trim().is_empty() {
                let raw = provider.default_model.trim();
                let display_default = provider
                    .model_options
                    .iter()
                    .find(|m| m.id.eq_ignore_ascii_case(raw))
                    .map(|m| m.name.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(raw);
                detail.push(format!("default: {display_default}"));
            }
            let mut opt =
                acp::SessionConfigSelectOption::new(provider.name.clone(), provider.name.clone());
            if !detail.is_empty() {
                opt = opt.description(detail.join(" · "));
            }
            opt
        })
        .collect();

    let current_value = if !resp.active.trim().is_empty() {
        resp.active.trim().to_string()
    } else if let Some(active) = resp.providers.iter().find(|p| p.active) {
        active.name.clone()
    } else {
        resp.providers[0].name.clone()
    };

    Some(
        acp::SessionConfigOption::select(CONFIG_ID_PROVIDER, "Provider", current_value, values)
            .description("Switch active gbx provider without restarting the session")
            .category(acp::SessionConfigOptionCategory::Other(
                CONFIG_ID_PROVIDER.to_string(),
            )),
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionConfigOption {
    pub id: String,
    pub category: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GrokSessionDetail {
    pub session_id: String,
    pub kind: String,
    pub cwd: String,
    pub current_model_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl GrokSessionDetail {
    pub(crate) fn build(
        session_id: String,
        cwd: String,
        current_model_id: String,
        title: Option<String>,
    ) -> Self {
        Self {
            session_id,
            kind: SessionKind::Build.as_ref().to_string(),
            cwd,
            current_model_id,
            title,
        }
    }
}

/// The built-in session-picker modes used when the model has no server list.
/// Reproduces the historical five rows and their labels.
pub(crate) fn legacy_session_effort_options() -> Vec<ReasoningEffortOption> {
    SELECTABLE_REASONING_EFFORTS
        .iter()
        .map(|&effort| ReasoningEffortOption {
            id: effort.as_ref().to_string(),
            value: effort,
            label: effort_label(effort),
            description: None,
            default: false,
        })
        .collect()
}

fn model_display_name(model: &acp::ModelInfo) -> String {
    if model.name.is_empty() {
        model.model_id.0.to_string()
    } else {
        model.name.clone()
    }
}

pub(crate) fn build_session_config_options(
    available_models: &[acp::ModelInfo],
    current_model_id: &acp::ModelId,
    effort_options: &[ReasoningEffortOption],
    current_effort: Option<ReasoningEffort>,
) -> Vec<SessionConfigOption> {
    let mut options = Vec::with_capacity(available_models.len() + effort_options.len());

    for model in available_models {
        options.push(SessionConfigOption {
            id: model.model_id.0.to_string(),
            category: "model".to_string(),
            label: model_display_name(model),
            description: None,
            selected: model.model_id == *current_model_id,
        });
    }

    for effort in effort_options {
        options.push(SessionConfigOption {
            id: effort.id.clone(),
            category: "mode".to_string(),
            label: effort.label.clone(),
            description: effort.description.clone(),
            selected: Some(effort.value) == current_effort,
        });
    }

    options
}

pub(crate) fn build_acp_config_options(
    available_models: &[acp::ModelInfo],
    current_model_id: &acp::ModelId,
    effort_options: &[ReasoningEffortOption],
    current_effort: Option<ReasoningEffort>,
) -> Vec<acp::SessionConfigOption> {
    let mut options = Vec::new();

    if !available_models.is_empty() {
        let values: Vec<acp::SessionConfigSelectOption> = available_models
            .iter()
            .map(|model| {
                acp::SessionConfigSelectOption::new(
                    model.model_id.0.to_string(),
                    model_display_name(model),
                )
            })
            .collect();
        // Keep the real model even if the catalog doesn't list it.
        let current_value = current_model_id.0.to_string();
        options.push(
            acp::SessionConfigOption::select(CONFIG_ID_MODEL, "Model", current_value, values)
                .category(acp::SessionConfigOptionCategory::Model),
        );
    }

    if !effort_options.is_empty() {
        // Keep the real effort even if it isn't a listed option (e.g. none/max);
        // fall back to the model default when none is set.
        let current_value = match current_effort {
            Some(effort) => effort_options
                .iter()
                .find(|option| option.value == effort)
                .map(|option| option.id.clone())
                .unwrap_or_else(|| effort.as_ref().to_string()),
            None => {
                let Some(option) = effort_options
                    .iter()
                    .find(|option| option.default)
                    .or(effort_options.first())
                else {
                    return options;
                };
                option.id.clone()
            }
        };
        let values: Vec<acp::SessionConfigSelectOption> = effort_options
            .iter()
            .map(|option| {
                let mut value =
                    acp::SessionConfigSelectOption::new(option.id.clone(), option.label.clone());
                if let Some(description) = &option.description {
                    value = value.description(description.clone());
                }
                value
            })
            .collect();
        options.push(
            acp::SessionConfigOption::select(
                CONFIG_ID_REASONING_EFFORT,
                "Reasoning Effort",
                current_value,
                values,
            )
            .category(acp::SessionConfigOptionCategory::ThoughtLevel),
        );
    }

    options
}

/// Build the full ACP `SessionConfigOption` list including standard `mode`, optional `provider`
/// (when `gbx_control` is configured), `model`, and `reasoning_effort`.
pub(crate) fn build_acp_config_options_full(
    current_mode_id: Option<&str>,
    providers: Option<&crate::gbx_control::ProvidersResponse>,
    available_models: &[acp::ModelInfo],
    current_model_id: &acp::ModelId,
    effort_options: &[ReasoningEffortOption],
    current_effort: Option<ReasoningEffort>,
) -> Vec<acp::SessionConfigOption> {
    let mut options = Vec::new();
    if let Some(mode_id) = current_mode_id {
        options.push(build_mode_config_option(mode_id));
    }
    if let Some(providers) = providers
        && let Some(provider_opt) = build_provider_config_option(providers)
    {
        options.push(provider_opt);
    }
    options.extend(build_acp_config_options(
        available_models,
        current_model_id,
        effort_options,
        current_effort,
    ));
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &'static str, name: &str) -> acp::ModelInfo {
        acp::ModelInfo::new(acp::ModelId::new(id), name.to_string())
    }

    #[test]
    fn options_have_one_selected_model_and_a_mode_per_effort() {
        let models = [
            model("grok-build", "Grok Build"),
            model("grok-4.5", "Grok 4.5"),
        ];
        let current = acp::ModelId::from("grok-build");
        let opts = build_session_config_options(
            &models,
            &current,
            &legacy_session_effort_options(),
            Some(ReasoningEffort::High),
        );

        let model_opts: Vec<_> = opts.iter().filter(|o| o.category == "model").collect();
        assert_eq!(model_opts.len(), 2);
        let selected_models: Vec<_> = model_opts.iter().filter(|o| o.selected).collect();
        assert_eq!(selected_models.len(), 1);
        let Some(selected_model) = selected_models.first() else {
            panic!("expected one selected model: {selected_models:?}");
        };
        assert_eq!(selected_model.id, "grok-build");

        let mode_opts: Vec<_> = opts.iter().filter(|o| o.category == "mode").collect();
        assert_eq!(mode_opts.len(), SELECTABLE_REASONING_EFFORTS.len());
        let selected_modes: Vec<_> = mode_opts.iter().filter(|o| o.selected).collect();
        assert_eq!(selected_modes.len(), 1);
        let Some(selected_mode) = selected_modes.first() else {
            panic!("expected one selected mode: {selected_modes:?}");
        };
        assert_eq!(selected_mode.id, "high");
        assert_eq!(selected_mode.label, "High");
    }

    #[test]
    fn none_effort_is_not_a_user_selectable_mode() {
        assert!(!SELECTABLE_REASONING_EFFORTS.contains(&ReasoningEffort::None));
        let models = [model("grok-build", "Grok Build")];
        let current = acp::ModelId::from("grok-build");
        let opts = build_session_config_options(
            &models,
            &current,
            &legacy_session_effort_options(),
            Some(ReasoningEffort::None),
        );
        let modes: Vec<_> = opts.iter().filter(|o| o.category == "mode").collect();
        assert!(modes.iter().all(|o| o.id != "none"));
        assert!(modes.iter().all(|o| !o.selected));
    }

    #[test]
    fn no_mode_options_when_model_lacks_effort_support() {
        let models = [model("grok-build", "Grok Build")];
        let current = acp::ModelId::from("grok-build");
        let opts = build_session_config_options(&models, &current, &[], None);
        assert_eq!(opts.len(), 1);
        assert!(opts.iter().all(|o| o.category == "model"));
    }

    #[test]
    fn model_label_falls_back_to_id_when_name_empty() {
        let models = [model("grok-build", "")];
        let current = acp::ModelId::from("grok-build");
        let opts = build_session_config_options(&models, &current, &[], None);
        let Some(first) = opts.first() else {
            panic!("expected one option: {opts:?}");
        };
        assert_eq!(first.label, "grok-build");
    }

    #[test]
    fn session_config_option_serializes_camel_case() {
        let opt = SessionConfigOption {
            id: "grok-build".to_string(),
            category: "model".to_string(),
            label: "Grok Build".to_string(),
            description: None,
            selected: true,
        };
        let v = serde_json::to_value(&opt).expect("serialize");
        assert_eq!(v.get("id").and_then(|x| x.as_str()), Some("grok-build"));
        assert_eq!(v.get("category").and_then(|x| x.as_str()), Some("model"));
        assert_eq!(v.get("label").and_then(|x| x.as_str()), Some("Grok Build"));
        assert_eq!(v.get("selected").and_then(|x| x.as_bool()), Some(true));
        assert!(v.get("description").is_none());
    }

    #[test]
    fn grok_session_detail_serializes_camel_case() {
        let detail = GrokSessionDetail::build(
            "sess-1".to_string(),
            "/Users/me/xai".to_string(),
            "grok-build".to_string(),
            None,
        );
        let v = serde_json::to_value(&detail).expect("serialize");
        assert_eq!(v.get("sessionId").and_then(|x| x.as_str()), Some("sess-1"));
        assert_eq!(v.get("kind").and_then(|x| x.as_str()), Some("build"));
        assert_eq!(v.get("cwd").and_then(|x| x.as_str()), Some("/Users/me/xai"));
        assert_eq!(
            v.get("currentModelId").and_then(|x| x.as_str()),
            Some("grok-build")
        );
        assert!(v.get("title").is_none());
    }

    #[test]
    fn acp_config_options_map_model_and_effort_selectors() {
        let models = [
            model("grok-build", "Grok Build"),
            model("grok-4.5", "Grok 4.5"),
        ];
        let efforts = [ReasoningEffortOption {
            id: "high".to_string(),
            value: ReasoningEffort::High,
            label: "High".to_string(),
            description: None,
            default: false,
        }];

        let options = build_acp_config_options(
            &models,
            &acp::ModelId::from("grok-4.5"),
            &efforts,
            Some(ReasoningEffort::High),
        );

        let expected = vec![
            acp::SessionConfigOption::select(
                CONFIG_ID_MODEL,
                "Model",
                "grok-4.5",
                vec![
                    acp::SessionConfigSelectOption::new("grok-build", "Grok Build"),
                    acp::SessionConfigSelectOption::new("grok-4.5", "Grok 4.5"),
                ],
            )
            .category(acp::SessionConfigOptionCategory::Model),
            acp::SessionConfigOption::select(
                CONFIG_ID_REASONING_EFFORT,
                "Reasoning Effort",
                "high",
                vec![acp::SessionConfigSelectOption::new("high", "High")],
            )
            .category(acp::SessionConfigOptionCategory::ThoughtLevel),
        ];
        assert_eq!(options, expected);
    }

    #[test]
    fn acp_config_options_effort_current_preserves_unlisted_value() {
        let models = [model("grok-4.5", "Grok 4.5")];
        let efforts = [ReasoningEffortOption {
            id: "high".to_string(),
            value: ReasoningEffort::High,
            label: "High".to_string(),
            description: None,
            default: false,
        }];
        let options = build_acp_config_options(
            &models,
            &acp::ModelId::from("grok-4.5"),
            &efforts,
            Some(ReasoningEffort::Low),
        );
        let effort = options
            .iter()
            .find(|o| o.id.0.as_ref() == CONFIG_ID_REASONING_EFFORT)
            .expect("effort selector present when the model supports effort");
        match &effort.kind {
            acp::SessionConfigKind::Select(select) => {
                assert_eq!(select.current_value.0.as_ref(), "low");
            }
            _ => panic!("effort must be a select"),
        }
    }

    #[test]
    fn acp_config_options_model_current_preserves_unlisted_value() {
        let models = [
            model("grok-build", "Grok Build"),
            model("grok-4.5", "Grok 4.5"),
        ];
        let options =
            build_acp_config_options(&models, &acp::ModelId::from("stale-model"), &[], None);
        let model = options
            .iter()
            .find(|o| o.id.0.as_ref() == CONFIG_ID_MODEL)
            .expect("model selector present");
        match &model.kind {
            acp::SessionConfigKind::Select(select) => {
                assert_eq!(select.current_value.0.as_ref(), "stale-model");
            }
            _ => panic!("model must be a select"),
        }
    }

    #[test]
    fn standard_acp_modes_cover_all_four_modes_and_parse_aliases() {
        let state = build_standard_acp_modes(ACP_MODE_AUTO);
        assert_eq!(state.current_mode_id.0.as_ref(), "auto");
        let ids: Vec<&str> = state
            .available_modes
            .iter()
            .map(|m| m.id.0.as_ref())
            .collect();
        assert_eq!(ids, vec!["default", "auto", "plan", "bypassPermissions"]);

        assert_eq!(
            StandardAcpMode::parse("default"),
            Some(StandardAcpMode::Default)
        );
        assert_eq!(StandardAcpMode::parse("auto"), Some(StandardAcpMode::Auto));
        assert_eq!(
            StandardAcpMode::parse("acceptEdits"),
            Some(StandardAcpMode::Auto)
        );
        assert_eq!(StandardAcpMode::parse("plan"), Some(StandardAcpMode::Plan));
        assert_eq!(
            StandardAcpMode::parse("bypassPermissions"),
            Some(StandardAcpMode::BypassPermissions)
        );
        assert_eq!(
            StandardAcpMode::parse("yolo"),
            Some(StandardAcpMode::BypassPermissions)
        );
        assert_eq!(StandardAcpMode::parse("browser_use"), None);
    }

    #[test]
    fn provider_config_option_formats_hints_and_tracks_active_provider() {
        let resp = crate::gbx_control::ProvidersResponse {
            active: "qoder".to_string(),
            providers: vec![
                crate::gbx_control::ProviderSummary {
                    name: "claude".to_string(),
                    kind: "oauth".to_string(),
                    protocol: "Anthropic".to_string(),
                    plan: "Claude Max".to_string(),
                    default_model: "claude-sonnet-4-6".to_string(),
                    models: vec!["claude-sonnet-4-6".to_string()],
                    model_options: vec![],
                    effort_level: "high".to_string(),
                    active: false,
                },
                crate::gbx_control::ProviderSummary {
                    name: "qoder".to_string(),
                    kind: "oauth".to_string(),
                    protocol: "OpenAI".to_string(),
                    plan: "Team Plan".to_string(),
                    default_model: "dfmodel".to_string(),
                    models: vec!["dfmodel".to_string()],
                    model_options: vec![crate::gbx_control::ModelOption {
                        id: "dfmodel".to_string(),
                        name: "DeepSeek-V4-Flash".to_string(),
                        ..Default::default()
                    }],
                    effort_level: String::new(),
                    active: true,
                },
            ],
        };

        let opt = build_provider_config_option(&resp).expect("provider option expected");
        assert_eq!(opt.id.0.as_ref(), CONFIG_ID_PROVIDER);
        assert_eq!(opt.name, "Provider");
        match &opt.kind {
            acp::SessionConfigKind::Select(select) => {
                assert_eq!(select.current_value.0.as_ref(), "qoder");
                let acp::SessionConfigSelectOptions::Ungrouped(items) = &select.options else {
                    panic!("expected ungrouped provider options");
                };
                assert_eq!(items.len(), 2);
                assert_eq!(items[0].value.0.as_ref(), "claude");
                assert_eq!(
                    items[0].description.as_deref(),
                    Some("Anthropic · Claude Max · default: claude-sonnet-4-6")
                );
                assert_eq!(items[1].value.0.as_ref(), "qoder");
                assert_eq!(
                    items[1].description.as_deref(),
                    Some("OpenAI · Team Plan · default: DeepSeek-V4-Flash")
                );
            }
            _ => panic!("provider must be a select"),
        }

        let empty = crate::gbx_control::ProvidersResponse::default();
        assert!(build_provider_config_option(&empty).is_none());
    }
}
