//! Direct Ollama `/api/chat` client modeled on Sashiko's `ollama.rs`.
//!
//! Keeps the request/response structs and HTTP error classification close to the Ollama API
//! without introducing a normalized cross-provider trait layer. The configured `url` is
//! treated directly as the true endpoint (no legacy URL rewriting).

use crate::config::AiConfig;
use reqwest::StatusCode;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::io::{BufRead, BufReader};
use std::time::Duration;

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

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaRequest {
    pub model: String,
    pub messages: Vec<OllamaMessage>,
    #[serde(default)]
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<OllamaOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub think: Option<Value>,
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

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_ctx: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_predict: Option<i32>,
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
    ApiError(StatusCode, String),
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
            Self::ApiError(code, msg) => write!(f, "API error {}: {}", code, msg),
        }
    }
}

/// Response envelope from Ollama `GET /api/tags`.
#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagModel {
    name: String,
}

/// NDJSON chunk emitted by Ollama `/api/chat` when `stream: true`.
#[derive(Debug, Deserialize, Default)]
struct OllamaStreamChunk {
    #[serde(default)]
    message: OllamaMessage,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    total_duration: u64,
    #[serde(default)]
    load_duration: u64,
    #[serde(default)]
    prompt_eval_count: u32,
    #[serde(default)]
    prompt_eval_duration: u64,
    #[serde(default)]
    eval_count: u32,
    #[serde(default)]
    eval_duration: u64,
    #[serde(default)]
    done_reason: Option<String>,
}

/// Extracts `scheme://host[:port]` from an endpoint URL for sibling endpoints like `/api/tags`.
pub fn origin_from_endpoint(endpoint: &str) -> Option<String> {
    let trimmed = endpoint.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        return None;
    }
    Some(format!("{}://{}", scheme, authority))
}

pub(crate) fn classify_http_error(status: StatusCode, error_text: String) -> OllamaError {
    match status.as_u16() {
        400 => OllamaError::BadRequest(error_text),
        401 | 403 => OllamaError::Authentication(error_text),
        404 => OllamaError::NotFound(error_text),
        429 => OllamaError::RateLimitExceeded(error_text),
        500 => OllamaError::ServerError(error_text),
        502 => OllamaError::BadGateway(error_text),
        _ => OllamaError::ApiError(status, error_text),
    }
}

/// Returns a short single-line preview of unexpected response payloads for diagnostics.
pub(crate) fn preview_snippet(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in text.chars().take(max_chars) {
        if ch == '\r' || ch == '\n' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    if text.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

/// Resolves the active Bearer API key from config, falling back to `env_key` when unset or blank.
pub(crate) fn resolve_api_key(config_key: Option<&str>, env_key: Option<&str>) -> Option<String> {
    config_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| env_key.map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
}

/// Lightweight blocking client for the configured Ollama generative endpoint.
pub struct OllamaClient {
    pub endpoint: String,
    /// Optional Bearer token (never logged or included in error strings).
    api_key: Option<String>,
    pub model: String,
    pub num_ctx: usize,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub think_mode: ThinkMode,
    pub timeout_secs: u64,
    client: Client,
}

impl OllamaClient {
    pub fn from_config(config: &AiConfig) -> Result<Self, OllamaError> {
        let timeout_secs = config.timeout_secs.max(1);
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| OllamaError::Transport(format!("Failed to build HTTP client: {}", e)))?;
        let env_key = std::env::var("OLLAMA_API_KEY").ok();
        let api_key = resolve_api_key(config.api_key.as_deref(), env_key.as_deref());

        Ok(Self {
            endpoint: config.url.trim().to_string(),
            api_key,
            model: config.model.clone(),
            num_ctx: config.num_ctx,
            max_tokens: config.max_tokens,
            temperature: config.temperature,
            think_mode: ThinkMode::from_config(config.think, &config.think_effort),
            timeout_secs,
            client,
        })
    }

    /// Attaches `Authorization: Bearer <api_key>` when an API key is configured.
    fn apply_auth(
        &self,
        req: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        match self.api_key.as_deref() {
            Some(key) if !key.is_empty() => req.bearer_auth(key),
            _ => req,
        }
    }

    fn build_request(
        &self,
        messages: Vec<OllamaMessage>,
        tools: Option<Vec<Value>>,
        stream: bool,
    ) -> OllamaRequest {
        OllamaRequest {
            model: self.model.clone(),
            messages,
            stream,
            format: None,
            tools,
            options: Some(OllamaOptions {
                temperature: self.temperature,
                num_ctx: Some(self.num_ctx),
                num_predict: Some(self.max_tokens as i32),
            }),
            think: Some(self.think_mode.to_json_value()),
        }
    }

    fn map_send_error(&self, err: reqwest::Error) -> OllamaError {
        if err.is_timeout() {
            OllamaError::Transport(format!(
                "Timeout after {}s waiting for model '{}': {}",
                self.timeout_secs, self.model, err
            ))
        } else if err.is_connect() {
            OllamaError::Transport(format!(
                "Connection refused at {} (is Ollama running?): {}",
                self.endpoint, err
            ))
        } else {
            OllamaError::Transport(err.to_string())
        }
    }

    /// Queries `GET {origin}/api/tags` to list locally installed Ollama model names.
    pub fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        let origin = origin_from_endpoint(&self.endpoint).ok_or_else(|| {
            OllamaError::BadRequest(format!("Invalid Ollama endpoint URL: '{}'", self.endpoint))
        })?;
        let tags_url = format!("{}/api/tags", origin);
        let res = self
            .apply_auth(self.client.get(&tags_url).timeout(Duration::from_secs(5)))
            .send()
            .map_err(|e| self.map_send_error(e))?;

        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().unwrap_or_default();
            return Err(classify_http_error(status, body));
        }

        let body = res
            .text()
            .map_err(|e| OllamaError::Transport(format!("Failed to read /api/tags body: {}", e)))?;
        let parsed: OllamaTagsResponse = serde_json::from_str(&body)
            .map_err(|e| OllamaError::Decode(format!("Decode /api/tags error: {}", e)))?;
        Ok(parsed.models.into_iter().map(|m| m.name).collect())
    }

    /// Sends one streaming NDJSON chat turn directly to `self.endpoint`.
    ///
    /// Calls `on_delta(thinking_delta, content_delta)` as each chunk arrives and returns the
    /// assembled [`OllamaResponse`] containing full content, thinking, tool calls, and metrics.
    pub fn chat_stream<F>(
        &self,
        messages: Vec<OllamaMessage>,
        tools: Option<Vec<Value>>,
        mut on_delta: F,
    ) -> Result<OllamaResponse, OllamaError>
    where
        F: FnMut(&str, &str),
    {
        let req = self.build_request(messages, tools, true);
        let res = self
            .apply_auth(self.client.post(&self.endpoint).json(&req))
            .send()
            .map_err(|e| self.map_send_error(e))?;

        if !res.status().is_success() {
            let status = res.status();
            let error_text = res.text().unwrap_or_default();
            return Err(classify_http_error(status, error_text));
        }

        let mut reader = BufReader::new(res);
        let mut line = String::new();
        let mut assembled = OllamaResponse::default();
        let mut full_content = String::new();
        let mut full_thinking = String::new();
        let mut tool_calls: Vec<OllamaToolCall> = Vec::new();

        loop {
            line.clear();
            let bytes_read = reader
                .read_line(&mut line)
                .map_err(|e| OllamaError::Transport(format!("Stream read error: {}", e)))?;
            if bytes_read == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let chunk: OllamaStreamChunk = serde_json::from_str(trimmed).map_err(|e| {
                let snippet = preview_snippet(trimmed, 120);
                let hint = if trimmed.starts_with("data:") {
                    " (looks like OpenAI SSE — switch ai.api_format to \"openai\" in Settings)"
                } else {
                    ""
                };
                OllamaError::Decode(format!(
                    "Stream decode error: {} — line: {:?}{}",
                    e, snippet, hint
                ))
            })?;

            let think_delta = chunk.message.thinking.as_deref().unwrap_or("");
            let content_delta = chunk.message.content.as_deref().unwrap_or("");
            if !think_delta.is_empty() {
                full_thinking.push_str(think_delta);
            }
            if !content_delta.is_empty() {
                full_content.push_str(content_delta);
            }
            if !think_delta.is_empty() || !content_delta.is_empty() {
                on_delta(think_delta, content_delta);
            }
            if let Some(calls) = chunk.message.tool_calls
                && !calls.is_empty()
            {
                tool_calls.extend(calls);
            }
            if !chunk.message.role.is_empty() {
                assembled.message.role = chunk.message.role;
            }
            if chunk.done {
                assembled.total_duration = chunk.total_duration;
                assembled.load_duration = chunk.load_duration;
                assembled.prompt_eval_count = chunk.prompt_eval_count;
                assembled.prompt_eval_duration = chunk.prompt_eval_duration;
                assembled.eval_count = chunk.eval_count;
                assembled.eval_duration = chunk.eval_duration;
                assembled.done_reason = chunk.done_reason;
                break;
            }
        }

        assembled.message.content = Some(full_content);
        assembled.message.thinking = if full_thinking.is_empty() {
            None
        } else {
            Some(full_thinking)
        };
        assembled.message.tool_calls = if tool_calls.is_empty() {
            None
        } else {
            Some(tool_calls)
        };
        Ok(assembled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_request_serializes_tools_and_options_cleanly() {
        let req = OllamaRequest {
            model: "gemma4:e2b".into(),
            messages: vec![OllamaMessage::with_role_and_content("user", "hello")],
            stream: false,
            format: None,
            tools: None,
            options: Some(OllamaOptions {
                temperature: Some(0.2),
                num_ctx: Some(16_384),
                num_predict: Some(2048),
            }),
            think: Some(ThinkMode::Low.to_json_value()),
        };
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["model"], "gemma4:e2b");
        assert_eq!(val["options"]["num_ctx"], 16_384);
        assert_eq!(val["think"], "low");
        assert!(val.get("tools").is_none());
        assert!(val.get("format").is_none());
    }

    #[test]
    fn origin_from_endpoint_extracts_scheme_host_port() {
        assert_eq!(
            origin_from_endpoint("http://localhost:11434/api/chat"),
            Some("http://localhost:11434".into())
        );
        assert_eq!(
            origin_from_endpoint("https://ollama.example.com/api/chat/"),
            Some("https://ollama.example.com".into())
        );
        assert_eq!(origin_from_endpoint("invalid-url"), None);
    }

    #[test]
    fn resolve_api_key_prefers_config_and_falls_back_to_env() {
        assert_eq!(
            resolve_api_key(Some("  cfg-key  "), Some("env-key")),
            Some("cfg-key".into())
        );
        assert_eq!(
            resolve_api_key(Some("   "), Some(" env-key ")),
            Some("env-key".into())
        );
        assert_eq!(resolve_api_key(None, Some("   ")), None);
        assert_eq!(resolve_api_key(None, None), None);
    }

    #[test]
    fn ollama_response_decodes_tool_calls_and_usage() {
        let raw = r#"{
            "message": {
                "role": "assistant",
                "content": "",
                "thinking": "Need previous paragraph.",
                "tool_calls": [
                    { "function": { "name": "grep_para", "arguments": { "direction": "both" } } }
                ]
            },
            "prompt_eval_count": 120,
            "eval_count": 18,
            "total_duration": 42000000
        }"#;
        let parsed: OllamaResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.prompt_eval_count, 120);
        assert_eq!(parsed.eval_count, 18);
        assert_eq!(
            parsed.message.thinking.as_deref(),
            Some("Need previous paragraph.")
        );
        let calls = parsed.message.tool_calls.unwrap();
        assert_eq!(calls[0].function.name, "grep_para");
        assert_eq!(calls[0].function.arguments["direction"], "both");
    }
}
