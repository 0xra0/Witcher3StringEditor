# DECISIONS.md — Witcher3StringEditor C# → Rust port

ADRs in decision order; a changed decision gets a new ADR that supersedes the old one.

## ADR-001: Shape — Linux desktop app plus a verification CLI
Status: accepted (2026-11-23)
Context: The original is a WPF GUI (net10.0-windows) that cannot build or run on this Linux
machine; rust-anything's `bridge` does not take C# units, so per-unit recording must go through a
runnable harness instead.
Decision: The port is a pure Rust desktop app (`rust/app`, eframe/egui) plus `rust/w3cli`, a small
CLI that mirrors a C# harness command-for-command (`decode-w3strings`, `encode-w3strings`,
`hash`, CSV/JSON/XLSX round trips). `w3cli` is the replay surface for the recorded cases and stays
after the lift; the GUI uses the same library crates.
Consequences: Recording and replay work on Linux; GUI correctness is checked by running the real
app on fixtures, not by recorded cases.

## ADR-002: Byte-exact bar
Status: accepted (2026-11-23)
Context: User requirement "byte-byte". XLSX is written by Syncfusion.XlsIO whose zip stream
internals cannot be reproduced by any Rust writer.
Decision: `.w3strings` output, CSV (pipe format) output and settings JSON must be byte-identical
to the C# original. XLSX must be cell-equivalent (opens with identical cells and formatting
semantics). Decoded values (items, texts) must match exactly. "The C# original" means its
serializer code as run on the recording machine (Linux): CSV line endings are `Environment.NewLine`
(`\n` here, `\r\n` in the shipped Windows build) — if Windows-parity line endings are wanted, that
is a case decision for the user at the wave-1 checkpoint. The harness's dump JSON (its own
interchange format, not app output) is byte-compared too, with the escape rule fixed in the
harness source.
Consequences: Every codec change is validated by byte comparison of harness outputs; XLSX is
compared cell-by-cell only.

## ADR-003: Platforms — Linux only
Status: accepted (2026-11-23)
Context: User chose Linux-only targets. The original relies on Windows for file association and
`witcher3.exe` launch.
Decision: Build and ship Linux x86-64. `FileAssociationService` and `PlayGameService`
(witcher3.exe launch) are dropped. App data lives under the XDG data dir
(`~/.local/share/Witcher3StringEditor`) instead of `%AppData%`.
Consequences: CsWin32 has no counterpart; backup/recent/log paths resolve per-platform from one
`AppPaths` module.

## ADR-004: Network features ported, behavior-equivalent
Status: accepted (2026-11-23)
Context: Translation helper (Microsoft/Google/Yandex via GTranslate), Nexus update check and
Nexus integration (ZeroQL GraphQL) hit remote servers; their responses cannot be byte-compared.
Decision: Port all three. Requests must match what the services expect (same endpoints, headers,
payload shapes); responses are compared on parsed behavior, not bytes. Research in
`rust/research/gtranslate-endpoints.md` before porting translate.
Consequences: GTranslate is replaced by hand-rolled reqwest clients; ZeroQL by a small GraphQL
JSON client.

## ADR-005: Cluster behavior without Raft
Status: accepted (2026-11-23)
Context: The original replicates recent-file/backup records through an internal Raft cluster
(DotNext.Net.Cluster, `Witcher3StringEditor/Cluster/` + `SharedRecordsService`, ~2500 lines).
No user-visible effect on a single machine; no Rust equivalent crate.
Decision: Do not port the Raft machinery. `RecentFilesService`, `BackupService` and settings
persistence behave identically, writing straight to their stores. `Cluster/`,
`SharedRecordsService`, `SharedRecordCodec`, `SharedRecordsStateMachine` stay unported reference.
Consequences: ~2.5k lines intentionally out of scope; shared-record events become direct writes.

## ADR-006: UI — egui replaces WPF/Syncfusion
Status: accepted (2026-11-23)
Context: WPF XAML, MVVM toolkit, Syncfusion SfGrid, converters, behaviors, template selectors
have no direct Rust counterparts; egui is immediate-mode.
Decision: UI is rebuilt in egui (eframe): main grid view with search/pagination/sort, add/delete/
edit, drag-and-drop open, dialogs (settings, backup, recent, dictionaries, about), 13 UI locales
ported from the .resx tables, theme following the original's look. Fonts for Latin, Greek,
Cyrillic, CJK and Thai are bundled (game text is multi-script; system-font coverage on Linux is
not guaranteed). Research in `rust/research/egui-platform.md` before wave 3.
Consequences: ViewModels/Views/Behaviors/Converters/TemplateSelectors do not port; their logic
moves into egui panels and plain functions.

## ADR-007: Dependency mapping
Status: accepted (2026-11-23)
Decision:
- Serilog → `tracing` (+ file sink), same log file location.
- Syncfusion.XlsIO → `calamine` (read) + `rust_xlsxwriter` (write).
- NReco.Text.AhoCorasickDoubleArrayTrie → `aho-corasick` crate.
- GTranslate → reqwest clients per ADR-004.
- ZeroQL → reqwest + serde_json GraphQL query (schema kept as reference).
- CommunityToolkit.Mvvm / HanumanInstitute.MvvmDialogs → egui immediate mode + `rfd` dialogs.
- System.Reactive messaging → plain channels/callbacks in egui.
- ZString → not needed (Rust strings are already UTF-8).
- CommunityToolkit.Diagnostics guards → plain `Result`/`debug_assert`.
Consequences: no MVVM layer, no DI container; `rust/app` owns construction directly.

## ADR-008: Verification — harness recording, byte comparison, gate
Status: accepted (2026-11-23)
Context: `bridge` takes no C# units; the equivalence proof needs a runnable original.
Decision: A C# console harness (`tools/harness`, net10.0, references Serializers/Contracts/
Dictionary) performs the recordable operations on fixture files. Cases are recorded with
`rust-anything app record` (two runs, noise wildcards). The Rust `w3cli` answers the same
commands; `app replay` must pass 100% before any wave closes, and every crate passes
`rust-anything gate`. Fixtures: generated v162/v164 containers, corrupt/edge inputs
(empty, bad magic, declared-size mismatch), CSVs with separators-in-text, settings JSON, and
non-ASCII text (Polish, CJK, Thai, emoji). Real game files may be added as fixtures later.
Consequences: The original's serializer behavior is frozen as cases before porting; a mismatch
is always a port bug, never a case edit (ADR-002).

## ADR-009: UTF-16 fidelity
Status: accepted (2026-11-23)
Context: C# strings are UTF-16; the key hash and the v162 codec count/iterate UTF-16 code units,
including lone surrogates the game may hold. Rust strings are UTF-8.
Decision: Any algorithm that indexes or counts code units (hash, v162 offsets/lengths, error
positions) operates on a UTF-16 view of the text (`u16` slice conversion at the boundary);
v164 paths and all file I/O are byte-level UTF-8. Ordering and length semantics follow C# per
case, verified by the recorded traps (Turkish i lowercase rules, surrogate pairs, U+FFFF).
Consequences: `rust/utf16.rs` helpers shared by codec and any consumer; no `char`-based
approximations where the original counts units.

## ADR-010: Waves and checkpoints
Status: accepted (2026-11-23)
Decision: Waves per `MAP.md`. Checkpoint with the user after each wave: units done, gate and
replay results, fallback rate. Wave 0 (contracts types, w3strings codec, hash) must reach 100%
replay before wave 1 starts.
Consequences: none.

## ADR-011: Strata local translation engine
Status: accepted (2026-12-08)
Context: The user runs a local Strata LLM server (OpenAI-compatible `/v1/chat/completions`,
no API key) at `http://127.0.0.1:8087/v1` serving `qwen4-35b-a3b`
(`/mnt/ssd/Strata`, started via `/mnt/ssd/Strata/run-strata-qwen4.sh`). The translate crate
only had online providers (Google, Microsoft, Yandex stub).
Decision: Add `Strata` as a fourth provider in `translate-rs`: one string per chat-completions
request, temperature 0.1, a localizer system prompt preserving placeholders/tags/whitespace,
response read from `choices[0].message.content` (surrounding quotes stripped). Endpoint/model
default to `http://127.0.0.1:8087/v1` / `qwen4-35b-a3b`, overridable by `STRATA_URL`/`STRATA_MODEL`
env and per app via local prefs. Strata calls get a 180 s timeout (the 10 s online-provider
budget is too tight for a local LLM).
Consequences: No new dependency; provider is selectable in Settings like the others; batch
translation stays sequential, which suits the server's one-sequence-at-a-time design.

## ADR-012: Game folders in a side file, not settings.json
Status: accepted (2026-12-08)
Context: The user wants the app to open `.w3strings` straight from the game installs
(`/mnt/ssd/Games/The Witcher 3 Wild Hunt Remastered`, `/mnt/sata/Games/The Witcher 3 REDkit`).
Adding fields to settings.json would break its byte-exact round trip (ADR-002).
Decision: New `game-folders.json` next to settings.json (XDG data dir), written/read by
`rust/app/src/local_prefs.rs`. It holds `game_folders`, `strata_endpoint`, `strata_model`
and is seeded with the two default folders on first run. The toolbar gains a
"Game Strings" button that scans the folders (depth 8, skip dot-dirs, cap 2000 files)
and lists the `.w3strings` files to open with one click.
Consequences: settings.json stays byte-exact; machine-specific paths stay out of the
ported settings format.

## ADR-013: Strata chunked batch mode
Status: accepted (2026-12-08)
Context: Sequential per-string Strata requests measured ~4.4 strings/min on the real
`content0/en.w3strings` (the server serves one sequence at a time, ~14 s per string);
batch-translating a full file this way is impractical.
Decision: `TranslationClient::translate_batch` packs non-blank strings into chunked
chat requests (max 8 strings / 4000 chars per chunk, one over-long string gets its own
chunk): the strings go in as a JSON array, the model must answer
`{"translations": [...]}` in the same order; the parser strips code fences, and a short
answer fails only the missing slots. Blank strings pass through untouched. Online
providers keep the sequential per-item path. GUI batch mode now goes through
`translate_batch`. Measured on the same 10 strings: 32.7 s (~18.4 strings/min), a 4.2x
speedup, with placeholder preservation intact.
Consequences: One malformed chunk fails only its own strings; order is guaranteed by
index mapping, not by trusting the model.
Amendment (2026-12-08, same session): chunk cap raised to 24 strings / 12000 chars
(user ruled out a second server: the machine is at 64% RAM, so throughput must come
from bigger chunks on the one sequence). Live re-measure on 50 real strings:
86.7 s = 34.6 strings/min (sequential 4.4, 8-string chunks 18.4) — ~8x sequential.

## ADR-014: C# reference removed from the repository
Status: accepted (2026-12-08)
Context: The port is complete (all waves done, 219/219 replay) and the user asked to track
only the Rust project on GitHub. The C# tree (Witcher3StringEditor* project folders,
`.slnx`, `Directory.Build.props`, `version.json`, the C# recording harness under
`tools/harness` and the Windows `publish-to-nexus.yml` workflow) was the characterization
reference per ADR-001/ADR-008.
Decision: Remove all C# sources, project files and the C#-only workflow from the tree.
Keep: `rust/`, `assets/` (README screenshots), root `Cargo.toml` workspace, README, LICENSE.
`version.json` goes with the C# build; the release version source of truth is now
`rust/app/Cargo.toml` (2.2.0). The pre-removal state is tagged `pre-csharp-removal` so the
reference stays reachable in git history without cluttering the tree.
Consequences: New characterization cases can no longer be recorded against the C# original
from a fresh clone (the harness is only in history); existing recorded fixtures and replay
under `rust/` are unaffected. README screenshots still show the original UI.

## ADR-015: Proprietary translation engines removed; generic OpenAI-compatible provider
Status: accepted (2026-12-08)
Context: MicrosoftTranslator/GoogleTranslator/YandexTranslator were free web-scraping clients
against proprietary services (fragile, and the Yandex one never worked); the user wants only
local/self-hosted engines. Strata and any other OpenAI API compatible server share the same
`/v1/chat/completions` shape.
Decision: `TRANSLATOR_NAMES` is now `["Strata", "OpenAI-Compatible"]`. Both resolve through one
request path: configurable endpoint + model + optional bearer key (`Authorization: Bearer`),
the same localizer prompts, and the same chunked batch mode (ADR-013). `Strata` keeps its
defaults (127.0.0.1:8087, qwen4-35b-a3b, no key; env `STRATA_URL`/`STRATA_MODEL`); the generic
provider is configured in Settings (endpoint, model, optional key stored in the local
`game-folders.json`, shown as a password field) or via env `OPENAI_API_URL`/`OPENAI_MODEL`/
`OPENAI_API_KEY`, and errors with a clear "not configured" message until then. Settings files
carrying a removed provider name are mapped to `Strata` on load; the translate crate returns a
"was removed" error if asked directly. The Google/Bing/Yandex client code is deleted.
Consequences: Translation never touches third-party cloud services; a revoked scraping endpoint
can no longer break the app. The API key sits in plaintext in the user's local prefs file —
acceptable for a desktop app, never committed (game-folders.json is untracked user data).
