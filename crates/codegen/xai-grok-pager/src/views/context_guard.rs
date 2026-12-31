//! Context-window & modality switch guard modal before `/model` or `/provider` switches.
//!
//! Protects active sessions from overflowing a smaller target model's context
//! window or switching to a non-vision model while image attachments are present.

use agent_client_protocol as acp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use xai_grok_shell::gbx_control::{ModelOption, ProvidersResponse};

use crate::acp::model_state::ModelState;
use crate::app::actions::ModelChoice;
use crate::gbx_i18n::t;
use crate::theme::Theme;
use crate::views::modal_window::{
    self as mw, ModalSizing, ModalWindowConfig, ModalWindowOutcome, ModalWindowState, Shortcut,
};

pub const DEFAULT_COMPACT_THRESHOLD_PCT: f64 = 0.85;

/// Extracted target model capability metadata for pre-switch checks.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetModelCaps {
    pub display_name: String,
    pub context_window: Option<u64>,
    pub compact_threshold_pct: f64,
    pub accepts_images: bool,
}

/// Reason(s) why switching to a target model/provider merits user confirmation.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextSwitchGuardWarning {
    pub target_name: String,
    pub context_tokens: u64,
    pub target_window: Option<u64>,
    pub threshold_pct: f64,
    pub window_exceeded: bool,
    pub image_incompatible: bool,
}

/// The deferred model or provider switch held until the user confirms or compaction finishes.
#[derive(Debug, Clone)]
pub enum PendingSwitchTarget {
    Model(ModelChoice),
    DefaultModel(acp::ModelId),
    Provider {
        name: String,
        model: Option<String>,
        effort: Option<String>,
        persist: bool,
    },
}

/// User selection inside [`ActiveModal::ContextSwitchGuard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextSwitchGuardChoice {
    CompactThenSwitch,
    SwitchAnyway,
    Cancel,
}

impl ContextSwitchGuardChoice {
    pub const ALL: [Self; 3] = [Self::CompactThenSwitch, Self::SwitchAnyway, Self::Cancel];

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::Cancel)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CompactThenSwitch => t("先压缩再切换", "Compact then switch"),
            Self::SwitchAnyway => t("直接切换", "Switch anyway"),
            Self::Cancel => t("取消", "Cancel"),
        }
    }
}

/// Outcome of routing a keypress through the guard modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardModalKeyOutcome {
    Changed,
    Unchanged,
    Resolved(ContextSwitchGuardChoice),
}

/// Extract capability metadata for a model in live `ModelState` (for `/model`).
pub fn target_caps_from_model_state(
    models: &ModelState,
    id: &acp::ModelId,
    explicit_window: Option<u64>,
) -> TargetModelCaps {
    let info = models.available.get(id);
    let meta = info.and_then(|i| i.meta.as_ref());
    let display_name = info
        .map(|i| i.name.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| id.0.to_string());
    let context_window = explicit_window
        .or_else(|| models.window_after_switch_to(id))
        .or_else(|| {
            meta.and_then(|m| {
                m.get("context_window")
                    .or_else(|| m.get("totalContextTokens"))
                    .and_then(|v| v.as_u64())
            })
        })
        .filter(|&w| w > 0);
    let compact_threshold_pct = meta
        .and_then(|m| {
            m.get("compact_threshold_pct")
                .or_else(|| m.get("compactThresholdPct"))
                .and_then(|v| v.as_f64())
        })
        .filter(|p| p.is_finite() && *p > 0.0 && *p <= 1.0)
        .unwrap_or(DEFAULT_COMPACT_THRESHOLD_PCT);
    let accepts_images = match meta {
        Some(m) => {
            if let Some(flag) = m.get("acceptsImages").and_then(|v| v.as_bool()) {
                flag
            } else if let Some(arr) = m
                .get("input_modalities")
                .or_else(|| m.get("inputModalities"))
                .and_then(|v| v.as_array())
                && !arr.is_empty()
            {
                arr.iter()
                    .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("image")))
            } else {
                true
            }
        }
        None => true,
    };
    TargetModelCaps {
        display_name,
        context_window,
        compact_threshold_pct,
        accepts_images,
    }
}

/// Extract capability metadata for a `/provider <name> [model]` switch from cached providers.
pub fn target_caps_from_providers(
    providers: &ProvidersResponse,
    provider_name: &str,
    requested_model: Option<&str>,
) -> Option<TargetModelCaps> {
    let provider = providers
        .providers
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(provider_name.trim()))?;
    let target_model = requested_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| provider.default_model.trim());
    let opt = find_model_option(&provider.model_options, target_model)?;
    let display_name = if !opt.name.trim().is_empty() {
        format!("{} / {}", provider.name, opt.name.trim())
    } else {
        format!("{} / {}", provider.name, opt.id.trim())
    };
    let compact_threshold_pct = opt
        .compact_threshold_pct
        .filter(|p| p.is_finite() && *p > 0.0 && *p <= 1.0)
        .unwrap_or(DEFAULT_COMPACT_THRESHOLD_PCT);
    let accepts_images = if opt.input_modalities.is_empty() {
        true
    } else {
        opt.input_modalities
            .iter()
            .any(|m| m.eq_ignore_ascii_case("image"))
    };
    Some(TargetModelCaps {
        display_name,
        context_window: opt.context_window.filter(|&w| w > 0),
        compact_threshold_pct,
        accepts_images,
    })
}

fn find_model_option<'a>(options: &'a [ModelOption], query: &str) -> Option<&'a ModelOption> {
    if query.is_empty() {
        return options.first();
    }
    options
        .iter()
        .find(|o| o.id.eq_ignore_ascii_case(query) || o.name.eq_ignore_ascii_case(query))
}

/// Evaluate whether switching to `target` should pop the context/modality guard modal.
/// Returns `None` when context is safely below threshold (or target window is unknown)
/// AND image compatibility is satisfied.
pub fn evaluate_context_switch_guard(
    context_tokens: u64,
    session_has_images: bool,
    target: &TargetModelCaps,
) -> Option<ContextSwitchGuardWarning> {
    let window_exceeded = target
        .context_window
        .filter(|&w| w > 0)
        .is_some_and(|window| {
            context_tokens > 0
                && (context_tokens as f64) >= (window as f64) * target.compact_threshold_pct
        });
    let image_incompatible = session_has_images && !target.accepts_images;
    if !window_exceeded && !image_incompatible {
        return None;
    }
    Some(ContextSwitchGuardWarning {
        target_name: target.display_name.clone(),
        context_tokens,
        target_window: target.context_window,
        threshold_pct: target.compact_threshold_pct,
        window_exceeded,
        image_incompatible,
    })
}

/// Format a token count compactly (`240K`, `200K`, `1M`, `850`).
pub fn format_token_window(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let m = tokens as f64 / 1_000_000.0;
        let formatted = format!("{m:.1}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}M")
    } else if tokens >= 1_000 {
        let k = tokens as f64 / 1_000.0;
        let formatted = format!("{k:.1}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}K")
    } else {
        tokens.to_string()
    }
}

/// Handle a keypress inside the context-switch guard modal.
pub fn handle_guard_key(
    window: &mut ModalWindowState,
    selected: &mut usize,
    key: &KeyEvent,
) -> GuardModalKeyOutcome {
    let chrome_cfg = ModalWindowConfig {
        title: "",
        tabs: None,
        shortcuts: &[],
        sizing: ModalSizing::default(),
        fold_info: None,
    };
    if matches!(
        mw::handle_modal_key(window, key, &chrome_cfg),
        ModalWindowOutcome::CloseRequested
    ) {
        return GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::Cancel);
    }
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return GuardModalKeyOutcome::Unchanged;
    }
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            *selected = selected.saturating_sub(1);
            GuardModalKeyOutcome::Changed
        }
        KeyCode::Down | KeyCode::Char('j') => {
            *selected = (*selected + 1).min(ContextSwitchGuardChoice::ALL.len() - 1);
            GuardModalKeyOutcome::Changed
        }
        KeyCode::Enter => {
            GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::from_index(*selected))
        }
        KeyCode::Char('1') | KeyCode::Char('c') => {
            GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::CompactThenSwitch)
        }
        KeyCode::Char('2') | KeyCode::Char('s') => {
            GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::SwitchAnyway)
        }
        KeyCode::Char('3') | KeyCode::Char('n') | KeyCode::Esc => {
            GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::Cancel)
        }
        _ => GuardModalKeyOutcome::Unchanged,
    }
}

/// Render the context-window / image compatibility guard modal.
pub fn render_context_switch_guard(
    buf: &mut Buffer,
    area: Rect,
    warning: &ContextSwitchGuardWarning,
    selected: usize,
    window: &mut ModalWindowState,
    compact: bool,
    theme: &Theme,
) {
    let title = t("上下文窗口切换提醒", "Context Window Guard");
    let shortcuts = [
        Shortcut {
            label: "↑/↓",
            clickable: false,
            id: 0,
        },
        Shortcut {
            label: "Enter",
            clickable: false,
            id: 0,
        },
        Shortcut {
            label: "1/2/3",
            clickable: false,
            id: 0,
        },
        Shortcut {
            label: "Esc",
            clickable: false,
            id: 0,
        },
    ];
    let sizing = ModalSizing {
        width_pct: 0.60,
        max_width: 78,
        min_width: 44,
        v_margin: 2,
        h_pad: 2,
        v_pad: 1,
        footer_lines: 2,
    }
    .with_compact(compact);
    let config = ModalWindowConfig {
        title,
        tabs: None,
        shortcuts: &shortcuts,
        sizing,
        fold_info: None,
    };

    const MAX_HEIGHT: u16 = 16;
    let outer = MAX_HEIGHT + sizing.v_margin * 2;
    let area = if area.height > outer {
        Rect {
            x: area.x,
            y: area.y + (area.height - outer) / 2,
            width: area.width,
            height: outer,
        }
    } else {
        area
    };

    let Some(mca) = mw::render_modal_window(buf, area, window, &config, theme) else {
        return;
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(format!("{}: ", t("目标模型", "Target")), theme.muted()),
        Span::styled(
            warning.target_name.clone(),
            Style::default()
                .fg(theme.text_primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::default());

    if warning.window_exceeded
        && let Some(target_window) = warning.target_window
    {
        let used = format_token_window(warning.context_tokens);
        let cap = format_token_window(target_window);
        let thresh = (warning.threshold_pct * 100.0).round() as u64;
        lines.push(Line::styled(
            format!(
                "{}: {used} / {cap} ({thresh}% {})",
                t(
                    "当前上下文接近或超出目标窗口",
                    "Context exceeds safe threshold"
                ),
                t("压缩阈值", "threshold"),
            ),
            Style::default().fg(theme.warning),
        ));
    }
    if warning.image_incompatible {
        lines.push(Line::styled(
            t(
                "当前会话包含图片附件，目标模型不支持图片输入。",
                "Active session contains images, which the target model does not support.",
            )
            .to_string(),
            Style::default().fg(theme.warning),
        ));
    }
    lines.push(Line::default());

    for (idx, choice) in ContextSwitchGuardChoice::ALL.iter().enumerate() {
        let is_selected = idx == selected;
        let prefix = if is_selected { "▸ " } else { "  " };
        let style = if is_selected {
            Style::default()
                .fg(theme.text_primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text_secondary)
        };
        lines.push(Line::styled(
            format!("{prefix}[{}] {}", idx + 1, choice.label()),
            style,
        ));
    }

    Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .render(mca.content, buf);
}

#[cfg(test)]
mod tests {
    use super::*;
    use xai_grok_shell::gbx_control::ProviderSummary;

    #[test]
    fn guard_triggers_above_threshold_and_skips_safe_or_unknown_window() {
        let caps_200k = TargetModelCaps {
            display_name: "Sonnet".into(),
            context_window: Some(200_000),
            compact_threshold_pct: 0.85,
            accepts_images: true,
        };
        // Below 85% of 200K (170K): no guard.
        assert!(evaluate_context_switch_guard(120_000, false, &caps_200k).is_none());
        // At/above 85% of 200K: guard triggers.
        let warn = evaluate_context_switch_guard(240_000, false, &caps_200k).unwrap();
        assert!(warn.window_exceeded);
        assert!(!warn.image_incompatible);
        assert_eq!(format_token_window(warn.context_tokens), "240K");
        assert_eq!(format_token_window(warn.target_window.unwrap()), "200K");

        // Unknown window (None or 0) with no image issue: no guard.
        let unknown = TargetModelCaps {
            display_name: "Unknown".into(),
            context_window: None,
            compact_threshold_pct: 0.85,
            accepts_images: true,
        };
        assert!(evaluate_context_switch_guard(500_000, false, &unknown).is_none());
    }

    #[test]
    fn guard_triggers_on_image_incompatibility() {
        let text_only = TargetModelCaps {
            display_name: "TextOnly".into(),
            context_window: Some(1_000_000),
            compact_threshold_pct: 0.85,
            accepts_images: false,
        };
        assert!(evaluate_context_switch_guard(10_000, false, &text_only).is_none());
        let warn = evaluate_context_switch_guard(10_000, true, &text_only).unwrap();
        assert!(!warn.window_exceeded);
        assert!(warn.image_incompatible);
    }

    #[test]
    fn target_caps_from_providers_extracts_window_and_modalities() {
        let providers = ProvidersResponse {
            active: "claude".into(),
            providers: vec![ProviderSummary {
                name: "deepseek".into(),
                default_model: "ds-chat".into(),
                model_options: vec![ModelOption {
                    id: "ds-chat".into(),
                    name: "DeepSeek Chat".into(),
                    context_window: Some(128_000),
                    compact_threshold_pct: Some(0.85),
                    input_modalities: vec!["text".into()],
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        let caps = target_caps_from_providers(&providers, "deepseek", None).unwrap();
        assert_eq!(caps.display_name, "deepseek / DeepSeek Chat");
        assert_eq!(caps.context_window, Some(128_000));
        assert!(!caps.accepts_images);
    }

    #[test]
    fn render_and_key_navigation_work() {
        let warn = ContextSwitchGuardWarning {
            target_name: "Claude Sonnet".into(),
            context_tokens: 240_000,
            target_window: Some(200_000),
            threshold_pct: 0.85,
            window_exceeded: true,
            image_incompatible: false,
        };
        let mut window = ModalWindowState::new();
        let mut selected = 0usize;
        let area = Rect::new(0, 0, 90, 24);
        let mut buf = Buffer::empty(area);
        render_context_switch_guard(
            &mut buf,
            area,
            &warn,
            selected,
            &mut window,
            false,
            &Theme::current(),
        );
        let text: String = (0..area.height)
            .map(|y| {
                (0..area.width)
                    .filter_map(|x| buf.cell((x, y)).map(|c| c.symbol().to_string()))
                    .collect::<String>()
            })
            .collect();
        assert!(text.contains("240K / 200K"), "{text}");
        assert!(text.contains("Compact then switch"), "{text}");

        let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(
            handle_guard_key(&mut window, &mut selected, &down),
            GuardModalKeyOutcome::Changed
        );
        assert_eq!(selected, 1);
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            handle_guard_key(&mut window, &mut selected, &enter),
            GuardModalKeyOutcome::Resolved(ContextSwitchGuardChoice::SwitchAnyway)
        );
    }
}
