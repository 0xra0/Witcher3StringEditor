# Witcher3StringEditor (Rust port) — Strata + game folders, 2026-12-08

Done (session 01a256d0-7f64-749d-b353-a1516c15df9c):
- translate-rs: added `Strata` provider (ADR-011): local OpenAI-compatible server,
  default http://127.0.0.1:8087/v1, model qwen4-35b-a3b; env STRATA_URL/STRATA_MODEL;
  180s timeout, temp 0.1, placeholders preserved, response choices[0].message.content
  with quote stripping. Tests: request body, response parse, with_strata overrides.
- app: new `local_prefs.rs` side file `game-folders.json` (ADR-012, keeps settings.json
  byte-exact): game_folders + strata_endpoint + strata_model; seeded with
  /mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered and /mnt/sata/Games/The Witcher 3 REDkit.
- GUI: Settings gains Strata endpoint/model fields + editable game folders list
  (saved on Save & Close); toolbar "Game Strings" button scans folders (depth 8,
  cap 2000) and lists 675 found .w3strings files to open with one click.
- Verified: cargo build workspace OK, clippy clean, 12 tests pass, app launches,
  live curl to Strata translated en→pl correctly through the exact payload shape.
- Docs: DECISIONS.md ADR-011/ADR-012, MAP.md translate row + new local-prefs row.

Live verification (cargo test -p witcher3-string-editor --test strata_live -- --ignored):
- Real content0/en.w3strings decoded via decode_strict, first 10 strings translated
  en->pl through the Strata provider: 10/10 ok, 135.8s = ~4.4 strings/min sequential
  (server runs one sequence at a time; ~14s per string on the 35B).
- Placeholder check: "{n}" and "%s" survive translation.
- Game-folder scan probe: 675 .w3strings files under the 2 configured folders.
- Live tests are #[ignore]d; default cargo test stays hermetic (3 ignored in strata_live).

ADR-013 chunked batch mode (2026-12-08, same session):
- translate-rs: `translate_batch` — Strata packs non-blank strings into chunked requests
  (8 strings / 4000 chars per chunk), JSON array in, `{"translations": [...]}` out,
  fence-stripping parser, per-slot errors, blanks pass through. Online providers unchanged.
- GUI batch mode now calls translate_batch; single-item mode unchanged.
- Live: same 10 content0 strings en->pl in 32.7s = 18.4 strings/min (vs 135.8s sequential,
  4.2x). Placeholders verified again. 10 unit tests + 3 live tests green, clippy clean.

Chunk cap raised to 24 strings / 12000 chars (2026-12-08, no second server: RAM at 64%):
- Live re-measure: 50 real content0 strings en->pl in 86.7s = 34.6 strings/min.
  Progression: sequential 4.4 -> 8-string chunks 18.4 -> 24-string chunks 34.6 strings/min (~8x).
- Long dialogue strings translate cleanly at the bigger chunk size; 10 unit + 4 live tests green.

Repo state (2026-12-08): C# codebase removed (ADR-014, tag pre-csharp-removal), Rust-only
tracking; .gitignore/.gitattributes trimmed; Cargo.lock tracked; CI workflow (rust-ci.yml)
green; manual release workflow (rust-release.yml) added — version from rust/app/Cargo.toml,
skips if the tag exists (guard-path verified green; create-path untested until next bump).

ADR-015 (2026-12-08): proprietary engines (Google/Microsoft/Yandex) removed; providers are
now ["Strata", "OpenAI-Compatible"] sharing one OpenAI-compatible path with optional Bearer
key. Generic provider configured in Settings (endpoint/model/password key field) or
OPENAI_API_URL/OPENAI_MODEL/OPENAI_API_KEY env; legacy settings names map to Strata on load.
Verified: 9+5 unit tests green, clippy clean; generic provider live-tested (single + batch)
against a mock OpenAI server (Strata server was down at the time; re-run strata_live with
W3SE_TEST_OPENAI_URL when it is up). Committed 09fb66f8.

Test Connection + /v1 auto-detect (2026-12-08, commit 4d0ce998): normalize_endpoint appends
/v1 to bare host:port URLs; Settings dialog gains a per-engine "Test Connection" button
(GET /v1/models, lists served ids, flags a configured model missing from the list, probes
the values as typed). Verified: 11+5 unit tests, live test_connection vs mock OpenAI server
(bare host auto-append + missing-model warning), app launches, clippy clean.

v2.3.0 released (2026-12-08): README AI-translation section + version bump 2.3.0 (17ea4d94),
Cargo.lock fix caught by CI --locked (0a45869b), rust-release.yml published v2.3.0 end to end
(first full create-path run), notes enriched. GitHub topics updated (local-llm,
openai-compatible, translation-service added).
