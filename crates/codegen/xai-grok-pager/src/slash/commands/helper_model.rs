//! `/helper-model` inspects or configures per-role helper models (`summary`,
//! `compact`, `classifier`, `subagent`) and the global helper model via
//! `GET`/`POST /gbx/v1/helper-model`.

use xai_grok_shell::gbx_control::HelperModelResponse;

use crate::acp::model_state::ModelState;
use crate::app::actions::Action;
use crate::gbx_i18n::t;
use crate::slash::command::{
    AppCtx, ArgItem, CommandExecCtx, CommandResult, SlashCommand, slash_meta,
};

pub const HELPER_ROLES: &[&str] = &["summary", "compact", "classifier", "subagent"];

pub struct HelperModelCommand;

impl SlashCommand for HelperModelCommand {
    slash_meta! {
        name: "helper-model",
        description: "Show or configure helper models for summary, compact, classifier, and subagent",
        usage: "/helper-model [show|clear|<role> <model|clear>|<model>] [--save]",
        takes_args: true,
        args_required: false,
        offered_when_session_less: true,
        arg_placeholder: "[show|clear|<role> <model|clear>|<model>] [--save]",
    }

    fn visible(&self, _ctx: &AppCtx) -> bool {
        xai_grok_shell::gbx_control::is_configured()
    }

    fn suggest_args(&self, ctx: &AppCtx, args_query: &str) -> Option<Vec<ArgItem>> {
        Some(suggest_args_from(ctx.models, args_query))
    }

    fn run(&self, ctx: &mut CommandExecCtx, args: &str) -> CommandResult {
        parse_helper_model_args(args, ctx.models)
    }
}

fn role_description(role: &str) -> &'static str {
    match role {
        "summary" => t(
            "会话标题、回合摘要与下一步建议",
            "Titles, turn summaries, and prompt suggestions",
        ),
        "compact" => t("上下文压缩总结", "Context compaction and summarization"),
        "classifier" => t("Auto 模式权限分类器", "Auto-mode permission classifier"),
        "subagent" => t(
            "子代理显式模型覆盖",
            "Explicit model override for spawned subagents",
        ),
        _ => "",
    }
}

fn is_role(token: &str) -> bool {
    HELPER_ROLES
        .iter()
        .any(|role| role.eq_ignore_ascii_case(token))
}

fn canonical_role(token: &str) -> Option<&'static str> {
    HELPER_ROLES
        .iter()
        .copied()
        .find(|role| role.eq_ignore_ascii_case(token))
}

fn resolve_model_token(raw: &str, models: &ModelState) -> String {
    let trimmed = raw.trim();
    if let Some(id) = models.resolve_by_name_or_id(trimmed) {
        return id.0.to_string();
    }
    trimmed.to_string()
}

fn split_role_prefix(args_query: &str) -> Option<(&'static str, &str)> {
    let trimmed = args_query.trim_start();
    for &role in HELPER_ROLES {
        if let Some(rest) = trimmed.get(role.len()..)
            && trimmed
                .get(..role.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(role))
            && rest.starts_with(char::is_whitespace)
        {
            return Some((role, rest.trim_start()));
        }
    }
    None
}

pub(crate) fn suggest_args_from(models: &ModelState, args_query: &str) -> Vec<ArgItem> {
    if let Some((role, _filter)) = split_role_prefix(args_query) {
        let mut items = Vec::with_capacity(models.available.len() + 1);
        items.push(ArgItem {
            display: "clear".to_string(),
            match_text: format!("{role} clear"),
            insert_text: format!("{role} clear"),
            description: t("清除该角色覆盖", "Clear this role override").to_string(),
        });
        for (id, info) in &models.available {
            items.push(ArgItem {
                display: info.name.clone(),
                match_text: format!("{role} {} {}", info.name, id.0),
                insert_text: format!("{role} {}", info.name),
                description: info.description.clone().unwrap_or_default(),
            });
        }
        return items;
    }

    let mut items = Vec::with_capacity(HELPER_ROLES.len() + models.available.len() + 2);
    items.push(ArgItem {
        display: "show".to_string(),
        match_text: "show".to_string(),
        insert_text: "show".to_string(),
        description: t("查看当前辅助模型配置", "Show current helper model bindings").to_string(),
    });
    items.push(ArgItem {
        display: "clear".to_string(),
        match_text: "clear".to_string(),
        insert_text: "clear".to_string(),
        description: t("清除全局辅助模型", "Clear global helper model").to_string(),
    });
    for &role in HELPER_ROLES {
        items.push(ArgItem {
            display: role.to_string(),
            match_text: role.to_string(),
            insert_text: format!("{role} "),
            description: role_description(role).to_string(),
        });
    }
    for (id, info) in &models.available {
        items.push(ArgItem {
            display: info.name.clone(),
            match_text: format!("{} {}", info.name, id.0),
            insert_text: info.name.clone(),
            description: info.description.clone().unwrap_or_default(),
        });
    }
    items
}

pub(crate) fn parse_helper_model_args(args: &str, models: &ModelState) -> CommandResult {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return CommandResult::Action(Action::ShowHelperModel);
    }

    let mut persist = false;
    let mut kept: Vec<&str> = Vec::new();
    for token in trimmed.split_whitespace() {
        match token {
            "--save" | "-s" | "--persist" => persist = true,
            other if other.starts_with('-') => {
                return CommandResult::Error(format!(
                    "{}: {other}. Usage: /helper-model [show|clear|<role> <model|clear>|<model>] [--save]",
                    t("未知选项", "Unknown flag"),
                ));
            }
            other => kept.push(other),
        }
    }

    if kept.is_empty() {
        return CommandResult::Error(
            t(
                "使用 --save 时需要指定模型或 clear。用法: /helper-model [show|clear|<role> <model|clear>|<model>] [--save]",
                "A model or clear target is required with --save. Usage: /helper-model [show|clear|<role> <model|clear>|<model>] [--save]",
            )
            .to_string(),
        );
    }

    let first = kept.first().copied().unwrap_or("");
    if kept.len() == 1
        && (first.eq_ignore_ascii_case("show")
            || first.eq_ignore_ascii_case("list")
            || first.eq_ignore_ascii_case("status"))
    {
        return CommandResult::Action(Action::ShowHelperModel);
    }

    if kept.len() == 1
        && (first.eq_ignore_ascii_case("clear")
            || first.eq_ignore_ascii_case("none")
            || first.eq_ignore_ascii_case("reset"))
    {
        return CommandResult::Action(Action::SetHelperModel {
            role: String::new(),
            model: String::new(),
            clear: true,
            persist,
        });
    }

    if let Some(role) = canonical_role(first) {
        let rest_tokens = kept.get(1..).unwrap_or(&[]);
        if rest_tokens.is_empty() {
            return CommandResult::Error(format!(
                "{}: /helper-model {role} <model|clear> [--save]",
                t("缺少模型参数。用法", "Missing model argument. Usage"),
            ));
        }
        let target = rest_tokens.join(" ");
        if target.eq_ignore_ascii_case("clear")
            || target.eq_ignore_ascii_case("none")
            || target.eq_ignore_ascii_case("reset")
        {
            return CommandResult::Action(Action::SetHelperModel {
                role: role.to_string(),
                model: String::new(),
                clear: true,
                persist,
            });
        }
        let resolved = resolve_model_token(&target, models);
        return CommandResult::Action(Action::SetHelperModel {
            role: role.to_string(),
            model: resolved,
            clear: false,
            persist,
        });
    }

    let target = kept.join(" ");
    let resolved = resolve_model_token(&target, models);
    CommandResult::Action(Action::SetHelperModel {
        role: String::new(),
        model: resolved,
        clear: false,
        persist,
    })
}

/// Format `HelperModelResponse` as a concise role -> model summary for scrollback.
pub(crate) fn format_helper_model_response(resp: &HelperModelResponse) -> String {
    let provider = if resp.provider.trim().is_empty() {
        "gbx"
    } else {
        resp.provider.trim()
    };
    let saved = if resp.persisted {
        t(" [已保存]", " [saved]")
    } else {
        ""
    };
    let global = if !resp.helper_model_name.trim().is_empty() {
        resp.helper_model_name.trim()
    } else if !resp.helper_model.trim().is_empty() {
        resp.helper_model.trim()
    } else {
        t("(未设置)", "(none)")
    };

    let mut lines = vec![format!(
        "{} ({provider}){saved}: {global}",
        t("辅助模型", "Helper model"),
    )];
    for &role in HELPER_ROLES {
        let value = match resp.roles.get(role) {
            Some(binding) => {
                let name = if !binding.model_name.trim().is_empty() {
                    binding.model_name.trim()
                } else {
                    binding.model.trim()
                };
                if name.is_empty() {
                    t("(主模型)", "(main model)").to_string()
                } else if binding.inherited {
                    format!("{name} {}", t("(继承)", "(inherited)"))
                } else {
                    name.to_string()
                }
            }
            None => t("(主模型)", "(main model)").to_string(),
        };
        lines.push(format!("  {role:<11} → {value}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol as acp;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use xai_grok_shell::gbx_control::HelperRoleBinding;

    fn sample_models() -> ModelState {
        let mut state = ModelState::default();
        let lite_id = acp::ModelId::new(Arc::from("qmodel"));
        state.available.insert(
            lite_id.clone(),
            acp::ModelInfo::new(lite_id, "Qwen Lite".to_string())
                .description(Some("0.3×".to_string())),
        );
        let free_id = acp::ModelId::new(Arc::from("fmodel"));
        state.available.insert(
            free_id.clone(),
            acp::ModelInfo::new(free_id, "Flash Free".to_string())
                .description(Some("0× (free)".to_string())),
        );
        state
    }

    #[test]
    fn parse_show_global_role_clear_and_save() {
        let models = sample_models();
        assert!(matches!(
            parse_helper_model_args("", &models),
            CommandResult::Action(Action::ShowHelperModel)
        ));
        assert!(matches!(
            parse_helper_model_args("show", &models),
            CommandResult::Action(Action::ShowHelperModel)
        ));
        match parse_helper_model_args("Qwen Lite --save", &models) {
            CommandResult::Action(Action::SetHelperModel {
                role,
                model,
                clear,
                persist,
            }) => {
                assert!(role.is_empty());
                assert_eq!(model, "qmodel");
                assert!(!clear);
                assert!(persist);
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse_helper_model_args("compact Flash Free", &models) {
            CommandResult::Action(Action::SetHelperModel {
                role,
                model,
                clear,
                persist,
            }) => {
                assert_eq!(role, "compact");
                assert_eq!(model, "fmodel");
                assert!(!clear);
                assert!(!persist);
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse_helper_model_args("summary clear --save", &models) {
            CommandResult::Action(Action::SetHelperModel {
                role,
                model,
                clear,
                persist,
            }) => {
                assert_eq!(role, "summary");
                assert!(model.is_empty());
                assert!(clear);
                assert!(persist);
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse_helper_model_args("clear", &models) {
            CommandResult::Action(Action::SetHelperModel {
                role,
                clear,
                persist,
                ..
            }) => {
                assert!(role.is_empty());
                assert!(clear);
                assert!(!persist);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            parse_helper_model_args("subagent", &models),
            CommandResult::Error(_)
        ));
    }

    #[test]
    fn suggest_args_offers_roles_and_multipliers() {
        let models = sample_models();
        let top = suggest_args_from(&models, "");
        assert!(
            top.iter()
                .any(|i| i.display == "summary" && i.insert_text == "summary ")
        );
        assert!(
            top.iter()
                .any(|i| i.display == "Qwen Lite" && i.description == "0.3×")
        );

        let role_stage = suggest_args_from(&models, "compact ");
        assert_eq!(role_stage[0].insert_text, "compact clear");
        assert!(
            role_stage
                .iter()
                .any(|i| i.insert_text == "compact Flash Free" && i.description == "0× (free)")
        );
    }

    #[test]
    fn format_response_displays_roles_and_inheritance() {
        let mut roles = BTreeMap::new();
        roles.insert(
            "summary".into(),
            HelperRoleBinding {
                model: "qmodel".into(),
                model_name: "Qwen Lite".into(),
                inherited: true,
            },
        );
        roles.insert(
            "compact".into(),
            HelperRoleBinding {
                model: "fmodel".into(),
                model_name: "Flash Free".into(),
                inherited: false,
            },
        );
        let resp = HelperModelResponse {
            provider: "qoder".into(),
            helper_model: "qmodel".into(),
            helper_model_name: "Qwen Lite".into(),
            roles,
            persisted: true,
        };
        let rendered = format_helper_model_response(&resp);
        assert!(rendered.contains("qoder"), "{rendered}");
        assert!(rendered.contains("Qwen Lite"), "{rendered}");
        assert!(rendered.contains("Flash Free"), "{rendered}");
        assert!(rendered.contains("summary"), "{rendered}");
        assert!(rendered.contains("subagent"), "{rendered}");
    }
}
