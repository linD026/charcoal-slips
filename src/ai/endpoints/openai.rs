//! Blocking OpenAI-compatible `/chat/completions` client.
//!
//! Treats `config.url` as the exact chat-completions endpoint URL (no legacy URL rewriting),
//! supports both Server-Sent Events (`data: {...}`) streaming and single-JSON responses,
//! and converts responses directly into the shared `OllamaMessage` / `OllamaResponse` types
//! used by `src/ai/agent.rs` and `src/ai/pmm/` so no extra provider trait layer is needed.

use super::types::{
    OllamaError, OllamaMessage, OllamaResponse, OllamaToolCall, OllamaToolCallFunction, ThinkMode,
};
use super::{
    AttemptError, apply_auth, build_http_client, ensure_success, get_text_checked, is_cancelled,
    map_send_error, origin_from_endpoint, parse_retry_after_header, preview_snippet,
    resolve_api_key,
};
use crate::config::AiConfig;
use reqwest::StatusCode;
use reqwest::blocking::Client;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};

/// Deserializes an optional usage sub-object, dropping it if an endpoint sends an unexpected shape.
fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or(None))
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OpenAiMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OpenAiToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Chain of thought used by OpenAI/vLLM/DeepSeek reasoning models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    /// Alternate chain-of-thought field emitted by OpenRouter and newer vLLM builds.
    /// Kept separate (not a serde alias) so payloads carrying both do not fail to decode.
    #[serde(default, skip_serializing)]
    pub reasoning: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OpenAiToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "default_tool_type")]
    pub tool_type: String,
    pub function: OpenAiToolCallFunction,
}

fn default_tool_type() -> String {
    "function".to_string()
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct OpenAiToolCallFunction {
    pub name: String,
    #[serde(default)]
    pub arguments: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct OpenAiResponse {
    #[serde(default)]
    pub choices: Vec<OpenAiChoice>,
    #[serde(default, deserialize_with = "lenient_option")]
    pub usage: Option<OpenAiUsage>,
}

#[derive(Debug, Deserialize)]
pub struct OpenAiChoice {
    #[serde(default)]
    pub message: OpenAiMessage,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

impl Default for OpenAiMessage {
    fn default() -> Self {
        Self {
            role: "assistant".to_string(),
            content: None,
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            reasoning: None,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct OpenAiUsage {
    #[serde(default)]
    pub prompt_tokens: u32,
    #[serde(default)]
    pub completion_tokens: u32,
}

/// Model-listing response supporting both standard OpenAI (`{ "data": [{ "id" }] }`)
/// and Open WebUI-style gateways (`{ "models": [{ "id" | "name" }] }`).
#[derive(Debug, Deserialize)]
struct ModelsListResponse {
    #[serde(default)]
    data: Vec<ModelListItem>,
    #[serde(default)]
    models: Vec<ModelListItem>,
}

#[derive(Debug, Deserialize)]
struct ModelListItem {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

/// Derives the sibling `/models` endpoint URL from a configured chat-completions URL.
///
/// Examples:
/// - `https://host/v1/chat/completions` -> `https://host/v1/models`
/// - `https://host/api/chat/completions` -> `https://host/api/models`
/// - `https://host/chat/completions` -> `https://host/models`
/// - `https://host/v1` -> `https://host/v1/models`
pub fn models_url_from_endpoint(endpoint: &str) -> Option<String> {
    let without_frag = endpoint.trim().split('#').next().unwrap_or("");
    let (base_url, query) = match without_frag.split_once('?') {
        Some((p, q)) => (p.trim_end_matches('/'), Some(q)),
        None => (without_frag.trim_end_matches('/'), None),
    };
    if base_url.is_empty() {
        return None;
    }
    let suffix = query.map(|q| format!("?{}", q)).unwrap_or_default();
    if let Some(prefix) = base_url.strip_suffix("/chat/completions") {
        let base = prefix.trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        return Some(format!("{}/models{}", base, suffix));
    }
    if base_url.ends_with("/models") {
        return Some(format!("{}{}", base_url, suffix));
    }
    let origin = origin_from_endpoint(base_url)?;
    let path = base_url
        .strip_prefix(&origin)
        .unwrap_or("")
        .trim_end_matches('/');
    if path.is_empty() {
        Some(format!("{}/models{}", origin, suffix))
    } else {
        Some(format!("{}{}/models{}", origin, path, suffix))
    }
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

/// Borrowed wire payload for zero-clone serialization inside `OpenAiClient::chat_stream_attempt`.
#[derive(Serialize)]
struct OpenAiChatBody<'a> {
    model: &'a str,
    messages: Vec<OpenAiMessageRef<'a>>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [Value]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
}

#[derive(Serialize)]
struct OpenAiMessageRef<'a> {
    role: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<OpenAiToolCallRef<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
}

#[derive(Serialize)]
struct OpenAiToolCallRef<'a> {
    id: Cow<'a, str>,
    #[serde(rename = "type")]
    tool_type: &'static str,
    function: OpenAiToolCallFnRef<'a>,
}

#[derive(Serialize)]
struct OpenAiToolCallFnRef<'a> {
    name: &'a str,
    arguments: Cow<'a, str>,
}

/// Converts an [`OpenAiResponse`] into the shared internal [`OllamaResponse`].
fn to_openai_messages_ref(messages: &[OllamaMessage]) -> Vec<OpenAiMessageRef<'_>> {
    messages
        .iter()
        .map(|msg| {
            let tool_calls = msg.tool_calls.as_deref().map(|calls| {
                calls
                    .iter()
                    .enumerate()
                    .map(|(i, tc)| {
                        let arguments = match &tc.function.arguments {
                            Value::String(s) => Cow::Borrowed(s.as_str()),
                            other => Cow::Owned(other.to_string()),
                        };
                        let id = match tc.id.as_deref() {
                            Some(id) => Cow::Borrowed(id),
                            None => Cow::Owned(format!("call_{}", i)),
                        };
                        OpenAiToolCallRef {
                            id,
                            tool_type: "function",
                            function: OpenAiToolCallFnRef {
                                name: &tc.function.name,
                                arguments,
                            },
                        }
                    })
                    .collect::<Vec<_>>()
            });
            // Some OpenAI-compatible backends reject assistant tool-call turns when `content` is omitted.
            let content = if msg.role == "assistant"
                && tool_calls.as_ref().is_some_and(|c| !c.is_empty())
                && msg.content.is_none()
            {
                Some("")
            } else {
                msg.content.as_deref()
            };
            OpenAiMessageRef {
                role: &msg.role,
                content,
                tool_calls,
                tool_call_id: msg.tool_call_id.as_deref(),
            }
        })
        .collect()
}

/// Converts an [`OpenAiResponse`] into the shared internal [`OllamaResponse`].
fn to_ollama_response(resp: OpenAiResponse) -> Result<OllamaResponse, OllamaError> {
    let choice =
        resp.choices.into_iter().next().ok_or_else(|| {
            OllamaError::Decode("OpenAI response contained no choices".to_string())
        })?;
    let thinking = choice
        .message
        .reasoning_content
        .filter(|s| !s.is_empty())
        .or_else(|| choice.message.reasoning.filter(|s| !s.is_empty()));
    let tool_calls = choice.message.tool_calls.and_then(|calls| {
        if calls.is_empty() {
            return None;
        }
        Some(
            calls
                .into_iter()
                .map(|tc| {
                    let parsed_args = if tc.function.arguments.trim().is_empty() {
                        Value::Object(serde_json::Map::new())
                    } else {
                        serde_json::from_str::<Value>(&tc.function.arguments)
                            .unwrap_or(Value::String(tc.function.arguments))
                    };
                    OllamaToolCall {
                        id: (!tc.id.is_empty()).then_some(tc.id),
                        function: OllamaToolCallFunction {
                            name: tc.function.name,
                            arguments: parsed_args,
                        },
                    }
                })
                .collect(),
        )
    });
    let usage = resp.usage.unwrap_or_default();
    Ok(OllamaResponse {
        message: OllamaMessage {
            role: if choice.message.role.is_empty() {
                "assistant".to_string()
            } else {
                choice.message.role
            },
            content: Some(choice.message.content.unwrap_or_default()),
            thinking,
            tool_calls,
            tool_call_id: None,
        },
        prompt_eval_count: usage.prompt_tokens,
        eval_count: usage.completion_tokens,
        done_reason: choice.finish_reason,
        ..Default::default()
    })
}

/// Detects whether a 400/422 response explicitly rejected `param_name`.
fn rejects_parameter(status: StatusCode, body: &str, param_name: &str) -> bool {
    if !matches!(
        status,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
    ) {
        return false;
    }
    let parsed = serde_json::from_str::<Value>(body).ok();
    let detail = parsed.as_ref().map(|v| &v["error"]);
    let param = detail.and_then(|v| v["param"].as_str());
    let kind = detail.and_then(|v| v["type"].as_str());
    let code = detail.and_then(|v| v["code"].as_str());
    if param == Some(param_name)
        && (kind == Some("invalid_request_error") || code == Some("unsupported_parameter"))
    {
        return true;
    }
    let msg = detail
        .and_then(|v| v["message"].as_str())
        .unwrap_or(body)
        .to_ascii_lowercase();
    let needles = [
        format!("unsupported parameter: '{param_name}'"),
        format!("unsupported parameter: \"{param_name}\""),
        format!("unsupported parameter: {param_name}"),
        format!("{param_name} is not supported"),
        format!("'{param_name}' is not supported"),
        format!("does not support {param_name}"),
        format!("unknown field '{param_name}'"),
        format!("unrecognized request argument supplied: {param_name}"),
    ];
    needles.iter().any(|n| msg.contains(n.as_str()))
}

/// Detects whether a 400/422 response explicitly rejected the `temperature` parameter.
pub fn rejects_temperature_parameter(status: StatusCode, body: &str) -> bool {
    rejects_parameter(status, body, "temperature")
}

/// Detects whether a 400/422 response explicitly rejected `stream_options`.
pub fn rejects_stream_options_parameter(status: StatusCode, body: &str) -> bool {
    rejects_parameter(status, body, "stream_options")
}

#[derive(Debug, Default)]
struct ToolCallDelta {
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

/// Accumulates SSE tool-call fragments by wire `index`, tolerating servers that omit `index`
/// or reuse `index: 0` with distinct `id`s.
#[derive(Debug, Default)]
struct ToolCallsAccumulator {
    calls: Vec<ToolCallDelta>,
    by_index: BTreeMap<u64, usize>,
}

impl ToolCallsAccumulator {
    fn slot(&mut self, index: Option<u64>, id: Option<&str>) -> &mut ToolCallDelta {
        let starts_new = |call: &ToolCallDelta| {
            id.is_some_and(|new_id| call.id.as_deref().is_some_and(|known| known != new_id))
        };
        let existing = match index {
            Some(idx) => self.by_index.get(&idx).copied(),
            None => self.calls.len().checked_sub(1),
        }
        .filter(|&pos| !starts_new(&self.calls[pos]));
        let pos = existing.unwrap_or_else(|| {
            self.calls.push(ToolCallDelta::default());
            self.calls.len() - 1
        });
        if let Some(idx) = index {
            self.by_index.insert(idx, pos);
        }
        &mut self.calls[pos]
    }

    fn push_delta(&mut self, call: &Value) {
        let index = call.get("index").and_then(Value::as_u64);
        let id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let slot = self.slot(index, id);
        if let Some(id_val) = id {
            slot.id = Some(id_val.to_string());
        }
        if let Some(function) = call.get("function") {
            if let Some(name) = function
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                slot.name = Some(name.to_string());
            }
            if let Some(args) = function.get("arguments").and_then(Value::as_str) {
                slot.arguments.push_str(args);
            }
        }
    }

    fn into_tool_calls(self) -> Option<Vec<OpenAiToolCall>> {
        if self.calls.is_empty() {
            return None;
        }
        Some(
            self.calls
                .into_iter()
                .map(|c| OpenAiToolCall {
                    id: c.id.unwrap_or_default(),
                    tool_type: default_tool_type(),
                    function: OpenAiToolCallFunction {
                        name: c.name.unwrap_or_default(),
                        arguments: c.arguments,
                    },
                })
                .collect(),
        )
    }
}

/// Folds SSE `chat.completion.chunk` events into a single [`OpenAiResponse`], emitting live
/// `(thinking_delta, content_delta)` callbacks along the way.
#[derive(Debug, Default)]
struct SseStreamAssembler {
    role: Option<String>,
    content: String,
    reasoning_content: String,
    reasoning: String,
    tool_calls: ToolCallsAccumulator,
    finish_reason: Option<String>,
    usage: Option<OpenAiUsage>,
    saw_done: bool,
    /// Unrecognized field names seen under `choices[0].delta` (for diagnosing empty outputs).
    unknown_delta_keys: Vec<String>,
}

impl SseStreamAssembler {
    fn on_data<F>(&mut self, data: &str, on_delta: &mut F) -> Result<bool, OllamaError>
    where
        F: FnMut(&str, &str),
    {
        if data == "[DONE]" {
            self.saw_done = true;
            return Ok(true);
        }
        let chunk: Value = serde_json::from_str(data).map_err(|e| {
            OllamaError::Decode(format!(
                "SSE chunk decode error: {} — data: {:?}",
                e,
                preview_snippet(data, 120)
            ))
        })?;
        if chunk.is_null() {
            return Err(OllamaError::RateLimitExceeded(
                "API returned JSON null (rate limit exceeded); wait and retry.".to_string(),
            ));
        }
        if let Some(error) = chunk.get("error").filter(|e| !e.is_null()) {
            return Err(OllamaError::from_stream_error(error.to_string()));
        }
        if let Some(usage_val) = chunk.get("usage").filter(|u| !u.is_null())
            && let Ok(parsed) = OpenAiUsage::deserialize(usage_val)
        {
            self.usage = Some(parsed);
        }
        if let Some(choices) = chunk.get("choices").and_then(Value::as_array)
            && let Some(choice) = choices.first()
        {
            if let Some(reason) = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                self.finish_reason = Some(reason.to_string());
            }
            // Prefer `delta`, falling back to `message` if a gateway sends a full message chunk.
            let payload = choice
                .get("delta")
                .filter(|d| !d.is_null())
                .or_else(|| choice.get("message").filter(|m| !m.is_null()));
            if let Some(delta) = payload {
                if let Some(obj) = delta.as_object() {
                    for k in obj.keys() {
                        if !matches!(
                            k.as_str(),
                            "role"
                                | "content"
                                | "reasoning_content"
                                | "reasoning"
                                | "thinking"
                                | "tool_calls"
                                | "refusal"
                        ) && !self.unknown_delta_keys.iter().any(|existing| existing == k)
                            && self.unknown_delta_keys.len() < 8
                        {
                            self.unknown_delta_keys.push(k.clone());
                        }
                    }
                }
                if let Some(role) = delta
                    .get("role")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.role = Some(role.to_string());
                }
                let rc = delta
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let r = delta.get("reasoning").and_then(Value::as_str).unwrap_or("");
                let th = delta.get("thinking").and_then(Value::as_str).unwrap_or("");
                let content_delta = delta.get("content").and_then(Value::as_str).unwrap_or("");
                let think_delta = if !rc.is_empty() {
                    self.reasoning_content.push_str(rc);
                    rc
                } else if !r.is_empty() {
                    self.reasoning.push_str(r);
                    r
                } else if !th.is_empty() {
                    self.reasoning.push_str(th);
                    th
                } else {
                    ""
                };
                if !content_delta.is_empty() {
                    self.content.push_str(content_delta);
                    on_delta(think_delta, content_delta);
                } else if let Some(refusal) = delta
                    .get("refusal")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.content.push_str(refusal);
                    on_delta(think_delta, refusal);
                } else if !think_delta.is_empty() {
                    on_delta(think_delta, "");
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        self.tool_calls.push_delta(call);
                    }
                }
            }
        }
        Ok(false)
    }

    fn complete_at_eof(&self) -> bool {
        self.saw_done
            || self
                .finish_reason
                .as_deref()
                .is_some_and(|r| !r.is_empty() && r != "error")
    }

    fn into_response(self) -> OpenAiResponse {
        OpenAiResponse {
            choices: vec![OpenAiChoice {
                message: OpenAiMessage {
                    role: self.role.unwrap_or_else(|| "assistant".to_string()),
                    content: Some(self.content),
                    tool_calls: self.tool_calls.into_tool_calls(),
                    tool_call_id: None,
                    reasoning_content: (!self.reasoning_content.is_empty())
                        .then_some(self.reasoning_content),
                    reasoning: (!self.reasoning.is_empty()).then_some(self.reasoning),
                },
                finish_reason: self.finish_reason,
            }],
            usage: self.usage,
        }
    }
}

/// Decodes a plain non-streaming JSON body, explicitly surfacing JSON `null` as a rate-limit error.
fn decode_plain_json_response(body: &str) -> Result<OpenAiResponse, OllamaError> {
    let trimmed = body.trim();
    if trimmed == "null" {
        return Err(OllamaError::RateLimitExceeded(
            "API returned JSON null (rate limit exceeded); wait and retry.".to_string(),
        ));
    }
    serde_json::from_str::<OpenAiResponse>(trimmed).map_err(|e| {
        OllamaError::Decode(format!(
            "OpenAI JSON decode error: {} — body: {:?}",
            e,
            preview_snippet(trimmed, 120)
        ))
    })
}

/// Parses a model list JSON payload into model ID strings (preserving server order).
fn parse_models_list(body: &str) -> Result<Vec<String>, OllamaError> {
    let trimmed = body.trim();
    if trimmed == "null" {
        return Err(OllamaError::RateLimitExceeded(
            "API returned JSON null while listing models; wait and retry.".to_string(),
        ));
    }
    let parsed: ModelsListResponse = serde_json::from_str(trimmed).map_err(|e| {
        OllamaError::Decode(format!(
            "Decode /models error: {} — body: {:?}",
            e,
            preview_snippet(trimmed, 120)
        ))
    })?;
    let mut out = Vec::with_capacity(parsed.data.len() + parsed.models.len());
    for item in parsed.data.into_iter().chain(parsed.models) {
        if let Some(id) = item
            .id
            .or(item.name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            out.push(id);
        }
    }
    Ok(out)
}

/// Lightweight blocking client for OpenAI-compatible `/chat/completions` endpoints.
pub struct OpenAiClient {
    pub endpoint: String,
    /// Optional Bearer token (never logged or included in error strings).
    api_key: Option<String>,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub think_mode: ThinkMode,
    pub timeout_secs: u64,
    temperature_unsupported: AtomicBool,
    stream_options_unsupported: AtomicBool,
    client: Client,
}

impl OpenAiClient {
    pub fn from_config(config: &AiConfig) -> Result<Self, OllamaError> {
        let timeout_secs = config.timeout_secs.max(1);
        let client = build_http_client(timeout_secs)?;
        let env_key = std::env::var("OPENAI_API_KEY")
            .or_else(|_| std::env::var("LLM_API_KEY"))
            .ok();
        let api_key = resolve_api_key(config.api_key.as_deref(), env_key.as_deref());

        Ok(Self {
            endpoint: config.url.trim().to_string(),
            api_key,
            model: config.model.clone(),
            max_tokens: config.max_tokens,
            temperature: config.temperature,
            think_mode: ThinkMode::from_config(config.think, &config.think_effort),
            timeout_secs,
            temperature_unsupported: AtomicBool::new(false),
            stream_options_unsupported: AtomicBool::new(false),
            client,
        })
    }

    fn build_chat_body<'a>(
        &'a self,
        messages: &'a [OllamaMessage],
        tools: Option<&'a [Value]>,
        stream: bool,
    ) -> OpenAiChatBody<'a> {
        let reasoning_effort = match self.think_mode {
            ThinkMode::Low => Some("low"),
            ThinkMode::Medium => Some("medium"),
            ThinkMode::High => Some("high"),
            ThinkMode::Off | ThinkMode::Auto => None,
        };
        let temperature = if !self.temperature_unsupported.load(Ordering::Relaxed) {
            self.temperature
        } else {
            None
        };
        let stream_options = (stream && !self.stream_options_unsupported.load(Ordering::Relaxed))
            .then_some(StreamOptions {
                include_usage: true,
            });
        OpenAiChatBody {
            model: &self.model,
            messages: to_openai_messages_ref(messages),
            stream,
            stream_options,
            tools,
            temperature,
            max_tokens: self.max_tokens,
            reasoning_effort,
        }
    }

    /// Queries the sibling `GET /models` endpoint derived from `self.endpoint`.
    pub fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        let models_url = models_url_from_endpoint(&self.endpoint).ok_or_else(|| {
            OllamaError::BadRequest(format!("Invalid endpoint URL: '{}'", self.endpoint))
        })?;
        let body = get_text_checked(
            &self.client,
            &models_url,
            self.api_key.as_deref(),
            10,
            &self.endpoint,
            &self.model,
            "",
            "/models",
        )?;
        parse_models_list(&body)
    }

    /// Sends one chat attempt to `self.endpoint` with `stream: true`.
    ///
    /// Automatically reads SSE `data:` streams with live `on_delta(thinking, content)` callbacks,
    /// falls back to plain JSON decoding if the server answers with a non-streaming JSON body,
    /// and preserves HTTP `Retry-After` metadata for [`super::retry_with_policy`]. Immediate
    /// `400`/`422` parameter-stripping retries (`temperature`, `stream_options`) run inside this
    /// attempt without sleeping or consuming transient retry budget.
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
        let mut req = self.build_chat_body(messages, tools, true);
        // At most one immediate retry per optional parameter (`temperature`, `stream_options`).
        for _ in 0..3 {
            if is_cancelled(cancel) {
                return Err(OllamaError::Cancelled.into());
            }
            let res = apply_auth(
                self.client.post(&self.endpoint).json(&req),
                self.api_key.as_deref(),
            )
            .send()
            .map_err(|e| map_send_error(e, &self.endpoint, &self.model, self.timeout_secs, ""))?;

            if res.status().is_success() {
                return self.read_chat_response(res, cancel, &mut on_delta);
            }
            let status = res.status();
            let retry_after = parse_retry_after_header(res.headers());
            let error_text = super::read_error_body_lossy(res, 512 * 1024);
            if req.temperature.is_some() && rejects_temperature_parameter(status, &error_text) {
                self.temperature_unsupported.store(true, Ordering::Relaxed);
                req.temperature = None;
                continue;
            }
            if req.stream_options.is_some() && rejects_stream_options_parameter(status, &error_text)
            {
                self.stream_options_unsupported
                    .store(true, Ordering::Relaxed);
                req.stream_options = None;
                continue;
            }
            return Err(AttemptError::from_http(status, retry_after, error_text));
        }
        Err(OllamaError::BadRequest(
            "Request failed after stripping unsupported optional parameters".to_string(),
        )
        .into())
    }

    fn read_chat_response<F>(
        &self,
        res: reqwest::blocking::Response,
        cancel: Option<&AtomicBool>,
        on_delta: &mut F,
    ) -> Result<OllamaResponse, AttemptError>
    where
        F: FnMut(&str, &str),
    {
        let res = ensure_success(res)?;
        let is_sse = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|ct| ct.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"));

        let mut reader = BufReader::new(res);
        if is_sse {
            return Ok(consume_sse_reader(&mut reader, None, cancel, on_delta)?);
        }

        // Peek the first non-empty line without buffering the full stream so gateways that emit
        // SSE without `Content-Type: text/event-stream` still deliver live deltas.
        let mut first_line = String::new();
        loop {
            if is_cancelled(cancel) {
                return Err(OllamaError::Cancelled.into());
            }
            first_line.clear();
            let n = crate::ai::endpoints::read_line_bounded(
                &mut reader,
                &mut first_line,
                crate::ai::endpoints::MAX_STREAM_LINE_BYTES,
            )?;
            if is_cancelled(cancel) {
                return Err(OllamaError::Cancelled.into());
            }
            if n == 0 {
                return Err(OllamaError::Decode(
                    "OpenAI endpoint returned an empty response body".to_string(),
                )
                .into());
            }
            if !first_line.trim().is_empty() {
                break;
            }
        }
        let first_trimmed = first_line.trim_start();
        if first_trimmed.starts_with("data:")
            || first_trimmed.starts_with(':')
            || first_trimmed.starts_with("event:")
        {
            return Ok(consume_sse_reader(
                &mut reader,
                Some(&first_line),
                cancel,
                on_delta,
            )?);
        }

        let mut body = first_line;
        crate::ai::endpoints::read_to_string_bounded(
            &mut reader,
            &mut body,
            crate::ai::endpoints::MAX_HTTP_BODY_BYTES,
        )?;
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled.into());
        }
        let parsed = decode_plain_json_response(&body)?;
        let ollama_resp = to_ollama_response(parsed)?;
        let think = ollama_resp.message.thinking.as_deref().unwrap_or("");
        let content = ollama_resp.message.content.as_deref().unwrap_or("");
        if !think.is_empty() || !content.is_empty() {
            on_delta(think, content);
        }
        Ok(ollama_resp)
    }
}

/// Consumes an SSE `data:` stream from `reader` (optionally processing an already-peeked first
/// line) and assembles the resulting [`OllamaResponse`].
fn consume_sse_reader<R: BufRead, F: FnMut(&str, &str)>(
    reader: &mut R,
    first_line: Option<&str>,
    cancel: Option<&AtomicBool>,
    on_delta: &mut F,
) -> Result<OllamaResponse, OllamaError> {
    let mut assembler = SseStreamAssembler::default();
    let mut process = |raw: &str| -> Result<bool, OllamaError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') {
            return Ok(false);
        }
        if let Some(data) = trimmed.strip_prefix("data:") {
            return assembler.on_data(data.trim(), on_delta);
        }
        Ok(false)
    };

    let mut done = false;
    if is_cancelled(cancel) {
        return Err(OllamaError::Cancelled);
    }
    if let Some(line) = first_line {
        done = process(line)?;
    }
    let mut line = String::new();
    while !done {
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled);
        }
        line.clear();
        let bytes_read = crate::ai::endpoints::read_line_bounded(
            reader,
            &mut line,
            crate::ai::endpoints::MAX_STREAM_LINE_BYTES,
        )?;
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled);
        }
        if bytes_read == 0 {
            break;
        }
        done = process(&line)?;
    }

    if !assembler.complete_at_eof() {
        return Err(OllamaError::Transport(
            "SSE stream ended before [DONE] or finish_reason".to_string(),
        ));
    }
    let unknown_keys = assembler.unknown_delta_keys.clone();
    let mut resp = to_ollama_response(assembler.into_response())?;
    let empty_content = resp
        .message
        .content
        .as_deref()
        .is_none_or(|c| c.trim().is_empty());
    let empty_thinking = resp
        .message
        .thinking
        .as_deref()
        .is_none_or(|t| t.trim().is_empty());
    if empty_content
        && empty_thinking
        && resp.message.tool_calls.is_none()
        && !unknown_keys.is_empty()
    {
        resp.message.thinking = Some(format!(
            "[diagnostic] Empty content/thinking; unrecognized delta keys seen: {}",
            unknown_keys.join(", ")
        ));
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn models_url_derives_sibling_models_endpoint() {
        assert_eq!(
            models_url_from_endpoint("https://api.openai.com/v1/chat/completions"),
            Some("https://api.openai.com/v1/models".into())
        );
        assert_eq!(
            models_url_from_endpoint("https://example.invalid/api/chat/completions/"),
            Some("https://example.invalid/api/models".into())
        );
        assert_eq!(
            models_url_from_endpoint("http://localhost:8000/v1"),
            Some("http://localhost:8000/v1/models".into())
        );
        assert_eq!(
            models_url_from_endpoint("http://localhost:8000"),
            Some("http://localhost:8000/models".into())
        );
    }

    #[test]
    fn request_maps_openai_fields_and_tool_call_history() {
        let msgs = vec![
            OllamaMessage {
                role: "assistant".into(),
                content: None,
                thinking: None,
                tool_calls: Some(vec![OllamaToolCall {
                    id: Some("call_abc".into()),
                    function: OllamaToolCallFunction {
                        name: "grep_para".into(),
                        arguments: json!({ "ids": ["P1"] }),
                    },
                }]),
                tool_call_id: None,
            },
            OllamaMessage::tool_result("call_abc", "para text"),
        ];
        let req = OpenAiChatBody {
            model: "test-model",
            messages: to_openai_messages_ref(&msgs),
            stream: true,
            stream_options: Some(StreamOptions {
                include_usage: true,
            }),
            tools: None,
            temperature: Some(0.2),
            max_tokens: 1024,
            reasoning_effort: Some("medium"),
        };
        let val = serde_json::to_value(&req).unwrap();
        assert!(val.get("options").is_none());
        assert!(val.get("think").is_none());
        assert_eq!(val["stream_options"]["include_usage"], true);
        assert_eq!(val["max_tokens"], 1024);
        assert_eq!(val["reasoning_effort"], "medium");
        assert_eq!(val["messages"][0]["content"], "");
        assert_eq!(val["messages"][0]["tool_calls"][0]["id"], "call_abc");
        assert_eq!(
            val["messages"][0]["tool_calls"][0]["function"]["arguments"],
            "{\"ids\":[\"P1\"]}"
        );
        assert_eq!(val["messages"][1]["role"], "tool");
        assert_eq!(val["messages"][1]["tool_call_id"], "call_abc");
    }

    #[test]
    fn sse_assembler_collects_content_reasoning_tool_calls_and_usage() {
        let mut asm = SseStreamAssembler::default();
        let mut deltas = Vec::new();
        let mut cb = |t: &str, c: &str| deltas.push((t.to_string(), c.to_string()));

        assert!(
            !asm.on_data(
                r#"{"choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"Think "}}]}"#,
                &mut cb
            )
            .unwrap()
        );
        assert!(
            !asm.on_data(
                r#"{"choices":[{"index":0,"delta":{"content":"Hel"}}]}"#,
                &mut cb
            )
            .unwrap()
        );
        assert!(
            !asm.on_data(
                r#"{"choices":[{"index":0,"delta":{"content":"lo","tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"grep_para","arguments":"{\"ids\":"}}]}}]}"#,
                &mut cb
            )
            .unwrap()
        );
        assert!(
            !asm.on_data(
                r#"{"choices":[{"index":0,"finish_reason":"tool_calls","delta":{"tool_calls":[{"index":0,"function":{"arguments":"[\"P2\"]}"}}]}}],"usage":{"prompt_tokens":11,"completion_tokens":7}}"#,
                &mut cb
            )
            .unwrap()
        );
        assert!(asm.on_data("[DONE]", &mut cb).unwrap());

        assert_eq!(
            deltas,
            vec![
                ("Think ".into(), "".into()),
                ("".into(), "Hel".into()),
                ("".into(), "lo".into()),
            ]
        );
        let resp = to_ollama_response(asm.into_response()).unwrap();
        assert_eq!(resp.message.content.as_deref(), Some("Hello"));
        assert_eq!(resp.message.thinking.as_deref(), Some("Think "));
        assert_eq!(resp.prompt_eval_count, 11);
        assert_eq!(resp.eval_count, 7);
        assert_eq!(resp.done_reason.as_deref(), Some("tool_calls"));
        let calls = resp.message.tool_calls.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id.as_deref(), Some("c1"));
        assert_eq!(calls[0].function.name, "grep_para");
        assert_eq!(calls[0].function.arguments, json!({ "ids": ["P2"] }));
    }

    #[test]
    fn plain_json_and_null_rate_limit_decode_cleanly() {
        let null_err = decode_plain_json_response("null").unwrap_err();
        assert!(matches!(null_err, OllamaError::RateLimitExceeded(_)));

        let body = r#"{
            "choices": [{
                "index": 0,
                "finish_reason": "stop",
                "message": { "role": "assistant", "content": "Context window is bounded." }
            }],
            "usage": { "prompt_tokens": 15, "completion_tokens": 6 }
        }"#;
        let resp = to_ollama_response(decode_plain_json_response(body).unwrap()).unwrap();
        assert_eq!(
            resp.message.content.as_deref(),
            Some("Context window is bounded.")
        );
        assert_eq!(resp.prompt_eval_count, 15);
        assert_eq!(resp.eval_count, 6);
        assert_eq!(resp.done_reason.as_deref(), Some("stop"));
    }

    #[test]
    fn parses_openai_and_models_array_envelopes() {
        let openai = r#"{"data":[{"id":"model-a"},{"id":"model-b"}]}"#;
        assert_eq!(
            parse_models_list(openai).unwrap(),
            vec!["model-a", "model-b"]
        );
        let alt = r#"{"models":[{"id":"m1"},{"name":"m2"}]}"#;
        assert_eq!(parse_models_list(alt).unwrap(), vec!["m1", "m2"]);
        assert!(matches!(
            parse_models_list("null").unwrap_err(),
            OllamaError::RateLimitExceeded(_)
        ));
    }

    #[test]
    fn sse_reads_thinking_field_and_flags_unknown_empty_delta_keys() {
        let raw = "data: {\"choices\":[{\"index\":0,\"delta\":{\"thinking\":\"step 1\"}}]}\n\
                   data: {\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{}}]}\n\
                   data: [DONE]\n";
        let mut reader = BufReader::new(raw.as_bytes());
        let mut think_seen = String::new();
        let mut cb = |t: &str, _c: &str| think_seen.push_str(t);
        let resp = consume_sse_reader(&mut reader, None, None, &mut cb).unwrap();
        assert_eq!(think_seen, "step 1");
        assert_eq!(resp.message.thinking.as_deref(), Some("step 1"));

        let weird = "data: {\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{\"custom_text\":\"hi\"}}]}\n\
                     data: [DONE]\n";
        let mut reader2 = BufReader::new(weird.as_bytes());
        let mut cb2 = |_t: &str, _c: &str| {};
        let resp2 = consume_sse_reader(&mut reader2, None, None, &mut cb2).unwrap();
        assert!(
            resp2
                .message
                .thinking
                .as_deref()
                .unwrap()
                .contains("custom_text")
        );
    }

    #[test]
    fn consumes_sse_reader_with_peeked_first_line() {
        let rest = "data: {\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{\"content\":\"world\"}}]}\n\ndata: [DONE]\n";
        let mut reader = BufReader::new(rest.as_bytes());
        let first = "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello \"}}]}\n";
        let mut seen = String::new();
        let mut cb = |_t: &str, c: &str| seen.push_str(c);
        let resp = consume_sse_reader(&mut reader, Some(first), None, &mut cb).unwrap();
        assert_eq!(seen, "hello world");
        assert_eq!(resp.message.content.as_deref(), Some("hello world"));
        assert_eq!(resp.done_reason.as_deref(), Some("stop"));
    }

    #[test]
    fn detects_temperature_rejection_errors() {
        let body = r#"{"error":{"message":"Unsupported value: 'temperature' does not support 0.0","type":"invalid_request_error","param":"temperature","code":"unsupported_value"}}"#;
        assert!(rejects_temperature_parameter(StatusCode::BAD_REQUEST, body));
        assert!(!rejects_temperature_parameter(
            StatusCode::UNAUTHORIZED,
            body
        ));
        assert!(!rejects_temperature_parameter(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"param":"max_tokens","type":"invalid_request_error"}}"#
        ));
        assert!(rejects_stream_options_parameter(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"Unrecognized request argument supplied: stream_options"}}"#
        ));
    }
}
