> *"Se me acaba el argumento y la metodología*
> *Cada vez que se aparece frente a mí tu anatomía*
> *Porque este amor ya no entiende de consejos, ni razones*
> *Se alimenta de pretextos y le faltan pantalones"*
> — Shakira

# testaruda

> **Why:** **testaruda** will enable **agents and human developers of charly-vibes repositories** to **run only the tests a code change can affect, with zero broken tests slipping through unselected** by **shrinking the executed test set by ≥90% on a warm store (full run history) across all five language adapters (rust, python, julia, clojure, typescript)** within **2–3 `testaruda exec` calibration cycles after a cold `testaruda init`**, as measured by **selected/total discovered tests per warm change with `testaruda calibrate` reporting recall = 1.0**, compared to **the full-suite baseline of running every discovered test on every change (`just test-full`)**.
>
> **Kill criteria:** if by **2027-06-01** warm-store selection across the dogfood matrix (dont, genesis, espectacular, vampiro) does not sustain the ≥90% reduction, or any regression-causing change completes with an empty selection (`testaruda calibrate` recall < 1.0), the value proposition is falsified and **charly** (project owner) must re-scope testaruda to a conservative run-everything gate or archive the tool.
>
> **Status:** [beta](docs/src/status.md) · select/doctor/explain shipped, five adapters · [Motivation & design](docs/src/index.md) · [charly-vibes Tool Ecosystem](https://charly-vibes.github.io/dulce-de-leche/ecosystem-map.html)
[![tracked with wai](https://img.shields.io/badge/tracked%20with-wai-blue)](https://github.com/charly-vibes/wai)

**testaruda** is a language-agnostic test selection engine. Given a code change,
it computes the set of tests that must run — modeled as the transpose of a
provenance-semiring dependency relation, evaluated incrementally, under a
recall-first soundness invariant.

## Installation

### Binary (curl)

```bash
V=$(basename "$(curl -fsSLI -o /dev/null -w '%{url_effective}' \
  https://github.com/charly-vibes/testaruda/releases/latest)" | sed 's/^v//')
TGT="$(uname -s | tr '[:upper:]' '[:lower:]')_$(uname -m | sed 's/^x86_64$/amd64/; s/^aarch64$/arm64/')"
curl -fsSL "https://github.com/charly-vibes/testaruda/releases/download/v${V}/testaruda_${V}_${TGT}.tar.gz" | tar xz
chmod +x testaruda testaruda-adapter-rust testaruda-adapter-python testaruda-adapter-typescript testaruda-adapter-clojure && sudo mv testaruda testaruda-adapter-{rust,python,typescript,clojure} /usr/local/bin/
```

### Cargo

```bash
cargo install testaruda
```

### Homebrew (macOS & Linux)

```bash
brew tap charly-vibes/charly
brew install testaruda
```

### Scoop (Windows)

```powershell
scoop bucket add charly https://github.com/charly-vibes/scoop-charly.git
scoop install testaruda
```

### From source

```bash
git clone https://github.com/charly-vibes/testaruda
cd testaruda
cargo install --path .
# Installs testaruda, testaruda-adapter-rust, and testaruda-adapter-python
```

## Quick Start

```bash
# Install
cargo install testaruda

# Initialize the store and config
testaruda init

# Discover tests through the configured language adapters
testaruda discover

# Select tests affected by uncommitted changes
testaruda select
```

See [**Getting Started →**](docs/src/getting-started.md) for a full walkthrough
with all commands, or [**CLI Reference →**](docs/src/cli.md) for detailed
option descriptions.

## Hook integration

In `--safe` mode (the hook-recommended mode), `testaruda select` exits `0`
when the selection is empty — a passing scan: "nothing affected, nothing to
run". No tolerance adapter is needed:

```yaml
pre-push:
  commands:
    affected-tests:
      run: testaruda select --safe --base origin/main --head HEAD
```

Plain (non-`--safe`) `select` keeps the documented exit-code contract: it
exits `20` on an empty selection — a valid outcome ("safe to skip",
[TIA-CI-003](docs/src/specs/ci-integration.md)), not a failure. A hook stage
that runs plain `select` must tolerate that code, or every docs-only or
config-only push red-lights:

```yaml
pre-push:
  commands:
    affected-tests:
      run: testaruda select --base origin/main --head HEAD || test $? -eq 20
```

The adapter turns `20` into a pass and leaves every other non-zero exit
failing the stage — `1` is a hard error. `testaruda` prints this hint on
stderr whenever it exits with `20`. Exit `21` ("no tests in inventory") is
different: it means the project has no known tests at all, so the tolerance
must NOT be extended to it — a test-less project silently passing is never
safe to skip. Runner recipes in the family apply the
same tolerance to `testaruda exec`: exit `0`, `10` (run everything) and `20`
(nothing to run) are green, `1` is not.

## Architecture

testaruda uses a three-layer architecture:

1. **Core engine**: Ascent-embedded Datalog selection query with provenance-semiring
   support for Boolean selection, Viterbi confidence scoring, and Tropical distance
2. **Store**: SQLite-backed persistence for the dependency graph
3. **Adapters**: Language-specific binaries that communicate via JSON over stdin/stdout

## Adapters

testaruda discovers tests by spawning language-specific adapter processes:

| Adapter | Language | Discovery Method |
|---------|----------|-----------------|
| `testaruda-adapter-rust` | Rust | Scans `#[test]` and `#[tokio::test]` attributes |
| `testaruda-adapter-python` | Python | Scans `test_*.py` / `*_test.py` files |
| `testaruda-adapter-julia` | Julia | Uses Testimonial.jl to discover `@testitem` tests |
| `testaruda-adapter-clojure` | Clojure | Scans `deftest` and `deftest-` forms via tree-sitter |
| `testaruda-adapter-typescript` | TypeScript | Scans `vitest.config.*` or `jest.config.*` for test files |

The Rust, Python, TypeScript, and Clojure adapters ship with testaruda. The Julia adapter is installed
through Testimonial.jl. See [Getting Started](docs/src/getting-started.md) for setup
and [Configuration](docs/src/configuration.md) for adapter registration.

### TypeScript

The TypeScript adapter (`testaruda-adapter-typescript`) discovers tests by detecting vitest
or jest configuration files and scanning for test file patterns. A declared
`bun test` script in `package.json` (or a `bun.lockb`/`bun.lock` lockfile,
when no runner config or devDependency wins) selects `bun test` as the runner.

**Prerequisites:**
- `npx vitest`, `npx jest`, or `bun test` available (the adapter delegates to the runner)
- The adapter is built automatically with `cargo build`

**Configuration in `testaruda.toml`:**
```toml
[adapters.extensions]
".ts" = "testaruda-adapter-typescript"
".tsx" = "testaruda-adapter-typescript"
".mts" = "testaruda-adapter-typescript"
".cts" = "testaruda-adapter-typescript"
```

**Detecting TypeScript projects:**
testaruda auto-detects TypeScript projects by looking for `vitest.config.ts`,
`vitest.config.js`, `jest.config.ts`, or `jest.config.js` at the project root,
or a `package.json` with `vitest` or `jest` in `devDependencies`.

> **Note:** Monorepo projects may have vitest/jest configs in subpackages.
> Use the `--test-dir` flag with `stress-test.sh` to target a specific subpackage.

### Clojure

The Clojure adapter (`testaruda-adapter-clojure`) discovers tests by parsing `.clj`,
`.cljs`, and `.cljc` files with tree-sitter and running a query for `deftest`/
`deftest-` forms. It supports both deps.edn (Cognitect) and project.clj (Leiningen)
project configurations.

**Prerequisites:**
- Clojure CLI tools (`clj`) or Leiningen (`lein`) on PATH
- The adapter is built automatically with `cargo build`

**Configuration in `testaruda.toml`:**
```toml
[adapters.extensions]
".clj" = "testaruda-adapter-clojure"
".cljs" = "testaruda-adapter-clojure"
".cljc" = "testaruda-adapter-clojure"
```

**Detecting Clojure projects:**
testaruda auto-detects Clojure projects by looking for `deps.edn` or
`project.clj` in the project root.

## Contract bundle

Every release ships `testaruda-<version>-contract-bundle.tar.gz` — the
extracted structural contract (`contract.json`) plus a digest-bound
`manifest.toml`, consumed by the wild contract checker. The manifest is the
trust-chain head: verify the bundle before use with

```sh
tar xzf testaruda-<version>-contract-bundle.tar.gz
test "sha256:$(sha256sum contract.json | cut -d' ' -f1)" = \
  "$(grep contract_sha256 manifest.toml | cut -d'"' -f2)" && echo verified
```

A `contract_sha256` mismatch means the bundle was tampered with or corrupted —
refuse it (diagnostic `bundle-digest-mismatch` at the consumer side).

## Requirements

See `docs/src/tia-srs-ears.md` for the full Software Requirements Specification
(EARS notation, draft v0.3). The SRS describes normative target behavior; use
the user guides and generated CLI reference for the currently available surface.

Contributor setup and quality checks are documented in
[Contributing](docs/src/contributing.md).

## License

Apache 2.0

## Documentation provenance

Rendered docs are generated artifacts; the repository sources are
authoritative — edit the repo sources, not the rendered output.
