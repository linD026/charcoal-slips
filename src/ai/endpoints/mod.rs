//! LLM endpoint clients and shared HTTP/auth/error helpers.
//!
//! Both [`ollama::OllamaClient`] and [`openai::OpenAiClient`] share the same blocking
//! `reqwest` plumbing, Bearer token resolution, HTTP status classification, and error
//! snippet formatting here so neither module duplicates transport boilerplate.

pub mod ollama;
pub mod openai;

use ollama::OllamaError;
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder, Response};
use std::time::Duration;

/// Builds a blocking HTTP client with the configured per-request timeout.
pub(crate) fn build_http_client(timeout_secs: u64) -> Result<Client, OllamaError> {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| OllamaError::Transport(format!("Failed to build HTTP client: {}", e)))
}

/// Attaches `Authorization: Bearer <api_key>` when a non-empty key is configured.
pub(crate) fn apply_auth(req: RequestBuilder, api_key: Option<&str>) -> RequestBuilder {
    match api_key {
        Some(key) if !key.is_empty() => req.bearer_auth(key),
        _ => req,
    }
}

/// Maps `reqwest` transport errors into concise, user-facing messages.
pub(crate) fn map_send_error(
    err: reqwest::Error,
    endpoint: &str,
    model: &str,
    timeout_secs: u64,
    connect_hint: &str,
) -> OllamaError {
    if err.is_timeout() {
        OllamaError::Transport(format!(
            "Timeout after {}s waiting for model '{}': {}",
            timeout_secs, model, err
        ))
    } else if err.is_connect() {
        OllamaError::Transport(format!(
            "Connection failed at {}{}: {}",
            endpoint, connect_hint, err
        ))
    } else {
        OllamaError::Transport(err.to_string())
    }
}

/// Returns `Ok(res)` for `2xx` responses, or classifies the HTTP error body.
pub(crate) fn ensure_success(res: Response) -> Result<Response, OllamaError> {
    if res.status().is_success() {
        return Ok(res);
    }
    let status = res.status();
    let error_text = res.text().unwrap_or_default();
    Err(classify_http_error(status, error_text))
}

/// Sends a Bearer-authenticated `GET` request and returns its body text on `2xx`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_text_checked(
    client: &Client,
    url: &str,
    api_key: Option<&str>,
    req_timeout_secs: u64,
    endpoint: &str,
    model: &str,
    connect_hint: &str,
    label: &str,
) -> Result<String, OllamaError> {
    let res = apply_auth(
        client
            .get(url)
            .timeout(Duration::from_secs(req_timeout_secs)),
        api_key,
    )
    .send()
    .map_err(|e| map_send_error(e, endpoint, model, req_timeout_secs, connect_hint))?;
    ensure_success(res)?
        .text()
        .map_err(|e| OllamaError::Transport(format!("Failed to read {} body: {}", label, e)))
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

/// Returns a single-line truncated preview of unexpected payloads in a single char pass.
pub(crate) fn preview_snippet(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out = String::with_capacity(max_chars.min(text.len()));
    for ch in chars.by_ref().take(max_chars) {
        out.push(if ch == '\r' || ch == '\n' { ' ' } else { ch });
    }
    if chars.next().is_some() {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn preview_snippet_flattens_newlines_and_truncates_in_one_pass() {
        assert_eq!(preview_snippet("a\nb\rc", 10), "a b c");
        assert_eq!(preview_snippet("abcdef", 4), "abcd...");
        assert_eq!(preview_snippet("abcd", 4), "abcd");
    }
}
