//! Types for the `search_tool`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default maximum number of results returned by `search_tool`.
pub const DEFAULT_SEARCH_LIMIT: u8 = 5;

/// Hard cap on results returned by `search_tool` so oversized caller limits
/// cannot dump dozens of full JSON tool schemas into context.
pub const MAX_SEARCH_LIMIT: u8 = 8;

/// Input for the `search_tool` tool.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct SearchToolInput {
    /// Keywords to match against tool names, server names, and descriptions.
    /// Include the server name and action for best results
    /// (e.g. "linear create issue", "slack read thread history").
    pub query: String,
    /// Maximum number of results to return (default 5, max 8).
    #[serde(default = "default_limit")]
    pub limit: Option<u8>,
}

fn default_limit() -> Option<u8> {
    Some(DEFAULT_SEARCH_LIMIT)
}
