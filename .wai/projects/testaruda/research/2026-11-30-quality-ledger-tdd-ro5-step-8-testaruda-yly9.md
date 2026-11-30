---
tags: [pipeline-run:tdd-ro5-2026-11-30-testaruda-yly9-clojure-adapter-selection-contract, pipeline-step:quality-ledger]
---

QUALITY LEDGER (tdd-ro5 step 8, testaruda-yly9):

GATES:
- RED (6 tests, exact expected failures) → GREEN (63 bin + 9 adapter_test + 5 queries + 9 static_deps, all green) → REFACTOR (reuse find_edn_vector_start; green re-verified) → RO5U fixes (doc + presence-only helper; green re-verified). commands: cargo test -p adapter-clojure, cargo fmt, cargo clippy -p adapter-clojure.
- FULL: just test (testaruda exec loop) exit 0, 347+17+6+8 results ingested. just lint (workspace clippy) green — only pre-existing unused-dep manifest warnings (serde in adapter-clojure, anyhow in testaruda), both predate this change.

RO5U STATUS: 1 high + 1 medium FIXED this run; 3 low documented-no-fix (escaped-quote heuristic convention, first-:test-map-wins false-negative honesty, pre-existing TIA-ADAPT-018 spec drift → follow-up ticket).

RISKS:
- Default runner without :test alias may fail at require time (test dirs off :paths classpath) — honest failure, yo3i owns the full-suite fallback contract.
- MainOpts positional mode assumes the custom runner accepts ns/var positionals (bogart's contract); other custom runner contracts remain unhandled (documented limitation).
- Pre-existing dogfood noise in just test (titi adapter spawn warnings, 5 unmatched store test ids, rust-adapter stale-prune UNIQUE warning) — unrelated to this diff, tracked in existing tickets.

NEXT: commit (feature branch fix/clojure-selection-contract), PR, file follow-up ticket for TIA-ADAPT-018 spec drift.
