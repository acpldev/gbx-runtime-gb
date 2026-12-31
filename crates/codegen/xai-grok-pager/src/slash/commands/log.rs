//! `/log [on|off|info|debug|path]` inspects or dynamically toggles live proxy
//! session logging via `GET`/`POST /gbx/v1/log`.

use xai_grok_shell::gbx_control::LogStateResponse;

use crate::app::actions::Action;
use crate::gbx_i18n::t;
use crate::slash::command::{
    AppCtx, ArgItem, CommandExecCtx, CommandResult, SlashCommand, slash_meta,
};

pub struct LogCommand;

impl SlashCommand for LogCommand {
    slash_meta! {
        name: "log",
        description: "Show or toggle gbx proxy session logging (on|off|info|debug|path)",
        usage: "/log [on|off|info|debug|path]",
        takes_args: true,
        args_required: false,
        offered_when_session_less: true,
        arg_placeholder: "[on|off|info|debug|path]",
    }

    fn visible(&self, _ctx: &AppCtx) -> bool {
        xai_grok_shell::gbx_control::is_configured()
    }

    fn suggest_args(&self, _ctx: &AppCtx, _args_query: &str) -> Option<Vec<ArgItem>> {
        Some(suggest_log_args())
    }

    fn run(&self, _ctx: &mut CommandExecCtx, args: &str) -> CommandResult {
        parse_log_args(args)
    }
}

pub(crate) fn suggest_log_args() -> Vec<ArgItem> {
    vec![
        ArgItem {
            display: "path".into(),
            match_text: "path".into(),
            insert_text: "path".into(),
            description: t(
                "显示当前日志级别与文件路径",
                "Show current log level and file path",
            )
            .into(),
        },
        ArgItem {
            display: "on".into(),
            match_text: "on".into(),
            insert_text: "on".into(),
            description: t(
                "开启调试日志（debug 别名）",
                "Enable debug logging (alias for debug)",
            )
            .into(),
        },
        ArgItem {
            display: "debug".into(),
            match_text: "debug".into(),
            insert_text: "debug".into(),
            description: t(
                "记录完整请求/响应调试日志",
                "Verbose request/response debug logging",
            )
            .into(),
        },
        ArgItem {
            display: "info".into(),
            match_text: "info".into(),
            insert_text: "info".into(),
            description: t("仅记录请求摘要与错误", "Request summary and error logging").into(),
        },
        ArgItem {
            display: "off".into(),
            match_text: "off".into(),
            insert_text: "off".into(),
            description: t("关闭当前会话代理日志", "Disable proxy session logging").into(),
        },
    ]
}

pub(crate) fn parse_log_args(args: &str) -> CommandResult {
    let trimmed = args.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("path")
        || trimmed.eq_ignore_ascii_case("status")
        || trimmed.eq_ignore_ascii_case("show")
    {
        return CommandResult::Action(Action::ShowProxyLog);
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "on" | "debug" | "info" | "off" => CommandResult::Action(Action::SetProxyLogLevel(lower)),
        _ => CommandResult::Error(format!(
            "{}: {trimmed}. Usage: /log [on|off|info|debug|path]",
            t("无效的日志级别", "Unknown log level"),
        )),
    }
}

pub(crate) fn format_log_state_response(resp: &LogStateResponse) -> String {
    let level = if resp.level.trim().is_empty() {
        "off"
    } else {
        resp.level.trim()
    };
    if resp.path.trim().is_empty() {
        format!("{}: {level}", t("代理日志级别", "Proxy log level"))
    } else {
        format!(
            "{}: {level}\n{}: {}",
            t("代理日志级别", "Proxy log level"),
            t("日志文件", "Log file"),
            resp.path.trim()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_log_args_handles_show_levels_and_invalid() {
        assert!(matches!(
            parse_log_args(""),
            CommandResult::Action(Action::ShowProxyLog)
        ));
        assert!(matches!(
            parse_log_args("path"),
            CommandResult::Action(Action::ShowProxyLog)
        ));
        for lvl in ["on", "OFF", "Info", "debug"] {
            match parse_log_args(lvl) {
                CommandResult::Action(Action::SetProxyLogLevel(got)) => {
                    assert_eq!(got, lvl.to_ascii_lowercase());
                }
                other => panic!("unexpected for {lvl}: {other:?}"),
            }
        }
        assert!(matches!(parse_log_args("trace"), CommandResult::Error(_)));
    }

    #[test]
    fn suggest_log_args_lists_all_modes() {
        let items = suggest_log_args();
        let names: Vec<&str> = items.iter().map(|i| i.display.as_str()).collect();
        assert_eq!(names, vec!["path", "on", "debug", "info", "off"]);
    }

    #[test]
    fn format_log_state_includes_level_and_path() {
        let off = LogStateResponse {
            level: "off".into(),
            path: String::new(),
        };
        assert_eq!(format_log_state_response(&off), "Proxy log level: off");

        let dbg = LogStateResponse {
            level: "debug".into(),
            path: "/tmp/gbx-proxy.log".into(),
        };
        let text = format_log_state_response(&dbg);
        assert!(text.contains("debug"));
        assert!(text.contains("/tmp/gbx-proxy.log"));
    }
}
