# Spike: Rust adapter recall gap — which test kinds get no dependency links

Ticket: testaruda-pybm (P2, analysis only — no behaviour change).
Measured: 2026-12-27, installed binaries (`testaruda-adapter-rust`, the
version shipping the closed inline-self-edge fix testaruda-khn7), against
whisper plus five sibling Rust repositories. Read-only method: the adapter
was spawned with the repo as cwd and driven over the stdin/stdout protocol
(`discover`, then `static-deps` with every `.rs` file the engine's walk
would feed it). No store was created and no file was modified in any
measured repo.

## Headline

**The "unlinked tests" class the ticket names is already closed by
testaruda-khn7.** Across all six repos, **0 of 3,198 discovered tests lack
dependency links** — every discovered test gets a self-edge to its own file
(khn7), plus import-resolved cross-file edges. The measured recall gap has
moved one step upstream: **tests the adapter never discovers at all.**

On whisper that is **34 of 195 test functions = 17.4%** — the "~17% of its
tests" the ticket cites. The ticket's "160 of 10,526 without links" was the
pre-khn7 audit window; replayed live, the unlinked count is 0 and the
equivalent recall loss is in discovery.

## Per-repo, per-category counts

| repo | discovered | `#[test]`/`#[tokio::test]` fns on disk | never discovered | unlinked (in store) | unresolved files |
|---|---:|---:|---:|---:|---:|
| whisper | 161 | 195 | 34 | 0 | 26 |
| bajan | 471 | 477 | 6 | 0 | 15 |
| kaya | 534 | 534 | 0 | 0 | 46 |
| podrás | 316 | 316 | 0 | 0 | 52 |
| tambor | 389 | 389 | 0 | 0 | 0 |
| wai | 1,327 | 1,371 | 44 | 0 | 91 |
| **total** | **3,198** | **3,282** | **84 (2.6%)** | **0** | **230** |

### By category (ticket taxonomy)

1. **Inline `#[cfg(test)] mod tests`** — fully discovered; khn7 self-edges
   link every one. whisper's 161 discovered tests are 25/53 files, the
   majority inline mods. **No gap.**
2. **`tests/` integration targets** — fully discovered (whisper: 11 files
   under `tests/`, e.g. `tests/cli/zone.rs`); linked via the khn7 self-edge
   plus `use <crate>::` resolution to `lib.rs`. **No gap.**
3. **Non-bare test fn declarations — THE gap.** 84 test functions across
   three repos are never discovered because `discover_all_tests` requires
   the word `fn` on the line immediately after the `#[test]` attribute:
   - whisper 34/34: **`pub(crate) fn`** test fns (integration-style helpers
     called from `tests/` targets);
   - wai 44/44: **stacked attributes** (`#[test]` followed by
     `#[should_panic]` / `#[ignore]` / `#[cfg(...)]` before `fn`);
   - bajan 6/6: stacked attributes.
   Undiscovered tests are invisible twice over: selection can never pick
   them, and exec grouping runs them only as part of a full-suite fallback.
4. **Doctests** — not discoverable at all (cargo compiles doc-comment code
   fences as separate tests; the adapter has no notion of them). Measured
   impact in this ecosystem: whisper 0, bajan 0, kaya 0, podrás 0, tambor 0,
   wai 1 rust fence. **Structural, currently negligible.**
5. **Macro-generated tests** — none present in any measured repo (no
   `rstest`, `test_case`, `proptest`, `quickcheck`, `criterion`). The
   discovery rule would also miss these unless the final attribute is
   exactly `#[test]`/`#[tokio::test]` — latent, not active.
6. **Generated code** — no effect: `target/`, hidden dirs and
   `.flatpak-builder/` are pruned from the walk; no generated `.rs` was
   found outside those.

### Secondary signal: unresolved files

230 files across the six repos have no test link at all (26 in whisper —
`src/lib.rs`, `src/recall.rs`, `src/doctor/*`, …). These are the files for
which selection degenerates to the component full-run fallback. That is the
recall-safe, zero-precision bucket the file→file edge work
(testaruda-kqf2, this wave) shrinks: `use crate::…`/`mod` resolution now
records `a.rs → b.rs` links and selection walks the transitive closure.
The remainder is dynamic (feature-gated, macro-routed) and is exactly what
runtime coverage edges are specified for — no new work needed.

## Root cause (undiscovered tests)

`discover_all_tests` (adapter-rust) scans for a line that is exactly
`#[test]` or starts with `#[tokio::test]` and reads **only the next line**
for `fn <name>(`. Any intervening token stops the match:

- visibility: `pub fn`, `pub(crate) fn` (whisper's house style for
  tests-shared-with-`tests/` targets);
- stacked attributes: `#[should_panic]`, `#[ignore]`, `#[cfg(...)]`
  (wai, bajan);
- anything else between attribute and `fn`.

Comparison with testaruda-khn7: khn7 fixed linking for tests that *are*
discovered (a file carrying test items depends on itself, regardless of
package root). It intentionally did not touch discovery, which is where the
remaining 2.6% (whisper: 17.4%) lives.

## Recommendation

| item | verdict | effort | note |
|---|---|---|---|
| Discovery: accept visibility + stacked attributes between `#[test]` and `fn` | **FIX — file a ticket** | ~1–2 h, low risk | bounded forward scan from the attribute: skip `#[…]`, `pub…`, `async`, `unsafe`, `const`, blank lines; stop at the first `fn name(` or any other token. node_id format unchanged; stale-item pruning (y3iv) replaces the store set on the next discover. Directly recovers whisper's 17% and wai's 44. |
| Doctests | **WONTFIX (for now)** | ~1–2 days if ever | 0–1 occurrences across all measured repos. Would need fence extraction plus a separate identity space (`file::doctest(name)`); revisit only if doc-test density grows. |
| Macro-generated tests | **WONTFIX** | — | none in the ecosystem. Case-expanding `rstest` is rustc's job; revisit on first sighting (the discovery scan fix keeps the door open). |
| Generated code | **WONTFIX** | — | already pruned by the walk. |
| Unresolved-file bucket | covered by testaruda-kqf2 (this wave) + runtime edges (specified) | — | no new ticket. |

Regression guard for the proposed discovery fix: add a fixture file with
`#[test]` + `#[should_panic]` + `pub(crate) fn` variants and assert all are
discovered and self-edged.
