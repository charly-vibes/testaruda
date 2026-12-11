# Project status brief

## Purpose / current state

none

## Focus

none

## In flight

- testaruda-2t3n — docs: apply README front-door standard v0.4 (§5.1) (status: open; priority: 1; age: 25d)
- testaruda-a7ug — epic: EGRP Phase-3 pilot product repo — e2e tier + scheduled mutation CI (status: open; priority: 1; age: 0d)
- testaruda-a7ug.1 — adopt `just e2e` slice 1: fresh-clone + random-order suite probes (EGRP G12 pilot) (status: blocked; priority: 1; age: 0d)
- testaruda-a7ug.3 — adopt `just e2e` slice 2: CLI surface contract + large-repo scale probe (EGRP G11/G12 pilot) (status: blocked; priority: 1; age: 0d; blocked by: testaruda-a7ug.1)
- testaruda-fh8s — P1: Upgrade value proposition to falsifiable VP in README, AGENTS.md, openspec (status: in_progress; priority: 1; age: 14d)
- testaruda-g45m — Implement Hegel property tests (status: open; priority: 1; age: 25d; blocked by: testaruda-lsz1)
- testaruda-jink — Adopt kaya: research record as the single source of truth (status: open; priority: 1; age: 16d)
- testaruda-jink.1 — Bootstrap kaya record: inventory, seed, capture recipe, kaya check green locally (status: open; priority: 1; age: 16d)
- testaruda-jink.5 — kaya record gates: hooks, CI parity, record-lag (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.1)
- testaruda-jink.6 — kaya publication: generated dossier in docs + link check (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.5)
- testaruda-jink.7 — kaya SSOT cutover: versions.ddl.toml pin + duplicate-doc retirement (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.6)
- testaruda-lsz1 — Research: Hegel property-based testing plan (antithesis-research) (status: open; priority: 1; age: 25d)
- testaruda-13kc — Reconcile TIA-ADAPT-018 spec drift: clojure node ids/suite kind (status: open; priority: 2; age: 11d)
- testaruda-47ws — Docs workflow fails on tag pushes: github-pages environment protection rejects tag-triggered deploys (status: open; priority: 2; age: 58d)
- testaruda-55zy — Adapter crate versions don't ride workspace releases — drift checks blind to adapter fixes (status: open; priority: 2; age: 11d)
(11 more omitted)

## Blocked / waiting

- testaruda-a7ug.3 — adopt `just e2e` slice 2: CLI surface contract + large-repo scale probe (EGRP G11/G12 pilot) (status: blocked; priority: 1; age: 0d; blocked by: testaruda-a7ug.1)
- testaruda-g45m — Implement Hegel property tests (status: open; priority: 1; age: 25d; blocked by: testaruda-lsz1)
- testaruda-jink.5 — kaya record gates: hooks, CI parity, record-lag (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.1)
- testaruda-jink.6 — kaya publication: generated dossier in docs + link check (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.5)
- testaruda-jink.7 — kaya SSOT cutover: versions.ddl.toml pin + duplicate-doc retirement (status: open; priority: 1; age: 16d; blocked by: testaruda-jink.6)
(1 more omitted)

## Next / ready

- testaruda-2t3n — docs: apply README front-door standard v0.4 (§5.1) (status: open; priority: 1; age: 25d)
- testaruda-a7ug — epic: EGRP Phase-3 pilot product repo — e2e tier + scheduled mutation CI (status: open; priority: 1; age: 0d)
- testaruda-jink — Adopt kaya: research record as the single source of truth (status: open; priority: 1; age: 16d)
- testaruda-jink.1 — Bootstrap kaya record: inventory, seed, capture recipe, kaya check green locally (status: open; priority: 1; age: 16d)
- testaruda-lsz1 — Research: Hegel property-based testing plan (antithesis-research) (status: open; priority: 1; age: 25d)
(13 more omitted)

## Parked

none

### Needs re-triage

none

## Recent

- c50825db77efc17ed134e0d9ea47953b82c07ebb beads: apply issue-review fixes to EGRP tickets (splits ≤120m, deps, red gates, files, base_commit, x-repo blocks) (2026-12-11T14:47:46Z)
- 3b27502f929814e8022cd6f85c9b84c3908ccd53 beads: file EGRP v0.3 implementation tickets (epic + children, phase-ordered) (2026-12-11T14:34:37Z)
- 95da93357e2a56423374eca64520b004cb8322a9 test: envelope_version assertion follows genesis-la4 caller-supplied contract (2026-12-03T21:49:05Z)
- 540f54c32d7aa65bbd9f3aa842c63c0188ea8ecb deps: genesis-vibes 0.17 — envelope cli_version param, ErrorRecord.message, NotApplicable (2026-12-03T21:43:22Z)
- d953f2b82b3c2d67dd8ea117731a5259ef05fadc test: genesis compatibility fixture covers git module + 0.13 API pins (dvf, tpf 3.1) (2026-12-03T19:23:09Z)
(195 more omitted)

## Health + confidence

Health: **amber** — basis: signals — owner: none — reason: orphan_commits: 27 commits in the 14-day window link no tracker id or open work-item path: 03a3eedf9d8df9e80edd19aac4c0ea8793269bf0 (Merge pull request #101 from charly-vibes/fix/clojure-selection-contract); 0b683dd45d19572ce6afe451a4b853b8ee8f4789 (test: pin runner-precedence contracts; fix vacuous tests-pass oracle); 1857cc50c051ab411886255d4a59674b08ea0565 (chore(whisper,wai): repo env fact + session-end handoff (close ritual)); 21df5ef892166e7e06a57cfe33d3a3b59a3abb83 (chore(beads): close kx1t/7rz7/ysvm/7r9l + srqu; export); 3b27502f929814e8022cd6f85c9b84c3908ccd53 (beads: file EGRP v0.3 implementation tickets (epic + children, phase-ordered)); 4cb44e604c3b6bd9543c90d1003c2627523a5868 (fix(adapter-typescript): bun partial selection over-approximates to whole files (rule-of-5 CORR-001)); 540f54c32d7aa65bbd9f3aa842c63c0188ea8ecb (deps: genesis-vibes 0.17 — envelope cli_version param, ErrorRecord.message, NotApplicable); 594bd4cb172ff96374c041fabff6dc2323f15c80 (chore(beads): close pevk + ymzg (fixed in Testimonial.jl); export); 6a62984529b3e809471a0d7bffb453517c372580 (Merge pull request #95 from charly-vibes/fix/safe-empty-selection-exit); 74c604001965206afa5b7c97a8a02d583f5c9703 (fix(adapter-clojure): strip reader metadata from deftest ids; drive custom :main-opts runners positionally); 79d321fad68c258a745c046e6403b30cec9292e3 (chore(beads): close yly9 — fixed in PR #101 (metadata-stripped deftest ids, positional MainOpts selection, non-cognitect Default fallback)); 9348f2d4838e28780aafcf6c70fcb696accee9af (Merge pull request #102 from charly-vibes/chore/release-0.5.11); 95da93357e2a56423374eca64520b004cb8322a9 (test: envelope_version assertion follows genesis-la4 caller-supplied contract); 9a826fb686455979224aae7a68aab7594bcf5890 (chore(wai): tdd-ro5 run complete — handoff, ship-close evidence, run status); b0a41f7fef40057f68e02a4ad6199725d819da8e (Merge pull request #96 from charly-vibes/chore/release-0.5.10); b57754e200f510a939025965eb20ed93296c6520 (chore: release 0.5.10); b84c8c5647eee062885102b7d4d04ee4c1de23b9 (Merge pull request #97 from charly-vibes/fix/open-bugs-wave); c1205e2a9cb0cac62a152e6c150b37347de16545 (chore(beads): export — yly9 claimed in_progress, file 13kc (TIA-ADAPT-018 spec drift follow-up)); c3b4248098686675bf8cb8087711104a8053e94b (Merge pull request #103 from charly-vibes/chore/bd-close-qybw); c50825db77efc17ed134e0d9ea47953b82c07ebb (beads: apply issue-review fixes to EGRP tickets (splits ≤120m, deps, red gates, files, base_commit, x-repo blocks)); d953f2b82b3c2d67dd8ea117731a5259ef05fadc (test: genesis compatibility fixture covers git module + 0.13 API pins (dvf, tpf 3.1)); e0912d6355ef3d62a77f26140b1d908fc7ac8ba9 (chore: release 0.5.11); e26dad59b202f962828fa95d6e0cc43f599ebb55 (Merge pull request #100 from charly-vibes/fix/ruleof5-review-followups); ec53c45819b7cdbc6351c0ad89c728d5acbdc792 (fix(wai): release-docs-fresh oracle matches repo changelog heading convention); ef42f57f401585820fd19d08ae1e6d902ae6f535 (refactor: address rule-of-5 review followups); f481516532542f65583cdc416732a244a33fac18 (chore(beads): close ckon/i5oe as shipped in v0.5.10; export); feef7a449963fd4f2b35552ff09ba0af0dce933b (chore(beads): export tracker state (tracked-export invariant))
- signal: orphan commits — 27 commits in the 14-day window link no tracker id or open work-item path: 03a3eedf9d8df9e80edd19aac4c0ea8793269bf0 (Merge pull request #101 from charly-vibes/fix/clojure-selection-contract); 0b683dd45d19572ce6afe451a4b853b8ee8f4789 (test: pin runner-precedence contracts; fix vacuous tests-pass oracle); 1857cc50c051ab411886255d4a59674b08ea0565 (chore(whisper,wai): repo env fact + session-end handoff (close ritual)); 21df5ef892166e7e06a57cfe33d3a3b59a3abb83 (chore(beads): close kx1t/7rz7/ysvm/7r9l + srqu; export); 3b27502f929814e8022cd6f85c9b84c3908ccd53 (beads: file EGRP v0.3 implementation tickets (epic + children, phase-ordered)); 4cb44e604c3b6bd9543c90d1003c2627523a5868 (fix(adapter-typescript): bun partial selection over-approximates to whole files (rule-of-5 CORR-001)); 540f54c32d7aa65bbd9f3aa842c63c0188ea8ecb (deps: genesis-vibes 0.17 — envelope cli_version param, ErrorRecord.message, NotApplicable); 594bd4cb172ff96374c041fabff6dc2323f15c80 (chore(beads): close pevk + ymzg (fixed in Testimonial.jl); export); 6a62984529b3e809471a0d7bffb453517c372580 (Merge pull request #95 from charly-vibes/fix/safe-empty-selection-exit); 74c604001965206afa5b7c97a8a02d583f5c9703 (fix(adapter-clojure): strip reader metadata from deftest ids; drive custom :main-opts runners positionally); 79d321fad68c258a745c046e6403b30cec9292e3 (chore(beads): close yly9 — fixed in PR #101 (metadata-stripped deftest ids, positional MainOpts selection, non-cognitect Default fallback)); 9348f2d4838e28780aafcf6c70fcb696accee9af (Merge pull request #102 from charly-vibes/chore/release-0.5.11); 95da93357e2a56423374eca64520b004cb8322a9 (test: envelope_version assertion follows genesis-la4 caller-supplied contract); 9a826fb686455979224aae7a68aab7594bcf5890 (chore(wai): tdd-ro5 run complete — handoff, ship-close evidence, run status); b0a41f7fef40057f68e02a4ad6199725d819da8e (Merge pull request #96 from charly-vibes/chore/release-0.5.10); b57754e200f510a939025965eb20ed93296c6520 (chore: release 0.5.10); b84c8c5647eee062885102b7d4d04ee4c1de23b9 (Merge pull request #97 from charly-vibes/fix/open-bugs-wave); c1205e2a9cb0cac62a152e6c150b37347de16545 (chore(beads): export — yly9 claimed in_progress, file 13kc (TIA-ADAPT-018 spec drift follow-up)); c3b4248098686675bf8cb8087711104a8053e94b (Merge pull request #103 from charly-vibes/chore/bd-close-qybw); c50825db77efc17ed134e0d9ea47953b82c07ebb (beads: apply issue-review fixes to EGRP tickets (splits ≤120m, deps, red gates, files, base_commit, x-repo blocks)); d953f2b82b3c2d67dd8ea117731a5259ef05fadc (test: genesis compatibility fixture covers git module + 0.13 API pins (dvf, tpf 3.1)); e0912d6355ef3d62a77f26140b1d908fc7ac8ba9 (chore: release 0.5.11); e26dad59b202f962828fa95d6e0cc43f599ebb55 (Merge pull request #100 from charly-vibes/fix/ruleof5-review-followups); ec53c45819b7cdbc6351c0ad89c728d5acbdc792 (fix(wai): release-docs-fresh oracle matches repo changelog heading convention); ef42f57f401585820fd19d08ae1e6d902ae6f535 (refactor: address rule-of-5 review followups); f481516532542f65583cdc416732a244a33fac18 (chore(beads): close ckon/i5oe as shipped in v0.5.10; export); feef7a449963fd4f2b35552ff09ba0af0dce933b (chore(beads): export tracker state (tracked-export invariant))

## Sources & freshness

| source | status | observed_at | staleness | detail |
| --- | --- | --- | --- | --- |
| beads | present | 2026-12-11T16:03:13Z | fresh | none |
| git | present | 2026-12-11T14:47:46Z | fresh | none |
| openspec | present | 2026-08-05T20:16:41Z | stale | none |
| whisper | present | 2026-10-14T22:44:23Z | stale | none |
| curation | present | 2026-11-18T21:12:08Z | stale | none |

Curation: updated_at 2026-11-18T21:12:08Z; confirmed_at none.

Freshness: generated_at 2026-12-11T16:04:22Z; per-source observed_at and staleness are listed above.
