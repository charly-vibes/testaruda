# Project status brief

## Purpose / current state

none

## Focus

none

## In flight

- testaruda-2t3n — docs: apply README front-door standard v0.4 (§5.1) (status: open; priority: 1; age: 29d)
- testaruda-a7ug — epic: EGRP Phase-3 pilot product repo — e2e tier + scheduled mutation CI (status: open; priority: 1; age: 4d)
- testaruda-a7ug.1 — adopt `just e2e` slice 1: fresh-clone + random-order suite probes (EGRP G12 pilot) (status: blocked; priority: 1; age: 4d)
- testaruda-a7ug.3 — adopt `just e2e` slice 2: CLI surface contract + large-repo scale probe (EGRP G11/G12 pilot) (status: blocked; priority: 1; age: 4d; blocked by: testaruda-a7ug.1)
- testaruda-fh8s — P1: Upgrade value proposition to falsifiable VP in README, AGENTS.md, openspec (status: in_progress; priority: 1; age: 18d)
- testaruda-g45m — Implement Hegel property tests (status: open; priority: 1; age: 29d; blocked by: testaruda-lsz1)
- testaruda-jink — Adopt kaya: research record as the single source of truth (status: open; priority: 1; age: 20d)
- testaruda-jink.1 — Bootstrap kaya record: inventory, seed, capture recipe, kaya check green locally (status: open; priority: 1; age: 20d)
- testaruda-jink.5 — kaya record gates: hooks, CI parity, record-lag (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.1)
- testaruda-jink.6 — kaya publication: generated dossier in docs + link check (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.5)
- testaruda-jink.7 — kaya SSOT cutover: versions.ddl.toml pin + duplicate-doc retirement (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.6)
- testaruda-lsz1 — Research: Hegel property-based testing plan (antithesis-research) (status: open; priority: 1; age: 29d)
- testaruda-13kc — Reconcile TIA-ADAPT-018 spec drift: clojure node ids/suite kind (status: open; priority: 2; age: 15d)
- testaruda-47ws — Docs workflow fails on tag pushes: github-pages environment protection rejects tag-triggered deploys (status: open; priority: 2; age: 62d)
- testaruda-55zy — Adapter crate versions don't ride workspace releases — drift checks blind to adapter fixes (status: open; priority: 2; age: 15d)
(12 more omitted)

## Blocked / waiting

- testaruda-a7ug.3 — adopt `just e2e` slice 2: CLI surface contract + large-repo scale probe (EGRP G11/G12 pilot) (status: blocked; priority: 1; age: 4d; blocked by: testaruda-a7ug.1)
- testaruda-g45m — Implement Hegel property tests (status: open; priority: 1; age: 29d; blocked by: testaruda-lsz1)
- testaruda-jink.5 — kaya record gates: hooks, CI parity, record-lag (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.1)
- testaruda-jink.6 — kaya publication: generated dossier in docs + link check (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.5)
- testaruda-jink.7 — kaya SSOT cutover: versions.ddl.toml pin + duplicate-doc retirement (status: open; priority: 1; age: 20d; blocked by: testaruda-jink.6)
(1 more omitted)

## Next / ready

- testaruda-2t3n — docs: apply README front-door standard v0.4 (§5.1) (status: open; priority: 1; age: 29d)
- testaruda-a7ug — epic: EGRP Phase-3 pilot product repo — e2e tier + scheduled mutation CI (status: open; priority: 1; age: 4d)
- testaruda-jink — Adopt kaya: research record as the single source of truth (status: open; priority: 1; age: 20d)
- testaruda-jink.1 — Bootstrap kaya record: inventory, seed, capture recipe, kaya check green locally (status: open; priority: 1; age: 20d)
- testaruda-lsz1 — Research: Hegel property-based testing plan (antithesis-research) (status: open; priority: 1; age: 29d)
(14 more omitted)

## Parked

none

### Needs re-triage

none

## Recent

- 3e762323e9b4130f6545b33bddf407f94c7f0d06 Merge pull request #108 from charly-vibes/feat/ddl-5f0m-env-rollout (2026-12-15T15:42:07Z)
- 13fdf81b82164d030c5d8974b534b2f246451788 chore: coordinated bump to ddl 0.14.3 (bind_npm_bin wrapper-context fix) (2026-12-15T15:23:43Z)
- ec5f3bf37f8a6ce507a047a61316d19e1f3f6125 Revert "fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug" (2026-12-15T14:42:50Z)
- e91c43e82eef1a76fc3c3b958823e81bedb1cd66 fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug (2026-12-15T14:42:32Z)
- 2adf04e21a8968ee0fbe60d4e05d85b0052da0f0 fix(ci): drop rust-cache's stale cargo ddl so the pinned bootstrap wins (2026-12-15T14:37:24Z)
(195 more omitted)

## Health + confidence

Health: **amber** — basis: signals — owner: none — reason: orphan_commits: 13 commits in the 14-day window link no tracker id or open work-item path: 13fdf81b82164d030c5d8974b534b2f246451788 (chore: coordinated bump to ddl 0.14.3 (bind_npm_bin wrapper-context fix)); 2adf04e21a8968ee0fbe60d4e05d85b0052da0f0 (fix(ci): drop rust-cache's stale cargo ddl so the pinned bootstrap wins); 3b27502f929814e8022cd6f85c9b84c3908ccd53 (beads: file EGRP v0.3 implementation tickets (epic + children, phase-ordered)); 3e762323e9b4130f6545b33bddf407f94c7f0d06 (Merge pull request #108 from charly-vibes/feat/ddl-5f0m-env-rollout); 540f54c32d7aa65bbd9f3aa842c63c0188ea8ecb (deps: genesis-vibes 0.17 — envelope cli_version param, ErrorRecord.message, NotApplicable); 61a18bc44d1ffa1482278c8a902fd61855994981 (chore(gates): arm EGRP gates via ddl init --gates (DDL-c0a9.11)); 95da93357e2a56423374eca64520b004cb8322a9 (test: envelope_version assertion follows genesis-la4 caller-supplied contract); c50825db77efc17ed134e0d9ea47953b82c07ebb (beads: apply issue-review fixes to EGRP tickets (splits ≤120m, deps, red gates, files, base_commit, x-repo blocks)); d1f9ed7cd07583a68cdf9a15aa452097375910d0 (beads: EGRP tickets — files metadata as JSON lists, issue-review source prompt, release+reinstall ticket); d953f2b82b3c2d67dd8ea117731a5259ef05fadc (test: genesis compatibility fixture covers git module + 0.13 API pins (dvf, tpf 3.1)); e91c43e82eef1a76fc3c3b958823e81bedb1cd66 (fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug); ec5f3bf37f8a6ce507a047a61316d19e1f3f6125 (Revert "fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug"); f95297ead9be8b1bafe580de65a37955910b7e7a (chore: declare the tool environment and convert CI to the lock (DDL-5f0m))
- signal: orphan commits — 13 commits in the 14-day window link no tracker id or open work-item path: 13fdf81b82164d030c5d8974b534b2f246451788 (chore: coordinated bump to ddl 0.14.3 (bind_npm_bin wrapper-context fix)); 2adf04e21a8968ee0fbe60d4e05d85b0052da0f0 (fix(ci): drop rust-cache's stale cargo ddl so the pinned bootstrap wins); 3b27502f929814e8022cd6f85c9b84c3908ccd53 (beads: file EGRP v0.3 implementation tickets (epic + children, phase-ordered)); 3e762323e9b4130f6545b33bddf407f94c7f0d06 (Merge pull request #108 from charly-vibes/feat/ddl-5f0m-env-rollout); 540f54c32d7aa65bbd9f3aa842c63c0188ea8ecb (deps: genesis-vibes 0.17 — envelope cli_version param, ErrorRecord.message, NotApplicable); 61a18bc44d1ffa1482278c8a902fd61855994981 (chore(gates): arm EGRP gates via ddl init --gates (DDL-c0a9.11)); 95da93357e2a56423374eca64520b004cb8322a9 (test: envelope_version assertion follows genesis-la4 caller-supplied contract); c50825db77efc17ed134e0d9ea47953b82c07ebb (beads: apply issue-review fixes to EGRP tickets (splits ≤120m, deps, red gates, files, base_commit, x-repo blocks)); d1f9ed7cd07583a68cdf9a15aa452097375910d0 (beads: EGRP tickets — files metadata as JSON lists, issue-review source prompt, release+reinstall ticket); d953f2b82b3c2d67dd8ea117731a5259ef05fadc (test: genesis compatibility fixture covers git module + 0.13 API pins (dvf, tpf 3.1)); e91c43e82eef1a76fc3c3b958823e81bedb1cd66 (fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug); ec5f3bf37f8a6ce507a047a61316d19e1f3f6125 (Revert "fix(ci): rebind openspec's store bin past ddl 0.14.2 bind_npm_bin launcher bug"); f95297ead9be8b1bafe580de65a37955910b7e7a (chore: declare the tool environment and convert CI to the lock (DDL-5f0m))

## Sources & freshness

| source | status | observed_at | staleness | detail |
| --- | --- | --- | --- | --- |
| beads | present | 2026-12-14T15:46:13Z | fresh | none |
| git | present | 2026-12-15T15:42:07Z | fresh | none |
| openspec | present | 2026-08-05T20:17:50Z | stale | none |
| whisper | present | 2026-10-14T22:44:23Z | stale | none |
| curation | present | 2026-11-18T21:12:08Z | stale | none |

Curation: updated_at 2026-11-18T21:12:08Z; confirmed_at none.

Freshness: generated_at 2026-12-15T18:47:32Z; per-source observed_at and staleness are listed above.
