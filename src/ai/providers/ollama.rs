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
use std::time::Duration;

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
    pub think: Option<bool>,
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
}

impl OllamaMessage {
    pub fn with_role_and_content(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: Some(content.into()),
            thinking: None,
            tool_calls: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OllamaToolCall {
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
}

impl Default for OllamaMessage {
    fn default() -> Self {
        Self {
            role: "assistant".to_string(),
            content: None,
            thinking: None,
            tool_calls: None,
        }
    }
}

#[derive(Debug)]
pub enum OllamaError {
    BadRequest(String),
    NotFound(String),
    ServerError(String),
    BadGateway(String),
    RateLimitExceeded(String),
    Transport(String),
    ApiError(StatusCode, String),
}

impl fmt::Display for OllamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRequest(msg) => write!(f, "Bad request (400): {}", msg),
            Self::NotFound(msg) => write!(f, "Not found (404): {}", msg),
            Self::ServerError(msg) => write!(f, "Server error (500): {}", msg),
            Self::BadGateway(msg) => write!(f, "Bad gateway (502): {}", msg),
            Self::RateLimitExceeded(msg) => write!(f, "Rate limit exceeded (429): {}", msg),
            Self::Transport(msg) => write!(f, "Transport error: {}", msg),
            Self::ApiError(code, msg) => write!(f, "API error {}: {}", code, msg),
        }
    }
}

/// Lightweight blocking client for the configured Ollama generative endpoint.
pub struct OllamaClient {
    pub endpoint: String,
    pub model: String,
    pub num_ctx: usize,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub think: bool,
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

        Ok(Self {
            endpoint: config.url.trim().to_string(),
            model: config.model.clone(),
            num_ctx: config.num_ctx,
            max_tokens: config.max_tokens,
            temperature: config.temperature,
            think: config.think,
            timeout_secs,
            client,
        })
    }

    /// Sends one non-streaming chat turn directly to `self.endpoint`.
    pub fn chat(
        &self,
        messages: Vec<OllamaMessage>,
        tools: Option<Vec<Value>>,
    ) -> Result<OllamaResponse, OllamaError> {
        let req = OllamaRequest {
            model: self.model.clone(),
            messages,
            stream: false,
            format: None,
            tools,
            options: Some(OllamaOptions {
                temperature: self.temperature,
                num_ctx: Some(self.num_ctx),
                num_predict: Some(self.max_tokens as i32),
            }),
            think: Some(self.think),
        };
        self.post_request(&req)
    }

    fn post_request(&self, body: &OllamaRequest) -> Result<OllamaResponse, OllamaError> {
        let res = self
            .client
            .post(&self.endpoint)
            .json(body)
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    OllamaError::Transport(format!(
                        "Timeout after {}s waiting for model '{}': {}",
                        self.timeout_secs, self.model, e
                    ))
                } else if e.is_connect() {
                    OllamaError::Transport(format!(
                        "Connection refused at {} (is Ollama running?): {}",
                        self.endpoint, e
                    ))
                } else {
                    OllamaError::Transport(e.to_string())
                }
            })?;

        if res.status().is_success() {
            let text = res.text().map_err(|e| {
                OllamaError::Transport(format!("Failed to read response body: {}", e))
            })?;
            return serde_json::from_str::<OllamaResponse>(&text)
                .map_err(|e| OllamaError::ServerError(format!("Decode error: {}", e)));
        }

        let status = res.status();
        let error_text = res.text().unwrap_or_default();
        match status.as_u16() {
            400 => Err(OllamaError::BadRequest(error_text)),
            404 => Err(OllamaError::NotFound(error_text)),
            429 => Err(OllamaError::RateLimitExceeded(error_text)),
            500 => Err(OllamaError::ServerError(error_text)),
            502 => Err(OllamaError::BadGateway(error_text)),
            _ => Err(OllamaError::ApiError(status, error_text)),
        }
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
            think: Some(false),
        };
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["model"], "gemma4:e2b");
        assert_eq!(val["options"]["num_ctx"], 16_384);
        assert!(val.get("tools").is_none());
        assert!(val.get("format").is_none());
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
