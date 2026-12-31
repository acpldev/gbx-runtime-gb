//! `x.ai/session/usage`: cumulative session token and cost totals as [`PromptUsage`].
//!
//! Reads the in-memory [`xai_chat_state::UsageLedger`] (main-loop and folded subagent spend).
//! Partial costs are scrubbed, since an absent cost does not mean free.
//! Totals reset when a session is resumed in a new agent process.

use agent_client_protocol as acp;
use serde::{Deserialize, Serialize};

use super::{ExtResult, parse_params, to_raw_response};
use crate::agent::MvpAgent;
use crate::extensions::notification::PromptUsage;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionUsageRequest {
    session_id: String,
}

/// Wire response for `x.ai/session/usage`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsageResponse {
    pub usage: PromptUsage,
}

#[tracing::instrument(skip_all, fields(method = %args.method))]
pub async fn handle(agent: &MvpAgent, args: &acp::ExtRequest) -> ExtResult {
    match args.method.as_ref() {
        "x.ai/session/usage" => handle_session_usage(agent, args).await,
        _ => Err(acp::Error::method_not_found()),
    }
}

async fn handle_session_usage(agent: &MvpAgent, args: &acp::ExtRequest) -> ExtResult {
    let req: SessionUsageRequest = parse_params(args)?;
    let session_id = acp::SessionId::new(req.session_id.as_str());

    // Wait out an in-flight session/load so a reconnecting client is not answered with not-found
    let Some(handle) = agent.session_handle_waiting_for_load(&session_id).await else {
        return Err(acp::Error::resource_not_found(Some(format!(
            "session not found: {}",
            req.session_id
        ))));
    };

    // Fail closed: a dead chat-state actor is an error, never a zero bill.
    let ledger = handle
        .chat_state_handle
        .try_get_session_usage()
        .await
        .map_err(|()| acp::Error::internal_error().data("failed to read session usage"))?;

    to_raw_response(&SessionUsageResponse {
        usage: PromptUsage::from(&ledger),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xai_chat_state::UsageLedger;
    use xai_grok_sampling_types::TokenUsage;

    fn usage(prompt: u32, completion: u32) -> TokenUsage {
        TokenUsage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: 0,
            reasoning_tokens: 0,
            cached_prompt_tokens: 0,
            cache_creation_prompt_tokens: 0,
        }
    }

    #[test]
    fn response_serializes_ledger_as_prompt_usage_wire_shape() {
        let mut ledger = UsageLedger::default();
        ledger.record_main_loop_call("grok-build", &usage(100, 10), Some(50), Some(20_000_000));
        let v = serde_json::to_value(&SessionUsageResponse {
            usage: PromptUsage::from(&ledger),
        })
        .unwrap();
        assert_eq!(
            v.pointer("/usage/inputTokens"),
            Some(&serde_json::json!(100))
        );
        assert_eq!(
            v.pointer("/usage/outputTokens"),
            Some(&serde_json::json!(10))
        );
        assert_eq!(v.pointer("/usage/numTurns"), Some(&serde_json::json!(1)));
        assert_eq!(
            v.pointer("/usage/costUsdTicks"),
            Some(&serde_json::json!(20_000_000))
        );
        assert_eq!(
            v.pointer("/usage/modelUsage/grok-build/inputTokens"),
            Some(&serde_json::json!(100))
        );
        let rt: SessionUsageResponse = serde_json::from_value(v).unwrap();
        assert_eq!(rt.usage.totals.cost_usd_ticks, Some(20_000_000));
    }

    #[test]
    fn response_scrubs_partial_costs() {
        let mut ledger = UsageLedger::default();
        ledger.record_main_loop_call("a", &usage(100, 10), None, Some(70));
        ledger.record_main_loop_call("a", &usage(50, 5), None, None);
        let v = serde_json::to_value(&SessionUsageResponse {
            usage: PromptUsage::from(&ledger),
        })
        .unwrap();
        // Scrubbed cost is either omitted or serialized as null.
        assert!(
            v.pointer("/usage/costUsdTicks")
                .is_none_or(serde_json::Value::is_null),
            "{v:?}"
        );
        assert_eq!(
            v.pointer("/usage/costIsPartial"),
            Some(&serde_json::json!(true))
        );
    }

    #[test]
    fn response_preserves_provider_model_name_and_computes_cache_hit_pct() {
        let mut ledger = UsageLedger::default();
        ledger.record_main_loop_call_attributed(
            "qoder / DeepSeek-Flash",
            Some("qoder".into()),
            Some("DeepSeek-Flash".into()),
            &TokenUsage {
                prompt_tokens: 1000,
                completion_tokens: 100,
                total_tokens: 1100,
                reasoning_tokens: 0,
                cached_prompt_tokens: 750,
                cache_creation_prompt_tokens: 0,
            },
            Some(40),
            None,
        );
        ledger.record_main_loop_call_attributed(
            "cc / Auto",
            Some("cc".into()),
            Some("Auto".into()),
            &TokenUsage {
                prompt_tokens: 1000,
                completion_tokens: 200,
                total_tokens: 1200,
                reasoning_tokens: 0,
                cached_prompt_tokens: 500,
                cache_creation_prompt_tokens: 0,
            },
            Some(60),
            None,
        );
        let usage = PromptUsage::from(&ledger);
        assert_eq!(usage.totals.provider, None);
        assert_eq!(usage.totals.model_name, None);
        assert_eq!(usage.cache_hit_pct(), Some(62.5));

        let qoder_row = &usage.model_usage["qoder / DeepSeek-Flash"];
        assert_eq!(qoder_row.provider.as_deref(), Some("qoder"));
        assert_eq!(qoder_row.model_name.as_deref(), Some("DeepSeek-Flash"));
        assert_eq!(
            qoder_row.display_label("qoder / DeepSeek-Flash"),
            "qoder / DeepSeek-Flash"
        );

        let cc_row = &usage.model_usage["cc / Auto"];
        assert_eq!(cc_row.provider.as_deref(), Some("cc"));
        assert_eq!(cc_row.model_name.as_deref(), Some("Auto"));
        assert_eq!(cc_row.display_label("cc / Auto"), "cc / Auto");

        // Fallback display_label edge cases:
        let prov_only = crate::extensions::notification::PromptUsageModel {
            provider: Some("qoder".into()),
            ..Default::default()
        };
        assert_eq!(prov_only.display_label("dfmodel"), "qoder / dfmodel");
        assert_eq!(
            prov_only.display_label("qoder / DeepSeek-Flash"),
            "qoder / DeepSeek-Flash"
        );
        let name_only = crate::extensions::notification::PromptUsageModel {
            model_name: Some("DeepSeek-Flash".into()),
            ..Default::default()
        };
        assert_eq!(name_only.display_label("dfmodel"), "DeepSeek-Flash");
        let unattributed = crate::extensions::notification::PromptUsageModel::default();
        assert_eq!(unattributed.display_label("grok-build"), "grok-build");

        let v = serde_json::to_value(&SessionUsageResponse { usage }).unwrap();
        assert!(v.pointer("/usage/provider").is_none());
        assert!(v.pointer("/usage/modelName").is_none());
        assert_eq!(
            v.pointer("/usage/modelUsage/qoder ~1 DeepSeek-Flash/provider"),
            Some(&serde_json::json!("qoder"))
        );
        assert_eq!(
            v.pointer("/usage/modelUsage/qoder ~1 DeepSeek-Flash/modelName"),
            Some(&serde_json::json!("DeepSeek-Flash"))
        );
        let rt: SessionUsageResponse = serde_json::from_value(v).unwrap();
        assert_eq!(rt.usage.cache_hit_pct(), Some(62.5));
        assert_eq!(
            rt.usage.model_usage["cc / Auto"].provider.as_deref(),
            Some("cc")
        );
        assert_eq!(
            rt.usage.model_usage["cc / Auto"].model_name.as_deref(),
            Some("Auto")
        );

        // Zero cached tokens yields None.
        let mut empty_cache = UsageLedger::default();
        empty_cache.record_main_loop_call("grok-build", &self::usage(500, 50), None, None);
        let plain = PromptUsage::from(&empty_cache);
        assert_eq!(plain.cache_hit_pct(), None);
        let plain_json = serde_json::to_value(&plain).unwrap();
        assert!(
            plain_json
                .pointer("/modelUsage/grok-build/provider")
                .is_none()
        );
        assert!(
            plain_json
                .pointer("/modelUsage/grok-build/modelName")
                .is_none()
        );
    }
}
