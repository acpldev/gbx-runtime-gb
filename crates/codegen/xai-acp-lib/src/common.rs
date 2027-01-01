use agent_client_protocol as acp;
use tokio::sync::{mpsc, oneshot};

use crate::message::{AcpAgentMessage, AcpClientMessage};

pub type AcpResult<T> = Result<T, acp::Error>;

pub type AcpRxo<T> = oneshot::Receiver<AcpResult<T>>;
pub type AcpTxo<T> = oneshot::Sender<AcpResult<T>>;

pub type AcpClientRx = mpsc::UnboundedReceiver<AcpClientMessage>;
pub type AcpClientTx = mpsc::UnboundedSender<AcpClientMessage>;

pub type AcpAgentRx = mpsc::UnboundedReceiver<AcpAgentMessage>;
pub type AcpAgentTx = mpsc::UnboundedSender<AcpAgentMessage>;

pub fn acp_internal_error(message: impl Into<String>) -> acp::Error {
    acp::Error::new(acp::ErrorCode::InternalError.into(), message)
}

/// The two ways an [`acp_send`](crate::acp_send) round-trip fails when the channel is closed.
/// Both surface as JSON-RPC `INTERNAL_ERROR`; the typed `data` discriminant lets callers
/// tell them apart without substring-matching the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpChannelFailure {
    /// The request could not be ENQUEUED: the receiver half (the peer's
    /// connection task) is already gone, so no peer is listening — e.g. a
    /// headless run with no client wired.
    SendFailed,
    /// The request was enqueued but the RESPONSE channel was dropped before a
    /// reply arrived: a peer received the request, then went away (disconnect /
    /// process exit) without answering.
    RecvFailed,
}

impl AcpChannelFailure {
    /// `data` object key under which [`acp_send`](crate::acp_send) records the
    /// kind. Namespaced so it can never collide with other `with_data` payloads.
    const DATA_KEY: &'static str = "xaiAcpChannelFailure";

    const fn tag(self) -> &'static str {
        match self {
            Self::SendFailed => "send_failed",
            Self::RecvFailed => "recv_failed",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "send_failed" => Some(Self::SendFailed),
            "recv_failed" => Some(Self::RecvFailed),
            _ => None,
        }
    }
}

/// Build the channel-closed error for [`acp_send`](crate::acp_send), tagging a typed
/// [`AcpChannelFailure`] in `data`. The error `code` stays `INTERNAL_ERROR`.
pub(crate) fn acp_channel_failure_error(
    message: impl Into<String>,
    kind: AcpChannelFailure,
) -> acp::Error {
    acp_internal_error(message).data(serde_json::json!({ AcpChannelFailure::DATA_KEY: kind.tag() }))
}

/// Recover the [`AcpChannelFailure`] kind from an error, or `None` if the error
/// did not originate from [`acp_send`](crate::acp_send)'s channel-closed paths
/// (or predates the tag). Consumers use this instead of inspecting `message`.
pub fn acp_channel_failure(err: &acp::Error) -> Option<AcpChannelFailure> {
    err.data
        .as_ref()
        .and_then(|data| data.get(AcpChannelFailure::DATA_KEY))
        .and_then(|value| value.as_str())
        .and_then(AcpChannelFailure::from_tag)
}

/// Default maximum serialized JSON bytes emitted per ACP gateway debug trace line.
/// Prevents multi-megabyte base64 image pastes (`session/prompt`) or large session
/// replays from bloating `GBX_GROK_DEBUG_LOG`.
pub const GATEWAY_LOG_MAX_BYTES: usize = 2048;

struct BoundedJsonWriter {
    buf: Vec<u8>,
    max_bytes: usize,
    total_bytes: usize,
}

impl BoundedJsonWriter {
    fn new(max_bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(max_bytes.min(256)),
            max_bytes,
            total_bytes: 0,
        }
    }

    fn finish(self) -> String {
        if self.total_bytes <= self.max_bytes {
            return String::from_utf8(self.buf).unwrap_or_default();
        }
        let valid_len = utf8_prefix_len(&self.buf);
        let prefix = std::str::from_utf8(&self.buf[..valid_len]).unwrap_or_default();
        format!("{prefix}... [truncated, {} bytes total]", self.total_bytes)
    }
}

fn utf8_prefix_len(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(err) => err.valid_up_to(),
    }
}

impl std::io::Write for BoundedJsonWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.total_bytes = self.total_bytes.saturating_add(data.len());
        let remaining = self.max_bytes.saturating_sub(self.buf.len());
        if remaining > 0 {
            let take = remaining.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Compact single-line JSON for gateway debug traces. Uncolored: this feeds log files.
/// Replaces the former `colored_json` helper (dropped to shrink the dependency tree).
#[doc(hidden)]
pub fn compact_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Compact single-line JSON capped to at most `max_bytes` of serialized JSON prefix
/// without allocating the full payload when `value` is huge (e.g., pasted base64 images).
#[doc(hidden)]
pub fn compact_json_preview<T: serde::Serialize>(value: &T, max_bytes: usize) -> String {
    let mut writer = BoundedJsonWriter::new(max_bytes);
    if serde_json::to_writer(&mut writer, value).is_err() {
        return String::new();
    }
    writer.finish()
}

#[cfg(test)]
mod channel_failure_tests {
    use super::{
        AcpChannelFailure, GATEWAY_LOG_MAX_BYTES, acp, acp_channel_failure,
        acp_channel_failure_error, acp_internal_error, compact_json_preview,
    };

    #[test]
    fn classifier_round_trips_both_kinds() {
        for kind in [AcpChannelFailure::SendFailed, AcpChannelFailure::RecvFailed] {
            let err = acp_channel_failure_error("boom", kind);
            // Code stays INTERNAL_ERROR for backward compatibility.
            assert_eq!(err.code, acp::ErrorCode::InternalError);
            assert_eq!(acp_channel_failure(&err), Some(kind));
        }
    }

    #[test]
    fn classifier_none_for_untagged_errors() {
        assert_eq!(acp_channel_failure(&acp_internal_error("plain")), None);
        // A different `with_data` payload must not be misread as a channel kind.
        assert_eq!(
            acp_channel_failure(&acp::Error::invalid_params().data("unknown session id")),
            None
        );
    }

    #[test]
    fn compact_json_preview_preserves_small_payloads() {
        let payload = serde_json::json!({"sessionId": "s1", "prompt": [{"text": "hello"}]});
        assert_eq!(
            compact_json_preview(&payload, GATEWAY_LOG_MAX_BYTES),
            serde_json::to_string(&payload).unwrap()
        );
    }

    #[test]
    fn compact_json_preview_truncates_large_payloads_with_total_size() {
        let big_image = "A".repeat(100_000);
        let payload = serde_json::json!({
            "sessionId": "s1",
            "prompt": [{"type": "image", "data": big_image}]
        });
        let full_len = serde_json::to_string(&payload).unwrap().len();
        let preview = compact_json_preview(&payload, 256);
        assert!(preview.starts_with("{\"prompt\":[{\"data\":\"") || preview.starts_with('{'));
        assert!(
            preview.ends_with(&format!("... [truncated, {full_len} bytes total]")),
            "unexpected preview: {preview}"
        );
        assert!(preview.len() < 320, "preview was {} bytes", preview.len());
    }

    #[test]
    fn compact_json_preview_truncates_safely_on_multibyte_utf8_boundary() {
        let payload = serde_json::json!({"text": "中文日志测试内容重复".repeat(20)});
        for cap in [10, 11, 12, 13, 14, 15, 25] {
            let preview = compact_json_preview(&payload, cap);
            assert!(preview.contains("... [truncated, "));
            assert!(preview.len() <= cap + 48);
        }
    }
}
