//! LLM endpoint clients and shared HTTP/auth/error/retry helpers.
//!
//! Both [`ollama::OllamaClient`] and [`openai::OpenAiClient`] share the same blocking
//! `reqwest` plumbing, Bearer token resolution, HTTP status classification, standardized
//! retry policy, and error snippet formatting here so neither module duplicates transport
//! boilerplate.

pub mod ollama;
pub mod openai;
pub mod types;

use crate::config::{AiApiFormat, AiConfig};
use ollama::OllamaClient;
use openai::OpenAiClient;
use regex::Regex;
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
pub use types::{OllamaError, OllamaMessage, OllamaResponse};

/// Hard upper bound applied when parsing server-indicated retry delays so malformed
/// headers or bodies cannot sleep indefinitely or panic `Duration::from_secs_f64`.
const MAX_SERVER_RETRY_WAIT_SECS: f64 = 300.0;

/// Key identifying a shared cooldown bucket (`(trimmed_endpoint, model)`).
pub type CooldownKey = (String, String);

/// Shared per-`(endpoint, model)` retry cooldown gate coordinated across concurrent agents.
///
/// When one agent receives a retryable failure (`429`, `Retry-After`, JSON `null`, transient
/// `5xx`/transport error), it advances the shared deadline (`max(existing, now + wait)`).
/// Sibling agents wait until that deadline before issuing their next attempt, without ever
/// holding the mutex while sleeping.
#[derive(Debug, Default)]
pub struct EndpointCooldown {
    deadlines: Mutex<HashMap<CooldownKey, (Instant, bool)>>,
}

impl EndpointCooldown {
    pub fn key(endpoint: &str, model: &str) -> CooldownKey {
        (endpoint.trim().to_string(), model.trim().to_string())
    }

    /// Returns remaining shared cooldown duration and whether it was server-indicated,
    /// pruning expired buckets opportunistically.
    pub fn remaining(&self, key: &CooldownKey) -> Option<(Duration, bool)> {
        let now = Instant::now();
        let mut map = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (dl, _)| *dl > now);
        let &(deadline, server_indicated) = map.get(key)?;
        let rem = deadline.saturating_duration_since(now);
        (!rem.is_zero()).then_some((rem, server_indicated))
    }

    /// Extends the cooldown deadline for `key` to at least `Instant::now() + wait`,
    /// returning the effective remaining duration and winning `server_indicated` flag.
    pub fn extend(
        &self,
        key: &CooldownKey,
        wait: Duration,
        server_indicated: bool,
    ) -> (Duration, bool) {
        let now = Instant::now();
        let candidate = now + wait;
        let mut map = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (dl, _)| *dl > now);
        let entry = map
            .entry(key.clone())
            .or_insert((candidate, server_indicated));
        if candidate > entry.0 {
            *entry = (candidate, server_indicated);
        }
        (entry.0.saturating_duration_since(now), entry.1)
    }
}

/// Configured retry policy for transient LLM endpoint failures.
///
/// Multi-agent runs share retry wait deadlines through [`EndpointCooldown`] keyed by
/// `(endpoint, model)` so concurrent agents back off together on rate limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total attempts allowed per reasoning step (always `>= 1`).
    pub max_attempts: usize,
    /// Fallback wait duration used when the server response does not indicate a delay.
    pub default_wait: Duration,
}

impl RetryPolicy {
    /// Builds a retry policy from [`AiConfig`], clamping `max_attempts` to at least `1`.
    pub fn from_config(config: &AiConfig) -> Self {
        Self {
            max_attempts: config.retry_max_attempts.max(1),
            default_wait: Duration::from_secs(config.retry_wait_secs),
        }
    }
}

/// Error returned by a single HTTP/stream attempt, preserving any server-indicated
/// retry delay without altering [`OllamaError`]'s variants.
#[derive(Debug)]
pub struct AttemptError {
    pub error: OllamaError,
    pub retry_after: Option<Duration>,
}

impl AttemptError {
    pub fn from_http(status: StatusCode, retry_after: Option<Duration>, body: String) -> Self {
        let body_wait = retry_after.or_else(|| parse_retry_after_body(&body));
        Self {
            error: classify_http_error(status, body),
            retry_after: body_wait,
        }
    }
}

impl From<OllamaError> for AttemptError {
    fn from(error: OllamaError) -> Self {
        let retry_after = error.body_text().and_then(parse_retry_after_body);
        Self { error, retry_after }
    }
}

/// Resolves the sleep duration for a retryable attempt failure.
///
/// Returns `(wait_duration, is_server_indicated)`.
pub fn resolve_retry_wait(err: &AttemptError, policy: &RetryPolicy) -> (Duration, bool) {
    if let Some(wait) = err.retry_after {
        (wait, true)
    } else {
        (policy.default_wait, false)
    }
}

/// Standardized retry wrapper for endpoint operations using [`std::thread::sleep`].
///
/// Retries only transient failures (`OllamaError::is_retryable`) up to `policy.max_attempts`.
/// When the failed response specifies a wait time (via `Retry-After` headers or body hints),
/// that delay is honored; otherwise `policy.default_wait` (default 60s) is used. When
/// `cooldown` is supplied, waits are coordinated across concurrent agents via
/// [`EndpointCooldown`].
pub fn retry_with_policy<T, F, R>(
    policy: &RetryPolicy,
    cooldown: Option<(&EndpointCooldown, &CooldownKey)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    op: F,
    on_retry: R,
) -> Result<T, OllamaError>
where
    F: FnMut() -> Result<T, AttemptError>,
    R: FnMut(usize, usize, Duration, bool, &OllamaError),
{
    retry_with_sleep(policy, cooldown, cancel, op, thread::sleep, on_retry)
}

/// Poll interval used when splitting retry/cooldown waits so cancellation reacts promptly.
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Returns `true` when an optional cooperative cancellation flag has been raised.
pub(crate) fn is_cancelled(cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

/// Sleeps for up to `total` in [`CANCEL_POLL_INTERVAL`] chunks, stopping early if `cancel` is set.
/// Returns `true` when cancelled before the wait finished.
pub(crate) fn sleep_with_cancel<S>(
    total: Duration,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    sleep_fn: &mut S,
) -> bool
where
    S: FnMut(Duration),
{
    if is_cancelled(cancel) {
        return true;
    }
    let mut remaining = total;
    while !remaining.is_zero() {
        let slice = remaining.min(CANCEL_POLL_INTERVAL);
        sleep_fn(slice);
        if is_cancelled(cancel) {
            return true;
        }
        remaining = remaining.saturating_sub(slice);
    }
    false
}

/// Testable core of [`retry_with_policy`] with an injectable sleep function and optional cancel flag.
pub(crate) fn retry_with_sleep<T, F, S, R>(
    policy: &RetryPolicy,
    cooldown: Option<(&EndpointCooldown, &CooldownKey)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    mut op: F,
    mut sleep_fn: S,
    mut on_retry: R,
) -> Result<T, OllamaError>
where
    F: FnMut() -> Result<T, AttemptError>,
    S: FnMut(Duration),
    R: FnMut(usize, usize, Duration, bool, &OllamaError),
{
    let max_attempts = policy.max_attempts.max(1);
    for attempt in 1..=max_attempts {
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled);
        }
        // Respect any active shared cooldown set by a sibling agent before sending.
        if let Some((gate, key)) = cooldown {
            while let Some((rem, indicated)) = gate.remaining(key) {
                if is_cancelled(cancel) {
                    return Err(OllamaError::Cancelled);
                }
                on_retry(
                    attempt.saturating_sub(1),
                    max_attempts,
                    rem,
                    indicated,
                    &OllamaError::RateLimitExceeded("Waiting for shared endpoint cooldown.".into()),
                );
                if sleep_with_cancel(rem, cancel, &mut sleep_fn) {
                    return Err(OllamaError::Cancelled);
                }
            }
        }
        if is_cancelled(cancel) {
            return Err(OllamaError::Cancelled);
        }
        match op() {
            Ok(val) => {
                if is_cancelled(cancel) {
                    return Err(OllamaError::Cancelled);
                }
                return Ok(val);
            }
            Err(attempt_err) => {
                if is_cancelled(cancel) || matches!(attempt_err.error, OllamaError::Cancelled) {
                    return Err(OllamaError::Cancelled);
                }
                let can_retry = attempt < max_attempts && attempt_err.error.is_retryable();
                if !can_retry {
                    return Err(attempt_err.error);
                }
                let (raw_wait, raw_indicated) = resolve_retry_wait(&attempt_err, policy);
                let (wait, server_indicated) = if let Some((gate, key)) = cooldown {
                    gate.extend(key, raw_wait, raw_indicated)
                } else {
                    (raw_wait, raw_indicated)
                };
                on_retry(
                    attempt,
                    max_attempts,
                    wait,
                    server_indicated,
                    &attempt_err.error,
                );
                if !wait.is_zero() && sleep_with_cancel(wait, cancel, &mut sleep_fn) {
                    return Err(OllamaError::Cancelled);
                }
            }
        }
    }
    unreachable!("max_attempts is clamped to >= 1")
}

/// Validates and clamps a server-provided retry delay in seconds.
fn clamp_retry_secs(secs: f64) -> Option<Duration> {
    (secs.is_finite() && secs >= 0.0)
        .then(|| Duration::from_secs_f64(secs.min(MAX_SERVER_RETRY_WAIT_SECS)))
}

/// Extracts a server-indicated retry delay from HTTP headers (`Retry-After-Ms`, `Retry-After`).
///
/// Supports millisecond headers, delta-seconds (integer or decimal), and RFC 2822 HTTP-dates.
pub(crate) fn parse_retry_after_header(headers: &HeaderMap) -> Option<Duration> {
    if let Some(ms_val) = headers.get("retry-after-ms").and_then(|v| v.to_str().ok())
        && let Ok(ms) = ms_val.trim().parse::<f64>()
        && let Some(dur) = clamp_retry_secs(ms / 1000.0)
    {
        return Some(dur);
    }

    let raw = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let trimmed = raw.trim();
    if let Ok(secs) = trimmed.parse::<f64>()
        && let Some(dur) = clamp_retry_secs(secs)
    {
        return Some(dur);
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        let now = chrono::Utc::now();
        let delta = dt.signed_duration_since(now);
        let raw_dur = delta.to_std().unwrap_or(Duration::ZERO);
        return Some(raw_dur.min(Duration::from_secs_f64(MAX_SERVER_RETRY_WAIT_SECS)));
    }
    None
}

/// Extracts a retry wait hint from a JSON or plain-text error body when no header is present.
pub(crate) fn parse_retry_after_body(body: &str) -> Option<Duration> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        for obj in [Some(&val), val.get("error")] {
            let Some(obj) = obj else { continue };
            for key in ["retry_after", "retry_after_secs", "retry_after_seconds"] {
                if let Some(secs) = obj.get(key).and_then(Value::as_f64)
                    && let Some(dur) = clamp_retry_secs(secs)
                {
                    return Some(dur);
                }
            }
            if let Some(delay) = obj.get("retryDelay").and_then(Value::as_str)
                && let Some(dur) = parse_duration_hint(delay)
            {
                return Some(dur);
            }
        }
    }
    parse_duration_hint(trimmed)
}

fn parse_duration_hint(text: &str) -> Option<Duration> {
    static RETRY_TEXT_RE: OnceLock<Regex> = OnceLock::new();
    let re = RETRY_TEXT_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:retry\s+after|try\s+again\s+in|wait(?:\s+for)?)\s+(\d+(?:\.\d+)?)\s*(ms|milliseconds?|s|sec|secs|seconds?|m|min|mins|minutes?)\b",
        )
        .expect("valid retry delay regex")
    });
    if let Some(caps) = re.captures(text) {
        let num = caps.get(1)?.as_str().parse::<f64>().ok()?;
        let unit = caps.get(2)?.as_str().to_ascii_lowercase();
        let secs = match unit.as_str() {
            "ms" | "millisecond" | "milliseconds" => num / 1000.0,
            "m" | "min" | "mins" | "minute" | "minutes" => num * 60.0,
            _ => num,
        };
        if let Some(dur) = clamp_retry_secs(secs) {
            return Some(dur);
        }
    }
    // Handle compact duration strings such as Google/gRPC `"15s"` or `"1.5s"` in `retryDelay`.
    let trimmed = text.trim();
    if let Some(num_str) = trimmed.strip_suffix('s')
        && let Ok(secs) = num_str.trim().parse::<f64>()
        && let Some(dur) = clamp_retry_secs(secs)
    {
        return Some(dur);
    }
    None
}

/// Active endpoint client selected directly by [`AiApiFormat`].
///
/// Shared by `src/ai/agent.rs` (multi-turn streaming with standardized retries) and
/// `src/ai/chat.rs` (model listing and compression).
pub enum ActiveClient {
    Ollama(OllamaClient),
    OpenAi(OpenAiClient),
}

impl ActiveClient {
    pub fn from_config(config: &AiConfig) -> Result<Self, OllamaError> {
        match config.api_format {
            AiApiFormat::Ollama => OllamaClient::from_config(config).map(Self::Ollama),
            AiApiFormat::OpenAi => OpenAiClient::from_config(config).map(Self::OpenAi),
        }
    }

    pub fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        match self {
            Self::Ollama(c) => c.list_models(),
            Self::OpenAi(c) => c.list_models(),
        }
    }

    /// Executes a single streaming chat attempt without retrying transient failures.
    pub fn chat_stream<F>(
        &self,
        messages: &[OllamaMessage],
        tools: Option<&[Value]>,
        on_delta: F,
    ) -> Result<OllamaResponse, OllamaError>
    where
        F: FnMut(&str, &str),
    {
        self.chat_stream_attempt(messages, tools, None, on_delta)
            .map_err(|e| e.error)
    }

    pub(crate) fn chat_stream_attempt<F>(
        &self,
        messages: &[OllamaMessage],
        tools: Option<&[Value]>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        on_delta: F,
    ) -> Result<OllamaResponse, AttemptError>
    where
        F: FnMut(&str, &str),
    {
        match self {
            Self::Ollama(c) => c.chat_stream_attempt(messages, tools, cancel, on_delta),
            Self::OpenAi(c) => c.chat_stream_attempt(messages, tools, cancel, on_delta),
        }
    }

    pub fn cooldown_key(&self) -> CooldownKey {
        match self {
            Self::Ollama(c) => EndpointCooldown::key(&c.endpoint, &c.model),
            Self::OpenAi(c) => EndpointCooldown::key(&c.endpoint, &c.model),
        }
    }

    /// Executes a streaming chat turn wrapped in the standardized [`retry_with_sleep`],
    /// optionally coordinated through a shared [`EndpointCooldown`] and cooperative `cancel` flag.
    #[allow(clippy::too_many_arguments)]
    pub fn chat_stream_with_retry<F, R>(
        &self,
        policy: &RetryPolicy,
        cooldown: Option<&EndpointCooldown>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        messages: &[OllamaMessage],
        tools: Option<&[Value]>,
        mut on_delta: F,
        on_retry: R,
    ) -> Result<OllamaResponse, OllamaError>
    where
        F: FnMut(&str, &str),
        R: FnMut(usize, usize, Duration, bool, &OllamaError),
    {
        let key = self.cooldown_key();
        let gate = cooldown.map(|c| (c, &key));
        retry_with_policy(
            policy,
            gate,
            cancel,
            || self.chat_stream_attempt(messages, tools, cancel, &mut on_delta),
            on_retry,
        )
    }
}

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

/// Cap per-line SSE/NDJSON stream reads so a malformed newline-less stream cannot exhaust RAM.
pub(crate) const MAX_STREAM_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Cap non-streaming HTTP body / error response reads.
pub(crate) const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Reads a single UTF-8 line up to `max_bytes`, failing cleanly instead of exhausting memory.
pub(crate) fn read_line_bounded<R: std::io::BufRead>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> Result<usize, OllamaError> {
    use std::io::{BufRead, Read};
    buf.clear();
    let mut raw = Vec::new();
    let n = reader
        .take((max_bytes as u64).saturating_add(1))
        .read_until(b'\n', &mut raw)
        .map_err(|e| OllamaError::Transport(format!("Stream read error: {}", e)))?;
    if n > max_bytes {
        return Err(OllamaError::Decode(format!(
            "Stream line exceeded {} byte limit",
            max_bytes
        )));
    }
    let text = String::from_utf8(raw)
        .map_err(|e| OllamaError::Decode(format!("Stream contained invalid UTF-8: {}", e)))?;
    buf.push_str(&text);
    Ok(n)
}

/// Reads remaining bytes from `reader` into `buf` up to `max_bytes` total bytes.
pub(crate) fn read_to_string_bounded<R: std::io::Read>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> Result<(), OllamaError> {
    use std::io::Read;
    let remaining = max_bytes.saturating_sub(buf.len());
    let mut extra = Vec::new();
    let n = reader
        .take((remaining as u64).saturating_add(1))
        .read_to_end(&mut extra)
        .map_err(|e| OllamaError::Transport(format!("Response read error: {}", e)))?;
    if n > remaining {
        return Err(OllamaError::Decode(format!(
            "Response body exceeded {} byte limit",
            max_bytes
        )));
    }
    let text = String::from_utf8(extra)
        .map_err(|e| OllamaError::Decode(format!("Response contained invalid UTF-8: {}", e)))?;
    buf.push_str(&text);
    Ok(())
}

/// Reads up to `max_bytes` from an HTTP error response using lossy UTF-8 decoding so
/// oversized or malformed error bodies never exhaust memory or vanish completely.
pub(crate) fn read_error_body_lossy(res: Response, max_bytes: usize) -> String {
    use std::io::Read;
    let mut raw = Vec::new();
    let _ = res.take(max_bytes as u64).read_to_end(&mut raw);
    String::from_utf8_lossy(&raw).into_owned()
}

/// Returns `Ok(res)` for `2xx` responses, or classifies the HTTP error along with any
/// `Retry-After` header or error-body wait hint.
pub(crate) fn ensure_success(res: Response) -> Result<Response, AttemptError> {
    if res.status().is_success() {
        return Ok(res);
    }
    let status = res.status();
    let retry_after = parse_retry_after_header(res.headers());
    let error_text = read_error_body_lossy(res, 512 * 1024);
    Err(AttemptError::from_http(status, retry_after, error_text))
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
    let ok_res = ensure_success(res).map_err(|e| e.error)?;
    let mut body = String::new();
    let mut reader = std::io::BufReader::new(ok_res);
    read_to_string_bounded(&mut reader, &mut body, MAX_HTTP_BODY_BYTES)
        .map_err(|e| OllamaError::Transport(format!("Failed to read {} body: {}", label, e)))?;
    Ok(body)
}

/// Extracts `scheme://host[:port]` from an endpoint URL for sibling endpoints like `/api/tags`.
pub fn origin_from_endpoint(endpoint: &str) -> Option<String> {
    let trimmed = endpoint.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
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
    use reqwest::header::HeaderValue;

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

    #[test]
    fn parse_retry_after_header_and_body_hints() {
        let mut headers = HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, HeaderValue::from_static("12"));
        assert_eq!(
            parse_retry_after_header(&headers),
            Some(Duration::from_secs(12))
        );

        headers.insert("retry-after-ms", HeaderValue::from_static("2500"));
        assert_eq!(
            parse_retry_after_header(&headers),
            Some(Duration::from_millis(2500))
        );

        let future = (chrono::Utc::now() + chrono::Duration::seconds(30)).to_rfc2822();
        let mut date_headers = HeaderMap::new();
        date_headers.insert(
            reqwest::header::RETRY_AFTER,
            HeaderValue::from_str(&future).unwrap(),
        );
        let parsed = parse_retry_after_header(&date_headers).unwrap();
        assert!(parsed.as_secs() >= 25 && parsed.as_secs() <= 35);

        assert_eq!(
            parse_retry_after_body(
                r#"{"error":{"message":"Rate limit. Please try again in 15s."}}"#
            ),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            parse_retry_after_body(r#"{"retry_after": 22}"#),
            Some(Duration::from_secs(22))
        );
        assert_eq!(
            parse_retry_after_body(r#"{"error":{"retryDelay":"7.5s"}}"#),
            Some(Duration::from_millis(7500))
        );
        assert_eq!(parse_retry_after_body("generic server failure"), None);
    }

    #[test]
    fn retry_with_sleep_honors_indicated_wait_default_wait_and_attempt_cap() {
        let policy = RetryPolicy {
            max_attempts: 3,
            default_wait: Duration::from_secs(60),
        };
        let mut calls = 0;
        let mut sleeps = Vec::new();
        let mut events = Vec::new();

        let res = retry_with_sleep(
            &policy,
            None,
            None,
            || {
                calls += 1;
                match calls {
                    1 => Err(AttemptError {
                        error: OllamaError::RateLimitExceeded("slow down".into()),
                        retry_after: Some(Duration::from_secs(15)),
                    }),
                    2 => Err(AttemptError {
                        error: OllamaError::ServerError("transient 500".into()),
                        retry_after: None,
                    }),
                    _ => Ok("ok"),
                }
            },
            |d| sleeps.push(d),
            |attempt, max, wait, indicated, _| events.push((attempt, max, wait, indicated)),
        );

        assert_eq!(res.unwrap(), "ok");
        assert_eq!(calls, 3);
        assert_eq!(
            sleeps.iter().copied().sum::<Duration>(),
            Duration::from_secs(75)
        );
        assert!(sleeps.iter().all(|d| *d <= CANCEL_POLL_INTERVAL));
        assert_eq!(
            events,
            vec![
                (1, 3, Duration::from_secs(15), true),
                (2, 3, Duration::from_secs(60), false),
            ]
        );
    }

    #[test]
    fn retry_with_sleep_aborts_promptly_when_cancelled_during_wait() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let policy = RetryPolicy {
            max_attempts: 3,
            default_wait: Duration::from_secs(60),
        };
        let cancel = AtomicBool::new(false);
        let mut calls = 0usize;
        let mut slices = 0usize;

        let err = retry_with_sleep::<(), _, _, _>(
            &policy,
            None,
            Some(&cancel),
            || {
                calls += 1;
                Err(AttemptError::from(OllamaError::ServerError("500".into())))
            },
            |_| {
                slices += 1;
                if slices == 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            |_, _, _, _, _| {},
        )
        .unwrap_err();

        assert!(matches!(err, OllamaError::Cancelled));
        assert_eq!(calls, 1);
        assert_eq!(slices, 2);
    }

    #[test]
    fn retry_with_sleep_stops_immediately_on_non_retryable_errors() {
        let policy = RetryPolicy {
            max_attempts: 3,
            default_wait: Duration::from_secs(60),
        };
        let mut calls = 0;
        let mut sleeps = Vec::new();

        let err = retry_with_sleep::<(), _, _, _>(
            &policy,
            None,
            None,
            || {
                calls += 1;
                Err(AttemptError::from(OllamaError::Authentication(
                    "bad key".into(),
                )))
            },
            |d| sleeps.push(d),
            |_, _, _, _, _| {},
        )
        .unwrap_err();

        assert!(matches!(err, OllamaError::Authentication(_)));
        assert_eq!(calls, 1);
        assert!(sleeps.is_empty());
    }

    #[test]
    fn retry_with_sleep_clamps_zero_max_attempts_to_one() {
        let policy = RetryPolicy {
            max_attempts: 0,
            default_wait: Duration::from_secs(60),
        };
        let mut calls = 0;
        let err = retry_with_sleep::<(), _, _, _>(
            &policy,
            None,
            None,
            || {
                calls += 1;
                Err(AttemptError::from(OllamaError::ServerError("boom".into())))
            },
            |_| panic!("should not sleep when clamped to 1 attempt"),
            |_, _, _, _, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, OllamaError::ServerError(_)));
        assert_eq!(calls, 1);
    }

    #[test]
    fn endpoint_cooldown_extends_monotonically_and_shares_remaining_wait() {
        let gate = EndpointCooldown::default();
        let key = EndpointCooldown::key("https://example.invalid/v1", "model-a");
        let other = EndpointCooldown::key("https://example.invalid/v1", "model-b");
        assert!(gate.remaining(&key).is_none());

        let (first, ind1) = gate.extend(&key, Duration::from_secs(30), true);
        assert!(first >= Duration::from_secs(29));
        assert!(ind1);
        // Shorter wait must not shrink an already longer shared deadline or flip its source flag.
        let (second, ind2) = gate.extend(&key, Duration::from_secs(5), false);
        assert!(second >= Duration::from_secs(28));
        assert!(ind2);
        assert!(gate.remaining(&other).is_none());
    }

    #[test]
    fn bounded_stream_and_body_readers_enforce_limits() {
        let mut cursor = std::io::Cursor::new(b"hello\nworld\n".to_vec());
        let mut line = String::new();
        let n = read_line_bounded(&mut cursor, &mut line, 16).unwrap();
        assert_eq!(n, 6);
        assert_eq!(line, "hello\n");

        let mut too_long = std::io::Cursor::new(b"0123456789\n".to_vec());
        let err = read_line_bounded(&mut too_long, &mut line, 8).unwrap_err();
        assert!(matches!(err, OllamaError::Decode(_)));

        let mut body = String::from("pre:");
        read_to_string_bounded(&mut std::io::Cursor::new(b"1234".to_vec()), &mut body, 8).unwrap();
        assert_eq!(body, "pre:1234");
        let err = read_to_string_bounded(&mut std::io::Cursor::new(b"x".to_vec()), &mut body, 8)
            .unwrap_err();
        assert!(matches!(err, OllamaError::Decode(_)));
    }
}
