use std::borrow::Cow;
use std::ffi::OsString;

pub const GBX_BUILTIN_MCP_URL_ENV: &str = "GBX_BUILTIN_MCP_URL";
pub const GBX_BUILTIN_MCP_NAME_ENV: &str = "GBX_BUILTIN_MCP_NAME";
pub const GBX_NO_COMPUTER_USE_ENV: &str = "GBX_NO_COMPUTER_USE";
pub const DEFAULT_BUILTIN_MCP_NAME: &str = "gbx-computer-use";
pub const GBX_LANG_ENV: &str = "GBX_LANG";
pub const GBX_SKILLS_DIRS_ENV: &str = "GBX_SKILLS_DIRS";

pub const FIRST_PARTY_CREDENTIAL_ENV_VARS: &[&str] = &[
    "GBX_GROK_AUTH",
    "GBX_GROK_AUTH_PATH",
    "GBX_XAI_API_KEY",
    "GBX_GROK_DEPLOYMENT_KEY",
    "GBX_GROK_CODE_XAI_API_KEY",
    "GBX_GROK_EXTRA_AUTH_KEY",
    "GBX_GROK_TRACE_UPLOAD_CREDENTIALS_FILE",
    "GBX_GROK_INTERNAL_OTLP_HEADERS",
    "GROK_AUTH",
    "GROK_AUTH_PATH",
    "XAI_API_KEY",
    "GROK_DEPLOYMENT_KEY",
    "GROK_CODE_XAI_API_KEY",
    "GROK_EXTRA_AUTH_KEY",
    "GROK_TRACE_UPLOAD_CREDENTIALS_FILE",
    "OTEL_EXPORTER_OTLP_HEADERS",
    "GROK_INTERNAL_OTLP_HEADERS",
];

/// Maps any `GROK_*` or `XAI_*` environment variable name to its isolated
/// `GBX_GROK_*` / `GBX_XAI_*` counterpart so `gbx-runtime-gb` never collides
/// with an official `grok` installation on the same machine.
pub fn gbx_env_name(name: &str) -> Cow<'_, str> {
    if name.starts_with("GROK_") || name.starts_with("XAI_") {
        Cow::Owned(format!("GBX_{name}"))
    } else {
        Cow::Borrowed(name)
    }
}

/// Read an environment variable, automatically applying the `GBX_` prefix to
/// `GROK_*` and `XAI_*` names (never falling back to unprefixed variables).
pub fn var(name: &str) -> Result<String, std::env::VarError> {
    let key = gbx_env_name(name);
    std::env::var(key.as_ref())
}

/// Read an OS-string environment variable with the same `GBX_` prefix rule.
pub fn var_os(name: &str) -> Option<OsString> {
    let key = gbx_env_name(name);
    std::env::var_os(key.as_ref())
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "enabled" => Some(true),
        "0" | "false" | "no" | "off" | "disabled" => Some(false),
        _ => None,
    }
}

pub fn env_bool(name: &str) -> Option<bool> {
    parse_bool(&var(name).ok()?)
}

pub fn env_string(name: &str) -> Option<String> {
    let value = var(name).ok()?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Configured Streamable HTTP URL for the parent `gbx` built-in MCP server (`GBX_BUILTIN_MCP_URL`).
pub fn builtin_mcp_url() -> Option<String> {
    env_string(GBX_BUILTIN_MCP_URL_ENV)
}

/// Configured name for the parent `gbx` built-in MCP server (`GBX_BUILTIN_MCP_NAME`, default `"gbx-computer-use"`).
pub fn builtin_mcp_name() -> String {
    env_string(GBX_BUILTIN_MCP_NAME_ENV).unwrap_or_else(|| DEFAULT_BUILTIN_MCP_NAME.to_string())
}

/// True when `GBX_NO_COMPUTER_USE` is set to a truthy spelling (`1`, `true`, `yes`, `on`, `enabled`).
pub fn computer_use_disabled() -> bool {
    matches!(env_bool(GBX_NO_COMPUTER_USE_ENV), Some(true))
}

/// True when `GBX_LANG` selects Simplified Chinese (`zh`, `zh-cn`, `zh_cn`, `zh-hans`, `zh_hans`,
/// case-insensitive). Defaults to `false` (English) when unset or empty.
pub fn is_zh() -> bool {
    let Some(raw) = env_string(GBX_LANG_ENV) else {
        return false;
    };
    matches!(
        raw.to_ascii_lowercase().as_str(),
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh_hans"
    )
}

/// Extra skill directories configured via `GBX_SKILLS_DIRS` (platform path-list separated,
/// e.g. `:` on Unix / `;` on Windows), with blank entries trimmed and omitted.
pub fn skills_dirs() -> Vec<std::path::PathBuf> {
    let Some(raw) = var_os(GBX_SKILLS_DIRS_ENV) else {
        return Vec::new();
    };
    std::env::split_paths(&raw)
        .filter_map(|p| {
            if let Some(s) = p.to_str() {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(trimmed))
                }
            } else if p.as_os_str().is_empty() {
                None
            } else {
                Some(p)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EnvVarGuard;

    #[test]
    fn gbx_env_name_prefixes_grok_and_xai_only() {
        assert_eq!(gbx_env_name("GROK_HOME"), "GBX_GROK_HOME");
        assert_eq!(gbx_env_name("XAI_API_KEY"), "GBX_XAI_API_KEY");
        assert_eq!(gbx_env_name("GBX_GROK_HOME"), "GBX_GROK_HOME");
        assert_eq!(gbx_env_name("NO_COLOR"), "NO_COLOR");
    }

    #[test]
    fn parse_bool_reads_known_spellings() {
        for on in ["1", "true", "YES", "On", "enabled"] {
            assert_eq!(parse_bool(on), Some(true), "{on}");
        }
        for off in ["0", "false", "NO", "Off", "disabled"] {
            assert_eq!(parse_bool(off), Some(false), "{off}");
        }
        for none in ["", "  ", "maybe", "2"] {
            assert_eq!(parse_bool(none), None, "{none:?}");
        }
    }

    #[test]
    fn env_string_reads_gbx_prefixed_and_ignores_unprefixed() {
        let guard = EnvVarGuard::set("GROK_TEST_ENV_STRING", "legacy")
            .and_remove("GBX_GROK_TEST_ENV_STRING");
        assert_eq!(env_string("GROK_TEST_ENV_STRING"), None);
        drop(guard);

        let guard = EnvVarGuard::set("GBX_GROK_TEST_ENV_STRING", "  hi  ");
        assert_eq!(env_string("GROK_TEST_ENV_STRING"), Some("hi".to_string()));
        guard.set_value("   ");
        assert_eq!(env_string("GROK_TEST_ENV_STRING"), None);
    }

    #[test]
    fn builtin_mcp_helpers_read_env_and_default_name() {
        let _guard = EnvVarGuard::remove(GBX_BUILTIN_MCP_URL_ENV)
            .and_remove(GBX_BUILTIN_MCP_NAME_ENV)
            .and_remove(GBX_NO_COMPUTER_USE_ENV);
        assert_eq!(builtin_mcp_url(), None);
        assert_eq!(builtin_mcp_name(), DEFAULT_BUILTIN_MCP_NAME);
        assert!(!computer_use_disabled());
        drop(_guard);

        let _guard = EnvVarGuard::set(GBX_BUILTIN_MCP_URL_ENV, " http://127.0.0.1:43210/gbx/mcp ")
            .and_set(GBX_BUILTIN_MCP_NAME_ENV, " custom-cua ")
            .and_set(GBX_NO_COMPUTER_USE_ENV, "true");
        assert_eq!(
            builtin_mcp_url().as_deref(),
            Some("http://127.0.0.1:43210/gbx/mcp")
        );
        assert_eq!(builtin_mcp_name(), "custom-cua");
        assert!(computer_use_disabled());
    }

    #[test]
    fn computer_use_disabled_recognizes_truthy_and_falsy_values() {
        for truthy in ["1", "true", "TRUE", "yes", "on"] {
            let _guard = EnvVarGuard::set(GBX_NO_COMPUTER_USE_ENV, truthy);
            assert!(computer_use_disabled(), "expected truthy for {truthy}");
        }
        for falsy in ["0", "false", "no", "off", "", "   "] {
            let _guard = EnvVarGuard::set(GBX_NO_COMPUTER_USE_ENV, falsy);
            assert!(!computer_use_disabled(), "expected falsy for {falsy:?}");
        }
    }

    #[test]
    fn is_zh_parses_chinese_locale_and_defaults_english() {
        {
            let _guard = EnvVarGuard::remove(GBX_LANG_ENV);
            assert!(!is_zh());
        }
        for zh in ["zh", "ZH", "zh-cn", "zh_CN", "zh-Hans", "  zh-CN  "] {
            let _guard = EnvVarGuard::set(GBX_LANG_ENV, zh);
            assert!(is_zh(), "expected is_zh() == true for {zh:?}");
        }
        for non_zh in ["", "  ", "en", "en-US", "ja", "fr"] {
            let _guard = EnvVarGuard::set(GBX_LANG_ENV, non_zh);
            assert!(!is_zh(), "expected is_zh() == false for {non_zh:?}");
        }
    }

    #[test]
    fn skills_dirs_splits_path_list_and_skips_blank_entries() {
        {
            let _guard = EnvVarGuard::remove(GBX_SKILLS_DIRS_ENV);
            assert!(skills_dirs().is_empty());
        }
        let joined = std::env::join_paths(["/a/skills", "  ", "/b/skills", " /c/skills "])
            .expect("join_paths");
        let joined_str = joined.to_string_lossy().into_owned();
        let _guard = EnvVarGuard::set(GBX_SKILLS_DIRS_ENV, &joined_str);
        assert_eq!(
            skills_dirs(),
            vec![
                std::path::PathBuf::from("/a/skills"),
                std::path::PathBuf::from("/b/skills"),
                std::path::PathBuf::from("/c/skills"),
            ]
        );
    }
}
