//! Translation providers for Witcher3StringEditor.
//!
//! Proprietary engines (Google, Microsoft, Yandex) were removed (ADR-015);
//! translation now runs through local / self-hosted OpenAI-compatible
//! chat-completions endpoints only:
//!
//! - `Strata` — the bundled local engine (`http://127.0.0.1:8087/v1`,
//!   model `qwen4-35b-a3b`), no API key
//! - `OpenAI-Compatible` — any other OpenAI API compatible server
//!   (llama.cpp, Ollama, vLLM, OpenRouter, ...): configurable endpoint,
//!   model and optional API key
//!
//! Both share the same request path and the chunked batch mode (ADR-013).
#![forbid(unsafe_code)]

use std::time::Duration;

use reqwest::Client;
use serde_json::Value;

pub const TRANSLATOR_NAMES: &[&str] = &["Strata", "OpenAI-Compatible"];

/// Proprietary providers removed in ADR-015; settings carrying one of these
/// names are mapped to `Strata` by the app on load
pub const REMOVED_TRANSLATOR_NAMES: &[&str] =
    &["MicrosoftTranslator", "GoogleTranslator", "YandexTranslator"];

/// Default Strata local server base (OpenAI-compatible `/v1` root)
pub const STRATA_DEFAULT_ENDPOINT: &str = "http://127.0.0.1:8087/v1";
/// Default Strata model id served by the local server
pub const STRATA_DEFAULT_MODEL: &str = "qwen4-35b-a3b";

/// A local LLM translation may take far longer than an ordinary HTTP call,
/// so the engine requests get their own generous budget
const ENGINE_TIMEOUT: Duration = Duration::from_secs(180);

/// Batch mode: max strings packed into one chat request.
/// The Strata server is one sequence at a time (RAM-bound: no second server),
/// so bigger chunks amortize the per-request prefill — validated live at 24.
const BATCH_MAX_ITEMS: usize = 24;
/// Batch mode: max total source characters per request
const BATCH_MAX_CHARS: usize = 12000;

/// Where one OpenAI-compatible provider lives: base URL, model and optional
/// bearer token
struct EngineTarget<'a> {
    endpoint: &'a str,
    model: &'a str,
    api_key: Option<&'a str>,
    /// Display name used in error messages
    label: &'a str,
}

#[derive(Clone)]
pub struct TranslationClient {
    http: Client,
    strata_endpoint: String,
    strata_model: String,
    openai_endpoint: String,
    openai_model: String,
    openai_api_key: String,
}

impl Default for TranslationClient {
    fn default() -> Self {
        Self::new()
    }
}

impl TranslationClient {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_default();
        Self {
            http,
            strata_endpoint: std::env::var("STRATA_URL")
                .map(|v| normalize_endpoint(&v))
                .unwrap_or_else(|_| STRATA_DEFAULT_ENDPOINT.into()),
            strata_model: std::env::var("STRATA_MODEL").unwrap_or_else(|_| STRATA_DEFAULT_MODEL.into()),
            openai_endpoint: std::env::var("OPENAI_API_URL").map(|v| normalize_endpoint(&v)).unwrap_or_default(),
            openai_model: std::env::var("OPENAI_MODEL").unwrap_or_default(),
            openai_api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
        }
    }

    /// Overrides the Strata endpoint and model (from the app's local prefs)
    pub fn with_strata(mut self, endpoint: &str, model: &str) -> Self {
        if !endpoint.trim().is_empty() {
            self.strata_endpoint = normalize_endpoint(endpoint);
        }
        if !model.trim().is_empty() {
            self.strata_model = model.trim().to_string();
        }
        self
    }

    /// Overrides the generic OpenAI-compatible endpoint, model and API key
    /// (from the app's local prefs; key stored locally, sent as a bearer token)
    pub fn with_openai(mut self, endpoint: &str, model: &str, api_key: &str) -> Self {
        if !endpoint.trim().is_empty() {
            self.openai_endpoint = normalize_endpoint(endpoint);
        }
        if !model.trim().is_empty() {
            self.openai_model = model.trim().to_string();
        }
        self.openai_api_key = api_key.trim().to_string();
        self
    }

    pub fn strata_endpoint(&self) -> &str {
        &self.strata_endpoint
    }

    pub fn strata_model(&self) -> &str {
        &self.strata_model
    }

    pub fn openai_endpoint(&self) -> &str {
        &self.openai_endpoint
    }

    pub fn openai_model(&self) -> &str {
        &self.openai_model
    }

    /// Resolves a provider name to its endpoint/model/key configuration
    fn target(&self, translator_name: &str) -> Result<EngineTarget<'_>, String> {
        match translator_name {
            "Strata" => Ok(EngineTarget {
                endpoint: &self.strata_endpoint,
                model: &self.strata_model,
                api_key: None,
                label: "Strata",
            }),
            "OpenAI-Compatible" => {
                if self.openai_endpoint.trim().is_empty() {
                    return Err(
                        "OpenAI-Compatible endpoint is not configured. Set it in Settings \
                         (Endpoint, Model and optional API key)."
                            .into(),
                    );
                }
                Ok(EngineTarget {
                    endpoint: &self.openai_endpoint,
                    model: &self.openai_model,
                    api_key: Some(self.openai_api_key.as_str()).filter(|k| !k.trim().is_empty()),
                    label: "OpenAI-Compatible",
                })
            }
            name if REMOVED_TRANSLATOR_NAMES.contains(&name) => Err(format!(
                "{name} was removed. Use the local Strata engine or configure any \
                 OpenAI-Compatible endpoint in Settings."
            )),
            _ => Err(format!("Unknown translation provider: {translator_name}")),
        }
    }

    /// Probes an OpenAI-compatible endpoint: `GET {base}/models` with the
    /// optional bearer key, then reports the served models and whether the
    /// configured model id is among them. Used by the Settings dialog's
    /// "Test Connection" button.
    pub async fn test_connection(
        &self,
        endpoint: &str,
        model: &str,
        api_key: &str,
    ) -> Result<String, String> {
        let base = normalize_endpoint(endpoint);
        if base.is_empty() {
            return Err(String::from("No endpoint configured"));
        }
        let url = format!("{base}/models");
        let mut request = self.http.get(&url).timeout(Duration::from_secs(10));
        if !api_key.trim().is_empty() {
            request = request.bearer_auth(api_key.trim());
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("Connection to {base} failed: {e}"))?;
        if !response.status().is_success() {
            return Err(format!("Connection to {base} failed: HTTP {}", response.status()));
        }
        let json: Value = response
            .json()
            .await
            .map_err(|e| format!("Connected to {base}, but the reply was not OpenAI-shaped: {e}"))?;
        let models: Vec<String> = json
            .get("data")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(summarize_models(&base, &models, model))
    }

    pub async fn translate(
        &self,
        translator_name: &str,
        text: &str,
        from_lang: &str,
        to_lang: &str,
    ) -> Result<String, String> {
        if text.trim().is_empty() {
            return Ok(text.to_string());
        }
        let target = self.target(translator_name)?;
        let url = format!("{}/chat/completions", target.endpoint);
        let body = openai_request_body(target.model, text, from_lang, to_lang);

        let mut request = self.http.post(&url).json(&body).timeout(ENGINE_TIMEOUT);
        if let Some(key) = target.api_key {
            request = request.bearer_auth(key);
        }

        let response = request
            .send()
            .await
            .map_err(|e| format!("{} request failed (is the server running?): {e}", target.label))?;

        if !response.status().is_success() {
            return Err(format!("{} returned status {}", target.label, response.status()));
        }

        let json: Value = response
            .json()
            .await
            .map_err(|e| format!("Invalid {} response: {e}", target.label))?;
        parse_openai_response(&json)
    }

    /// Translates many strings in one call. Both OpenAI-compatible engines
    /// pack strings into chunked chat requests (ADR-013), so any compatible
    /// backend gets the same batch speedup. Returns one result per input,
    /// in order; blank inputs pass through.
    pub async fn translate_batch(
        &self,
        translator_name: &str,
        texts: &[&str],
        from_lang: &str,
        to_lang: &str,
    ) -> Vec<Result<String, String>> {
        let target = match self.target(translator_name) {
            Ok(target) => target,
            Err(err) => return vec![Err(err); texts.len()],
        };

        // Chunk the non-blank strings, blank ones pass through untouched
        let mut slots: Vec<Option<Result<String, String>>> = texts.iter().map(|_| None).collect();
        for group in openai_chunk_indices(texts) {
            let chunk: Vec<&str> = group.iter().map(|&i| texts[i]).collect();
            let results = self.translate_chunk(&target, &chunk, from_lang, to_lang).await;
            for (i, result) in group.into_iter().zip(results) {
                slots[i] = Some(result);
            }
        }
        slots
            .into_iter()
            .enumerate()
            .map(|(i, slot)| slot.unwrap_or_else(|| Ok(texts[i].to_string())))
            .collect()
    }

    /// One chat request carrying several strings (JSON array in, JSON out)
    async fn translate_chunk(
        &self,
        target: &EngineTarget<'_>,
        texts: &[&str],
        from_lang: &str,
        to_lang: &str,
    ) -> Vec<Result<String, String>> {
        let url = format!("{}/chat/completions", target.endpoint);
        let body = openai_batch_request_body(target.model, texts, from_lang, to_lang);

        let mut request = self.http.post(&url).json(&body).timeout(ENGINE_TIMEOUT);
        if let Some(key) = target.api_key {
            request = request.bearer_auth(key);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => {
                let err =
                    format!("{} request failed (is the server running?): {e}", target.label);
                return vec![Err(err); texts.len()];
            }
        };

        if !response.status().is_success() {
            let err = format!("{} returned status {}", target.label, response.status());
            return vec![Err(err); texts.len()];
        }

        let json: Value = match response.json().await {
            Ok(json) => json,
            Err(e) => {
                return vec![Err(format!("Invalid {} response: {e}", target.label)); texts.len()]
            }
        };
        parse_openai_batch_response(&json, texts.len(), target.label)
    }
}

/// Appends `/v1` to a bare `scheme://host[:port]` URL so users can paste
/// `http://127.0.0.1:8087` and still reach the OpenAI-compatible API; an
/// explicit path is kept as typed (custom proxies stay untouched)
pub fn normalize_endpoint(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    match after_scheme.find('/') {
        // No path at all, or just the root slash: add the API root
        None => format!("{trimmed}/v1"),
        Some(0) => format!("{trimmed}/v1"),
        Some(_) => trimmed.to_string(),
    }
}

/// Human-readable summary for the Test Connection button
fn summarize_models(base: &str, models: &[String], configured: &str) -> String {
    if models.is_empty() {
        return format!("Connected to {base} (the endpoint reported no model list)");
    }
    let shown = models.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    let more = if models.len() > 5 {
        format!(" … (+{} more)", models.len() - 5)
    } else {
        String::new()
    };
    let check = if configured.trim().is_empty() {
        String::new()
    } else if models.iter().any(|m| m == configured.trim()) {
        format!(" Configured model '{configured}' is served.")
    } else {
        format!(" ⚠ configured model '{configured}' is NOT in the endpoint's list.")
    };
    format!(
        "Connected to {base} — {} model(s): {shown}{more}.{check}",
        models.len()
    )
}

/// Builds the chat-completions payload for one translation request
fn openai_request_body(model: &str, text: &str, from_lang: &str, to_lang: &str) -> Value {
    let source = if from_lang.is_empty() || from_lang == "auto" {
        "the source language".to_string()
    } else {
        format!("language '{from_lang}'")
    };
    let system = "You are a professional video game localizer. Translate the user's text \
        into the target language, keeping the tone and style of the game. Output ONLY the \
        translated text: no explanations, no quotes around it. Preserve placeholders \
        (such as {n}, %s, %d), HTML/XML tags, line breaks and leading/trailing whitespace \
        exactly as in the source.";
    serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": format!("Translate from {source} to language '{to_lang}':\n{text}")}
        ],
        "temperature": 0.1,
        "stream": false
    })
}

/// Groups the indices of non-blank strings into request chunks:
/// at most `BATCH_MAX_ITEMS` strings and `BATCH_MAX_CHARS` characters per
/// chunk (a single over-long string still gets its own chunk)
fn openai_chunk_indices(texts: &[&str]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut current_chars = 0usize;
    for (i, text) in texts.iter().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let len = text.chars().count();
        if !current.is_empty()
            && (current.len() >= BATCH_MAX_ITEMS || current_chars + len > BATCH_MAX_CHARS)
        {
            groups.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        current.push(i);
        current_chars += len;
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

/// Builds the chat-completions payload for one batch request: the strings go
/// in as a JSON array, the model must answer with `{"translations": [...]}`
fn openai_batch_request_body(
    model: &str,
    texts: &[&str],
    from_lang: &str,
    to_lang: &str,
) -> Value {
    let source = if from_lang.is_empty() || from_lang == "auto" {
        "the source language".to_string()
    } else {
        format!("language '{from_lang}'")
    };
    let system = "You are a professional video game localizer. The user sends a JSON array of \
        strings to translate. Return ONLY a JSON object with a single key \"translations\" whose \
        value is an array of the translated strings — exactly one per input string, in the same \
        order, no extra keys, no markdown. Keep the tone and style of the game. Preserve \
        placeholders (such as {n}, %s, %d), HTML/XML tags, line breaks and leading/trailing \
        whitespace exactly as in each source string.";
    let user = format!(
        "Translate each string from {source} to language '{to_lang}'. Input array:\n{}",
        serde_json::to_string(texts).unwrap_or_else(|_| "[]".into())
    );
    serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "temperature": 0.1,
        "stream": false
    })
}

/// Parses a batch response into exactly `expected` per-slot results.
/// A missing/short slot is that slot's error; a whole unparseable response
/// fails every slot (the caller already handles that shape).
fn parse_openai_batch_response(
    json: &Value,
    expected: usize,
    label: &str,
) -> Vec<Result<String, String>> {
    let no_array = || format!("No translations array in {label} batch response");
    let Some(array) = extract_openai_json(json)
        .and_then(|v| v.get("translations").and_then(Value::as_array).cloned())
    else {
        return vec![Err(no_array()); expected];
    };
    (0..expected)
        .map(|i| match array.get(i).and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => Ok(text.to_string()),
            _ => Err(format!("{label} batch response is missing translation {i}")),
        })
        .collect()
}

/// Strips markdown code fences and picks the outermost JSON object from the
/// model's reply (the single-string path reads message.content directly)
fn extract_openai_json(json: &Value) -> Option<Value> {
    let content = json.pointer("/choices/0/message/content")?.as_str()?;
    let trimmed = content.trim();
    let trimmed = trimmed
        .strip_prefix("```")
        .map(|s| s.trim_start_matches("json"))
        .unwrap_or(trimmed)
        .trim()
        .strip_suffix("```")
        .unwrap_or(trimmed)
        .trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')? + 1;
    serde_json::from_str(&trimmed[start..end]).ok()
}

fn parse_openai_response(json: &Value) -> Result<String, String> {
    let content = json
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| String::from("No translation text in engine response"))?;
    // Strip a single pair of wrapping quotes some models add
    let trimmed = content.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    if unquoted.is_empty() {
        Err("The engine returned an empty translation".into())
    } else {
        Ok(unquoted.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn removed_and_unknown_providers_return_a_helpful_error() {
        let client = TranslationClient::new();
        for name in REMOVED_TRANSLATOR_NAMES {
            let err = client.translate(name, "test", "en", "pl").await.unwrap_err();
            assert!(err.contains("was removed"), "{err}");
        }
        assert!(client
            .translate("Unknown", "test", "en", "pl")
            .await
            .unwrap_err()
            .contains("Unknown translation provider"));
    }

    #[tokio::test]
    async fn unconfigured_openai_compatible_fails_without_network() {
        let client = TranslationClient::new().with_openai("", "", "");
        let err = client
            .translate("OpenAI-Compatible", "test", "en", "pl")
            .await
            .unwrap_err();
        assert!(err.contains("not configured"), "{err}");
        // The batch path reports the same error for every slot
        let results = client.translate_batch("OpenAI-Compatible", &["a", "b"], "en", "pl").await;
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.as_ref().unwrap_err().contains("not configured")));
    }

    #[test]
    fn openai_compatible_is_a_registered_provider() {
        assert_eq!(TRANSLATOR_NAMES, &["Strata", "OpenAI-Compatible"]);
    }

    #[test]
    fn test_normalize_endpoint() {
        // Bare host: /v1 is appended automatically
        assert_eq!(normalize_endpoint("http://127.0.0.1:8087"), "http://127.0.0.1:8087/v1");
        assert_eq!(normalize_endpoint(" http://my.host:11434/ "), "http://my.host:11434/v1");
        // Explicit /v1 stays as typed (trailing slashes trimmed)
        assert_eq!(normalize_endpoint("http://x/v1/"), "http://x/v1");
        // Custom proxy paths are kept
        assert_eq!(normalize_endpoint("http://x/api/openai"), "http://x/api/openai");
        assert_eq!(normalize_endpoint(""), "");
        // with_openai normalizes what it stores
        let client = TranslationClient::new().with_openai("http://10.0.0.5:9999", "m", "");
        assert_eq!(client.openai_endpoint(), "http://10.0.0.5:9999/v1");
    }

    #[test]
    fn test_summarize_models() {
        let models = vec!["qwen4-35b-a3b".to_string(), "other".to_string()];
        let ok = summarize_models("http://x/v1", &models, "qwen4-35b-a3b");
        assert!(ok.contains("Connected to http://x/v1") && ok.contains("2 model(s)") && ok.contains("is served"));
        let missing = summarize_models("http://x/v1", &models, "nope");
        assert!(missing.contains("NOT in the endpoint's list"));
        let no_check = summarize_models("http://x/v1", &models, "");
        assert!(!no_check.contains("configured model"));
        let none = summarize_models("http://x/v1", &[], "m");
        assert!(none.contains("reported no model list"));
        // Long lists are capped at five shown ids
        let many: Vec<String> = (0..8).map(|i| format!("m{i}")).collect();
        let capped = summarize_models("http://x/v1", &many, "");
        assert!(capped.contains("+3 more"));
    }

    #[test]
    fn test_openai_request_body() {
        let body = openai_request_body("qwen4-35b-a3b", "Hello world", "en", "pl");
        assert_eq!(body["model"], "qwen4-35b-a3b");
        assert_eq!(body["temperature"], 0.1);
        assert_eq!(body["stream"], false);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        let user = messages[1]["content"].as_str().unwrap();
        assert!(user.contains("language 'en'") && user.contains("language 'pl'"));
        assert!(user.contains("Hello world"));
        // Empty source language falls back to auto-detect wording
        let auto = openai_request_body("m", "hi", "", "de");
        assert!(auto["messages"][1]["content"].as_str().unwrap().contains("the source language"));
    }

    #[test]
    fn test_parse_openai_response() {
        let json: Value = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "Cześć świecie\n"}}]
        });
        assert_eq!(parse_openai_response(&json).unwrap(), "Cześć świecie");

        let quoted: Value = serde_json::json!({
            "choices": [{"message": {"content": "\"Witaj\""}}]
        });
        assert_eq!(parse_openai_response(&quoted).unwrap(), "Witaj");

        let empty: Value = serde_json::json!({"choices": []});
        assert!(parse_openai_response(&empty).is_err());
    }

    #[test]
    fn test_with_strata_and_openai_overrides() {
        let client = TranslationClient::new()
            .with_strata("http://10.0.0.5:9999/v1/", " other-model ")
            .with_openai(" http://api.example.com/v1/ ", " llama3 ", "  sk-secret  ");
        assert_eq!(client.strata_endpoint(), "http://10.0.0.5:9999/v1");
        assert_eq!(client.strata_model(), "other-model");
        assert_eq!(client.openai_endpoint(), "http://api.example.com/v1");
        assert_eq!(client.openai_model(), "llama3");
        assert_eq!(client.openai_api_key, "sk-secret");

        // Blank values keep the Strata defaults; OpenAI-Compatible has none
        let client = TranslationClient::new().with_strata("", "").with_openai("", "", "");
        assert_eq!(client.strata_endpoint(), STRATA_DEFAULT_ENDPOINT);
        assert_eq!(client.strata_model(), STRATA_DEFAULT_MODEL);
        assert!(client.openai_endpoint().is_empty());

        // Target resolution: Strata always resolves, generic needs an endpoint
        assert!(client.target("Strata").is_ok());
        assert!(client.target("OpenAI-Compatible").is_err());
        let client = TranslationClient::new().with_openai("http://x/v1", "m", "");
        let target = client.target("OpenAI-Compatible").unwrap();
        assert_eq!(target.api_key, None, "empty key means no auth header");
        let target = client.target("OpenAI-Compatible").unwrap();
        assert_eq!(target.endpoint, "http://x/v1");
    }

    #[test]
    fn test_openai_chunk_indices() {
        // Blanks are skipped entirely
        let texts = vec!["a", "", "b", "c"];
        assert_eq!(openai_chunk_indices(&texts), vec![vec![0, 2, 3]]);
        // Count cap: 24 items per chunk
        let texts: Vec<String> = (0..26).map(|i| format!("t{i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let groups = openai_chunk_indices(&refs);
        assert_eq!(
            groups,
            vec![
                (0..24).collect::<Vec<usize>>(),
                vec![24, 25]
            ]
        );
        // Char cap: two 7000-char strings exceed the 12000 budget together,
        // so the second forces a split; the short one still fits after it
        let long = "x".repeat(7000);
        let texts = vec![long.as_str(), long.as_str(), "short"];
        let groups = openai_chunk_indices(&texts);
        assert_eq!(groups, vec![vec![0], vec![1, 2]]);
        // Only blanks -> no chunks at all
        assert!(openai_chunk_indices(&["", "  "]).is_empty());
    }

    #[test]
    fn test_openai_batch_request_body() {
        let body = openai_batch_request_body("qwen4-35b-a3b", &["one", "two"], "en", "pl");
        assert_eq!(body["model"], "qwen4-35b-a3b");
        let user = body["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("[\"one\",\"two\"]") || user.contains("[\"one\", \"two\"]"));
        assert!(user.contains("language 'pl'"));
    }

    #[test]
    fn test_parse_openai_batch_response() {
        let reply: Value = serde_json::json!({
            "choices": [{"message": {"content":
                "```json\n{\"translations\": [\"jeden\", \"dwa\"]}\n```"}}]
        });
        let results = parse_openai_batch_response(&reply, 2, "Strata");
        assert_eq!(results[0].as_deref(), Ok("jeden"));
        assert_eq!(results[1].as_deref(), Ok("dwa"));

        // Short answer: missing slots fail individually
        let results = parse_openai_batch_response(&reply, 3, "Strata");
        assert_eq!(results[0].as_deref(), Ok("jeden"));
        assert!(results[2].is_err());

        // Unparseable reply: every slot fails with the same message
        let junk: Value = serde_json::json!({"choices": [{"message": {"content": "no json here"}}]});
        let results = parse_openai_batch_response(&junk, 2, "OpenAI-Compatible");
        assert!(results.iter().all(|r| r.is_err()));
        assert!(results[0].as_ref().unwrap_err().contains("OpenAI-Compatible"));
    }
}
