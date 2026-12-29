//! Shared wire-level message, response, tool-call, thinking-mode, and error types
//! used by both `endpoints::ollama` and `endpoints::openai`, as well as `ai::agent`,
//! `ai::pmm`, and UI settings.

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// Thinking/reasoning control serialized to Ollama's `think` field (`bool` or effort string).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThinkMode {
    #[default]
    Off,
    Auto,
    Low,
    Medium,
    High,
}

impl ThinkMode {
    pub const ALL: [Self; 5] = [Self::Off, Self::Auto, Self::Low, Self::Medium, Self::High];

    pub fn from_config(think: bool, effort: &str) -> Self {
        if !think {
            return Self::Off;
        }
        match effort.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "medium" => Self::Medium,
            "high" => Self::High,
            _ => Self::Auto,
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn to_json_value(self) -> Value {
        match self {
            Self::Off => Value::Bool(false),
            Self::Auto => Value::Bool(true),
            Self::Low => Value::String("low".to_string()),
            Self::Medium => Value::String("medium".to_string()),
            Self::High => Value::String("high".to_string()),
        }
    }
}

/// Estimates JSON payload bytes without allocating a serialized `String`.
pub(crate) fn json_value_approx_bytes(v: &Value) -> usize {
    match v {
        Value::Null => 4,
        Value::Bool(_) => 5,
        Value::Number(_) => 8,
        Value::String(s) => s.len() + 2,
        Value::Array(arr) => arr.iter().map(|x| json_value_approx_bytes(x) + 1).sum(),
        Value::Object(map) => map
            .iter()
            .map(|(k, val)| k.len() + json_value_approx_bytes(val) + 4)
            .sum(),
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OllamaToolCall>>,
    /// Matching call ID for `role: "tool"` messages on OpenAI-compatible endpoints.
    /// Unused (`None`) for native Ollama `/api/chat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl OllamaMessage {
    pub fn with_role_and_content(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: Some(content.into()),
            thinking: None,
            tool_calls: None,
            tool_call_id: None,
        }
    }

    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content.into()),
            thinking: None,
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
        }
    }

    /// Approximate heap bytes owned by this message (for `RightTab::Monitor`).
    pub fn approx_bytes(&self) -> usize {
        let mut bytes = self.role.capacity()
            + self.content.as_ref().map_or(0, String::capacity)
            + self.thinking.as_ref().map_or(0, String::capacity)
            + self.tool_call_id.as_ref().map_or(0, String::capacity);
        if let Some(ref calls) = self.tool_calls {
            bytes += calls.capacity() * std::mem::size_of::<OllamaToolCall>();
            for tc in calls {
                bytes += tc.id.as_ref().map_or(0, String::capacity)
                    + tc.function.name.capacity()
                    + json_value_approx_bytes(&tc.function.arguments);
            }
        }
        bytes
    }
}

impl Default for OllamaMessage {
    fn default() -> Self {
        Self {
            role: "assistant".to_string(),
            content: None,
            thinking: None,
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaToolCall {
    /// Call identifier echoed back on `role: "tool"` responses for OpenAI-compatible endpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub function: OllamaToolCallFunction,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaToolCallFunction {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct OllamaResponse {
    pub message: OllamaMessage,
    #[serde(default)]
    pub total_duration: u64,
    #[serde(default)]
    pub load_duration: u64,
    #[serde(default)]
    pub prompt_eval_count: u32,
    #[serde(default)]
    pub prompt_eval_duration: u64,
    #[serde(default)]
    pub eval_count: u32,
    #[serde(default)]
    pub eval_duration: u64,
    /// Ollama termination reason (e.g., `"stop"`, `"length"` when `num_predict` is hit).
    #[serde(default)]
    pub done_reason: Option<String>,
}

#[derive(Debug)]
pub enum OllamaError {
    BadRequest(String),
    Authentication(String),
    NotFound(String),
    ServerError(String),
    BadGateway(String),
    RateLimitExceeded(String),
    Decode(String),
    Transport(String),
    Cancelled,
    ApiError(StatusCode, String),
}

impl OllamaError {
    /// Classifies an in-stream JSON error payload so transient rate-limit, overload, or
    /// 5xx errors stay eligible for `RetryPolicy` / `EndpointCooldown` instead of being
    /// downgraded to non-retryable `ApiError(StatusCode::OK, ...)`.
    pub(crate) fn from_stream_error(msg: String) -> Self {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("429")
            || lower.contains("rate limit")
            || lower.contains("rate_limit")
            || lower.contains("too many requests")
        {
            Self::RateLimitExceeded(msg)
        } else if lower.contains("502") || lower.contains("bad gateway") {
            Self::BadGateway(msg)
        } else if lower.contains("503")
            || lower.contains("504")
            || lower.contains("529")
            || lower.contains("overload")
            || lower.contains("service unavailable")
            || lower.contains("temporarily unavailable")
        {
            Self::ApiError(StatusCode::SERVICE_UNAVAILABLE, msg)
        } else if lower.contains("500") || lower.contains("internal server error") {
            Self::ServerError(msg)
        } else {
            Self::ApiError(StatusCode::OK, msg)
        }
    }

    /// Returns `true` for transient failures eligible for standardized retry/backoff.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::RateLimitExceeded(_)
            | Self::ServerError(_)
            | Self::BadGateway(_)
            | Self::Transport(_) => true,
            Self::ApiError(code, _) => matches!(code.as_u16(), 408 | 503 | 504 | 529),
            Self::BadRequest(_)
            | Self::Authentication(_)
            | Self::NotFound(_)
            | Self::Decode(_)
            | Self::Cancelled => false,
        }
    }

    /// Returns the raw error body text for retry-delay hint inspection.
    pub(crate) fn body_text(&self) -> Option<&str> {
        match self {
            Self::RateLimitExceeded(s)
            | Self::ServerError(s)
            | Self::BadGateway(s)
            | Self::Transport(s)
            | Self::ApiError(_, s) => Some(s.as_str()),
            Self::BadRequest(_)
            | Self::Authentication(_)
            | Self::NotFound(_)
            | Self::Decode(_)
            | Self::Cancelled => None,
        }
    }
}

impl fmt::Display for OllamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRequest(msg) => write!(f, "Bad request (400): {}", msg),
            Self::Authentication(msg) => write!(f, "Authentication error: {}", msg),
            Self::NotFound(msg) => write!(f, "Not found (404): {}", msg),
            Self::ServerError(msg) => write!(f, "Server error (500): {}", msg),
            Self::BadGateway(msg) => write!(f, "Bad gateway (502): {}", msg),
            Self::RateLimitExceeded(msg) => write!(f, "Rate limit exceeded (429): {}", msg),
            Self::Decode(msg) => write!(f, "Response decode error: {}", msg),
            Self::Transport(msg) => write!(f, "Transport error: {}", msg),
            Self::Cancelled => write!(f, "Stopped by user"),
            Self::ApiError(code, msg) => write!(f, "API error {}: {}", code, msg),
        }
    }
}
