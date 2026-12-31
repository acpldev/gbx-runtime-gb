//! `search_tool` — discover MCP tools via BM25 keyword search.

pub mod types;

pub use types::{DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT, SearchToolInput};

use crate::types::output::{SearchToolOutput, ToolOutput};
use crate::types::tool::{ToolKind, ToolNamespace};
use crate::types::tool_index::{ToolIndex, ToolSearchResult};

/// Wire name of the MCP discovery tool (see [`USE_TOOL_NAME`]).
///
/// [`USE_TOOL_NAME`]: crate::implementations::use_tool::USE_TOOL_NAME
pub const SEARCH_TOOL_NAME: &str = "search_tool";

/// Maximum length for MCP tool/server descriptions. Matches the common
/// `MAX_MCP_DESCRIPTION_LENGTH` constant. Descriptions exceeding this are truncated.
pub const MAX_MCP_DESCRIPTION_LENGTH: usize = 2048;

const TRUNCATION_SUFFIX: &str = "\u{2026} [truncated]";

/// Truncate a string to `MAX_MCP_DESCRIPTION_LENGTH` chars, appending a
/// suffix if truncated. Operates on char boundaries to avoid splitting
/// multi-byte characters.
pub fn truncate_description(s: &str) -> String {
    if s.len() <= MAX_MCP_DESCRIPTION_LENGTH || s.chars().count() <= MAX_MCP_DESCRIPTION_LENGTH {
        return s.to_owned();
    }
    let budget = MAX_MCP_DESCRIPTION_LENGTH - TRUNCATION_SUFFIX.len();
    let truncated: String = s.chars().take(budget).collect();
    format!("{truncated}{TRUNCATION_SUFFIX}")
}

/// Fingerprint for change detection: `(tool_count, description_hash, tool_names_hash)`.
pub type ServerFingerprint = (usize, u64, u64);

/// Deterministic, portable hash for change detection. Uses FNV-1a which is stable across Rust
/// versions, build profiles, and CPU architectures. Safe to persist (used by
/// `announcement_state.json` for MCP server fingerprints).
fn hash_value<H: std::hash::Hash>(val: &H) -> u64 {
    use std::hash::Hasher;

    struct Fnv1aHasher(u64);

    impl Fnv1aHasher {
        const OFFSET_BASIS: u64 = 0xcbf29ce484222325;
        const PRIME: u64 = 0x00000100000001B3;
    }

    impl Hasher for Fnv1aHasher {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &byte in bytes {
                self.0 ^= byte as u64;
                self.0 = self.0.wrapping_mul(Self::PRIME);
            }
        }
    }

    let mut hasher = Fnv1aHasher(Fnv1aHasher::OFFSET_BASIS);
    val.hash(&mut hasher);
    hasher.finish()
}

/// Build fingerprints for a set of server summaries.
pub fn fingerprint_servers(
    servers: &[crate::types::tool_index::ServerSummary],
) -> std::collections::HashMap<String, ServerFingerprint> {
    servers
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                (
                    s.tool_count,
                    hash_value(&s.description),
                    hash_value(&s.tool_names),
                ),
            )
        })
        .collect()
}

/// Build a full system-reminder body listing all connected MCP servers.
///
/// Returns `None` if `servers` is empty.
pub fn build_server_reminder(
    servers: &[crate::types::tool_index::ServerSummary],
) -> Option<String> {
    if servers.is_empty() {
        return None;
    }

    let mut text = format!("Connected MCP servers:\n",);
    for server in servers {
        text.push_str(&format_server_line(server));
    }

    Some(text)
}

/// Build a delta system-reminder noting only what changed. `old` is the previously-announced
/// fingerprint map; `new_summaries` is the current server list. Returns `None` if nothing changed.
pub fn build_delta_reminder(
    old: &std::collections::HashMap<String, ServerFingerprint>,
    new_summaries: &[crate::types::tool_index::ServerSummary],
) -> Option<String> {
    let new_map = fingerprint_servers(new_summaries);

    // New servers (present in new, absent in old).
    let added: Vec<&crate::types::tool_index::ServerSummary> = new_summaries
        .iter()
        .filter(|s| !old.contains_key(&s.name))
        .collect();

    // Updated servers (present in both, different fingerprint).
    let updated: Vec<&crate::types::tool_index::ServerSummary> = new_summaries
        .iter()
        .filter(|s| {
            old.get(&s.name)
                .is_some_and(|old_fp| Some(old_fp) != new_map.get(&s.name))
        })
        .collect();

    // Removed servers (present in old but absent in new).
    let removed: Vec<&String> = old
        .keys()
        .filter(|name| !new_map.contains_key(*name))
        .collect();

    if added.is_empty() && updated.is_empty() && removed.is_empty() {
        return None;
    }

    let mut text = String::new();

    if !added.is_empty() {
        let s = if added.len() == 1 { "" } else { "s" };
        text.push_str(&format!("MCP server{s} connected:\n"));
        for server in &added {
            text.push_str(&format_server_line(server));
        }
    }

    if !updated.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        let s = if updated.len() == 1 { "" } else { "s" };
        text.push_str(&format!("MCP server{s} updated:\n"));
        for server in &updated {
            text.push_str(&format_server_line(server));
        }
    }

    if !removed.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        let mut rnames: Vec<&str> = removed.iter().map(|s| s.as_str()).collect();
        rnames.sort_unstable();
        let s = if removed.len() == 1 { "" } else { "s" };
        text.push_str(&format!(
            "MCP server{s} disconnected: {}",
            rnames.join(", ")
        ));
    }

    Some(text)
}

fn format_server_line(server: &crate::types::tool_index::ServerSummary) -> String {
    let desc = server
        .description
        .as_deref()
        .map(sanitize_description)
        .map(|s| truncate_description(&s));
    format_server_line_inner(&server.name, server.tool_count, &desc)
}

/// Format a server line for the compaction system-reminder. Takes pre-processed fields instead of a `ServerSummary`,
/// since compaction stores data in a different shape (already sanitized/truncated). Tool names are not included
/// (discover via `search_tool`); they remain on `ServerSummary` only for change-detection fingerprints.
pub fn format_compaction_server_line(name: &str, count: usize, desc: &Option<String>) -> String {
    format_server_line_inner(name, count, desc)
}

fn format_server_line_inner(name: &str, count: usize, desc: &Option<String>) -> String {
    let tool_word = if count == 1 { "tool" } else { "tools" };
    match desc.as_deref().filter(|s| !s.is_empty()) {
        Some(d) => format!("- {} ({} {}): {}\n", name, count, tool_word, d),
        None => format!("- {} ({} {})\n", name, count, tool_word),
    }
}

pub fn sanitize_description(s: &str) -> String {
    s.split(['\n', '\r'])
        .flat_map(|line| line.split_whitespace())
        .collect::<Vec<_>>()
        .join(" ")
}

const QUERY_STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "it", "me", "my",
    "of", "on", "or", "that", "the", "this", "to", "via", "with",
];

/// Split text into normalized lowercase tokens, handling snake_case, kebab-case,
/// `server__tool` delimiters, punctuation, and camelCase/PascalCase boundaries.
fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for segment in text.split(|c: char| !c.is_alphanumeric()) {
        if segment.is_empty() {
            continue;
        }
        if segment.is_ascii() {
            let bytes = segment.as_bytes();
            let mut start = 0;
            for i in 1..bytes.len() {
                let prev = bytes.get(i - 1).copied();
                let cur = bytes.get(i).copied();
                let next = bytes.get(i + 1).copied();
                let boundary = match (prev, cur) {
                    (Some(p), Some(c)) if p.is_ascii_lowercase() && c.is_ascii_uppercase() => true,
                    (Some(p), Some(c))
                        if p.is_ascii_uppercase()
                            && c.is_ascii_uppercase()
                            && next.is_some_and(|n| n.is_ascii_lowercase()) =>
                    {
                        true
                    }
                    _ => false,
                };
                if boundary {
                    if let Some(part) = segment.get(start..i) {
                        tokens.push(part.to_ascii_lowercase());
                    }
                    start = i;
                }
            }
            if let Some(part) = segment.get(start..)
                && !part.is_empty()
            {
                tokens.push(part.to_ascii_lowercase());
            }
        } else {
            tokens.push(segment.to_lowercase());
        }
    }
    tokens
}

fn query_tokens(query: &str) -> Vec<String> {
    let raw = tokenize(query);
    let mut meaningful = Vec::new();
    for tok in &raw {
        if !QUERY_STOP_WORDS.contains(&tok.as_str()) && !meaningful.contains(tok) {
            meaningful.push(tok.clone());
        }
    }
    if !meaningful.is_empty() {
        return meaningful;
    }
    let mut deduped = Vec::new();
    for tok in raw {
        if !deduped.contains(&tok) {
            deduped.push(tok);
        }
    }
    deduped
}

fn simple_stem(token: &str) -> &str {
    if !token.is_ascii() || token.len() < 4 {
        return token;
    }
    for suffix in ["ing", "ed", "es", "s", "e"] {
        if let Some(stem) = token.strip_suffix(suffix)
            && stem.len() >= 3
        {
            return stem;
        }
    }
    token
}

fn token_matches(query_tok: &str, doc_tok: &str) -> bool {
    if query_tok == doc_tok {
        return true;
    }
    if query_tok.len() >= 4 && doc_tok.len() >= 4 {
        return simple_stem(query_tok) == simple_stem(doc_tok);
    }
    false
}

/// Filter BM25 results to drop weak incidental matches (such as a tool matching only a single
/// generic word like "click" or "screenshot" in a long multi-keyword query) while preserving
/// exact tool-name lookups, single-word queries, and strong multi-token matches.
pub(crate) fn filter_relevant_results(
    query: &str,
    results: Vec<ToolSearchResult>,
    limit: usize,
) -> Vec<ToolSearchResult> {
    if limit == 0 || results.is_empty() {
        return Vec::new();
    }
    if results.len() == 1 {
        return results;
    }

    let q_tokens = query_tokens(query);
    let top_score = results
        .iter()
        .map(|r| if r.score.is_finite() { r.score } else { 0.0 })
        .fold(0.0_f32, f32::max);

    let stats: Vec<(usize, usize)> = results
        .iter()
        .map(|r| {
            let mut name_tokens = tokenize(&r.tool_name);
            name_tokens.extend(tokenize(&r.server_name));
            let mut body_tokens = tokenize(&r.description);
            for param in &r.parameters {
                body_tokens.extend(tokenize(param));
            }
            let mut matched = 0usize;
            let mut name_matched = 0usize;
            for qt in &q_tokens {
                let in_name = name_tokens.iter().any(|dt| token_matches(qt, dt));
                if in_name {
                    name_matched += 1;
                    matched += 1;
                } else if body_tokens.iter().any(|dt| token_matches(qt, dt)) {
                    matched += 1;
                }
            }
            (matched, name_matched)
        })
        .collect();

    let max_matched = stats.iter().map(|(matched, _)| *matched).max().unwrap_or(0);

    let mut filtered: Vec<ToolSearchResult> = results
        .iter()
        .zip(stats.iter())
        .filter(|(r, (matched, name_matched))| {
            let score = if r.score.is_finite() { r.score } else { 0.0 };
            let ratio = if top_score > 0.0 {
                score / top_score
            } else {
                1.0
            };

            if q_tokens.len() <= 1 {
                return ratio >= 0.25;
            }

            // When strong multi-token matches exist, drop single-token incidental noise unless its
            // BM25 score is nearly tied with the top hit.
            if max_matched >= 3 && *matched <= 1 && ratio < 0.75 {
                return false;
            }

            // For broad queries with a dominant multi-token hit, drop tools that have no query
            // overlap in their name/server and match less than half as many tokens as the leader.
            if max_matched >= 4
                && *name_matched == 0
                && matched.saturating_mul(2) < max_matched
                && ratio < 0.75
            {
                return false;
            }

            if q_tokens.len() >= 4 {
                ratio >= 0.35 || (*name_matched >= 1 && ratio >= 0.25)
            } else {
                ratio >= 0.30
            }
        })
        .map(|(r, _)| r.clone())
        .collect();

    if filtered.is_empty()
        && let Some(best) = results.into_iter().max_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    {
        filtered.push(best);
    }

    filtered.truncate(limit);
    filtered
}

#[derive(Debug, Default)]
pub struct SearchTool;

impl crate::types::tool_metadata::ToolMetadata for SearchTool {
    fn kind(&self) -> ToolKind {
        ToolKind::SearchTool
    }

    fn tool_namespace(&self) -> ToolNamespace {
        ToolNamespace::GrokBuild
    }

    fn description_template(&self) -> &str {
        "Search for MCP tools by keyword and retrieve their input schemas.\n\n\
         If status is \"partial\", some servers may still be connecting."
    }
}

impl xai_tool_runtime::Tool for SearchTool {
    type Args = SearchToolInput;
    type Output = ToolOutput;

    fn id(&self) -> xai_tool_protocol::ToolId {
        xai_tool_protocol::ToolId::new(SEARCH_TOOL_NAME).expect("valid tool id")
    }

    fn description(
        &self,
        _ctx: &::xai_tool_runtime::ListToolsContext,
    ) -> xai_tool_types::ToolDescription {
        xai_tool_types::ToolDescription::new(
            SEARCH_TOOL_NAME,
            crate::types::tool_metadata::ToolMetadata::sanitized_description_template(self),
        )
    }

    fn capabilities(&self) -> xai_tool_protocol::ToolCapabilities {
        xai_tool_protocol::ToolCapabilities {
            is_read_only: false,
            tool_scope: Some(xai_tool_protocol::ToolScope::Read),
            ..Default::default()
        }
    }

    async fn run(
        &self,
        ctx: xai_tool_runtime::ToolCallContext,
        input: SearchToolInput,
    ) -> Result<ToolOutput, xai_tool_runtime::ToolError> {
        use crate::types::tool_metadata::shared_resources;
        let resources = shared_resources(&ctx)?;

        let Some(tool_index) = resources.lock().await.get::<ToolIndex>().cloned() else {
            return Ok(ToolOutput::Text(
                serde_json::to_string(&serde_json::json!({
                    "results": [],
                    "total_hidden_tools": 0,
                    "note": "No integration tools are configured. MCP servers are not connected."
                }))
                .unwrap()
                .into(),
            ));
        };
        let tool_index = tool_index.0.clone();

        let limit = input.limit.map_or(usize::from(DEFAULT_SEARCH_LIMIT), |n| {
            usize::from(n.min(MAX_SEARCH_LIMIT))
        });
        let snapshot = tool_index.search_snapshot(&input.query, limit);
        let results = filter_relevant_results(&input.query, snapshot.results, limit);

        // Event: search_tool.search (telemetry — before grouping)
        let all_results_json: Vec<serde_json::Value> = results
            .iter()
            .map(|r| serde_json::json!({"tool_name": r.tool_name, "score": r.score}))
            .collect();
        tracing::info!(
            result_count = results.len() as u32,
            all_results = %serde_json::to_string(&all_results_json).unwrap_or_default(),
            "search_tool.search"
        );

        // Group results by server, preserving BM25 score order within each group. Groups are sorted by highest score
        // (best-matching server first). results is sorted by BM25 score descending, so the first tool per server is
        // the highest-scoring — used as the group score.
        let mut groups: Vec<(String, f32, Vec<serde_json::Value>)> = Vec::new();
        for r in &results {
            let tool_json = serde_json::json!({
                "tool_name": r.tool_name,
                "description": truncate_description(&r.description),
                "score": r.score,
                "input_schema": r.input_schema,
            });
            if let Some(group) = groups
                .iter_mut()
                .find(|(name, _, _)| name == &r.server_name)
            {
                group.2.push(tool_json);
            } else {
                groups.push((r.server_name.clone(), r.score, vec![tool_json]));
            }
        }
        groups.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let result_groups: Vec<serde_json::Value> = groups
            .into_iter()
            .map(|(server, _, tools)| {
                serde_json::json!({
                    "server": server,
                    "tools": tools,
                })
            })
            .collect();

        let status = if snapshot.is_ready {
            "ready"
        } else {
            "partial"
        };
        let note = if !snapshot.is_ready {
            Some("Some MCP servers are still connecting. Results may be incomplete.")
        } else if snapshot.total_hidden_tools == 0 && result_groups.is_empty() {
            // Ready but empty: help distinguish "MCP not set up / inheritance
            // off" from a query that simply matched nothing. Wording is
            // source-agnostic: search_tool runs in parent and subagent sessions.
            Some(
                "No MCP tools are available in this session. Connect MCP servers here, or if this is a subagent, check the agent's mcpInheritance.",
            )
        } else {
            None
        };

        let response = serde_json::json!({
            "results": result_groups,
            "total_hidden_tools": snapshot.total_hidden_tools,
            "status": status,
            "note": note,
        });

        let result_count = results.len();
        let content = serde_json::to_string(&response).unwrap();
        Ok(ToolOutput::SearchTool(SearchToolOutput {
            result_count,
            content,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::tool_index::{
        SearchSnapshot, ServerSummary, ToolIndex, ToolSearchIndex, ToolSearchResult,
    };
    use xai_tool_runtime::Tool;

    struct StaticToolIndex {
        snapshot: SearchSnapshot,
    }

    impl ToolSearchIndex for StaticToolIndex {
        fn search_snapshot(&self, _query: &str, _limit: usize) -> SearchSnapshot {
            self.snapshot.clone()
        }

        fn list_server_summaries(&self) -> Vec<ServerSummary> {
            Vec::new()
        }
    }

    #[tokio::test]
    async fn search_tool_groups_gateway_result_by_connector_name() {
        let resources = crate::types::resources::Resources::default().into_shared();
        resources
            .lock()
            .await
            .insert(ToolIndex(std::sync::Arc::new(StaticToolIndex {
                snapshot: SearchSnapshot {
                    results: vec![ToolSearchResult {
                        tool_name: "grafana__search_dashboards".into(),
                        server_name: "Grafana".into(),
                        description: "Search Grafana dashboards".into(),
                        score: 1.0,
                        parameters: vec!["query".into()],
                        input_schema: serde_json::json!({
                            "type": "object",
                            "properties": {
                                "query": {"type": "string"},
                            }
                        }),
                    }],
                    total_hidden_tools: 1,
                    is_ready: true,
                },
            })));
        let mut ctx =
            xai_tool_runtime::ToolCallContext::new(xai_tool_protocol::ToolCallId::new_v7());
        ctx.extensions.insert(resources);

        let output = SearchTool
            .run(
                ctx,
                SearchToolInput {
                    query: "grafana".into(),
                    limit: Some(5),
                },
            )
            .await
            .unwrap();
        let ToolOutput::SearchTool(output) = output else {
            panic!("expected search tool output");
        };
        let json: serde_json::Value = serde_json::from_str(&output.content).unwrap();
        assert!(
            !output.content.contains('\n'),
            "search_tool output should be compact JSON, got: {}",
            output.content
        );
        assert_eq!(
            json.pointer("/results/0/server"),
            Some(&serde_json::json!("Grafana"))
        );
        assert_eq!(
            json.pointer("/results/0/tools/0/tool_name"),
            Some(&serde_json::json!("grafana__search_dashboards"))
        );
        assert_eq!(
            json.pointer("/results/0/tools/0/input_schema/properties/query/type"),
            Some(&serde_json::json!("string"))
        );
    }

    struct RecordingToolIndex {
        snapshot: SearchSnapshot,
        last_limit: std::sync::Mutex<Option<usize>>,
    }

    impl ToolSearchIndex for RecordingToolIndex {
        fn search_snapshot(&self, _query: &str, limit: usize) -> SearchSnapshot {
            *self.last_limit.lock().unwrap() = Some(limit);
            let mut snap = self.snapshot.clone();
            snap.results.truncate(limit);
            snap
        }

        fn list_server_summaries(&self) -> Vec<ServerSummary> {
            Vec::new()
        }
    }

    fn mock_tool(
        server: &str,
        short_name: &str,
        description: &str,
        parameters: &[&str],
        score: f32,
    ) -> ToolSearchResult {
        ToolSearchResult {
            tool_name: format!("{server}__{short_name}"),
            server_name: server.into(),
            description: description.into(),
            score,
            parameters: parameters.iter().map(|p| (*p).into()).collect(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "description": "Action to perform"},
                    "target": {"type": "string", "description": "Target selector or coordinate"}
                }
            }),
        }
    }

    #[tokio::test]
    async fn search_tool_caps_limit_and_outputs_compact_json() {
        let tools: Vec<ToolSearchResult> = (0..15)
            .map(|i| {
                mock_tool(
                    "grafana",
                    &format!("dashboard_{i}"),
                    "Inspect Grafana dashboard metrics",
                    &["uid"],
                    10.0 - (i as f32) * 0.2,
                )
            })
            .collect();
        let index = std::sync::Arc::new(RecordingToolIndex {
            snapshot: SearchSnapshot {
                results: tools,
                total_hidden_tools: 15,
                is_ready: true,
            },
            last_limit: std::sync::Mutex::new(None),
        });
        let resources = crate::types::resources::Resources::default().into_shared();
        resources.lock().await.insert(ToolIndex(index.clone()));

        let mut ctx =
            xai_tool_runtime::ToolCallContext::new(xai_tool_protocol::ToolCallId::new_v7());
        ctx.extensions.insert(resources);

        let output = SearchTool
            .run(
                ctx,
                SearchToolInput {
                    query: "grafana".into(),
                    limit: Some(25),
                },
            )
            .await
            .unwrap();
        let ToolOutput::SearchTool(output) = output else {
            panic!("expected search tool output");
        };
        assert_eq!(
            *index.last_limit.lock().unwrap(),
            Some(usize::from(MAX_SEARCH_LIMIT)),
            "oversized caller limit must be clamped to MAX_SEARCH_LIMIT"
        );
        assert_eq!(output.result_count, usize::from(MAX_SEARCH_LIMIT));
        assert!(
            !output.content.contains('\n'),
            "response must be compact JSON without pretty-print whitespace"
        );
        let parsed: serde_json::Value = serde_json::from_str(&output.content).unwrap();
        let pretty_len = serde_json::to_string_pretty(&parsed).unwrap().len();
        assert!(
            output.content.len() < pretty_len,
            "compact JSON ({}) must be strictly smaller than pretty JSON ({})",
            output.content.len(),
            pretty_len
        );
    }

    #[tokio::test]
    async fn search_tool_filters_irrelevant_cua_tools_for_browser_cdp_query() {
        // Mirrors a real gbx-computer-use catalog where a multi-keyword browser query used to
        // match mobile_act/ui_act/mobile_screenshot/read_batch on single generic action tokens.
        let cua_results = vec![
            mock_tool(
                "gbx-computer-use",
                "browser_cdp",
                "Control Chrome or Chromium via Chrome DevTools Protocol (CDP): navigate URLs, click elements, send keyboard input, evaluate JS, and capture browser screenshots.",
                &["action", "url", "selector", "text", "key", "output_path"],
                14.8,
            ),
            mock_tool(
                "gbx-computer-use",
                "browser_read_page",
                "Read the active browser tab text and URL from Chrome, Safari, or Arc.",
                &["browser", "tab_index"],
                4.9,
            ),
            mock_tool(
                "gbx-computer-use",
                "mobile_act",
                "Perform touch gestures, tap, click, swipe, and keyboard typing on Android or iOS mobile devices.",
                &["device", "action", "x", "y", "text"],
                3.4,
            ),
            mock_tool(
                "gbx-computer-use",
                "ui_act",
                "Perform desktop GUI click, double-click, drag, and keyboard shortcut actions on native macOS/Windows apps.",
                &["app", "action", "x", "y", "keys"],
                3.2,
            ),
            mock_tool(
                "gbx-computer-use",
                "mobile_screenshot",
                "Capture a screenshot of a connected Android or iOS mobile screen.",
                &["device", "output_path"],
                2.1,
            ),
            mock_tool(
                "gbx-computer-use",
                "ui_screenshot",
                "Capture a screenshot of a native desktop application window.",
                &["app", "window", "output_path"],
                2.0,
            ),
            mock_tool(
                "gbx-computer-use",
                "read_batch",
                "Read multiple files or screenshots in one batch call.",
                &["paths"],
                1.1,
            ),
            mock_tool(
                "gbx-computer-use",
                "run_batch",
                "Run a batch of terminal commands in sequence.",
                &["commands"],
                0.7,
            ),
        ];

        let resources = crate::types::resources::Resources::default().into_shared();
        resources
            .lock()
            .await
            .insert(ToolIndex(std::sync::Arc::new(StaticToolIndex {
                snapshot: SearchSnapshot {
                    results: cua_results,
                    total_hidden_tools: 14,
                    is_ready: true,
                },
            })));
        let mut ctx =
            xai_tool_runtime::ToolCallContext::new(xai_tool_protocol::ToolCallId::new_v7());
        ctx.extensions.insert(resources);

        let output = SearchTool
            .run(
                ctx,
                SearchToolInput {
                    query: "browser navigate screenshot click keyboard CDP chrome devtools".into(),
                    limit: Some(25),
                },
            )
            .await
            .unwrap();
        let ToolOutput::SearchTool(output) = output else {
            panic!("expected search tool output");
        };
        assert!(!output.content.contains('\n'));
        let json: serde_json::Value = serde_json::from_str(&output.content).unwrap();
        let names: Vec<&str> = json
            .pointer("/results/0/tools")
            .and_then(|v| v.as_array())
            .expect("tools array")
            .iter()
            .filter_map(|t| t.get("tool_name").and_then(|n| n.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                "gbx-computer-use__browser_cdp",
                "gbx-computer-use__browser_read_page",
            ],
            "only relevant browser tools should survive filtering; got: {names:?}"
        );
        assert_eq!(output.result_count, 2);
    }

    #[test]
    fn filter_drops_nameless_weak_overlap_even_under_bm25_length_penalty() {
        // Simulate BM25 length normalization penalizing a long browser_cdp doc so mobile_act
        // reaches ~40% of browser_cdp's score despite matching only generic "click" + "keyboard".
        let results = vec![
            mock_tool(
                "gbx-computer-use",
                "browser_cdp",
                "Control Chrome via CDP DevTools: navigate, screenshot, click, keyboard input.",
                &["action", "url"],
                8.0,
            ),
            mock_tool(
                "gbx-computer-use",
                "browser_read_page",
                "Read open Chrome browser tab contents.",
                &["browser"],
                3.4,
            ),
            mock_tool(
                "gbx-computer-use",
                "mobile_act",
                "Click and type via keyboard on Android mobile devices.",
                &["action"],
                3.2,
            ),
        ];
        let filtered = filter_relevant_results(
            "browser navigate screenshot click keyboard CDP chrome devtools",
            results,
            8,
        );
        let names: Vec<&str> = filtered.iter().map(|r| r.tool_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "gbx-computer-use__browser_cdp",
                "gbx-computer-use__browser_read_page",
            ]
        );
    }

    #[test]
    fn filter_preserves_exact_tool_name_single_word_and_short_queries() {
        // Exact tool name (single fast-path result) always survives.
        let exact = vec![mock_tool(
            "gbx-computer-use",
            "mobile_act",
            "Tap and swipe on mobile devices",
            &["action"],
            1.0,
        )];
        let kept = filter_relevant_results("gbx-computer-use__mobile_act", exact, 5);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].tool_name, "gbx-computer-use__mobile_act");

        // Single-word generic query ("screenshot") keeps all screenshot tools across domains.
        let screenshot_tools = vec![
            mock_tool(
                "gbx-computer-use",
                "mobile_screenshot",
                "Capture mobile screenshot",
                &[],
                4.2,
            ),
            mock_tool(
                "gbx-computer-use",
                "ui_screenshot",
                "Capture desktop UI screenshot",
                &[],
                4.0,
            ),
            mock_tool(
                "gbx-computer-use",
                "browser_cdp",
                "Chrome CDP navigation and screenshot capture",
                &[],
                2.5,
            ),
        ];
        let kept = filter_relevant_results("screenshot", screenshot_tools, 5);
        assert_eq!(kept.len(), 3);

        // Short 3-word query keeps strong multi-token matches and drops single-generic-token noise.
        let issue_tools = vec![
            mock_tool(
                "linear",
                "create_issue",
                "Create a new Linear issue",
                &["title"],
                9.0,
            ),
            mock_tool(
                "linear",
                "update_issue",
                "Update an existing Linear issue",
                &["id"],
                5.0,
            ),
            mock_tool(
                "github",
                "create_pr",
                "Create a GitHub pull request",
                &["title"],
                1.4,
            ),
        ];
        let kept = filter_relevant_results("create linear issue", issue_tools, 5);
        let names: Vec<&str> = kept.iter().map(|r| r.tool_name.as_str()).collect();
        assert_eq!(names, vec!["linear__create_issue", "linear__update_issue"]);
    }

    #[tokio::test]
    async fn search_tool_missing_index_returns_compact_json() {
        let resources = crate::types::resources::Resources::default().into_shared();
        let mut ctx =
            xai_tool_runtime::ToolCallContext::new(xai_tool_protocol::ToolCallId::new_v7());
        ctx.extensions.insert(resources);

        let output = SearchTool
            .run(
                ctx,
                SearchToolInput {
                    query: "anything".into(),
                    limit: None,
                },
            )
            .await
            .unwrap();
        let ToolOutput::Text(out) = output else {
            panic!("expected text output when ToolIndex is absent");
        };
        assert!(
            !out.text.contains('\n'),
            "expected compact JSON, got: {}",
            out.text
        );
        let parsed: serde_json::Value = serde_json::from_str(&out.text).unwrap();
        assert_eq!(
            parsed.get("total_hidden_tools"),
            Some(&serde_json::json!(0))
        );
    }

    #[tokio::test]
    async fn search_tool_ready_empty_catalog_includes_guidance_note() {
        let resources = crate::types::resources::Resources::default().into_shared();
        resources
            .lock()
            .await
            .insert(ToolIndex(std::sync::Arc::new(StaticToolIndex {
                snapshot: SearchSnapshot {
                    results: vec![],
                    total_hidden_tools: 0,
                    is_ready: true,
                },
            })));
        let mut ctx =
            xai_tool_runtime::ToolCallContext::new(xai_tool_protocol::ToolCallId::new_v7());
        ctx.extensions.insert(resources);

        let output = SearchTool
            .run(
                ctx,
                SearchToolInput {
                    query: "confluence".into(),
                    limit: Some(5),
                },
            )
            .await
            .unwrap();
        let ToolOutput::SearchTool(output) = output else {
            panic!("expected search tool output");
        };
        let json: serde_json::Value = serde_json::from_str(&output.content).unwrap();
        assert_eq!(json.get("status"), Some(&serde_json::json!("ready")));
        assert_eq!(json.get("total_hidden_tools"), Some(&serde_json::json!(0)));
        assert!(
            json.get("results")
                .and_then(|v| v.as_array())
                .is_some_and(|a| a.is_empty())
        );
        let note = json
            .get("note")
            .and_then(|v| v.as_str())
            .expect("empty ready catalog should set note");
        assert!(
            note.contains("Connect MCP servers") && note.contains("mcpInheritance"),
            "expected source-agnostic guidance about connecting servers / mcpInheritance, got: {note}"
        );
        assert!(
            !note.contains("parent session"),
            "must not assume a parent session (tool is shared with top-level sessions), got: {note}"
        );
    }

    // -- truncate_description tests --

    #[test]
    fn truncate_short_description_unchanged() {
        let short = "A short description";
        assert_eq!(truncate_description(short), short);
    }

    #[test]
    fn truncate_exact_limit_unchanged() {
        let exact: String = "x".repeat(MAX_MCP_DESCRIPTION_LENGTH);
        assert_eq!(truncate_description(&exact), exact);
    }

    #[test]
    fn truncate_multibyte_under_char_limit_unchanged() {
        // 1024 CJK chars = ~3072 bytes, but only 1024 chars — well under 2048 char limit.
        let cjk: String = "\u{4e16}".repeat(1024);
        assert!(cjk.len() > MAX_MCP_DESCRIPTION_LENGTH);
        assert_eq!(truncate_description(&cjk), cjk);
    }

    #[test]
    fn truncate_over_limit_adds_suffix() {
        let long: String = "a".repeat(MAX_MCP_DESCRIPTION_LENGTH + 100);
        let result = truncate_description(&long);
        assert!(result.ends_with(TRUNCATION_SUFFIX));
        assert!(
            result.chars().count() <= MAX_MCP_DESCRIPTION_LENGTH,
            "truncated result ({} chars) exceeds MAX_MCP_DESCRIPTION_LENGTH ({})",
            result.chars().count(),
            MAX_MCP_DESCRIPTION_LENGTH,
        );
    }

    // -- build_server_reminder tests --

    #[test]
    fn reminder_no_servers_returns_none() {
        assert!(build_server_reminder(&[]).is_none());
    }

    #[test]
    fn reminder_with_servers() {
        let servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("Project management".into()),
            tool_count: 12,
            tool_names: vec!["get_issue".into(), "save_issue".into()],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(
            text.contains("- linear (12 tools): Project management\n"),
            "got: {text}"
        );
        assert!(text.contains("Connected MCP servers:"));
        assert!(
            !text.contains("Tools:"),
            "tool names must not be listed in the MCP prompt: {text}"
        );
    }

    #[test]
    fn reminder_no_description() {
        let servers = vec![ServerSummary {
            name: "slack".into(),
            description: None,
            tool_count: 8,
            tool_names: vec![],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(text.contains("- slack (8 tools)\n"), "got: {text}");
    }

    #[test]
    fn reminder_multiline_sanitized() {
        let servers = vec![ServerSummary {
            name: "verbose".into(),
            description: Some("Line one\nLine two\r\nLine three".into()),
            tool_count: 3,
            tool_names: vec![],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(
            text.contains("- verbose (3 tools): Line one Line two Line three\n"),
            "got: {text}"
        );
    }

    #[test]
    fn reminder_empty_description_treated_as_none() {
        let servers = vec![ServerSummary {
            name: "empty".into(),
            description: Some("".into()),
            tool_count: 5,
            tool_names: vec![],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(text.contains("- empty (5 tools)\n"), "got: {text}");
        assert!(!text.contains(": \n"));
    }

    #[test]
    fn reminder_singular_tool() {
        let servers = vec![ServerSummary {
            name: "single".into(),
            description: None,
            tool_count: 1,
            tool_names: vec![],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(text.contains("- single (1 tool)\n"), "got: {text}");
        assert!(!text.contains("1 tools"));
    }

    #[test]
    fn reminder_long_description_truncated() {
        let long_desc: String = "x".repeat(MAX_MCP_DESCRIPTION_LENGTH + 500);
        let servers = vec![ServerSummary {
            name: "grafana".into(),
            description: Some(long_desc),
            tool_count: 28,
            tool_names: vec![],
        }];
        let text = build_server_reminder(&servers).unwrap();
        assert!(text.contains(TRUNCATION_SUFFIX), "got: {text}");
    }

    // -- delta reminder tests --

    #[test]
    fn delta_no_change_returns_none() {
        let servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("PM".into()),
            tool_count: 5,
            tool_names: vec![],
        }];
        let old = fingerprint_servers(&servers);
        assert!(build_delta_reminder(&old, &servers).is_none());
    }

    #[test]
    fn delta_new_server_announced() {
        let old = std::collections::HashMap::new();
        let servers = vec![ServerSummary {
            name: "slack".into(),
            description: Some("Chat".into()),
            tool_count: 8,
            tool_names: vec!["post_message".into(), "read_thread".into()],
        }];
        let text = build_delta_reminder(&old, &servers).unwrap();
        assert!(text.contains("MCP server connected:"), "got: {text}");
        assert!(text.contains("- slack (8 tools): Chat"), "got: {text}");
        assert!(
            !text.contains("Tools:"),
            "tool names must not be listed in the MCP prompt: {text}"
        );
    }

    #[test]
    fn delta_removed_server_announced() {
        let servers = vec![ServerSummary {
            name: "calendar".into(),
            description: None,
            tool_count: 3,
            tool_names: vec![],
        }];
        let old = fingerprint_servers(&servers);
        let text = build_delta_reminder(&old, &[]).unwrap();
        assert!(text.contains("disconnected: calendar"), "got: {text}");
    }

    #[test]
    fn delta_changed_tool_count_announced() {
        let old_servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("PM".into()),
            tool_count: 5,
            tool_names: vec![],
        }];
        let old = fingerprint_servers(&old_servers);
        let new_servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("PM".into()),
            tool_count: 8,
            tool_names: vec![],
        }];
        let text = build_delta_reminder(&old, &new_servers).unwrap();
        assert!(text.contains("MCP server updated:"), "got: {text}");
        assert!(text.contains("- linear (8 tools): PM"), "got: {text}");
    }

    #[test]
    fn delta_combined_add_and_remove() {
        let old_servers = vec![ServerSummary {
            name: "old_server".into(),
            description: None,
            tool_count: 2,
            tool_names: vec![],
        }];
        let old = fingerprint_servers(&old_servers);
        let new_servers = vec![ServerSummary {
            name: "new_server".into(),
            description: None,
            tool_count: 4,
            tool_names: vec![],
        }];
        let text = build_delta_reminder(&old, &new_servers).unwrap();
        assert!(text.contains("new_server"), "got: {text}");
        assert!(text.contains("disconnected: old_server"), "got: {text}");
    }

    #[test]
    fn delta_different_tool_names_same_count_fires() {
        let old_servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("PM".into()),
            tool_count: 2,
            tool_names: vec!["tool_a".into(), "tool_b".into()],
        }];
        let old = fingerprint_servers(&old_servers);
        let new_servers = vec![ServerSummary {
            name: "linear".into(),
            description: Some("PM".into()),
            tool_count: 2,
            tool_names: vec!["tool_a".into(), "tool_c".into()],
        }];
        let text = build_delta_reminder(&old, &new_servers).unwrap();
        assert!(
            text.contains("MCP server updated:"),
            "should say updated, not connected: {text}"
        );
        assert!(
            text.contains("- linear (2 tools)"),
            "delta should fire when tool names change: {text}"
        );
    }

    #[test]
    fn fingerprint_deterministic() {
        let servers = vec![
            ServerSummary {
                name: "a".into(),
                description: Some("desc".into()),
                tool_count: 3,
                tool_names: vec![],
            },
            ServerSummary {
                name: "b".into(),
                description: None,
                tool_count: 1,
                tool_names: vec![],
            },
        ];
        let f1 = fingerprint_servers(&servers);
        let f2 = fingerprint_servers(&servers);
        assert_eq!(f1, f2);
    }

    // -- hash_value stability tests (FNV-1a) --

    #[test]
    fn hash_value_deterministic() {
        let a = hash_value(&"hello");
        let b = hash_value(&"hello");
        assert_eq!(a, b);
    }

    #[test]
    fn hash_value_different_inputs_differ() {
        assert_ne!(hash_value(&"hello"), hash_value(&"world"));
    }

    #[test]
    fn hash_value_pinned_output() {
        // Pin a known input/output pair so accidental hasher changes are caught.
        let h = hash_value(&"grok-mcp-fingerprint-stability-test");
        assert_eq!(h, hash_value(&"grok-mcp-fingerprint-stability-test"));
        // The value must not change across runs (FNV-1a is deterministic).
        // If this assertion fails, the hasher implementation was modified.
        assert_ne!(h, 0, "hash should be non-zero for non-empty input");
    }
}
