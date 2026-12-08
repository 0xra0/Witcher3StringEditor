//! Translation providers for Witcher3StringEditor:
//! GoogleTranslator, MicrosoftTranslator, YandexTranslator, Strata (local LLM).
#![forbid(unsafe_code)]

use std::time::Duration;

use reqwest::Client;
use serde_json::Value;

pub const TRANSLATOR_NAMES: &[&str] = &[
    "MicrosoftTranslator",
    "GoogleTranslator",
    "YandexTranslator",
    "Strata",
];

/// Default Strata local server base (OpenAI-compatible `/v1` root)
pub const STRATA_DEFAULT_ENDPOINT: &str = "http://127.0.0.1:8087/v1";
/// Default Strata model id served by the local server
pub const STRATA_DEFAULT_MODEL: &str = "qwen4-35b-a3b";
/// Strata runs a local LLM: translation may take far longer than the 10s
/// network timeout the online providers use, so it gets its own budget
const STRATA_TIMEOUT: Duration = Duration::from_secs(180);

/// Strata batch mode: max strings packed into one chat request.
/// The server is one sequence at a time (RAM-bound: no second server), so
/// bigger chunks amortize the per-request prefill — validated live at 24.
const STRATA_BATCH_MAX_ITEMS: usize = 24;
/// Strata batch mode: max total source characters per request
const STRATA_BATCH_MAX_CHARS: usize = 12000;

#[derive(Clone)]
pub struct TranslationClient {
    http: Client,
    strata_endpoint: String,
    strata_model: String,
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
            strata_endpoint: std::env::var("STRATA_URL").unwrap_or_else(|_| STRATA_DEFAULT_ENDPOINT.into()),
            strata_model: std::env::var("STRATA_MODEL").unwrap_or_else(|_| STRATA_DEFAULT_MODEL.into()),
        }
    }

    /// Overrides the Strata endpoint and model (from the app's local prefs)
    pub fn with_strata(mut self, endpoint: &str, model: &str) -> Self {
        if !endpoint.trim().is_empty() {
            self.strata_endpoint = endpoint.trim().trim_end_matches('/').to_string();
        }
        if !model.trim().is_empty() {
            self.strata_model = model.trim().to_string();
        }
        self
    }

    pub fn strata_endpoint(&self) -> &str {
        &self.strata_endpoint
    }

    pub fn strata_model(&self) -> &str {
        &self.strata_model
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

        match translator_name {
            "GoogleTranslator" => self.translate_google(text, from_lang, to_lang).await,
            "MicrosoftTranslator" => self.translate_microsoft(text, from_lang, to_lang).await,
            "YandexTranslator" => self.translate_yandex(text, from_lang, to_lang).await,
            "Strata" => self.translate_strata(text, from_lang, to_lang).await,
            _ => Err(format!("Unknown translation provider: {translator_name}")),
        }
    }

    /// Strata: local LLM translation engine served at `strata_endpoint`
    /// (OpenAI-compatible `POST /v1/chat/completions`, no API key)
    pub async fn translate_strata(
        &self,
        text: &str,
        from_lang: &str,
        to_lang: &str,
    ) -> Result<String, String> {
        let url = format!("{}/chat/completions", self.strata_endpoint);
        let body = strata_request_body(&self.strata_model, text, from_lang, to_lang);

        let response = self
            .http
            .post(&url)
            .json(&body)
            .timeout(STRATA_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("Strata request failed (is the local server running?): {e}"))?;

        if !response.status().is_success() {
            return Err(format!("Strata returned status {}", response.status()));
        }

        let json: Value = response
            .json()
            .await
            .map_err(|e| format!("Invalid Strata response: {e}"))?;
        parse_strata_response(&json)
    }

    /// Translates many strings in one call. Strata packs them into chunked
    /// chat requests (ADR-013); online providers fall back to sequential
    /// per-string requests, matching the original per-item behavior.
    /// Returns one result per input, in order; blank inputs pass through.
    pub async fn translate_batch(
        &self,
        translator_name: &str,
        texts: &[&str],
        from_lang: &str,
        to_lang: &str,
    ) -> Vec<Result<String, String>> {
        if texts.is_empty() {
            return Vec::new();
        }
        if translator_name != "Strata" {
            let mut out = Vec::with_capacity(texts.len());
            for text in texts {
                out.push(self.translate(translator_name, text, from_lang, to_lang).await);
            }
            return out;
        }

        // Strata: chunk the non-blank strings, blank ones pass through untouched
        let mut slots: Vec<Option<Result<String, String>>> = texts.iter().map(|_| None).collect();
        for group in strata_chunk_indices(texts) {
            let chunk: Vec<&str> = group.iter().map(|&i| texts[i]).collect();
            let results = self.translate_strata_chunk(&chunk, from_lang, to_lang).await;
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

    /// One Strata chat request carrying several numbered strings (JSON in, JSON out)
    async fn translate_strata_chunk(
        &self,
        texts: &[&str],
        from_lang: &str,
        to_lang: &str,
    ) -> Vec<Result<String, String>> {
        let url = format!("{}/chat/completions", self.strata_endpoint);
        let body = strata_batch_request_body(&self.strata_model, texts, from_lang, to_lang);

        let response = match self
            .http
            .post(&url)
            .json(&body)
            .timeout(STRATA_TIMEOUT)
            .send()
            .await
        {
            Ok(response) => response,
            Err(e) => {
                let err = format!("Strata request failed (is the local server running?): {e}");
                return vec![Err(err); texts.len()];
            }
        };

        if !response.status().is_success() {
            let err = format!("Strata returned status {}", response.status());
            return vec![Err(err); texts.len()];
        }

        let json: Value = match response.json().await {
            Ok(json) => json,
            Err(e) => return vec![Err(format!("Invalid Strata response: {e}")); texts.len()],
        };
        parse_strata_batch_response(&json, texts.len())
    }

    pub async fn translate_google(
        &self,
        text: &str,
        from_lang: &str,
        to_lang: &str,
    ) -> Result<String, String> {
        let from = if from_lang.is_empty() { "auto" } else { from_lang };
        let url = format!(
            "https://translate.googleapis.com/translate_a/single?client=gtx&sl={from}&tl={to_lang}&dt=t&q={}",
            urlencoding(text)
        );

        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Google translate request failed: {}", e.without_url()))?;

        if !resp.status().is_success() {
            return Err(format!("Google translate returned status {}", resp.status()));
        }

        let body = resp
            .text()
            .await
            .map_err(|e| format!("Failed to read response body: {e}"))?;

        parse_google_response(&body)
    }

    pub async fn translate_microsoft(
        &self,
        text: &str,
        from_lang: &str,
        to_lang: &str,
    ) -> Result<String, String> {
        // Bing translation endpoint
        let url = "https://www.bing.com/ttranslatev3";
        let mut form = vec![
            ("text", text),
            ("to", to_lang),
        ];
        if !from_lang.is_empty() && from_lang != "auto" {
            form.push(("fromLang", from_lang));
        }

        let response = self
            .http
            .post(url)
            .form(&form)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("Microsoft translation request failed: {e}"))?;
        let json: Value = response.json().await
            .map_err(|e| format!("Invalid Microsoft translation response: {e}"))?;
        json.pointer("/0/translations/0/text")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "No translation text in Microsoft response".into())
    }

    pub async fn translate_yandex(
        &self,
        _text: &str,
        _from_lang: &str,
        _to_lang: &str,
    ) -> Result<String, String> {
        Err("Yandex translation is unavailable. Select another provider in Settings.".into())
    }
}

/// Builds the chat-completions payload for one translation request
fn strata_request_body(
    model: &str,
    text: &str,
    from_lang: &str,
    to_lang: &str,
) -> Value {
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

/// Groups the indices of non-blank strings into Strata request chunks:
/// at most `STRATA_BATCH_MAX_ITEMS` strings and `STRATA_BATCH_MAX_CHARS`
/// characters per chunk (a single over-long string still gets its own chunk)
fn strata_chunk_indices(texts: &[&str]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut current_chars = 0usize;
    for (i, text) in texts.iter().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let len = text.chars().count();
        if !current.is_empty()
            && (current.len() >= STRATA_BATCH_MAX_ITEMS
                || current_chars + len > STRATA_BATCH_MAX_CHARS)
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
fn strata_batch_request_body(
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
fn parse_strata_batch_response(json: &Value, expected: usize) -> Vec<Result<String, String>> {
    let no_array = || String::from("No translations array in Strata batch response");
    let Some(array) = extract_strata_json(json)
        .and_then(|v| v.get("translations").and_then(Value::as_array).cloned())
    else {
        return vec![Err(no_array()); expected];
    };
    (0..expected)
        .map(|i| match array.get(i).and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => Ok(text.to_string()),
            _ => Err(format!("Strata batch response is missing translation {i}")),
        })
        .collect()
}

/// Strips markdown code fences and picks the outermost JSON object from the
/// model's reply (the single-string path reads message.content directly)
fn extract_strata_json(json: &Value) -> Option<Value> {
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

fn parse_strata_response(json: &Value) -> Result<String, String> {
    let content = json
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| String::from("No translation text in Strata response"))?;
    // Strip a single pair of wrapping quotes some models add
    let trimmed = content.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    if unquoted.is_empty() {
        Err("Strata returned an empty translation".into())
    } else {
        Ok(unquoted.to_string())
    }
}

fn parse_google_response(body: &str) -> Result<String, String> {
    let json: Value = serde_json::from_str(body)
        .map_err(|e| format!("Failed to parse Google translate response: {e}"))?;

    let Some(first_arr) = json.get(0).and_then(|v| v.as_array()) else {
        return Err("Unexpected Google response format".into());
    };

    let mut result = String::new();
    for chunk in first_arr {
        if let Some(str_val) = chunk.get(0).and_then(|v| v.as_str()) {
            result.push_str(str_val);
        }
    }

    if result.is_empty() {
        Err("No translation text extracted from Google response".into())
    } else {
        Ok(result)
    }
}

fn urlencoding(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unsupported_providers_return_an_error() {
        let client = TranslationClient::new();
        assert!(client.translate("YandexTranslator", "test", "en", "pl")
            .await.unwrap_err().contains("Yandex translation is unavailable"));
        assert!(client.translate("Unknown", "test", "en", "pl")
            .await.unwrap_err().contains("Unknown translation provider"));
    }

    #[test]
    fn test_parse_google_response() {
        let mock_body = r#"[[["Cześć świecie","Hello world",null,null,1]],null,"en"]"#;
        let res = parse_google_response(mock_body).unwrap();
        assert_eq!(res, "Cześć świecie");
    }

    #[test]
    fn test_url_encoding() {
        assert_eq!(urlencoding("hello world!"), "hello%20world%21");
    }

    #[test]
    fn strata_is_a_registered_provider() {
        assert!(TRANSLATOR_NAMES.contains(&"Strata"));
    }

    #[test]
    fn test_strata_request_body() {
        let body = strata_request_body("qwen4-35b-a3b", "Hello world", "en", "pl");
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
        let auto = strata_request_body("m", "hi", "", "de");
        assert!(auto["messages"][1]["content"].as_str().unwrap().contains("the source language"));
    }

    #[test]
    fn test_parse_strata_response() {
        let json: Value = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "Cześć świecie\n"}}]
        });
        assert_eq!(parse_strata_response(&json).unwrap(), "Cześć świecie");

        let quoted: Value = serde_json::json!({
            "choices": [{"message": {"content": "\"Witaj\""}}]
        });
        assert_eq!(parse_strata_response(&quoted).unwrap(), "Witaj");

        let empty: Value = serde_json::json!({"choices": []});
        assert!(parse_strata_response(&empty).is_err());
    }

    #[test]
    fn test_with_strata_overrides() {
        let client = TranslationClient::new().with_strata("http://10.0.0.5:9999/v1/", " other-model ");
        assert_eq!(client.strata_endpoint(), "http://10.0.0.5:9999/v1");
        assert_eq!(client.strata_model(), "other-model");
        // Blank values keep the defaults
        let client = TranslationClient::new().with_strata("", "");
        assert_eq!(client.strata_endpoint(), STRATA_DEFAULT_ENDPOINT);
        assert_eq!(client.strata_model(), STRATA_DEFAULT_MODEL);
    }

    #[test]
    fn test_strata_chunk_indices() {
        // Blanks are skipped entirely
        let texts = vec!["a", "", "b", "c"];
        assert_eq!(strata_chunk_indices(&texts), vec![vec![0, 2, 3]]);
        // Count cap: 24 items per chunk
        let texts: Vec<String> = (0..26).map(|i| format!("t{i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let groups = strata_chunk_indices(&refs);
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
        let groups = strata_chunk_indices(&texts);
        assert_eq!(groups, vec![vec![0], vec![1, 2]]);
        // Only blanks -> no chunks at all
        assert!(strata_chunk_indices(&["", "  "]).is_empty());
    }

    #[test]
    fn test_strata_batch_request_body() {
        let body = strata_batch_request_body("qwen4-35b-a3b", &["one", "two"], "en", "pl");
        assert_eq!(body["model"], "qwen4-35b-a3b");
        let user = body["messages"][1]["content"].as_str().unwrap();
        assert!(user.contains("[\"one\",\"two\"]") || user.contains("[\"one\", \"two\"]"));
        assert!(user.contains("language 'pl'"));
    }

    #[test]
    fn test_parse_strata_batch_response() {
        let reply: Value = serde_json::json!({
            "choices": [{"message": {"content":
                "```json\n{\"translations\": [\"jeden\", \"dwa\"]}\n```"}}]
        });
        let results = parse_strata_batch_response(&reply, 2);
        assert_eq!(results[0].as_deref(), Ok("jeden"));
        assert_eq!(results[1].as_deref(), Ok("dwa"));

        // Short answer: missing slots fail individually
        let results = parse_strata_batch_response(&reply, 3);
        assert_eq!(results[0].as_deref(), Ok("jeden"));
        assert!(results[2].is_err());

        // Unparseable reply: every slot fails with the same message
        let junk: Value = serde_json::json!({"choices": [{"message": {"content": "no json here"}}]});
        let results = parse_strata_batch_response(&junk, 2);
        assert!(results.iter().all(|r| r.is_err()));
    }
}
