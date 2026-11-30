---
tags: [pipeline-run:tdd-ro5-2026-11-30-testaruda-yly9-clojure-adapter-selection-contract, pipeline-step:ship-close]
---

RO5U-FIXES-R2: (MED-2) kaocha+cognitect detection fixtures extended with the :main-opts real aliases carry — pins dep-check-over-MainOpts precedence; both green. (MED-1) tests-pass oracle was VACUOUS — with pipefail, 'if cargo | grep' returns cargo's non-zero exit even on grep match, failure branch unreachable (never failed on real failures OR compile errors; r1 review caught only the compile gap). Rewritten with explicit exit-code capture + 'test result: ok' requirement; green path exit 0, failure branch negative-tested (exit 1). Commit 0b683dd, all 8 gates green.
