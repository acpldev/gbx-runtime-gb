//! Lightweight bilingual UI helper (`GBX_LANG=zh|en`) backed by `xai_grok_env::is_zh`.
//!
//! Defaults to English whenever `GBX_LANG` is unset or non-Chinese so all
//! existing English UI tests stay unchanged.

/// Returns `true` when `GBX_LANG` selects Chinese (`zh`, `zh-cn`, `zh_cn`, `zh-hans`, `zh_hans`).
pub fn is_zh() -> bool {
    xai_grok_shell::gbx_control::is_zh()
}

/// Select `zh` when `GBX_LANG` is Chinese, otherwise `en`.
pub fn t(zh: &'static str, en: &'static str) -> &'static str {
    t_for(is_zh(), zh, en)
}

/// Pure helper selecting `zh` or `en` from an explicit flag (useful in unit tests).
pub const fn t_for(zh_mode: bool, zh: &'static str, en: &'static str) -> &'static str {
    if zh_mode { zh } else { en }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_for_selects_expected_language() {
        assert_eq!(t_for(false, "退出", "Quit"), "Quit");
        assert_eq!(t_for(true, "退出", "Quit"), "退出");
    }

    #[test]
    #[serial_test::serial]
    fn is_zh_and_t_honor_gbx_lang_env() {
        let prev = std::env::var_os("GBX_LANG");

        unsafe { std::env::remove_var("GBX_LANG") };
        assert!(!is_zh());
        assert_eq!(t("退出", "Quit"), "Quit");

        unsafe { std::env::set_var("GBX_LANG", "en") };
        assert!(!is_zh());
        assert_eq!(t("退出", "Quit"), "Quit");

        for val in ["zh", "ZH", "zh-CN", "zh_cn", "zh-Hans"] {
            unsafe { std::env::set_var("GBX_LANG", val) };
            assert!(is_zh(), "expected is_zh() for GBX_LANG={val}");
            assert_eq!(t("退出", "Quit"), "退出");
        }

        match prev {
            Some(v) => unsafe { std::env::set_var("GBX_LANG", v) },
            None => unsafe { std::env::remove_var("GBX_LANG") },
        }
    }
}
