//! `/provider` (alias `/p`) opens an interactive 3-stage chained picker mirroring `/model`:
//! 1. Pick a configured `gbx` provider (`Pick provider`).
//! 2. Pick a model for that provider with human-facing display names (`Pick model`).
//!    For the currently active provider this links directly to `ctx.models` (`ModelState`).
//! 3. If the chosen model supports reasoning effort, pick the effort level (`Pick reasoning effort`).
//!
//! Direct CLI-style invocations also work:
//! - `/provider <name>`
//! - `/provider <name> <model>`
//! - `/provider <name> <model> <effort>`
//! - `/provider <name> [model] [effort] --save`
//! - `/provider list`

use xai_grok_shell::gbx_control::{ProviderSummary, ProvidersResponse, format_rate_multiplier};
use xai_grok_shell::sampling::types::{
    ReasoningEffort, ReasoningEffortOption, supports_reasoning_effort_meta,
};

use crate::acp::model_state::ModelState;
use crate::app::actions::Action;
use crate::slash::command::{
    AppCtx, ArgItem, CommandExecCtx, CommandResult, SlashCommand, slash_meta,
};
use crate::slash::commands::effort_levels::{
    build_effort_arg_items, effort_description, legacy_effort_options,
};

pub struct ProviderCommand;

impl SlashCommand for ProviderCommand {
    slash_meta! {
        name: "provider",
        aliases: ["p"],
        description: "Switch active gbx provider, model, and effort",
        usage: "/provider <provider> [model] [effort] [--save]",
        takes_args: true,
        args_required: true,
        offered_when_session_less: true,
        arg_placeholder: "<provider> [model] [effort]",
    }

    fn visible(&self, _ctx: &AppCtx) -> bool {
        xai_grok_shell::gbx_control::is_configured()
    }

    fn suggest_args(&self, ctx: &AppCtx, args_query: &str) -> Option<Vec<ArgItem>> {
        let cached = xai_grok_shell::gbx_control::cached_providers()?;
        suggest_args_from(&cached, ctx.models, args_query)
    }

    fn preselected_arg(&self, ctx: &AppCtx, args_query: &str) -> Option<String> {
        let cached = xai_grok_shell::gbx_control::cached_providers()?;
        preselected_arg_from(&cached, ctx.models, args_query)
    }

    fn run(&self, ctx: &mut CommandExecCtx, args: &str) -> CommandResult {
        let trimmed = args.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("list") || trimmed == "--list" {
            return CommandResult::Action(Action::ListProviders);
        }

        // Pull `--save` / `-s` / `--persist` out from anywhere without disturbing multi-word model names.
        let mut persist = false;
        let mut kept_tokens: Vec<&str> = Vec::new();
        for token in trimmed.split_whitespace() {
            match token {
                "--save" | "-s" | "--persist" => persist = true,
                other if other.starts_with('-') => {
                    return CommandResult::Error(format!(
                        "Unknown flag: {other}. Usage: /provider <provider> [model] [effort] [--save]"
                    ));
                }
                other => kept_tokens.push(other),
            }
        }
        if kept_tokens.is_empty() {
            return CommandResult::Error(
                "Provider name is required with --save. Usage: /provider <provider> [model] [effort] [--save]"
                    .into(),
            );
        }

        let cleaned = kept_tokens.join(" ");
        let cached = xai_grok_shell::gbx_control::cached_providers();
        parse_run_args(&cleaned, persist, cached.as_ref(), ctx.models)
    }
}

/// Modal picker header for `/provider`, following the 3-stage chain.
pub(crate) fn picker_title(models: &ModelState, args_query: &str) -> &'static str {
    if let Some(cached) = xai_grok_shell::gbx_control::cached_providers() {
        return picker_title_from(&cached, models, args_query);
    }
    crate::gbx_i18n::t("选择 Provider", "Pick provider")
}

fn picker_title_from(
    providers: &ProvidersResponse,
    ctx_models: &ModelState,
    args_query: &str,
) -> &'static str {
    match chained_phase(providers, ctx_models, args_query) {
        Some(ChainedPhase::Effort { .. }) => {
            crate::gbx_i18n::t("选择推理强度", "Pick reasoning effort")
        }
        Some(ChainedPhase::Model { .. }) => crate::gbx_i18n::t("选择模型", "Pick model"),
        None => crate::gbx_i18n::t("选择 Provider", "Pick provider"),
    }
}

/// Step back one level in the `ArgPicker` modal (`Effort` -> `Model` -> `Provider`).
/// Returns `Some(next_args_query)` when a parent level exists, or `None` at Stage 1.
pub(crate) fn step_back_query(models: &ModelState, args_query: &str) -> Option<String> {
    if args_query.is_empty() {
        return None;
    }
    if let Some(cached) = xai_grok_shell::gbx_control::cached_providers()
        && let Some(ChainedPhase::Effort {
            provider_prefix, ..
        }) = chained_phase(&cached, models, args_query)
    {
        return Some(format!("{provider_prefix} "));
    }
    Some(String::new())
}

#[derive(Debug, Clone)]
struct ResolvedModel {
    id: String,
    name: String,
    description: String,
    is_current: bool,
    is_default: bool,
    effort_options: Vec<ReasoningEffortOption>,
    current_effort: Option<ReasoningEffort>,
    default_effort: Option<ReasoningEffort>,
}

impl ResolvedModel {
    fn supports_effort(&self) -> bool {
        !self.effort_options.is_empty()
    }
}

enum ChainedPhase {
    Model {
        provider_prefix: String,
        models: Vec<ResolvedModel>,
        filter: String,
    },
    Effort {
        provider_prefix: String,
        model: ResolvedModel,
        prefix: String,
        filter: String,
    },
}

fn effective_models_for_provider(
    p: &ProviderSummary,
    ctx_models: &ModelState,
) -> Vec<ResolvedModel> {
    // Active provider links directly to live `ModelState` (exact parity with `/model`).
    if p.active && !ctx_models.available.is_empty() {
        let current_id = ctx_models.current.as_ref();
        return ctx_models
            .available
            .iter()
            .map(|(id, info)| {
                let is_current = current_id == Some(id);
                let supports = supports_reasoning_effort_meta(info.meta.as_ref());
                let effort_options = if supports {
                    let opts = ctx_models.reasoning_effort_options_for(id);
                    if opts.is_empty() {
                        legacy_effort_options()
                    } else {
                        opts
                    }
                } else {
                    Vec::new()
                };
                let default_effort = ctx_models
                    .preselected_effort_option_for(id)
                    .map(|opt| opt.value);
                ResolvedModel {
                    id: id.0.to_string(),
                    name: info.name.clone(),
                    description: info.description.clone().unwrap_or_default(),
                    is_current,
                    is_default: id.0.eq_ignore_ascii_case(p.default_model.trim()),
                    effort_options,
                    current_effort: is_current.then_some(ctx_models.reasoning_effort).flatten(),
                    default_effort,
                }
            })
            .collect();
    }

    // Other providers use rich `model_options` from `GET /gbx/v1/providers`.
    let default_lower = p.default_model.trim().to_ascii_lowercase();
    if !p.model_options.is_empty() {
        return p
            .model_options
            .iter()
            .filter(|opt| !opt.id.trim().is_empty())
            .map(|opt| {
                let id = opt.id.trim().to_string();
                let name = if opt.name.trim().is_empty() {
                    id.clone()
                } else {
                    opt.name.trim().to_string()
                };
                let default_effort = opt
                    .default_effort
                    .trim()
                    .parse::<ReasoningEffort>()
                    .ok()
                    .or_else(|| p.effort_level.trim().parse::<ReasoningEffort>().ok());
                let effort_options = if opt.supports_effort {
                    let mut parsed: Vec<ReasoningEffortOption> = opt
                        .effort_levels
                        .iter()
                        .filter_map(|lvl| {
                            let val = lvl.trim().parse::<ReasoningEffort>().ok()?;
                            Some(ReasoningEffortOption {
                                id: val.as_ref().to_string(),
                                value: val,
                                label: val.to_string(),
                                description: Some(effort_description(val).to_string()),
                                default: default_effort == Some(val),
                            })
                        })
                        .collect();
                    if parsed.is_empty() {
                        parsed = legacy_effort_options();
                    }
                    parsed
                } else {
                    Vec::new()
                };
                ResolvedModel {
                    is_default: !default_lower.is_empty()
                        && id.to_ascii_lowercase() == default_lower,
                    id,
                    name,
                    description: opt
                        .rate_multiplier
                        .filter(|r| r.is_finite() && *r >= 0.0)
                        .map(format_rate_multiplier)
                        .unwrap_or_default(),
                    is_current: false,
                    effort_options,
                    current_effort: None,
                    default_effort,
                }
            })
            .collect();
    }

    // Fallback for plain model ID lists.
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in std::iter::once(p.default_model.as_str()).chain(p.models.iter().map(String::as_str))
    {
        let trimmed = raw.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_ascii_lowercase()) {
            continue;
        }
        out.push(ResolvedModel {
            is_default: !default_lower.is_empty() && trimmed.to_ascii_lowercase() == default_lower,
            id: trimmed.to_string(),
            name: trimmed.to_string(),
            description: String::new(),
            is_current: false,
            effort_options: Vec::new(),
            current_effort: None,
            default_effort: None,
        });
    }
    out
}

fn split_on_key<'a>(args: &'a str, key: &str) -> Option<&'a str> {
    let rest = args.get(key.len()..)?;
    if args
        .get(..key.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(key))
        && rest.starts_with(char::is_whitespace)
    {
        Some(rest)
    } else {
        None
    }
}

fn match_provider_prefix<'a>(
    providers: &'a ProvidersResponse,
    args_query: &'a str,
) -> Option<(&'a ProviderSummary, &'a str)> {
    let mut best: Option<(&'a ProviderSummary, &str)> = None;
    for p in &providers.providers {
        if best.is_some_and(|(prev, _)| prev.name.len() >= p.name.len()) {
            continue;
        }
        if let Some(rest) = split_on_key(args_query, &p.name) {
            best = Some((p, rest));
        }
    }
    best
}

fn match_model_prefix<'a>(
    models: &'a [ResolvedModel],
    rest_trimmed: &'a str,
) -> Option<(&'a ResolvedModel, &'a str, &'a str)> {
    let mut best: Option<(&'a ResolvedModel, &'a str, &'a str)> = None;
    for m in models {
        for key in [m.name.as_str(), m.id.as_str()] {
            if best.is_some_and(|(_, prev_key, _)| prev_key.len() >= key.len()) {
                continue;
            }
            if let Some(tail) = split_on_key(rest_trimmed, key) {
                best = Some((m, key, tail));
            }
        }
    }
    best
}

fn chained_phase(
    providers: &ProvidersResponse,
    ctx_models: &ModelState,
    args_query: &str,
) -> Option<ChainedPhase> {
    let (provider, rest) = match_provider_prefix(providers, args_query)?;
    let models = effective_models_for_provider(provider, ctx_models);
    if models.is_empty() {
        return None;
    }

    let rest_trimmed = rest.trim_start();
    if let Some((model, model_key, tail)) = match_model_prefix(&models, rest_trimmed) {
        if model.supports_effort() {
            let effort_trimmed = tail.trim_start();
            // Stop suggesting once effort token is committed with trailing whitespace (e.g. for `--save`).
            if !effort_trimmed.is_empty()
                && (effort_trimmed.contains(char::is_whitespace)
                    || tail.ends_with(char::is_whitespace))
            {
                return None;
            }
            return Some(ChainedPhase::Effort {
                provider_prefix: provider.name.clone(),
                model: model.clone(),
                prefix: format!("{} {model_key}", provider.name),
                filter: effort_trimmed.to_string(),
            });
        }
        return None;
    }

    Some(ChainedPhase::Model {
        provider_prefix: provider.name.clone(),
        models,
        filter: rest_trimmed.to_string(),
    })
}

/// Case-insensitive subsequence match (same semantics as fuzzy filter, scoped ONLY to the current stage token).
fn matches_stage_filter(candidate: &str, filter: &str) -> bool {
    let filter = filter.trim();
    if filter.is_empty() {
        return true;
    }
    let mut needle = filter.chars().flat_map(char::to_lowercase).peekable();
    for ch in candidate.chars().flat_map(char::to_lowercase) {
        if needle.peek() == Some(&ch) {
            needle.next();
            if needle.peek().is_none() {
                return true;
            }
        }
    }
    needle.peek().is_none()
}

fn suggest_args_from(
    providers: &ProvidersResponse,
    ctx_models: &ModelState,
    args_query: &str,
) -> Option<Vec<ArgItem>> {
    if providers.providers.is_empty() {
        return None;
    }
    match chained_phase(providers, ctx_models, args_query) {
        Some(ChainedPhase::Effort {
            model,
            prefix,
            filter,
            ..
        }) => {
            let filtered_opts: Vec<ReasoningEffortOption> = model
                .effort_options
                .iter()
                .filter(|opt| {
                    matches_stage_filter(&opt.label, &filter)
                        || matches_stage_filter(&opt.id, &filter)
                })
                .cloned()
                .collect();
            let items = build_effort_arg_items(
                &filtered_opts,
                model.current_effort,
                model.is_current,
                |opt| format!("{prefix} {}", opt.id),
            );
            Some(items)
        }
        Some(ChainedPhase::Model {
            provider_prefix,
            models,
            filter,
        }) => {
            let items: Vec<ArgItem> = models
                .into_iter()
                .filter(|m| {
                    matches_stage_filter(&m.name, &filter) || matches_stage_filter(&m.id, &filter)
                })
                .map(|m| {
                    let suffix = if m.is_current {
                        " (current)"
                    } else if m.is_default {
                        " (default)"
                    } else {
                        ""
                    };
                    let display = format!("{}{suffix}", m.name);
                    let insert_text = if m.supports_effort() {
                        format!("{provider_prefix} {} ", m.name)
                    } else {
                        format!("{provider_prefix} {}", m.name)
                    };
                    ArgItem {
                        display,
                        match_text: format!("{provider_prefix} {} {}", m.name, m.id),
                        insert_text,
                        description: m.description,
                    }
                })
                .collect();
            Some(items)
        }
        None => Some(build_provider_items(providers, ctx_models)),
    }
}

fn preselected_arg_from(
    providers: &ProvidersResponse,
    ctx_models: &ModelState,
    args_query: &str,
) -> Option<String> {
    match chained_phase(providers, ctx_models, args_query) {
        Some(ChainedPhase::Effort {
            model,
            prefix,
            filter,
            ..
        }) => {
            if !filter.is_empty() {
                return None;
            }
            let target_effort = model
                .current_effort
                .or(model.default_effort)
                .or_else(|| {
                    model
                        .effort_options
                        .iter()
                        .find(|o| o.default)
                        .map(|o| o.value)
                })
                .or_else(|| model.effort_options.first().map(|o| o.value))?;
            let opt = model
                .effort_options
                .iter()
                .find(|o| o.value == target_effort)?;
            Some(format!("{prefix} {}", opt.id))
        }
        Some(ChainedPhase::Model {
            provider_prefix,
            models,
            filter,
        }) => {
            if !filter.is_empty() {
                return None;
            }
            let target = models
                .iter()
                .find(|m| m.is_current)
                .or_else(|| models.iter().find(|m| m.is_default))
                .or_else(|| models.first())?;
            if target.supports_effort() {
                Some(format!("{provider_prefix} {} ", target.name))
            } else {
                Some(format!("{provider_prefix} {}", target.name))
            }
        }
        None => {
            if !args_query.trim().is_empty() {
                return None;
            }
            let active = providers.providers.iter().find(|p| p.active)?;
            Some(provider_insert_text(active, ctx_models))
        }
    }
}

fn provider_insert_text(p: &ProviderSummary, ctx_models: &ModelState) -> String {
    if effective_models_for_provider(p, ctx_models).is_empty() {
        p.name.clone()
    } else {
        // Trailing space makes Enter advance to the chained model sub-menu instead of submitting.
        format!("{} ", p.name)
    }
}

fn default_model_display(p: &ProviderSummary, ctx_models: &ModelState) -> String {
    let models = effective_models_for_provider(p, ctx_models);
    if let Some(cur) = models.iter().find(|m| m.is_current) {
        return cur.name.clone();
    }
    if let Some(def) = models.iter().find(|m| m.is_default) {
        return def.name.clone();
    }
    if let Some(first) = models.first() {
        return first.name.clone();
    }
    p.default_model.clone()
}

fn build_provider_items(providers: &ProvidersResponse, ctx_models: &ModelState) -> Vec<ArgItem> {
    providers
        .providers
        .iter()
        .map(|p| {
            let display = if p.active {
                format!("{} (current)", p.name)
            } else {
                p.name.clone()
            };
            let mut detail = Vec::new();
            if !p.protocol.is_empty() {
                detail.push(p.protocol.clone());
            }
            if !p.plan.is_empty() {
                detail.push(p.plan.clone());
            }
            let def_label = default_model_display(p, ctx_models);
            if !def_label.is_empty() {
                detail.push(def_label);
            }
            ArgItem {
                display,
                match_text: p.name.clone(),
                insert_text: provider_insert_text(p, ctx_models),
                description: detail.join(" · "),
            }
        })
        .collect()
}

fn parse_run_args(
    cleaned: &str,
    persist: bool,
    cached: Option<&ProvidersResponse>,
    ctx_models: &ModelState,
) -> CommandResult {
    // Resolve `<provider>` first (exact/case-insensitive against cached providers, else first token).
    let (provider_name, provider_opt, rest) = if let Some(providers) = cached {
        if let Some((p, tail)) = match_provider_prefix(providers, cleaned) {
            (p.name.clone(), Some(p), tail.trim())
        } else if let Some(p) = providers
            .providers
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(cleaned))
        {
            (p.name.clone(), Some(p), "")
        } else {
            let mut parts = cleaned.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("").to_string();
            let tail = parts.next().unwrap_or("").trim();
            (name, None, tail)
        }
    } else {
        let mut parts = cleaned.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("").to_string();
        let tail = parts.next().unwrap_or("").trim();
        (name, None, tail)
    };

    if rest.is_empty() {
        return CommandResult::Action(Action::SwitchProvider {
            name: provider_name,
            model: None,
            effort: None,
            persist,
        });
    }

    // Resolve `[model] [effort]` using the provider's catalog when available (handles multi-word display names).
    if let Some(provider) = provider_opt {
        let models = effective_models_for_provider(provider, ctx_models);
        // Full-string exact match on display name or ID (no effort suffix).
        if let Some(m) = models
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(rest) || m.id.eq_ignore_ascii_case(rest))
        {
            return CommandResult::Action(Action::SwitchProvider {
                name: provider_name,
                model: Some(m.id.clone()),
                effort: None,
                persist,
            });
        }
        // Prefix match `<model> <effort>`.
        if let Some((m, _, tail)) = match_model_prefix(&models, rest) {
            let effort_tok = tail.trim();
            if effort_tok.is_empty() {
                return CommandResult::Action(Action::SwitchProvider {
                    name: provider_name,
                    model: Some(m.id.clone()),
                    effort: None,
                    persist,
                });
            }
            if let Ok(parsed) = effort_tok.parse::<ReasoningEffort>() {
                return CommandResult::Action(Action::SwitchProvider {
                    name: provider_name,
                    model: Some(m.id.clone()),
                    effort: Some(parsed.as_ref().to_string()),
                    persist,
                });
            }
            return CommandResult::Error(format!(
                "Unknown effort level: {effort_tok}. Expected one of low, medium, high, xhigh, max."
            ));
        }
    }

    // Fallback positional split when catalog isn't cached or user passed a custom model ID.
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    match tokens.as_slice() {
        [model] => CommandResult::Action(Action::SwitchProvider {
            name: provider_name,
            model: Some((*model).to_string()),
            effort: None,
            persist,
        }),
        [model, effort_tok] => match effort_tok.parse::<ReasoningEffort>() {
            Ok(parsed) => CommandResult::Action(Action::SwitchProvider {
                name: provider_name,
                model: Some((*model).to_string()),
                effort: Some(parsed.as_ref().to_string()),
                persist,
            }),
            Err(_) => CommandResult::Error(format!(
                "Unknown effort level: {effort_tok}. Expected one of low, medium, high, xhigh, max."
            )),
        },
        _ => CommandResult::Error(
            "Too many arguments. Usage: /provider <provider> [model] [effort] [--save]".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol as acp;
    use std::sync::Arc;
    use xai_grok_shell::gbx_control::ModelOption;

    fn sample_providers() -> ProvidersResponse {
        ProvidersResponse {
            active: "qoder-yuwenhaibo@foxmail.com".to_string(),
            providers: vec![
                ProviderSummary {
                    name: "qoder-yuwenhaibo@foxmail.com".to_string(),
                    kind: "oauth".to_string(),
                    protocol: "Qoder".to_string(),
                    plan: "Qoder".to_string(),
                    default_model: "auto".to_string(),
                    models: vec![
                        "auto".to_string(),
                        "ultimate".to_string(),
                        "cmodel".to_string(),
                    ],
                    model_options: vec![
                        ModelOption {
                            id: "auto".to_string(),
                            name: "Auto".to_string(),
                            supports_effort: false,
                            effort_levels: vec![],
                            default_effort: String::new(),
                            rate_multiplier: None,
                            rate_unit: String::new(),
                            ..Default::default()
                        },
                        ModelOption {
                            id: "ultimate".to_string(),
                            name: "Ultimate".to_string(),
                            supports_effort: true,
                            effort_levels: vec!["low".into(), "medium".into(), "high".into()],
                            default_effort: "high".to_string(),
                            rate_multiplier: Some(2.0),
                            rate_unit: "credits".to_string(),
                            ..Default::default()
                        },
                        ModelOption {
                            id: "cmodel".to_string(),
                            name: "Sonus".to_string(),
                            supports_effort: true,
                            effort_levels: vec!["medium".into(), "high".into()],
                            default_effort: "high".to_string(),
                            rate_multiplier: Some(0.3),
                            rate_unit: "credits".to_string(),
                            ..Default::default()
                        },
                    ],
                    effort_level: String::new(),
                    active: true,
                },
                ProviderSummary {
                    name: "relay".to_string(),
                    kind: "api".to_string(),
                    protocol: "Responses".to_string(),
                    plan: "Pro".to_string(),
                    default_model: "gpt-5.4".to_string(),
                    models: vec!["gpt-5.4".to_string()],
                    model_options: vec![ModelOption {
                        id: "gpt-5.4".to_string(),
                        name: "GPT-5.4".to_string(),
                        supports_effort: true,
                        effort_levels: vec![
                            "low".into(),
                            "medium".into(),
                            "high".into(),
                            "xhigh".into(),
                        ],
                        default_effort: "high".to_string(),
                        rate_multiplier: None,
                        rate_unit: String::new(),
                        ..Default::default()
                    }],
                    effort_level: String::new(),
                    active: false,
                },
            ],
        }
    }

    fn live_models_state() -> ModelState {
        let mut state = ModelState::default();
        let auto_id = acp::ModelId::new(Arc::from("auto"));
        state.available.insert(
            auto_id.clone(),
            acp::ModelInfo::new(auto_id.clone(), "Auto".to_string()),
        );
        let ult_id = acp::ModelId::new(Arc::from("ultimate"));
        let mut meta = serde_json::Map::new();
        meta.insert(
            "supportsReasoningEffort".into(),
            serde_json::Value::Bool(true),
        );
        state.available.insert(
            ult_id.clone(),
            acp::ModelInfo::new(ult_id, "Ultimate".to_string())
                .meta(serde_json::Value::Object(meta.clone()).as_object().cloned()),
        );
        let sonus_id = acp::ModelId::new(Arc::from("cmodel"));
        state.available.insert(
            sonus_id.clone(),
            acp::ModelInfo::new(sonus_id, "Sonus".to_string())
                .meta(serde_json::Value::Object(meta).as_object().cloned()),
        );
        state.current = Some(auto_id);
        state
    }

    #[test]
    fn stage2_uses_display_names_and_filters_only_on_model_token() {
        let providers = sample_providers();
        let live = live_models_state();
        // Typing "u" after provider containing "u" ("yuwenhaibo") must filter strictly by model name/id.
        let items = suggest_args_from(&providers, &live, "qoder-yuwenhaibo@foxmail.com u").unwrap();
        let displays: Vec<&str> = items.iter().map(|i| i.display.as_str()).collect();
        assert_eq!(displays, vec!["Auto (current)", "Ultimate", "Sonus"]);
        // Ultimate supports reasoning effort -> trailing space chains to Stage 3.
        assert_eq!(
            items[1].insert_text,
            "qoder-yuwenhaibo@foxmail.com Ultimate "
        );
        // Auto does not support effort -> submits directly.
        assert_eq!(items[0].insert_text, "qoder-yuwenhaibo@foxmail.com Auto");
    }

    #[test]
    fn stage3_chains_into_reasoning_effort_for_both_active_and_other_providers() {
        let providers = sample_providers();
        let live = live_models_state();

        // Active provider linked to ModelState:
        assert_eq!(
            picker_title_from(&providers, &live, "qoder-yuwenhaibo@foxmail.com Ultimate "),
            "Pick reasoning effort"
        );
        let efforts =
            suggest_args_from(&providers, &live, "qoder-yuwenhaibo@foxmail.com Ultimate ").unwrap();
        assert!(!efforts.is_empty());
        assert!(
            efforts
                .iter()
                .any(|e| e.insert_text == "qoder-yuwenhaibo@foxmail.com Ultimate high")
        );

        // Inactive provider using ModelOption effort_levels from gbx:
        assert_eq!(
            picker_title_from(&providers, &live, "relay GPT-5.4 "),
            "Pick reasoning effort"
        );
        let relay_efforts = suggest_args_from(&providers, &live, "relay GPT-5.4 ").unwrap();
        assert_eq!(relay_efforts.len(), 4);
        assert_eq!(
            preselected_arg_from(&providers, &live, "relay GPT-5.4 ").as_deref(),
            Some("relay GPT-5.4 high")
        );
    }

    #[test]
    fn parse_run_args_resolves_display_name_and_effort() {
        let providers = sample_providers();
        let live = live_models_state();
        match parse_run_args(
            "qoder-yuwenhaibo@foxmail.com Sonus high",
            false,
            Some(&providers),
            &live,
        ) {
            CommandResult::Action(Action::SwitchProvider {
                name,
                model,
                effort,
                persist,
            }) => {
                assert_eq!(name, "qoder-yuwenhaibo@foxmail.com");
                assert_eq!(model.as_deref(), Some("cmodel"));
                assert_eq!(effort.as_deref(), Some("high"));
                assert!(!persist);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn stage2_surfaces_multipliers_only_when_present_for_active_and_inactive_providers() {
        let mut providers = sample_providers();
        // Add an inactive provider with mixed priced/free/plain models.
        providers.providers.push(ProviderSummary {
            name: "kiro".to_string(),
            kind: "oauth".to_string(),
            protocol: "Kiro".to_string(),
            plan: "Pro".to_string(),
            default_model: "sonnet".to_string(),
            models: vec!["sonnet".into(), "free-mini".into(), "plain".into()],
            model_options: vec![
                ModelOption {
                    id: "sonnet".into(),
                    name: "Claude Sonnet".into(),
                    supports_effort: false,
                    effort_levels: vec![],
                    default_effort: String::new(),
                    rate_multiplier: Some(0.6),
                    rate_unit: "credits".into(),
                    ..Default::default()
                },
                ModelOption {
                    id: "free-mini".into(),
                    name: "Mini".into(),
                    supports_effort: false,
                    effort_levels: vec![],
                    default_effort: String::new(),
                    rate_multiplier: Some(0.0),
                    rate_unit: "credits".into(),
                    ..Default::default()
                },
                ModelOption {
                    id: "plain".into(),
                    name: "Plain".into(),
                    supports_effort: false,
                    effort_levels: vec![],
                    default_effort: String::new(),
                    rate_multiplier: None,
                    rate_unit: String::new(),
                    ..Default::default()
                },
            ],
            effort_level: String::new(),
            active: false,
        });

        // Active provider reads descriptions straight from live ModelState (populated by /v1/models).
        let mut live = live_models_state();
        if let Some(info) = live
            .available
            .get_mut(&acp::ModelId::new(Arc::from("ultimate")))
        {
            info.description = Some("2×".to_string());
        }
        if let Some(info) = live
            .available
            .get_mut(&acp::ModelId::new(Arc::from("cmodel")))
        {
            info.description = Some("0.3×".to_string());
        }

        let active_items =
            suggest_args_from(&providers, &live, "qoder-yuwenhaibo@foxmail.com ").unwrap();
        let active_descs: Vec<(&str, &str)> = active_items
            .iter()
            .map(|i| (i.display.as_str(), i.description.as_str()))
            .collect();
        assert_eq!(
            active_descs,
            vec![
                ("Auto (current)", ""),
                ("Ultimate", "2×"),
                ("Sonus", "0.3×"),
            ]
        );

        // Inactive provider with multipliers formats them and leaves absent ones blank.
        let kiro_items = suggest_args_from(&providers, &live, "kiro ").unwrap();
        let kiro_descs: Vec<(&str, &str)> = kiro_items
            .iter()
            .map(|i| (i.display.as_str(), i.description.as_str()))
            .collect();
        assert_eq!(
            kiro_descs,
            vec![
                ("Claude Sonnet (default)", "0.6×"),
                ("Mini", "0× (free)"),
                ("Plain", ""),
            ]
        );

        // Inactive provider without multipliers keeps descriptions empty.
        let relay_items = suggest_args_from(&providers, &live, "relay ").unwrap();
        assert_eq!(relay_items[0].description, "");
    }
}
