//! Read-only system-block text for `/queue`, `/tasks`, and `/usage`.
//!
//! Plain text committed into scrollback; minimal mode has no interactive panes, so these blocks are its main way to inspect that state.
//! The formatting lives outside `dispatch` so it is easy to unit test.
use crate::app::agent::{BgTaskState, BgTaskStatus};
use crate::app::agent_view::AgentView;
use crate::app::subagent::format_subagent_label;
use crate::util::{format_duration, group_thousands};
impl BgTaskState {
    pub(crate) fn display_kind(&self) -> &'static str {
        if self.is_monitor { "Monitor" } else { "Task" }
    }
}
/// `/queue` body: a read-only list of the queued prompts.
/// Rows from the server's shared queue (minus the prompt already running) come first in broadcast order, then the local queue (`pending_prompts`).
/// This matches [`crate::views::queue_pane::QueuePane::sync_from_merged`]'s ordering.
pub(crate) fn queue_block_text(agent: &AgentView) -> String {
    let running_id = agent.session.current_prompt_id.as_deref();
    let mut rows: Vec<String> = Vec::new();
    let mut pos = 1usize;
    for wire in &agent.shared_queue {
        if running_id == Some(wire.id.as_str()) {
            continue;
        }
        rows.push(format_queue_row(pos, &wire.text));
        pos += 1;
    }
    for prompt in &agent.session.pending_prompts {
        rows.push(format_queue_row(pos, &prompt.text));
        pos += 1;
    }
    if rows.is_empty() {
        "Queue is empty.".to_string()
    } else {
        let header = format!(
            "Queued prompt{} ({}):",
            if rows.len() == 1 { "" } else { "s" },
            rows.len()
        );
        join_header_rows(header, rows)
    }
}
/// `/tasks` body: [`crate::views::tasks_pane::TasksPane`] without its styled rows.
pub(crate) fn tasks_block_text(agent: &AgentView) -> String {
    let mut rows: Vec<String> = Vec::new();
    let mut workflows: Vec<_> = agent.workflow_runs.iter().collect();
    workflows.sort_by(|a, b| {
        b.is_active()
            .cmp(&a.is_active())
            .then(b.received_at.cmp(&a.received_at))
            .then(a.run_id.cmp(&b.run_id))
    });
    for run in workflows {
        let active = run.active_agent_count();
        let agents = match active {
            0 => String::new(),
            1 => " · 1 agent".to_string(),
            n => format!(" · {n} agents"),
        };
        let phase = run
            .current_phase
            .as_deref()
            .map(str::trim)
            .filter(|phase| !phase.is_empty())
            .map(|phase| format!(" · {phase}"))
            .unwrap_or_default();
        rows.push(format!(
            "  {:<9}Workflow · {}{phase}{agents}  ({})",
            if run.is_active() {
                "running".to_string()
            } else {
                run.status.replace('_', " ")
            },
            run.name,
            format_duration(std::time::Duration::from_millis(run.live_elapsed_ms()))
        ));
    }
    let mut subs: Vec<_> = agent
        .subagent_sessions
        .values()
        .filter(|s| s.attempt.workflow_run_id.is_none())
        .collect();
    subs.sort_by(|a, b| {
        b.is_running()
            .cmp(&a.is_running())
            .then(b.attempt.started_at.cmp(&a.attempt.started_at))
            .then(a.child_session_id.cmp(&b.child_session_id))
    });
    for info in subs {
        let (type_label, desc) = format_subagent_label(info);
        let status = if info.attempt.pending_kill {
            "stopping"
        } else if info.is_running() {
            "running"
        } else {
            info.attempt.status.as_deref().unwrap_or("done")
        };
        let label = if desc.is_empty() {
            type_label
        } else {
            format!("{type_label} · {desc}")
        };
        rows.push(format!(
            "  {status:<9}{label}  ({})",
            format_duration(info.display_elapsed())
        ));
    }
    let mut tasks: Vec<_> = agent.session.bg_tasks.values().collect();
    tasks.sort_by(|a, b| {
        let (ar, br) = (
            a.status == BgTaskStatus::Running,
            b.status == BgTaskStatus::Running,
        );
        br.cmp(&ar)
            .then(b.start_time.cmp(&a.start_time))
            .then(a.task_id.cmp(&b.task_id))
    });
    for task in tasks {
        let kind = task.display_kind();
        let one_line = task
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| first_nonempty_line(&task.command));
        let status = if task.pending_kill {
            "stopping"
        } else {
            match task.status {
                BgTaskStatus::Running => "running",
                BgTaskStatus::Done => "done",
                BgTaskStatus::Failed => "failed",
            }
        };
        rows.push(format!(
            "  {status:<9}{kind} · {one_line}  ({})",
            format_duration(task.elapsed())
        ));
    }
    let mut sched: Vec<_> = agent.session.scheduled_tasks.values().collect();
    sched.sort_by(|a, b| {
        a.tag
            .cmp(&b.tag)
            .then(a.human_schedule.cmp(&b.human_schedule))
            .then(a.task_id.cmp(&b.task_id))
    });
    for info in sched {
        rows.push(format!(
            "  {:<9}{} · {} · {}",
            "scheduled",
            info.tag,
            info.human_schedule,
            first_nonempty_line(&info.prompt)
        ));
    }
    if rows.is_empty() {
        "No background tasks, workflows, or subagents.".to_string()
    } else {
        let header = format!(
            "Task{} ({}):",
            if rows.len() == 1 { "" } else { "s" },
            rows.len()
        );
        join_header_rows(header, rows)
    }
}
/// `/usage` body: per-session token and cost totals, covering the ledger's lifetime (since session start, or since the last `/resume`).
pub(crate) fn session_usage_block_text(
    usage: &xai_grok_shell::extensions::notification::PromptUsage,
) -> String {
    let t = &usage.totals;
    if t.model_calls == 0 && usage.model_usage.is_empty() {
        return if usage.usage_is_incomplete {
            "Session usage: none recorded, but tracking is incomplete and may under-count."
                .to_string()
        } else {
            "Session usage: no model calls yet in this session.".to_string()
        };
    }
    let mut rows = Vec::new();
    rows.push(format!(
        "  Input tokens:   {} ({} cached)",
        group_thousands(t.input_tokens),
        group_thousands(t.cached_read_tokens),
    ));
    rows.push(format!(
        "  Output tokens:  {} ({} reasoning)",
        group_thousands(t.output_tokens),
        group_thousands(t.reasoning_tokens),
    ));
    rows.push(format!(
        "  Total tokens:   {}",
        group_thousands(t.total_tokens)
    ));
    rows.push(format!(
        "  Model calls:    {} · API time: {}",
        group_thousands(t.model_calls),
        format_duration(std::time::Duration::from_millis(t.api_duration_ms)),
    ));
    rows.push(format!("  Cost:           {}", format_cost(t)));
    if usage.model_usage.len() > 1 {
        rows.push(String::new());
        rows.push("  By model:".to_string());
        for (model, m) in &usage.model_usage {
            rows.push(format_by_model_row(model, m));
        }
    }
    if usage.usage_is_incomplete {
        rows.push("  Note: usage is incomplete and may under-count.".to_string());
    }
    join_header_rows(
        "Session usage (since start or last resume):".to_string(),
        rows,
    )
}
/// Bilingual runtime-sourced `/usage` block for GBX sessions (omits `Cost: not available`,
/// displays `<provider> / <wrapped_display_model>`, and surfaces prompt cache hit %).
pub(crate) fn gbx_session_usage_block_text(
    usage: &xai_grok_shell::extensions::notification::PromptUsage,
) -> String {
    gbx_session_usage_block_text_for(usage, crate::gbx_i18n::is_zh())
}

pub(crate) fn gbx_session_usage_block_text_for(
    usage: &xai_grok_shell::extensions::notification::PromptUsage,
    zh: bool,
) -> String {
    use xai_grok_shell::extensions::notification::ticks_to_usd;
    use xai_grok_shell::gbx_control::format_tokens_compact;

    let t = &usage.totals;
    if t.model_calls == 0 && usage.model_usage.is_empty() {
        return if usage.usage_is_incomplete {
            crate::gbx_i18n::t_for(
                zh,
                "会话用量：尚未记录，但统计不完整，可能偏低。",
                "Session usage: none recorded, but tracking is incomplete and may under-count.",
            )
            .to_string()
        } else {
            crate::gbx_i18n::t_for(
                zh,
                "会话用量：当前会话尚未发起模型调用。",
                "Session usage: no model calls yet in this session.",
            )
            .to_string()
        };
    }

    let mut rows = Vec::new();
    let input_str = group_thousands(t.input_tokens);
    let mut input_details: Vec<String> = Vec::new();
    if t.cached_read_tokens > 0 {
        let cached_str = group_thousands(t.cached_read_tokens);
        if let Some(pct) = usage.cache_hit_pct() {
            if zh {
                input_details.push(format!("{cached_str} 命中缓存，{pct:.0}%"));
            } else {
                input_details.push(format!("{cached_str} cached, {pct:.0}%"));
            }
        } else if zh {
            input_details.push(format!("{cached_str} 命中缓存"));
        } else {
            input_details.push(format!("{cached_str} cached"));
        }
    }
    if t.cache_creation_tokens > 0 {
        let write_str = group_thousands(t.cache_creation_tokens);
        if zh {
            input_details.push(format!("{write_str} 缓存写入"));
        } else {
            input_details.push(format!("{write_str} cache write"));
        }
    }
    if zh {
        if input_details.is_empty() {
            rows.push(format!("  输入 Token：{input_str}"));
        } else {
            rows.push(format!(
                "  输入 Token：{input_str}（{}）",
                input_details.join("，")
            ));
        }
    } else if input_details.is_empty() {
        rows.push(format!("  Input tokens:   {input_str}"));
    } else {
        rows.push(format!(
            "  Input tokens:   {input_str} ({})",
            input_details.join(", ")
        ));
    }

    let out_str = group_thousands(t.output_tokens);
    if t.reasoning_tokens > 0 {
        let reason_str = group_thousands(t.reasoning_tokens);
        if zh {
            rows.push(format!("  输出 Token：{out_str}（{reason_str} 推理）"));
        } else {
            rows.push(format!(
                "  Output tokens:  {out_str} ({reason_str} reasoning)"
            ));
        }
    } else if zh {
        rows.push(format!("  输出 Token：{out_str}"));
    } else {
        rows.push(format!("  Output tokens:  {out_str}"));
    }

    if zh {
        rows.push(format!("  总计 Token：{}", group_thousands(t.total_tokens)));
        rows.push(format!(
            "  模型调用：{} 次 · API 耗时：{}",
            group_thousands(t.model_calls),
            format_duration(std::time::Duration::from_millis(t.api_duration_ms)),
        ));
    } else {
        rows.push(format!(
            "  Total tokens:   {}",
            group_thousands(t.total_tokens)
        ));
        rows.push(format!(
            "  Model calls:    {} · API time: {}",
            group_thousands(t.model_calls),
            format_duration(std::time::Duration::from_millis(t.api_duration_ms)),
        ));
    }

    if let Some(ticks) = t.cost_usd_ticks {
        if zh {
            rows.push(format!("  费用：${:.4}", ticks_to_usd(ticks)));
        } else {
            rows.push(format!("  Cost:           ${:.4}", ticks_to_usd(ticks)));
        }
    }

    let show_by_model = usage.model_usage.len() > 1
        || usage
            .model_usage
            .values()
            .any(|m| m.provider.as_deref().is_some_and(|p| !p.trim().is_empty()));
    if show_by_model {
        rows.push(String::new());
        rows.push(crate::gbx_i18n::t_for(zh, "  按模型分布：", "  By model:").to_string());
        for (key, m) in &usage.model_usage {
            let label = m.display_label(key);
            let m_in = format_tokens_compact(m.input_tokens as i64);
            let m_out = format_tokens_compact(m.output_tokens as i64);
            let mut cache_parts: Vec<String> = Vec::new();
            if m.cached_read_tokens > 0 {
                let cr = format_tokens_compact(m.cached_read_tokens as i64);
                cache_parts.push(if zh {
                    format!("读:{cr}")
                } else {
                    format!("r:{cr}")
                });
            }
            if m.cache_creation_tokens > 0 {
                let cw = format_tokens_compact(m.cache_creation_tokens as i64);
                cache_parts.push(if zh {
                    format!("写:{cw}")
                } else {
                    format!("w:{cw}")
                });
            }
            let cache_suffix = if cache_parts.is_empty() {
                String::new()
            } else if zh {
                format!("（缓存 {}）", cache_parts.join(" "))
            } else {
                format!(" (cache {})", cache_parts.join(" "))
            };
            let cost_suffix = m
                .cost_usd_ticks
                .map(|ticks| format!(" · ${:.4}", ticks_to_usd(ticks)))
                .unwrap_or_default();
            if zh {
                rows.push(format!(
                    "    {label}（{} 次请求）：输入 {m_in} / 输出 {m_out}{cache_suffix}{cost_suffix}",
                    m.model_calls
                ));
            } else {
                let req_word = if m.model_calls == 1 { "req" } else { "reqs" };
                rows.push(format!(
                    "    {label} ({} {req_word}): {m_in} in / {m_out} out{cache_suffix}{cost_suffix}",
                    m.model_calls
                ));
            }
        }
    }

    if usage.usage_is_incomplete {
        rows.push(
            crate::gbx_i18n::t_for(
                zh,
                "  说明：统计可能不完整，数值可能偏低。",
                "  Note: usage is incomplete and may under-count.",
            )
            .to_string(),
        );
    }

    join_header_rows(
        crate::gbx_i18n::t_for(
            zh,
            "会话用量（自启动或上次恢复起）：",
            "Session usage (since start or last resume):",
        )
        .to_string(),
        rows,
    )
}
/// Formats one `By model:` row. The cost cell is omitted when `cost_usd_ticks` is `None`.
fn format_by_model_row(
    model: &str,
    m: &xai_grok_shell::extensions::notification::PromptUsageModel,
) -> String {
    let tokens = group_thousands(m.total_tokens);
    if m.cost_usd_ticks.is_some() {
        format!("    {model}: {tokens} Tokens · {}", format_cost(m))
    } else {
        format!("    {model}: {tokens} Tokens")
    }
}
/// Formats the cost cell. Ticks are 1e10 per USD; a partial sum is reported as absent.
fn format_cost(m: &xai_grok_shell::extensions::notification::PromptUsageModel) -> String {
    use xai_grok_shell::extensions::notification::ticks_to_usd;
    match m.cost_usd_ticks {
        Some(ticks) => format!("${:.4}", ticks_to_usd(ticks)),
        None if m.cost_is_partial => "not available (not reported for some calls)".to_string(),
        None => "not available (not reported)".to_string(),
    }
}
/// First non-empty, trimmed line of `text` (empty string if none). Collapses a multi-line prompt/command to a single display line.
pub(crate) fn first_nonempty_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}
/// Format one `/queue` row as `  #N  <first non-empty line>` with a `(+K more lines)` suffix for multi-line prompts.
fn format_queue_row(pos: usize, text: &str) -> String {
    let first_line = first_nonempty_line(text);
    let extra = text.lines().count().saturating_sub(1);
    if extra > 0 {
        format!(
            "  #{pos}  {first_line}  (+{extra} more line{})",
            if extra == 1 { "" } else { "s" }
        )
    } else {
        format!("  #{pos}  {first_line}")
    }
}
fn join_header_rows(header: String, rows: Vec<String>) -> String {
    std::iter::once(header)
        .chain(rows)
        .collect::<Vec<_>>()
        .join("\n")
}
#[cfg(test)]
mod tests {
    use super::*;
    use xai_grok_shell::extensions::notification::{PromptUsage, PromptUsageModel};
    fn model_row(input: u64, output: u64, ticks: Option<i64>) -> PromptUsageModel {
        PromptUsageModel {
            input_tokens: input,
            output_tokens: output,
            total_tokens: input + output,
            cached_read_tokens: 0,
            cache_creation_tokens: 0,
            reasoning_tokens: 0,
            model_calls: 1,
            api_duration_ms: 1_000,
            cost_usd_ticks: ticks,
            cost_is_partial: false,
            cost_missing_calls: 0,
            provider: None,
            model_name: None,
        }
    }
    #[test]
    fn session_usage_block_empty_ledger() {
        let usage = PromptUsage::default();
        assert_eq!(
            session_usage_block_text(&usage),
            "Session usage: no model calls yet in this session."
        );
        let incomplete = PromptUsage {
            usage_is_incomplete: true,
            ..Default::default()
        };
        assert!(session_usage_block_text(&incomplete).contains("incomplete"));
    }
    #[test]
    fn session_usage_block_formats_tokens_and_cost() {
        let mut totals = model_row(1_234_567, 45_678, Some(12_345_000_000));
        totals.cached_read_tokens = 1_000_000;
        totals.reasoning_tokens = 12_000;
        totals.model_calls = 42;
        totals.api_duration_ms = 192_000;
        let usage = PromptUsage {
            totals,
            ..Default::default()
        };
        let text = session_usage_block_text(&usage);
        insta::assert_snapshot!("session_usage_block_full", text);
    }
    #[test]
    fn session_usage_block_lists_models_when_multiple() {
        let mut usage = PromptUsage {
            totals: model_row(150, 15, None),
            ..Default::default()
        };
        usage
            .model_usage
            .insert("grok-build".into(), model_row(100, 10, None));
        usage
            .model_usage
            .insert("grok-4".into(), model_row(50, 5, None));
        let text = session_usage_block_text(&usage);
        insta::assert_snapshot!("session_usage_block_by_model", text);
    }
    #[test]
    fn session_usage_block_by_model_shows_cost_only_when_known() {
        let mut usage = PromptUsage {
            totals: model_row(123_556, 1_010, Some(20_000_000)),
            ..Default::default()
        };
        usage.model_usage.insert(
            "grok-4.7-build".into(),
            model_row(123_456, 1_000, Some(20_000_000)),
        );
        usage
            .model_usage
            .insert("grok-4".into(), model_row(100, 10, None));
        let text = session_usage_block_text(&usage);
        let rows: Vec<&str> = text
            .lines()
            .skip_while(|line| *line != "  By model:")
            .skip(1)
            .collect();
        assert_eq!(
            rows,
            [
                "    grok-4.7-build: 124,456 Tokens · $0.0020",
                "    grok-4: 110 Tokens",
            ],
            "{text}"
        );
    }
    #[test]
    fn session_usage_block_absent_cost_is_unknown_not_free() {
        let usage = PromptUsage {
            totals: model_row(100, 10, None),
            ..Default::default()
        };
        let text = session_usage_block_text(&usage);
        insta::assert_snapshot!("session_usage_block_absent_cost", text);
        assert!(!text.contains("$0"), "{text}");
    }
    #[test]
    fn session_usage_block_flags_partial_and_incomplete() {
        let mut totals = model_row(100, 10, None);
        totals.cost_is_partial = true;
        let usage = PromptUsage {
            totals,
            usage_is_incomplete: true,
            ..Default::default()
        };
        let text = session_usage_block_text(&usage);
        assert!(text.contains("not reported for some calls"), "{text}");
        assert!(text.contains("usage is incomplete"), "{text}");
    }
    #[test]
    fn group_thousands_groups_digits() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1_000), "1,000");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }
    #[test]
    fn first_nonempty_line_skips_blank_leading_lines() {
        assert_eq!(first_nonempty_line("\n  \n  hello \nworld"), "hello");
        assert_eq!(first_nonempty_line("   "), "");
        assert_eq!(first_nonempty_line(""), "");
        assert_eq!(first_nonempty_line("only"), "only");
    }
    #[test]
    fn format_queue_row_single_line() {
        assert_eq!(format_queue_row(1, "fix the bug"), "  #1  fix the bug");
    }
    #[test]
    fn format_queue_row_multiline_reports_extra_lines() {
        assert_eq!(
            format_queue_row(2, "first\nsecond"),
            "  #2  first  (+1 more line)"
        );
        assert_eq!(
            format_queue_row(3, "first\nsecond\nthird"),
            "  #3  first  (+2 more lines)"
        );
    }

    #[test]
    fn gbx_session_usage_block_formats_empty_and_incomplete_in_en_and_zh() {
        let empty = PromptUsage::default();
        assert_eq!(
            gbx_session_usage_block_text_for(&empty, false),
            "Session usage: no model calls yet in this session."
        );
        assert_eq!(
            gbx_session_usage_block_text_for(&empty, true),
            "会话用量：当前会话尚未发起模型调用。"
        );

        let incomplete = PromptUsage {
            usage_is_incomplete: true,
            ..Default::default()
        };
        assert!(gbx_session_usage_block_text_for(&incomplete, false).contains("incomplete"));
        assert!(gbx_session_usage_block_text_for(&incomplete, true).contains("统计不完整"));
    }

    #[test]
    fn gbx_session_usage_block_formats_cache_write_optional_cost_and_single_provider_model() {
        let mut totals = model_row(200_000, 4_000, None);
        totals.cached_read_tokens = 120_000;
        totals.cache_creation_tokens = 10_000;
        totals.reasoning_tokens = 0;
        totals.model_calls = 1;
        totals.api_duration_ms = 5_000;
        let mut single = totals.clone();
        single.provider = Some("qoder".into());
        single.model_name = Some("DeepSeek-Flash".into());

        let mut usage = PromptUsage {
            totals,
            ..Default::default()
        };
        usage
            .model_usage
            .insert("qoder / DeepSeek-Flash".into(), single);

        let en = gbx_session_usage_block_text_for(&usage, false);
        assert!(
            en.contains("Input tokens:   200,000 (120,000 cached, 60%, 10,000 cache write)"),
            "{en}"
        );
        assert!(en.contains("Output tokens:  4,000\n"), "{en}");
        assert!(!en.contains("reasoning"), "{en}");
        assert!(!en.contains("Cost:"), "{en}");
        assert!(
            en.contains(
                "qoder / DeepSeek-Flash (1 req): 200.0K in / 4.0K out (cache r:120.0K w:10.0K)"
            ),
            "{en}"
        );

        let zh = gbx_session_usage_block_text_for(&usage, true);
        assert!(
            zh.contains("输入 Token：200,000（120,000 命中缓存，60%，10,000 缓存写入）"),
            "{zh}"
        );
        assert!(zh.contains("输出 Token：4,000\n"), "{zh}");
        assert!(!zh.contains("推理"), "{zh}");
        assert!(!zh.contains("费用："), "{zh}");
        assert!(
            zh.contains("qoder / DeepSeek-Flash（1 次请求）：输入 200.0K / 输出 4.0K（缓存 读:120.0K 写:10.0K）"),
            "{zh}"
        );

        // With explicit cost_usd_ticks present, render Cost / 费用.
        usage.totals.cost_usd_ticks = Some(25_000_000);
        assert!(
            gbx_session_usage_block_text_for(&usage, false).contains("Cost:           $0.0025")
        );
        assert!(gbx_session_usage_block_text_for(&usage, true).contains("费用：$0.0025"));

        // Zero cache omits cache parenthetical cleanly.
        let no_cache = PromptUsage {
            totals: model_row(500, 100, None),
            ..Default::default()
        };
        let en_plain = gbx_session_usage_block_text_for(&no_cache, false);
        assert!(en_plain.contains("Input tokens:   500\n"), "{en_plain}");
        assert!(!en_plain.contains("cached"), "{en_plain}");
        assert!(!en_plain.contains("By model:"), "{en_plain}");
    }
}
