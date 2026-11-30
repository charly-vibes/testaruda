---
tags: [pipeline-run:tdd-ro5-2026-11-30-testaruda-yly9-clojure-adapter-selection-contract, pipeline-step:fix-review]
---

RO5U-FIXES: (1) HIGH — TestRunner::Default doc updated to describe the inline-script fallback (no clojure -M:test implication). (2) MEDIUM — find_test_alias_main_opts (Option<Vec<String>>) replaced by test_alias_has_main_opts -> bool; doc states presence-only rationale (alias merges runner main at run time; adapter never replays args); scan_edn_strings call dropped, find_edn_vector_start probe kept as the vector-presence check. No behavior change → no new tests (both are doc/internals). cargo fmt; cargo test -p adapter-clojure 63+9+5+9 green; clippy: only the pre-existing unused-dep serde manifest warning.
