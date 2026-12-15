---
tags: [pipeline-run:tdd-ro5-2026-11-30-testaruda-yly9-clojure-adapter-selection-contract, pipeline-step:orient]
---

ORIENT: testaruda-yly9 — adapter-clojure selection contract broken (bogart pilot). Two live failures: (1) discover mangles metadata deftests — reader metadata ^:acceptance leaks into node_id plus spurious (Test) suffix; (2) run-args emits cognitect -n flag, drops var-level selection, no per-project runner override for custom :main-opts. Ticket body is authoritative (filed 2026-11-30 from live evidence session). No turu handoff for yly9. Related closed tickets: ymzg (julia run-args), oeft (run-args failure handling); mirror bug qybw (typescript id mangling, open). Code surface: adapter-clojure/src/main.rs (cmd_discover, build_run_args_response), src/project.rs (TestRunner detection). Claimed ticket, on tdd-ro5 pipeline.
