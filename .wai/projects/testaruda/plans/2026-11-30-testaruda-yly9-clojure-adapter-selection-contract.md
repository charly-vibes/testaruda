---
tags: [pipeline-run:tdd-ro5-2026-11-30-testaruda-yly9-clojure-adapter-selection-contract, pipeline-step:plan]
---

testaruda-yly9: clojure adapter selection contract (RED→GREEN→refactor).

DESIRED BEHAVIOR
1. discover: metadata-carrying deftests yield clean node_ids — root cause found: tree-sitter-clojure 0.1 defines sym_lit = seq(repeat(_metadata_lit), _sym_qualified), so ^:acceptance + symbol is ONE sym_lit; fix queries/discover.scm to capture field name: (sym_name) instead of the whole sym_lit. Reproduced on current main (probe fixture /tmp/bogart-probe): node_id 'ns::^:acceptance remote-transport-holds(Test)'.
2. run-args: NEW TestRunner::MainOpts — deps.edn :test alias declaring :main-opts (custom runner main, e.g. bogart.test-runner) → positional ns/var selection: [clojure, -M:test, ns/var, ...]; parse_selection's testable_ids already produce ns/name form. Preserves var-level selection; project's own runner main invoked via alias.
3. run-args Default arm: stop emitting cognitect -n (wrong when no cognitect dep); emit generic inline clojure.test script via -e (clojure -M:test -e when :test alias exists, bare clojure -e otherwise); reuse clojure_test_script from the babashka path. Add has_test_alias: bool to ProjectConfig.

DESIGN DECISIONS
- (Test) suffix KEPT: discover↔ingest name symmetry — ingest attributes failures as ns::name(Test) (main.rs:802), parse_node_id strips (Test) (main.rs:480). Documented in .scm header.
- Per-project testaruda.toml runner override REJECTED for now: adapter protocol passes only selected to run-args (src/adapter.rs:426); config flow = engine change; positional mode covers live bogart evidence.
- Detection is heuristic (Decision 6 balanced-brace style): find :test keyword followed by '{' (rejects :test-paths substring), balanced string-aware block scan, :main-opts + '[' inside → scan_edn_strings.
- Default-without-test-alias may fail at require (test dirs off classpath) — honest failure, yo3i owns the full fallback contract.
- Out of scope: TIA-ADAPT-018 spec drift (spec says ns-level ids + suite clojure.test; impl always var-level + unit) → follow-up ticket; babashka/lein/kaocha arms; non-positional custom runner contracts.

TESTS (RED first)
1. adapter_test.rs discover_strips_reader_metadata_from_deftest_names — fixture with ^:acceptance deftest + plain deftest → exact clean node_ids.
2. main.rs run_args_main_opts_runner_uses_positional_ns_var — MainOpts config → [clojure, -M:test, ns/var].
3. main.rs run_args_default_emits_inline_script_no_cognitect_flag — Default config → no -n, has -e + require script.
4. project.rs: main_opts alias detected → MainOpts; :test alias without :main-opts stays Default (has_test_alias=true); :main-opts outside :test alias not detected.
5. Existing: Cognitect -n shape test unchanged (arm untouched); babashka unchanged; adapter-level run-args shape-agnostic.

NARROW: cargo test -p adapter-clojure. FULL: just test + just lint (clippy workspace).
FILES: adapter-clojure/queries/discover.scm; adapter-clojure/src/project.rs; adapter-clojure/src/main.rs.
