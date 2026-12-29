# Changelog

## [0.5.13] — 2026-12-29

### Fixed

- **Selection: the confidence floor judges edge evidence, not statistical
  quality** (testaruda-1m6y). The 0.5.12 invocation-quality factor
  (TIA-CONF-002) seeded the selection lattice, so a young store's
  sparse-history penalty (e.g. 0.42 with two runs and two fingerprint-unknown
  units) dragged a direct, maximum-k binding below the 0.5 threshold and
  triggered the conservative component fallback — sweeping the entire
  component into a full run and defeating pruning. The quality factor is now
  a report-time multiplier: reported effective confidence still reflects
  dependency evidence quality, while the fallback decision rests on the
  testaruda-0bwk evidence deficits and the testaruda-mniy unknown-coverage
  fail-safe. Always-run selections keep reporting 1.0.

### Fixed (adapter)

- **rust-adapter: one canonical target per resolved module** — src roots may
  hold both `src` and `./src` spellings of the same directory, and a single
  `mod` declaration resolved to two edges whose store insertions split
  content units into clean and dot-prefixed duplicates. Targets are
  canonicalized and deduplicated; the store additionally normalizes
  dot-prefixed paths at the content-unit boundary.

## Unreleased

### Fixed

- Selection: an indirect dependency change no longer reports "safe to
  skip". Selection now follows file→file dependency edges transitively
  (test_a imports a.py, a.py imports b.py: breaking b.py selects test_a),
  and when a changed file has no known link to any test — direct or
  transitive — every test is selected with an explicit
  "unknown coverage: … all tests selected for recall safety" hint instead
  of an empty, exit-0 safe-to-skip result (testaruda-mniy). Unresolved
  links keep "unknown = run" semantics: they never read as "no
  dependency" (testaruda-kqf2). Rust adapter's full-run fallback is
  unchanged.

### Added

- Adapters: static-deps responses carry `source_edges` (file→file links
  with `resolved`/`external`/`unresolved` status and a reason) and
  `test_unresolved` (test→module links that resolve to no file). Python,
  Rust and TypeScript adapters emit them; the fields are optional so older
  adapters stay compatible (testaruda-kqf2).
- Graph export: `testaruda graph` (TIA-STORE-003) now emits
  `source_edges` and `unresolved_test_links` alongside the test→file
  `edges`, each entry carrying `edge_kind`, `status` and `reason`, and the
  format is versioned via a top-level `schema_version` (currently 1).
  Consumers can distinguish "no edge" from "unknown"; `testaruda import`
  refuses exports from a newer schema. Documented in `docs/src/cli.md`,
  `docs/src/adapter-protocol.md`, and `schemas/graph-export-v1.json`
  (testaruda-xbip).

## 0.5.11 — clojure selection contract fix; open-bug wave (2026-11-30)

### Fixed

- Clojure adapter: reader metadata no longer leaks into deftest node_ids.
  tree-sitter-clojure includes `^:meta` inside the `sym_lit` node, so
  `(deftest ^:acceptance foo …)` was discovered as
  `ns::^:acceptance foo(Test)` — an id matching nothing runnable (verified
  live against a real deps.edn repository). The bare deftest symbol is
  captured now; metadata-free deftests discover identically to before, and
  the `(Test)` suffix convention is unchanged so discover ids stay
  symmetric with ingest failure attribution (testaruda-yly9).
- Clojure adapter: projects wiring a custom runner through the deps.edn
  `:test` alias's `:main-opts` (e.g. bogart.test-runner) now get positional
  `ns/var` selection — run-args emit `clojure -M:test <ns>/<var> …` so
  var-level selection survives. Previously such projects fell into the
  cognitect `-n` namespace form, which custom runners reject live
  ("unknown test namespace: -n") (testaruda-yly9).
- Clojure adapter: "no runner detected" no longer impersonates Cognitect.
  The Default path falls back to a generic inline `clojure.test` script
  via `-e`, running on the `:test` alias classpath when the alias exists
  and on `:paths` otherwise — no more `-n` without the cognitect dep
  (testaruda-yly9).
- CLI: a malformed existing testaruda.toml is rejected during selection
  instead of silently dropping adapters, environment or must-run rules
  (testaruda-kx1t).
- exec: a wedged previous run is reported at start — stale-exec lockfile
  detection records pid + start time (testaruda-7rz7).
- TypeScript adapter: `--version` is implemented, unblocking consumer
  drift checks against installed binaries (testaruda-7r9l).

### Added

- Verbosity: `-v` logs each adapter's command line and exit status
  (testaruda-ysvm).

## 0.5.10 — bun test runner support; safe-mode empty selection passes (2026-11-27)

### Added

- TypeScript adapter: `bun test` is now a supported runner (testaruda-i5oe).
  Detection order: a declared `bun test` `scripts.test` in `package.json`
  outranks everything; otherwise a `bun.lockb`/`bun.lock` lockfile when no
  runner config file is present; otherwise `bun` in `devDependencies`.
  Run-args emit `bun test --reporter=junit --reporter-outfile=…` with
  file-path filters (bun ≥ 1.1.30 for the junit reporter). Ingest is
  runner-aware: bun's junit `classname` describe chains (`inner > outer`)
  are reversed and re-joined to match the `::`-joined discovery ids, so
  nested results match known items. bun-style double-escaped `&gt;` chains
  are handled.
- README: TypeScript section documents bun selection; hook-integration
  section records the safe-mode exit contract.

### Fixed

- CLI: `select --safe` with an empty selection now exits 0 in every output
  mode (human/json/agent/pre-edit), carrying the
  "no tests selected — safe to skip (TIA-CI-003)" reason; previously the
  JSON/agent/pre-edit paths exited 20 and red-lit every docs-only or
  config-only push through the pre-push hook (testaruda-ckon). Plain CI
  mode (no `--safe`) keeps the documented exit-20 contract.
- TypeScript adapter: self-closing junit `<testcase …/>` no longer swallows
  the following failing testcase (testaruda-xd53); multi-line junit blocks
  now scan to `</testcase>`.
- TypeScript adapter: partial selection under bun over-approximates to
  whole files — a `file::test` node_id filter makes bun run 0 tests with
  exit 0 (verified against bun 1.3.12); whole-file over-selection is the
  sanctioned recall-safe behavior (SAFE-004).

## 0.5.7 — contract bundle attached to releases (2026-10-15)

### Added

- Release: every release now ships
  `testaruda-<version>-contract-bundle.tar.gz` — the extracted structural
  contract (`contract.json`) plus a digest-bound `manifest.toml` (tool,
  version, commit, profile, contract_sha256, extractor_version,
  extracted_at), produced by the pinned `wild-vibes 0.2.0` extractor on the
  exact release checkout (beads wild-xc4, rung-2 shadow pilot of the
  wild.adopt ladder). The bundle gates nothing yet; the manifest is the
  digest-bound trust-chain head — digest verification one-liner in the
  README Contract bundle section.

## 0.5.6 — release-quality gates: archive verification, binary smoke, publication gating (2026-10-15)

### Fixed

- Store: test items absent from a completed discovery walk are now pruned
  at discover time — per-adapter replacement semantics applied only after
  COMPLETED full walks, never partial changed-file discovery. Cascades
  edges/reverse index/run history/provenance in one transaction; keeps
  still-present tests' history and invalidates stale selection caches
  (testaruda-y3iv, PR #87).
- CI: selected test items whose path matches a `[discover].exclude`
  pattern are dropped before grouping and never reach the runner — stale
  python fixture items no longer wedge the pre-push gate with exit 2
  (testaruda-8trl, PR #86).
- Ranking calibration: vacuous pass when the hold-out set has 0 failures
  no longer produces a degenerate score (testaruda-cpd, PR #85).
- Adapter-typescript: junit ingest XML-unescapes `name`/`file` attributes
  — `&`-encoded test names matched 0 store items after discover
  refresh (testaruda-uwup, PR #84).

### Changed

- Release quality (epic testaruda-h7bv): `just ci` gates the whole
  workspace — shipped adapter crates fail PR quality checks too
  (h7bv.1, PR #88). Release archives are verified for completeness
  (all 5 advertised binaries, exec bits, checksums) and smoke-tested
  (`--version` / adapter handshake) on every build platform before
  anything is uploaded (h7bv.2, PR #89). Publication to GitHub release,
  crates.io, homebrew tap and scoop is coupled to a workspace quality
  job on the exact tag commit — a red tag commit ships nowhere
  (h7bv.3, PR #90).

## 0.5.5 — adapter-clojure run-args contract + babashka runner (2026-10-14)

### Fixed

- Adapter-clojure: run-args emits the TIA-ADAPT-007 contract
  (`{"runner_args": [...], "collection_path"}`) — the legacy
  `{"command", "args", "env"}` shape failed engine deserialization with
  "missing field `runner_args`", so `exec` could never run a clojure/babashka
  project (gh-81, testaruda-0af8).
- Adapter-clojure: bb.edn projects now detect a Babashka runner. ns-less
  `.bb` script files (the finanzas convention — self-running scripts that
  call `System/exit`) run as `bb <file>` child processes; test namespaces
  load via `clojure.test/run-tests` (babashka.test-runner only when bb.edn
  declares the dep — it is not bundled with bb).
- Adapter-clojure: ingest now parses clojure.test text output (`FAIL in
  (name) (file:line)`), attributing failures to `ns::name(Test)` via the
  path-derived namespace convention; JUnit XML results switched to the
  engine's `TestRunResult` keys (`outcome`/`duration_ms`/`error_text`) —
  the previous `passed`/`time` keys were never read.

## 0.5.4 — bounded adapter execution, stale-test pruning, gitignored exclusion (2026-10-14)

Fixes-only release from five days of dogfooding: one wedge-class bug, two
selection-correctness gaps, and the selection-confidence P1 wave.

### Fixed

- Engine: `exec` prunes selected tests whose files are absent at HEAD — stale
  calibration after a branch switch now exits cleanly instead of running ghost
  ids (gh-71, #73).
- Engine: the adapter pipeline drops gitignored files/items at the choke
  point — generated artifacts (build outputs, compiled proptest modules) no
  longer become test items or content units (gh-64, #74).
- Engine: selection confidence semantics corrected and adapter IO bounded
  (P1 wave 0bwk/yvyb/v9ey/2bxl, #77) — a silent or partial-line adapter hits
  a typed deadline instead of blocking forever on a live pipe.
- Engine: a hung adapter child can no longer wedge `exec` —
  `[adapters] timeout_ms` configures the per-response deadline (default 30s),
  the deadline kill takes the adapter's whole process group (shim chains no
  longer orphan grandchildren), and the kill reap is bounded
  (testaruda-cd4u).

### Changed

- Internal: all git invocation in `src/change.rs` delegates to the shared
  `genesis::git` module; genesis-vibes bumped 0.8 → 0.13 (#78).

## 0.5.3 — adapter discovery ancestry + collection_path ingest, tarballs ship all adapters (2026-10-09)

Fixes release so consumer repos (tambor CI) can pin one version and get a
working `init → exec → ingest` cycle with the TypeScript adapter.

### Fixed

- Engine: CI ingest now picks up results written to the `collection_path`
  file on top of the 0.5.2 stdout fix — `vitest --reporter=junit
  --outputFile` writes the XML to the file and nothing to stdout
  (testaruda-2xn1, 4a51638).
- TypeScript adapter: discovery nesting depth is derived from the directory
  tree ancestry, not source rows — pre-fix ids collapsed nested describe
  blocks and only 59/325 vitest results matched (testaruda-0ej2, 73ca44f).

### Changed

- Release: tarballs and zip now bundle `testaruda-adapter-typescript` and
  `testaruda-adapter-clojure` alongside the engine and the Rust/Python
  adapters, and the Homebrew/Scoop manifests install all five binaries —
  consumer repos previously had to cargo-install the missing adapters from
  a git tag.

## 0.5.2 — ingest, discovery, and selected-execution fixes (2026-10-07)

Fixes-only release closing three selection-correctness gaps and one
release-infra gap found in fleet dogfooding.

### Fixed

- Engine: CI ingest now picks up results written to the `collection_path`
  file — the typescript adapter writes junit XML via `vitest --outputFile`, so
  the XML never reached stdout and `exec` ingested 0 testcases, leaving the
  selection store cold. `run_output_for_ingest` prefers the collection_path
  file when the runner (re)wrote it during the run (mtime snapshot before
  spawn, stale-file protected) (testaruda-2xn1).
- Python adapter: discovery honors project exclusion globs instead of
  walking everything (testaruda-vpnf).
- Engine: selected execution fails loudly when the selected target is
  unavailable instead of silently proceeding (testaruda-oeft).
- Release: published tarballs ship the binary with the executable bit set —
  upload-artifact does not preserve file permissions, so `curl | tar xz &&
  ./testaruda` failed with "Permission denied" (testaruda fleet DDL-3av).

## 0.5.1 — cold-start loop fixes, Rust inline-test self-edges (2026-09-30)

Fixes-only release closing the biggest value-prop gaps found in the
round-1–3 benchmark across 12 Rust + 12 Python repos: on 0.5.0 a fresh
`init → exec` on a Python repo ingested **0 results** (the one cycle the
whole product depends on) and inline-test Rust repos always over-selected.

### Fixed

- Engine: cold-store `exec`/`select --ci` deadlock — the emitter exited 10
  before run+ingest, so run history stayed empty forever; exit now happens
  after run+ingest (testaruda-1m3i).
- Engine: runner ids resolve tolerantly against store node ids (exact,
  then unique fn-name suffix) instead of silently dropping results
  (testaruda-1m3i, testaruda-a6gw); `LIKE` wildcards in test names escaped
  (testaruda-a6gw).
- Python adapter: real pytest JUnit XML parsed — single-line format and
  classname-derived file paths (testaruda-00p9).
- Python adapter: verbose-mode progress-column parsing; `file::fn` ids get
  a file-prefix store rule (testaruda-l0ts).
- Python adapter: project-local `.venv/bin/pytest` preferred over global
  pytest (testaruda-n3wn).
- Rust adapter: inline `#[cfg(test)]` tests under any package root get
  self-edges via test-map membership (not path prefix) — inline-test repos
  no longer over-select (testaruda-khn7).
- Rust adapter: `crate::` imports resolve against discovered package src
  roots from Cargo.toml lib paths (testaruda-khn7).
- Rust adapter: cargo run-args filter contract pinned — bare short names as
  substring filters (never `--exact`), prefix collisions over-run
  (recall-safe), stale names run 0 tests and exit 0 (testaruda-u1bv).
- All adapters + engine: hidden directories (`.claude/worktrees/agent-*`,
  dot configs) are skipped in discovery walks — agent worktrees no longer
  inflate discovery 9x (testaruda-n338, testaruda-zlyk).
- TypeScript adapter: test-dir convention requires TS/JS extensions
  (testaruda-rx2x).
- Engine: polyglot selections run through per-adapter runner groups — a
  single-adapter resolution sent pytest `.ts` paths and exited 4
  (testaruda-kkno).
- Engine: failed runners surface the last 5 stderr lines with the exit
  code, making e.g. un-instantiated Julia `[extras]` deps diagnosable
  (testaruda-ylyl).

### Changed

- adapter-typescript / adapter-clojure 0.2.0 → 0.2.1 (hidden-dir walk fix).
- Docs: calibration ramp documented in getting-started — cold stores run
  the full suite by design (SAFE-007), exit 10 on early cycles is expected
  (testaruda-ycg8); docs/cli.md regenerated (exec subcommand was missing
  since v0.3.0).

## 0.5.0 — exec subcommand, babashka support in the Clojure adapter (2026-09-29)

### Added

- `testaruda exec` subcommand — select→run→ingest→calibrate loop with an
  uncalibrated-store advisory that fires before select (gh-26 / testaruda-n5b4).

### Fixed

- Clojure adapter: babashka `.bb` files are now treated as Clojure-family
  sources — discover and static-deps honor repos that map `.bb` to the adapter
  (gh-34 / testaruda-rfxa).
- Clojure adapter: top-level `(require '[ns :as alias])` forms (babashka
  script style) now produce dependency edges — previously only `:require`
  keywords inside `(ns ...)` matched (testaruda-xcb6).
- Clojure adapter: ns-less script files map to a namespace via the Clojure
  path convention (`src/finanzas/my_ns.bb` → `finanzas.my-ns`) instead of
  landing in `unresolved` (testaruda-t79n).
- Engine: saturating distance arithmetic in Ascent rules — u32 overflow on
  long dependency chains could corrupt distance comparison (testaruda-vax).
- ISO timestamp formatting now uses the `time` crate instead of ~55 lines of
  hand-rolled calendar math (testaruda-jxd0).
- Python adapter: strip trailing comments from import lines
  (`import ctypes  # noqa` no longer yields a bogus module name)
  (testaruda-wpil).
- Feedback: multi-line stdin descriptions no longer truncated to the first
  line — pinned by regression test; fixed upstream in genesis-vibes 0.8.1
  (gh-27 / testaruda-p5zl).
- `validate-imports.py`: relative-import base resolution iterated dotted
  strings char-by-char, producing phantom mismatches (testaruda-rpqs).
- Pre-edit mode now exits with the outcome-derived CI code (testaruda-ljeg).
- Suggestion path only fires on invalid subcommands (testaruda-ixp0).
- Genesis suggestion suppressed when clap already prints its tip
  (testaruda-p1uv).

### Changed

- genesis-vibes 0.7 → 0.8.2 (envelope API, feedback `--title` flag).
- dont epistemic gate wired into pre-commit and CI (`just check-claims`)
  (testaruda-zvbw).
- Docs: getting-started example prefers the global `--json` flag (testaruda-qdw9).

---

## 0.4.0 — genesis v0.6.0 adoption, content unit dedup, CI exit codes (2026-08-05)

### Added

- genesis v0.6.0 envelope API adoption (testaruda-2wwn).

### Fixed

- Preserve CI exit status in JSON output mode (testaruda-fnyi).
- Prevent duplicate content units when symbol is NULL — partial unique
  indexes (testaruda-p37i).
- Accept human-readable node_id in `testaruda explain` (testaruda-8dm).
- Improve ingest error message for invalid outcome (testaruda-7dq).
- Handle git porcelain rename paths with `->` arrow (testaruda-jzp).
- Skip genesis suggestion logic on help/version display (testaruda-ll8).

### Changed

- Default tracing level info → warn (testaruda-f05).
- Command registry updated — validate→oracle, added status/fingerprint
  (testaruda-iwf).
- `--help` shows proper description via Cli doc comment (testaruda-kxr).

---
## 0.3.1 — Full genesis v0.4.0 adoption (2026-07-31)

### Added

- `genesis::cli::maybe_print_version_json` — structured `--version --json` output
  via genesis envelope (pre-parsed before clap).
- `genesis::fixture::Fixture` — adopted in test files (`ordering`, `seeded_fault`)
  replacing `tempfile::TempDir` + manual file writes.
- Documentation: genesis adoption table in `llms.txt`/`llm.txt` covering all 14 modules.

### Fixed

- Markdown table formatting in `llms.txt`/`llm.txt` genesis adoption tables.

### Changed

- genesis-vibes dependency confirmed at 0.4 (unchanged).

---

## 0.3.0 — genesis v0.4.0 adoption, .NET adapter support (2026-07-30)

### Added

- genesis v0.4.0 modules: CliVerbosity (global `-v`/`-vv`/`-vvv` + `-q`), CliFormat
  (global `--json`/`--human` with TTY auto-detect), discovery module (cross-tool
  registration in `.genesis/tools.toml`), scaffold, status, feedback.
- `.NET adapter (titi)`: opt-in extension mappings for `.cs`/`.fs`/`.vb`/`.csproj`/`.sln`/`.slnx`
  via `titi testaruda-adapter` external binary (TIA-ADAPT-024).
- `testaruda fingerprint` subcommand — refresh all content unit fingerprints from disk.
- `testaruda status` subcommand — cross-tool health summary via genesis.
- Stress-test: `--mode synthetic` for meaningful adapter quality measurement.
- Rust adapter static dependency edge analysis from test file imports.

### Fixed

- Rust adapter: use `.get()` instead of `[]` indexing for Cargo.toml parsing.
- TypeScript adapter: path canonicalization for static-deps edge discovery.
- Clojure adapter: flat static-deps response format matching core protocol.
- Test alignment: Julia, TypeScript, and .NET adapter integration tests updated
  to match actual protocol wire formats (edges as `Vec<DepEdge>`, discover as
  direct array, fingerprint params format).

### Changed

- `testaruda select --json` replaced by global `--json`/`--human` flags (available
  on all commands, with TTY auto-detect: JSON for agents/pipes, Human for terminals).
- genesis-vibes dependency bumped from 0.3 to 0.4.

---

## 0.2.6 — Julia Base.Test support, titi adapter compliance (2026-07-28)

### Added

- Julia adapter now discovers `@testset` blocks (Base.Test) alongside existing
  `@testitem` (ReTestItems.jl) support. Includes file-level fallback for files
  with no test blocks (closes testaruda-thz).
- titi (.NET) adapter protocol compliance: handshake now includes `version`,
  `protocol`, and nested `capabilities`; all responses include `ok: true/false`;
  error format follows the standard `{ok: false, error: {message: ...}}` envelope.
- Custom `@testset` type discovery (e.g. `@testset MyCustomType ...`).
- Helper-file exclusion in file-level fallback (skips `helpers.jl`, `utils.jl`).

### Fixed

- O(n²) dedup in `discover_testsets` replaced with O(1) `Set{Tuple{String,Int}}`.

---

## 0.2.5 — Spec-contract coverage sweep (2026-07-28)

### Added

- Clojure adapter: all 6 commands (handshake, discover, static-deps,
  fingerprint, run-args, ingest) with fixture project, integration tests,
  and documentation (closes 19 tickets).
- .NET adapter detection shell-split infrastructure: `parse_command_string()`
  + `spawn_adapter()` helper in `src/adapter.rs` (TIA-ADAPT-024).
- 26 new espectacular contracts covering change-detection, adapter-protocol,
  agent-mode, local-mode, observability, selection-engine, and non-functional
  domains — `ah check` now reports 0 issues.
- JSON Schema for agent and pre-edit output formats
  (`docs/schemas/agent-output.schema.json`,
  `docs/schemas/pre-edit-output-v1.json`).
- TypeScript and Clojure adapter documentation in `docs/configuration.md`.

### Fixed

- `run_adapter_pipeline` error diagnostics name resolved binary (e.g. `titi`)
  not full command string.
- Adapter-clojure protocol standardized to use params-style invocation.
- Stress-test harness: adapter resolved to absolute path, `--test-dir` flag,
  empty node_ids handled.
- Multi-language benchmark script.

---

## 0.2.2 — Pre-push integration (2026-07-17)

### Added

- `testaruda select --safe`: pre-flight checks (testaruda.toml, store,
  git refs) with graceful fallback to `cargo test`. Implies --ci.
  Intended for pre-push hooks in Rust projects.
- `.flatpak-builder/` exclusion in Rust adapter discover to avoid
  bloated discovery in Flatpak build environments.

### Fixed

- `schema_version()` query table name mismatch (`_schema_version` vs
  `schema_version`).
- CI mode now propagates test runner exit code instead of always exiting 0.
- `--safe` mode captures exit code before ingesting results, preserving
  the feedback loop for failed runs.

---

## 0.2.1 — UX Round 5 implementation (2026-07-15)

### Added
- `testaruda completions bash|zsh|fish|powershell` subcommand (clap_complete) (UX8)
- `gen-cli-docs` hidden subcommand + `just doc-cli`/`just doc-cli-check` for CLI doc freshness (TIA-PORT-004)
- JSON Schema at `schemas/agent-output-v1.json` + `docs/agent-mode.md` for LLM agent consumers (TIA-AGENT-008)
- `Store::check_initialized()` — graceful error on store ops before `init` (TIA-LOCAL-006)
- Pre-edit output now emits structured JSON (`testaruda-pre-edit-v1`) instead of emoji prose (TIA-AGENT-005)
- `TestOrdering::Display` impl for help text and `ValueEnum` derive for validation (TIA-SEL-008)
- NO_COLOR, CLICOLOR, and non-TTY ANSI suppression (UX9)

### Fixed
- Tracing output routed to stderr to prevent breaking `--json`/`--agent` parsing (TIA-OBS-005)
- `--ordering` now validates against enumerated values — no silent default fallback for typos (TIA-SEL-008)
- `explain <unknown-id>` returns clear error instead of `{dependencies:[]}` (UX10)
- Parallel test interference in adapter-python CWD-manipulating tests (spurious `No such file or directory`)
- Duplicate quick-start docs collapsed into canonical Tutorial (UX7)

### Changed
- `--ordering` field type from `String` to `TestOrdering` (clap ValueEnum)
- `docs/cli.md` regenerated from clap definitions, covers all 12 subcommands
- `README.md` Quick Start trimmed; `docs/getting-started.md` links to reference docs