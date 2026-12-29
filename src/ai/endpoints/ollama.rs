//! Direct Ollama `/api/chat` client.
//!
//! Keeps the request/response structs and HTTP error classification close to the Ollama API
//! without introducing a normalized cross-provider trait layer. The configured `url` is
//! treated directly as the true endpoint (no legacy URL rewriting).

use super::types::{OllamaError, OllamaMessage, OllamaResponse, OllamaToolCall, ThinkMode};
use super::{
    AttemptError, apply_auth, build_http_client, ensure_success, get_text_checked, is_cancelled,
    map_send_error, origin_from_endpoint, preview_snippet, resolve_api_key,
};
use crate::config::AiConfig;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::BufReader;
use std::sync::atomic::AtomicBool;

/// Borrowed wire payload for zero-clone serialization inside `OllamaClient::chat_stream_attempt`.
#[derive(Serialize)]
struct OllamaChatBody<'a> {
    model: &'a str,
    messages: &'a [OllamaMessage],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [Value]>,
    options: OllamaOptions,
    think: Value,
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
    #[serde(default)]
    error: Option<String>,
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
        let client = build_http_client(timeout_secs)?;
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

    fn build_chat_body<'a>(
        &'a self,
        messages: &'a [OllamaMessage],
        tools: Option<&'a [Value]>,
        stream: bool,
    ) -> OllamaChatBody<'a> {
        OllamaChatBody {
            model: &self.model,
            messages,
            stream,
            tools,
            options: OllamaOptions {
                temperature: self.temperature,
                num_ctx: Some(self.num_ctx),
                num_predict: Some(i32::try_from(self.max_tokens).unwrap_or(i32::MAX)),
            },
            think: self.think_mode.to_json_value(),
        }
    }

    /// Queries `GET {origin}/api/tags` to list locally installed Ollama model names.
    pub fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        let origin = origin_from_endpoint(&self.endpoint).ok_or_else(|| {
            OllamaError::BadRequest(format!("Invalid Ollama endpoint URL: '{}'", self.endpoint))
        })?;
        let tags_url = format!("{}/api/tags", origin);
        let body = get_text_checked(
            &self.client,
            &tags_url,
            self.api_key.as_deref(),
            5,
            &self.endpoint,
            &self.model,
            " (is Ollama running?)",
            "/api/tags",
        )?;
        let parsed: OllamaTagsResponse = serde_json::from_str(&body).map_err(|e| {
            OllamaError::Decode(format!(
                "Decode /api/tags error: {} — body: {:?}",
                e,
                preview_snippet(&body, 120)
            ))
        })?;
        Ok(parsed.models.into_iter().map(|m| m.name).collect())
    }

    /// Single NDJSON streaming attempt directly against `self.endpoint`.
    ///
    /// Calls `on_delta(thinking_delta, content_delta)` as each chunk arrives and returns the
    /// assembled [`OllamaResponse`] containing full content, thinking, tool calls, and metrics,
    /// preserving HTTP `Retry-After` metadata for [`super::retry_with_policy`].
    pub(crate) fn chat_stream_attempt<F>(
        &self,
        messages: &[OllamaMessage],
        tools: Option<&[Value]>,
        cancel: Option<&AtomicBool>,
        mut on_delta: F,
    ) -> Result<OllamaResponse, AttemptError>
    where
        F: FnMut(&str, &str),
    {
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled.into());
        }
        let req = self.build_chat_body(messages, tools, true);
        let res = apply_auth(
            self.client.post(&self.endpoint).json(&req),
            self.api_key.as_deref(),
        )
        .send()
        .map_err(|e| {
            map_send_error(
                e,
                &self.endpoint,
                &self.model,
                self.timeout_secs,
                " (is Ollama running?)",
            )
        })?;
        let res = ensure_success(res)?;

        let mut reader = BufReader::new(res);
        let mut line = String::new();
        let mut assembled = OllamaResponse::default();
        let mut full_content = String::new();
        let mut full_thinking = String::new();
        let mut tool_calls: Vec<OllamaToolCall> = Vec::new();

        let mut saw_done = false;
        loop {
            if is_cancelled(cancel) {
                return Err(OllamaError::Cancelled.into());
            }
            line.clear();
            let bytes_read = crate::ai::endpoints::read_line_bounded(
                &mut reader,
                &mut line,
                crate::ai::endpoints::MAX_STREAM_LINE_BYTES,
            )?;
            if is_cancelled(cancel) {
                return Err(OllamaError::Cancelled.into());
            }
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
            if let Some(err) = chunk.error.filter(|s| !s.trim().is_empty()) {
                return Err(OllamaError::from_stream_error(err).into());
            }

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
                saw_done = true;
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
        if !saw_done {
            return Err(OllamaError::Transport(
                "Ollama NDJSON stream ended before done:true".to_string(),
            )
            .into());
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
        let msgs = vec![OllamaMessage::with_role_and_content("user", "hello")];
        let req = OllamaChatBody {
            model: "gemma4:e2b",
            messages: &msgs,
            stream: false,
            tools: None,
            options: OllamaOptions {
                temperature: Some(0.2),
                num_ctx: Some(16_384),
                num_predict: Some(2048),
            },
            think: ThinkMode::Low.to_json_value(),
        };
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["model"], "gemma4:e2b");
        assert_eq!(val["options"]["num_ctx"], 16_384);
        assert_eq!(val["think"], "low");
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
