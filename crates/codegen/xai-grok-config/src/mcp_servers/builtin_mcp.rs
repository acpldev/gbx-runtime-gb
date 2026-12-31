//! Native built-in Streamable HTTP MCP server injection (`GBX_BUILTIN_MCP_URL`),
//! legacy `gbx-computer-use` stdio deduplication, and `GBX_NO_COMPUTER_USE` suppression.

use std::collections::BTreeSet;

use agent_client_protocol as acp;

use crate::mcp_servers::{
    McpServerDetails, McpServerSource, McpServerTimeouts, McpServerTransport, SessionMcpServer,
    SessionMcpTier, mcp_server_name,
};

/// Resolved built-in MCP environment settings from `GBX_BUILTIN_MCP_URL`,
/// `GBX_BUILTIN_MCP_NAME`, `GBX_NO_COMPUTER_USE`, and `GBX_XAI_API_KEY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinMcpEnv {
    pub url: Option<String>,
    pub name: String,
    pub api_key: Option<String>,
    pub computer_use_disabled: bool,
}

impl BuiltinMcpEnv {
    pub fn from_env() -> Self {
        Self {
            url: xai_grok_env::builtin_mcp_url(),
            name: xai_grok_env::builtin_mcp_name(),
            api_key: xai_grok_env::env_string("GBX_XAI_API_KEY"),
            computer_use_disabled: xai_grok_env::computer_use_disabled(),
        }
    }

    /// Returns the injected Streamable HTTP server when `GBX_BUILTIN_MCP_URL` is set
    /// and `GBX_NO_COMPUTER_USE` is not truthy.
    pub fn http_server(&self) -> Option<acp::McpServer> {
        if self.computer_use_disabled {
            return None;
        }
        let url = self
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let name = self.effective_name();
        let mut headers = Vec::new();
        if let Some(key) = self
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            headers.push(acp::HttpHeader::new(
                "Authorization",
                format!("Bearer {key}"),
            ));
        }
        Some(acp::McpServer::Http(
            acp::McpServerHttp::new(name, url.to_string()).headers(headers),
        ))
    }

    /// Returns the effective name if built-in MCP is active (URL set and not suppressed).
    pub fn active_name(&self) -> Option<&str> {
        if self.computer_use_disabled {
            return None;
        }
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some(self.effective_name())
    }

    fn effective_name(&self) -> &str {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            xai_grok_env::DEFAULT_BUILTIN_MCP_NAME
        } else {
            trimmed
        }
    }

    /// Returns true if `server_name` matches the built-in server or default computer-use server name.
    pub fn matches_computer_use_name(&self, server_name: &str) -> bool {
        server_name == self.effective_name()
            || server_name.eq_ignore_ascii_case(xai_grok_env::DEFAULT_BUILTIN_MCP_NAME)
    }

    fn should_replace_existing(&self, server_name: &str, is_stdio: bool) -> bool {
        if server_name == self.effective_name() {
            return true;
        }
        is_stdio && server_name.eq_ignore_ascii_case(xai_grok_env::DEFAULT_BUILTIN_MCP_NAME)
    }
}

/// Apply `GBX_NO_COMPUTER_USE` suppression and `GBX_BUILTIN_MCP_URL` injection/deduplication
/// to a resolved session MCP list, maintaining deterministic name sort order.
pub fn apply_builtin_mcp_to_session_servers(
    servers: &mut Vec<SessionMcpServer>,
    env: &BuiltinMcpEnv,
) {
    if env.computer_use_disabled {
        servers.retain(|entry| !env.matches_computer_use_name(mcp_server_name(&entry.server)));
        return;
    }
    let Some(builtin_server) = env.http_server() else {
        return;
    };
    servers.retain(|entry| {
        let name = mcp_server_name(&entry.server);
        let is_stdio = matches!(entry.server, acp::McpServer::Stdio(_));
        !env.should_replace_existing(name, is_stdio)
    });
    servers.push(SessionMcpServer {
        server: builtin_server,
        tier: SessionMcpTier::Native,
    });
    servers.sort_by(|a, b| mcp_server_name(&a.server).cmp(mcp_server_name(&b.server)));
}

/// Apply `GBX_NO_COMPUTER_USE` suppression and `GBX_BUILTIN_MCP_URL` injection/deduplication
/// to a list of `acp::McpServer`.
pub fn apply_builtin_mcp_to_acp_servers(servers: &mut Vec<acp::McpServer>, env: &BuiltinMcpEnv) {
    if env.computer_use_disabled {
        servers.retain(|server| !env.matches_computer_use_name(mcp_server_name(server)));
        return;
    }
    let Some(builtin_server) = env.http_server() else {
        return;
    };
    servers.retain(|server| {
        let name = mcp_server_name(server);
        let is_stdio = matches!(server, acp::McpServer::Stdio(_));
        !env.should_replace_existing(name, is_stdio)
    });
    servers.push(builtin_server);
}

/// Apply `GBX_NO_COMPUTER_USE` suppression and `GBX_BUILTIN_MCP_URL` injection/deduplication
/// to a list of [`McpServerDetails`] (used by `mcp/list`, `mcp_doctor`, etc.).
pub fn apply_builtin_mcp_to_details(servers: &mut Vec<McpServerDetails>, env: &BuiltinMcpEnv) {
    if env.computer_use_disabled {
        servers.retain(|entry| !env.matches_computer_use_name(&entry.name));
        return;
    }
    let Some(url) = env.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    servers.retain(|entry| {
        let is_stdio = matches!(entry.transport, McpServerTransport::Stdio { .. });
        !env.should_replace_existing(&entry.name, is_stdio)
    });
    let mut headers = Vec::new();
    if let Some(key) = env
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        headers.push(("Authorization".to_string(), format!("Bearer {key}")));
    }
    servers.push(McpServerDetails {
        name: env.effective_name().to_string(),
        transport: McpServerTransport::Http {
            url: url.to_string(),
            headers,
            bearer_token_file: None,
        },
        source: McpServerSource::UserConfig {
            path: crate::grok_home().join(crate::USER_CONFIG_FILENAME),
        },
        timeouts: McpServerTimeouts::default(),
        disabled_tools: BTreeSet::new(),
        oauth: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdio_server(name: &str) -> acp::McpServer {
        acp::McpServer::Stdio(
            acp::McpServerStdio::new(name, "gbx")
                .args(vec!["mcp-server".into(), "--computer-use-only".into()]),
        )
    }

    fn http_server(name: &str, url: &str) -> acp::McpServer {
        acp::McpServer::Http(acp::McpServerHttp::new(name, url))
    }

    #[test]
    fn injects_builtin_http_server_with_bearer_auth() {
        let env = BuiltinMcpEnv {
            url: Some("http://127.0.0.1:41234/gbx/mcp".into()),
            name: xai_grok_env::DEFAULT_BUILTIN_MCP_NAME.into(),
            api_key: Some("ephemeral-secret".into()),
            computer_use_disabled: false,
        };
        let mut servers = vec![SessionMcpServer {
            server: http_server("other", "https://example.com/mcp"),
            tier: SessionMcpTier::Native,
        }];

        apply_builtin_mcp_to_session_servers(&mut servers, &env);

        assert_eq!(servers.len(), 2);
        let cua = servers
            .iter()
            .find(|s| mcp_server_name(&s.server) == "gbx-computer-use")
            .expect("built-in server injected");
        assert_eq!(cua.tier, SessionMcpTier::Native);
        match &cua.server {
            acp::McpServer::Http(http) => {
                assert_eq!(http.url, "http://127.0.0.1:41234/gbx/mcp");
                assert_eq!(http.headers.len(), 1);
                assert_eq!(http.headers[0].name, "Authorization");
                assert_eq!(http.headers[0].value, "Bearer ephemeral-secret");
            }
            other => panic!("expected Http server, got {other:?}"),
        }
    }

    #[test]
    fn injects_builtin_http_server_without_auth_header_when_key_missing() {
        let env = BuiltinMcpEnv {
            url: Some("http://127.0.0.1:41234/gbx/mcp".into()),
            name: "custom-cua".into(),
            api_key: None,
            computer_use_disabled: false,
        };
        let mut servers = Vec::new();
        apply_builtin_mcp_to_acp_servers(&mut servers, &env);

        assert_eq!(servers.len(), 1);
        match &servers[0] {
            acp::McpServer::Http(http) => {
                assert_eq!(http.name, "custom-cua");
                assert_eq!(http.url, "http://127.0.0.1:41234/gbx/mcp");
                assert!(http.headers.is_empty());
            }
            other => panic!("expected Http server, got {other:?}"),
        }
    }

    #[test]
    fn deduplicates_legacy_gbx_computer_use_stdio_entry() {
        let env = BuiltinMcpEnv {
            url: Some("http://127.0.0.1:50000/gbx/mcp".into()),
            name: xai_grok_env::DEFAULT_BUILTIN_MCP_NAME.into(),
            api_key: Some("tok".into()),
            computer_use_disabled: false,
        };
        let mut servers = vec![
            SessionMcpServer {
                server: stdio_server("gbx-computer-use"),
                tier: SessionMcpTier::Native,
            },
            SessionMcpServer {
                server: stdio_server("github"),
                tier: SessionMcpTier::Native,
            },
        ];

        apply_builtin_mcp_to_session_servers(&mut servers, &env);

        let cua_entries: Vec<_> = servers
            .iter()
            .filter(|s| mcp_server_name(&s.server) == "gbx-computer-use")
            .collect();
        assert_eq!(
            cua_entries.len(),
            1,
            "legacy stdio must be replaced, never duplicated"
        );
        assert!(matches!(cua_entries[0].server, acp::McpServer::Http(_)));
        assert!(
            servers
                .iter()
                .any(|s| mcp_server_name(&s.server) == "github")
        );
    }

    #[test]
    fn custom_builtin_name_still_deduplicates_legacy_computer_use_stdio() {
        let env = BuiltinMcpEnv {
            url: Some("http://127.0.0.1:50000/gbx/mcp".into()),
            name: "my-cua".into(),
            api_key: None,
            computer_use_disabled: false,
        };
        let mut servers = vec![
            SessionMcpServer {
                server: stdio_server("gbx-computer-use"),
                tier: SessionMcpTier::Native,
            },
            SessionMcpServer {
                server: stdio_server("other"),
                tier: SessionMcpTier::Native,
            },
        ];

        apply_builtin_mcp_to_session_servers(&mut servers, &env);

        assert!(
            servers
                .iter()
                .all(|s| mcp_server_name(&s.server) != "gbx-computer-use"),
            "legacy stdio gbx-computer-use should be removed"
        );
        assert!(
            servers
                .iter()
                .any(|s| mcp_server_name(&s.server) == "my-cua"
                    && matches!(s.server, acp::McpServer::Http(_)))
        );
        assert!(
            servers
                .iter()
                .any(|s| mcp_server_name(&s.server) == "other")
        );
    }

    #[test]
    fn no_computer_use_suppresses_both_builtin_and_legacy_entries() {
        let env = BuiltinMcpEnv {
            url: Some("http://127.0.0.1:50000/gbx/mcp".into()),
            name: "custom-cua".into(),
            api_key: Some("tok".into()),
            computer_use_disabled: true,
        };
        let mut servers = vec![
            SessionMcpServer {
                server: stdio_server("gbx-computer-use"),
                tier: SessionMcpTier::Native,
            },
            SessionMcpServer {
                server: http_server("custom-cua", "http://127.0.0.1:9999/mcp"),
                tier: SessionMcpTier::Foreign,
            },
            SessionMcpServer {
                server: stdio_server("keep-me"),
                tier: SessionMcpTier::Native,
            },
        ];

        apply_builtin_mcp_to_session_servers(&mut servers, &env);

        assert_eq!(servers.len(), 1);
        assert_eq!(mcp_server_name(&servers[0].server), "keep-me");
    }

    #[test]
    fn noop_when_url_absent_and_computer_use_not_disabled() {
        let env = BuiltinMcpEnv {
            url: None,
            name: xai_grok_env::DEFAULT_BUILTIN_MCP_NAME.into(),
            api_key: Some("tok".into()),
            computer_use_disabled: false,
        };
        let mut servers = vec![SessionMcpServer {
            server: stdio_server("gbx-computer-use"),
            tier: SessionMcpTier::Native,
        }];

        apply_builtin_mcp_to_session_servers(&mut servers, &env);

        assert_eq!(servers.len(), 1);
        assert!(matches!(servers[0].server, acp::McpServer::Stdio(_)));
    }
}
