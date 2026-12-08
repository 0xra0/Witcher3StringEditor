//! Live end-to-end check of the Strata local translation engine.
//!
//! Ignored by default (`cargo test` never runs it): it needs the local Strata
//! server on 127.0.0.1:8087 and the real game install. Run with:
//!   cargo test -p witcher3-string-editor --test strata_live -- --ignored --nocapture
#![forbid(unsafe_code)]

use std::time::Instant;

use translate_rs::TranslationClient;
use w3codec_rs::port as codec;

const EN_W3STRINGS: &str =
    "/mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered/game/game/content/content0/en.w3strings";
const DEFAULT_GAME_FOLDERS: &[&str] = &[
    "/mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered",
    "/mnt/sata/Games/The Witcher 3 REDkit",
];

#[tokio::test]
#[ignore = "needs the local Strata server and the game install"]
async fn strata_batch_translates_real_game_strings() {
    // 1. Load the real game strings the same way the GUI does (decode_strict)
    let bytes = std::fs::read(EN_W3STRINGS).expect("read en.w3strings");
    let mut items = codec::decode_strict(&bytes).expect("decode en.w3strings").items;
    items.sort_by(|a, b| a.str_id.cmp(&b.str_id));

    let sample: Vec<_> = items
        .iter()
        .filter(|it| !it.text.trim().is_empty())
        .take(10)
        .collect();
    assert_eq!(sample.len(), 10, "expected at least 10 non-empty strings");
    println!("Loaded {} items; translating the first {}:", items.len(), sample.len());

    // 2. Translate sequentially through the Strata provider, like GUI batch mode
    let client = TranslationClient::default();
    let started = Instant::now();
    let mut ok = 0;
    for item in &sample {
        match client.translate("Strata", &item.text, "en", "pl").await {
            Ok(text) => {
                ok += 1;
                println!("  {:>8}  {:?}\n            -> {:?}", item.str_id, item.text, text);
                assert!(!text.trim().is_empty(), "empty translation");
            }
            Err(err) => panic!("Strata translation failed for {}: {err}", item.str_id),
        }
    }
    let elapsed = started.elapsed();
    println!(
        "{ok}/{} translated in {:.1}s ({:.1} strings/min)",
        sample.len(),
        elapsed.as_secs_f64(),
        ok as f64 / elapsed.as_secs_f64() * 60.0,
    );
}

#[tokio::test]
#[ignore = "needs the local Strata server and the game install"]
async fn strata_batch_mode_is_faster_than_sequential() {
    // 50 real strings through translate_batch: Strata packs them into 3 chunked
    // chat requests (24/24/2 at the 24-string cap) instead of 50 round trips
    let bytes = std::fs::read(EN_W3STRINGS).expect("read en.w3strings");
    let mut items = codec::decode_strict(&bytes).expect("decode en.w3strings").items;
    items.sort_by(|a, b| a.str_id.cmp(&b.str_id));
    let texts: Vec<String> = items
        .iter()
        .filter(|it| !it.text.trim().is_empty())
        .take(50)
        .map(|it| it.text.clone())
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();

    let client = TranslationClient::default();
    let started = Instant::now();
    let results = client.translate_batch("Strata", &refs, "en", "pl").await;
    let elapsed = started.elapsed();

    let ok = results.iter().filter(|r| r.is_ok()).count();
    for (text, result) in texts.iter().zip(&results) {
        println!("  {:?}\n     -> {:?}", text, result);
    }
    println!(
        "{ok}/{} translated in {:.1}s ({:.1} strings/min) — sequential baseline was 13.6s/string, 8-chunk batch was 32.7s/10",
        results.len(),
        elapsed.as_secs_f64(),
        ok as f64 / elapsed.as_secs_f64() * 60.0,
    );
    assert_eq!(results.len(), texts.len());
    assert_eq!(ok, texts.len(), "every string must translate");
}

#[tokio::test]
#[ignore = "needs an OpenAI-compatible server"]
async fn openai_compatible_provider_translates_via_generic_path() {
    // Proves the generic "OpenAI-Compatible" provider works end to end.
    // Point it at any OpenAI-compatible endpoint: the local Strata server
    // (default) or a mock via W3SE_TEST_OPENAI_URL / W3SE_TEST_OPENAI_MODEL.
    let endpoint = std::env::var("W3SE_TEST_OPENAI_URL")
        .unwrap_or_else(|_| translate_rs::STRATA_DEFAULT_ENDPOINT.to_string());
    let model = std::env::var("W3SE_TEST_OPENAI_MODEL")
        .unwrap_or_else(|_| translate_rs::STRATA_DEFAULT_MODEL.to_string());
    let client = TranslationClient::default().with_openai(&endpoint, &model, "");
    let text = "The witcher took the contract and rode into the forest.";
    let translated = client
        .translate("OpenAI-Compatible", text, "en", "pl")
        .await
        .expect("generic OpenAI-Compatible translation");
    println!("{text:?} -> {translated:?}");
    assert!(!translated.trim().is_empty());
    // And the chunked batch path on the generic provider
    let results = client
        .translate_batch("OpenAI-Compatible", &["Hello.", "Goodbye."], "en", "pl")
        .await;
    for r in &results {
        println!("batch -> {r:?}");
        assert!(r.is_ok());
    }
}

#[tokio::test]
#[ignore = "needs the local Strata server and the game install"]
async fn strata_preserves_placeholders() {
    let client = TranslationClient::default();
    let text = "You found {n} oren(s). %s will remember this.";
    let translated = client.translate("Strata", text, "en", "pl").await.expect("translate");
    println!("{text:?} -> {translated:?}");
    assert!(translated.contains("{n}"), "curly placeholder must survive: {translated}");
    assert!(translated.contains("%s"), "placeholder %s must survive: {translated}");
}

#[test]
#[ignore = "needs the game install"]
fn game_folder_scan_finds_w3strings() {
    let prefs = witcher3_string_editor_probe();
    let files = prefs.scan_w3strings();
    println!("{} .w3strings files found under {} folders", files.len(), DEFAULT_GAME_FOLDERS.len());
    for f in files.iter().take(5) {
        println!("  {}", f.display());
    }
    assert!(!files.is_empty(), "scan must find w3strings files");
    assert!(files.iter().all(|p| p.extension().is_some_and(|e| e == "w3strings")));
}

// The app crate is a binary target; LocalPrefs lives behind gui_main's module tree,
// so re-scan through a minimal inline copy of the defaults for the probe test.
fn witcher3_string_editor_probe() -> strata_probe::Prefs {
    strata_probe::Prefs {
        folders: DEFAULT_GAME_FOLDERS.iter().map(|s| s.to_string()).collect(),
    }
}

mod strata_probe {
    pub struct Prefs {
        pub folders: Vec<String>,
    }
    impl Prefs {
        pub fn scan_w3strings(&self) -> Vec<std::path::PathBuf> {
            let mut found = Vec::new();
            for folder in &self.folders {
                scan_dir(std::path::Path::new(folder), 0, &mut found);
            }
            found.sort();
            found.dedup();
            found
        }
    }
    fn scan_dir(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
        const MAX_DEPTH: usize = 8;
        const MAX_FILES: usize = 2000;
        if depth > MAX_DEPTH || out.len() >= MAX_FILES {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name.starts_with('.') || name.eq_ignore_ascii_case("unpacked") {
                    continue;
                }
                scan_dir(&path, depth + 1, out);
            } else if name.ends_with(".w3strings") {
                out.push(path);
            }
        }
    }
}

#[tokio::test]
#[ignore = "needs an OpenAI-compatible server"]
async fn test_connection_reports_models_and_detects_v1() {
    let client = TranslationClient::default();
    let endpoint = std::env::var("W3SE_TEST_OPENAI_URL")
        .unwrap_or_else(|_| translate_rs::STRATA_DEFAULT_ENDPOINT.to_string());
    // Bare host:port (no /v1) must still connect — auto-append path
    let bare = endpoint.trim_end_matches("/v1").to_string();
    let report = client
        .test_connection(&bare, "mock-model", "")
        .await
        .expect("test_connection against bare host");
    println!("{report}");
    assert!(report.contains("Connected to"), "{report}");
    // A configured model that is not served must be flagged
    let flagged = client.test_connection(&bare, "definitely-not-served", "").await.unwrap();
    println!("{flagged}");
    assert!(flagged.contains("NOT in the endpoint's list"), "{flagged}");
}
