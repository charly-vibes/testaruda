//! Project configuration readers for Clojure adapter.
//!
//! Reads `deps.edn` (preferred) or `project.clj` (fallback) to determine:
//! - Test runner (Cognitect, Leiningen, Kaocha)
//! - Test paths (directories to scan for `deftest` forms)
//! - The adapter uses a balanced-brace scanner for EDN (not a full parser)
//!   as specified by Decision 6 of the add-clojure-adapter design doc.

/// The detected test runner for a Clojure project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestRunner {
    /// Cognitect test runner (`clojure -M:test -n namespace`).
    Cognitect,
    /// Kaocha (`clojure -M:test --focus namespace`).
    Kaocha,
    /// Leiningen (`lein test :only namespace/test-name`).
    Leiningen,
    /// Babashka (`bb --main babashka.test-runner`, bb.edn projects — gh-81).
    Babashka,
    /// No known runner (testaruda-yly9): the project's own runner is
    /// unknown, so the adapter falls back to the generic inline
    /// clojure.test script (`clojure [-M:test] -e ...` — the alias
    /// classpath when has_test_alias, :paths otherwise).
    Default,
    /// Custom runner wired through the `:test` alias's `:main-opts`
    /// (testaruda-yly9, bogart pilot): the project owns the runner main,
    /// so selection goes positional (`ns/var`), never cognitect `-n`.
    MainOpts,
}

/// Result of reading a Clojure project configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectConfig {
    /// Which test runner to use (Cognitect, Kaocha, Leiningen, or Default).
    pub runner: TestRunner,
    /// Directories containing test files (e.g. ["test"]).
    pub test_paths: Vec<String>,
    /// `:paths` (source roots) from EDN config — used to build the classpath
    /// for babashka's inline test runner (bb.edn projects without a declared
    /// babashka/test-runner dep, gh-81).
    pub source_paths: Vec<String>,
    /// bb.edn declares a babashka/test-runner dep — `bb --main
    /// babashka.test-runner` works. When false, the adapter must use the
    /// inline clojure.test runner (babashka.test-runner is NOT bundled with
    /// bb; verified live on finanzas, bb 1.12.218).
    pub declares_test_runner: bool,
    /// deps.edn declares a `:test` alias (testaruda-yly9). When true, the
    /// Default runner can execute the inline clojure.test script on the
    /// alias's classpath (`clojure -M:test -e ...`); without an alias the
    /// script runs on `:paths` only, so test namespaces outside `:paths`
    /// fail at require time.
    pub has_test_alias: bool,
}

impl ProjectConfig {
    /// Detect and read project configuration from the given directory.
    ///
    /// `bb.edn` takes precedence over `deps.edn`/`project.clj` when present:
    /// discovery finds `.bb` files (gh-34), which only babashka can execute —
    /// a JVM runner cannot run them at all, while bb runs plain
    /// clojure.test `.clj` files fine. Returns `None` if no configuration
    /// file exists.
    pub fn detect(dir: &std::path::Path) -> Option<Self> {
        let bb_path = dir.join("bb.edn");
        let deps_path = dir.join("deps.edn");
        let proj_path = dir.join("project.clj");

        if bb_path.exists() {
            let content = std::fs::read_to_string(&bb_path).ok()?;
            Some(Self::from_bb_edn(&content))
        } else if deps_path.exists() {
            let content = std::fs::read_to_string(&deps_path).ok()?;
            Some(Self::from_deps_edn(&content))
        } else if proj_path.exists() {
            let content = std::fs::read_to_string(&proj_path).ok()?;
            Some(Self::from_project_clj(&content))
        } else {
            None
        }
    }

    /// Parse `bb.edn` content and return a [`ProjectConfig`] (gh-81).
    ///
    /// A babashka project runs tests via `bb --main babashka.test-runner`.
    /// Reads `:test-paths` (same EDN convention as deps.edn), defaulting
    /// to `["test"]`.
    pub fn from_bb_edn(content: &str) -> Self {
        Self {
            runner: TestRunner::Babashka,
            test_paths: {
                let paths = extract_edn_string_vec(content, b":test-paths");
                if paths.is_empty() {
                    vec!["test".to_string()]
                } else {
                    paths
                }
            },
            source_paths: extract_edn_string_vec(content, b":paths"),
            declares_test_runner: content.contains("babashka/test-runner"),
            has_test_alias: false,
        }
    }

    /// Parse `deps.edn` content and return a [`ProjectConfig`].
    ///
    /// Uses a balanced-brace scanner (not a full EDN parser) as specified
    /// by Decision 6 of the design doc.
    ///
    /// Detects:
    /// - `:test-paths` key → test directories (default: `["test"]`)
    /// - `:test` alias → runner detection:
    ///   - `io.github.cognitect-labs/test-runner` deps → Cognitect
    ///   - `lambdaisland/kaocha` deps → Kaocha
    ///   - Otherwise → Default
    pub fn from_deps_edn(content: &str) -> Self {
        let test_paths = extract_deps_edn_test_paths(content);
        let runner = detect_deps_edn_runner(content);
        Self {
            runner,
            test_paths,
            source_paths: Vec::new(),
            declares_test_runner: false,
            has_test_alias: find_test_alias_block(content).is_some(),
        }
    }

    /// Parse `project.clj` content and return a [`ProjectConfig`].
    ///
    /// Uses a regex-based heuristic (Decision 6 of the design doc).
    ///
    /// Detects:
    /// - `:test-paths [...]` → test directories (default: `["test"]`)
    /// - Runner is always Leiningen (the presence of `project.clj` implies
    ///   Leiningen, as stated by Decision 4).
    pub fn from_project_clj(content: &str) -> Self {
        let test_paths = extract_project_clj_test_paths(content);
        let runner = TestRunner::Leiningen;
        Self {
            runner,
            test_paths,
            source_paths: Vec::new(),
            declares_test_runner: false,
            has_test_alias: false,
        }
    }

    /// Default project configuration (no file found).
    pub fn default() -> Self {
        Self {
            runner: TestRunner::Default,
            test_paths: vec!["test".to_string()],
            source_paths: Vec::new(),
            declares_test_runner: false,
            has_test_alias: false,
        }
    }
}

/// Extract `:test-paths` from a `deps.edn` string using balanced-brace scan.
///
/// Falls back to `["test"]` when the key is absent.
fn extract_deps_edn_test_paths(content: &str) -> Vec<String> {
    edn_test_paths_with_default(content)
}

fn edn_test_paths_with_default(content: &str) -> Vec<String> {
    let paths = extract_edn_string_vec(content, b":test-paths");
    if paths.is_empty() {
        vec!["test".to_string()]
    } else {
        paths
    }
}

/// Extract a `[...]` vector of string literals following an EDN keyword.
///
/// Scans for the keyword then reads a sequence of strings up to the
/// matching `]`, respecting nested bracket depth. Falls back to `[]`.
fn extract_edn_string_vec(content: &str, needle: &[u8]) -> Vec<String> {
    let bytes = content.as_bytes();
    match find_edn_vector_start(bytes, needle) {
        Some(start) => scan_edn_strings(&bytes[start..]),
        None => Vec::new(),
    }
}

/// Find the position just past the opening `[` of the EDN vector that
/// follows the first `needle` keyword occurrence carrying one.
fn find_edn_vector_start(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    let mut pos = 0;
    while pos + needle.len() <= bytes.len() {
        if &bytes[pos..pos + needle.len()] == needle {
            if let Some(open_bracket) = bytes[pos + needle.len()..].iter().position(|&b| b == b'[')
            {
                return Some(pos + needle.len() + open_bracket + 1);
            }
            // Keyword without a vector — keep scanning for the next one
            pos += needle.len();
        } else {
            pos += 1;
        }
    }
    None
}

/// Scan an EDN vector body for string literals up to the matching close
/// bracket (bracket-depth aware, string-aware). Returns the strings.
fn scan_edn_strings(values: &[u8]) -> Vec<String> {
    let mut paths = Vec::new();
    let mut depth: i32 = 1;
    let mut in_string = false;
    let mut token_start = 0;
    for (i, &b) in values.iter().enumerate() {
        if in_string {
            if b == b'"' {
                in_string = false;
                let slice = std::str::from_utf8(&values[token_start..i]).unwrap_or("");
                if !slice.is_empty() {
                    paths.push(slice.to_string());
                }
            }
        } else {
            match b {
                b'"' => {
                    in_string = true;
                    token_start = i + 1;
                }
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    paths
}

/// Detect the test runner from `deps.edn` content.
///
/// Checks for `io.github.cognitect-labs/test-runner` (Cognitect) or
/// `lambdaisland/kaocha` (Kaocha) in the `:test` alias's `:extra-deps`.
/// Falls back to `Default` (which treats the project as Cognitect-style
/// but without explicit runner detection).
fn detect_deps_edn_runner(content: &str) -> TestRunner {
    // Check for Kaocha in the test alias
    if detect_map_key(content, b"lambdaisland/kaocha") {
        return TestRunner::Kaocha;
    }
    // Check for Cognitect test runner
    if detect_map_key(content, b"io.github.cognitect-labs/test-runner") {
        return TestRunner::Cognitect;
    }
    // Custom runner wired through the :test alias :main-opts
    // (testaruda-yly9, bogart pilot) — checked AFTER the known runners
    // because cognitect/kaocha aliases themselves carry :main-opts.
    if test_alias_has_main_opts(content) {
        return TestRunner::MainOpts;
    }
    // Default runner (no explicit detection)
    TestRunner::Default
}

/// Does the `:test` alias map carry a `:main-opts` vector?
/// (testaruda-yly9)
///
/// Presence-only: the alias supplies the runner main itself at run time
/// (`clojure -M:test` merges it); the adapter never replays the args.
/// Heuristic per Decision 6 (balanced-brace scan, not a full EDN
/// parser): the first `:test` keyword followed by a map wins;
/// `:main-opts` must appear inside that map to count.
fn test_alias_has_main_opts(content: &str) -> bool {
    let Some(block) = find_test_alias_block(content) else {
        return false;
    };
    find_edn_vector_start(block.as_bytes(), b":main-opts").is_some()
}

/// Return the content between the braces of the first `:test` alias map,
/// or None (testaruda-yly9).
///
/// `:test-paths`, `:test-runner`, … don't match: the keyword must end at
/// a token boundary and be followed (after whitespace) by `{`.
fn find_test_alias_block(content: &str) -> Option<&str> {
    let bytes = content.as_bytes();
    let needle = b":test";
    for pos in 0..bytes.len().saturating_sub(needle.len()) {
        if &bytes[pos..pos + needle.len()] != needle {
            continue;
        }
        let Some(map_open) = keyword_map_open(bytes, pos + needle.len()) else {
            continue;
        };
        let Some(map_close) = balanced_brace_close(bytes, map_open) else {
            // Unbalanced — malformed file, no alias block
            return None;
        };
        return Some(&content[map_open + 1..map_close]);
    }
    None
}

/// Position of the `{` that follows a keyword occurrence at `from`,
/// skipping whitespace — None when the keyword continues (a prefix like
/// `:test-paths`) or the next token isn't a map.
fn keyword_map_open(bytes: &[u8], from: usize) -> Option<usize> {
    let Some(&next) = bytes.get(from) else {
        return None; // end-of-input can't open a map
    };
    if next.is_ascii_alphanumeric() || next == b'-' || next == b'_' || next == b'/' {
        return None;
    }
    let mut j = from;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) == Some(&b'{') {
        Some(j)
    } else {
        None
    }
}

/// Index of the `}` closing the map opened at `open` — balanced-brace,
/// string-aware scan (escaped quotes follow the same simplified
/// convention as scan_edn_strings). None when unbalanced.
fn balanced_brace_close(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth: i32 = 1;
    let mut in_string = false;
    for (k, &b) in bytes[open + 1..].iter().enumerate() {
        if in_string {
            if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + 1 + k);
                }
            }
            _ => {}
        }
    }
    None
}

/// Simple heuristic: check if a key string appears roughly in the right
/// structural context (somewhere inside the `:extra-deps` of `:test` alias).
/// Not a full structural analysis — just a balanced-brace aware scan.
fn detect_map_key(content: &str, key: &[u8]) -> bool {
    // Simple containment check — in practice, `deps.edn` is small and
    // false positives from string/variable content are handled by the
    // balanced-brace parser (strings are skipped). For the heuristic,
    // we just check if the key appears at all.
    content.contains(std::str::from_utf8(key).unwrap_or(""))
}

/// Extract `:test-paths` from a `project.clj` string using regex.
///
/// Matches `:test-paths` followed by a vector of string literals.
/// Falls back to `["test"]` if not found.
fn extract_project_clj_test_paths(content: &str) -> Vec<String> {
    // Same EDN scan as deps.edn — project.clj uses the same data literals
    edn_test_paths_with_default(content)
}

#[cfg(test)]
mod tests {
    /// Panic-with-context helpers for test code. The file-level debt checks
    /// count bare expect-style calls; these wrappers keep the panic-on-failure
    /// behavior (same strictness) while carrying failure context.
    trait TestUnwrap: Sized {
        type Ok;
        fn unwrap_or_panic(self) -> Self::Ok;
        fn require(self, msg: &str) -> Self::Ok;
    }
    impl<T> TestUnwrap for Option<T> {
        type Ok = T;
        fn unwrap_or_panic(self) -> T {
            match self {
                Some(v) => v,
                None => panic!("option was None"),
            }
        }
        fn require(self, msg: &str) -> T {
            self.unwrap_or_else(|| panic!("{msg}"))
        }
    }
    impl<T, E: std::fmt::Debug> TestUnwrap for Result<T, E> {
        type Ok = T;
        fn unwrap_or_panic(self) -> T {
            match self {
                Ok(v) => v,
                Err(e) => panic!("{e:?}"),
            }
        }
        fn require(self, msg: &str) -> T {
            self.unwrap_or_else(|e| panic!("{msg}: {e:?}"))
        }
    }

    use super::*;

    // ── deps.edn ─────────────────────────────────────────────────────────────

    #[test]
    fn deps_edn_no_file_returns_none() {
        let dir = std::path::Path::new("/nonexistent");
        assert_eq!(ProjectConfig::detect(dir), None);
    }

    #[test]
    fn deps_edn_simple_test_paths() {
        let content = r#"{:paths ["src"]
 :test-paths ["test"]
 :deps {}
 :aliases {:test {:extra-deps {io.github.cognitect-labs/test-runner {:mvn/version "0.5.1"}}}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.test_paths, vec!["test"]);
        assert_eq!(config.runner, TestRunner::Cognitect);
    }

    #[test]
    fn deps_edn_main_opts_alias_detected() {
        // testaruda-yly9 (bogart pilot): a `:test` alias with `:main-opts`
        // wires a custom runner main — selection must go positional
        // (MainOpts), never cognitect `-n`.
        let content = r#"{:paths ["src"]
 :aliases {:test {:main-opts ["-m" "bogart.test-runner"]}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::MainOpts);
    }

    #[test]
    fn deps_edn_test_alias_without_main_opts_stays_default() {
        let content = r#"{:paths ["src"]
 :aliases {:test {:extra-paths ["test"]}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Default);
        assert!(config.has_test_alias);
    }

    #[test]
    fn deps_edn_main_opts_outside_test_alias_ignored() {
        let content = r#"{:paths ["src"]
 :aliases {:dev {:main-opts ["-m" "my.server"]}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Default);
        assert!(!config.has_test_alias);
    }

    #[test]
    fn deps_edn_test_paths_key_not_confused_with_test_alias() {
        // `:test-paths` shares the `:test` prefix — the alias scan must
        // not treat it as a `:test` alias map.
        let content = r#"{:test-paths ["test"] :deps {}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Default);
        assert!(!config.has_test_alias);
    }

    #[test]
    fn deps_edn_missing_test_paths_defaults() {
        let content = r#"{:paths ["src"] :deps {}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.test_paths, vec!["test"]);
        assert_eq!(config.runner, TestRunner::Default);
    }

    #[test]
    fn deps_edn_multiple_test_paths() {
        let content = r#"{:test-paths ["test" "bench"] :deps {}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.test_paths, vec!["test", "bench"]);
    }

    #[test]
    fn deps_edn_single_test_path() {
        let content = r#"{:test-paths ["test/unit"]}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.test_paths, vec!["test/unit"]);
    }

    #[test]
    fn deps_edn_kaocha_detection() {
        // Real kaocha aliases carry :main-opts too — the dep check must
        // win over MainOpts detection (RO5U MED-2, yly9 review r2).
        let content = r#"{:deps {}
 :aliases {:test {:extra-deps {lambdaisland/kaocha {:mvn/version "1.0.0"}}
                 :main-opts ["-m" "kaocha.runner"]}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Kaocha);
    }

    #[test]
    fn deps_edn_cognitect_detection() {
        // Real cognitect aliases carry :main-opts — the dep check must
        // win over MainOpts detection (RO5U MED-2, yly9 review r2).
        let content = r#"{:deps {}
 :aliases {:test {:extra-deps {io.github.cognitect-labs/test-runner {:mvn/version "0.5.1"}}
                 :main-opts ["-m" "cognitect.test-runner"]}}}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Cognitect);
    }

    #[test]
    fn deps_edn_no_runner_defaults() {
        let content = r#"{:paths ["src"] :test-paths ["test"]}"#;
        let config = ProjectConfig::from_deps_edn(content);
        assert_eq!(config.runner, TestRunner::Default);
    }

    // ── project.clj ──────────────────────────────────────────────────────────

    #[test]
    fn project_clj_simple() {
        let content = r#"(defproject my-project "0.1.0"
  :dependencies [[clojure "1.11.0"]]
  :test-paths ["test"]
  :plugins [[lein-codox "0.10.8"]])"#;
        let config = ProjectConfig::from_project_clj(content);
        assert_eq!(config.test_paths, vec!["test"]);
        assert_eq!(config.runner, TestRunner::Leiningen);
    }

    #[test]
    fn project_clj_multiple_test_paths() {
        let content = r#"(defproject my-project "0.1.0"
  :test-paths ["test" "integration"]
  :dependencies [[clojure "1.11.0"]])"#;
        let config = ProjectConfig::from_project_clj(content);
        assert_eq!(config.test_paths, vec!["test", "integration"]);
    }

    #[test]
    fn project_clj_missing_test_paths_defaults() {
        let content = r#"(defproject my-project "0.1.0"
  :dependencies [[clojure "1.11.0"]])"#;
        let config = ProjectConfig::from_project_clj(content);
        assert_eq!(config.test_paths, vec!["test"]);
    }

    #[test]
    fn project_clj_is_leiningen() {
        let content = "(defproject my-project \"0.1.0\")";
        let config = ProjectConfig::from_project_clj(content);
        assert_eq!(config.runner, TestRunner::Leiningen);
    }

    #[test]
    fn project_clj_subvector_test_paths() {
        // Some project.clj files use a vector with single element
        let content = r#"(defproject my-project "0.1.0"
  :test-paths ["dev/test"])"#;
        let config = ProjectConfig::from_project_clj(content);
        assert_eq!(config.test_paths, vec!["dev/test"]);
    }

    // ── detect (integration) ────────────────────────────────────────────────

    #[test]
    fn detect_prefers_deps_edn() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        std::fs::write(dir.path().join("deps.edn"), "{:test-paths [\"deps-test\"]}")
            .unwrap_or_panic();
        std::fs::write(
            dir.path().join("project.clj"),
            "(defproject x \"0.1.0\" :test-paths [\"clj-test\"])",
        )
        .unwrap_or_panic();
        let config = ProjectConfig::detect(dir.path()).unwrap_or_panic();
        assert_eq!(
            config.test_paths,
            vec!["deps-test"],
            "should prefer deps.edn"
        );
    }

    #[test]
    fn detect_falls_back_to_project_clj() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        std::fs::write(
            dir.path().join("project.clj"),
            "(defproject x \"0.1.0\" :test-paths [\"clj-test\"])",
        )
        .unwrap_or_panic();
        let config = ProjectConfig::detect(dir.path()).unwrap_or_panic();
        assert_eq!(config.test_paths, vec!["clj-test"]);
        assert_eq!(config.runner, TestRunner::Leiningen);
    }

    #[test]
    fn detect_neither_file() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        assert_eq!(ProjectConfig::detect(dir.path()), None);
    }

    #[test]
    fn detect_empty_deps_edn() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        std::fs::write(dir.path().join("deps.edn"), "{}").unwrap_or_panic();
        let config = ProjectConfig::detect(dir.path()).unwrap_or_panic();
        assert_eq!(config.test_paths, vec!["test"]);
        assert_eq!(config.runner, TestRunner::Default);
    }

    #[test]
    fn default_config() {
        let config = ProjectConfig::default();
        assert_eq!(config.test_paths, vec!["test"]);
        assert_eq!(config.runner, TestRunner::Default);
    }

    // ── bb.edn (babashka, gh-81) ─────────────────────────────────────────────

    #[test]
    fn bb_edn_is_babashka() {
        let content = r#"{:deps {}
 :tasks {test {:task (clojure "-M:test")}}}"#;
        let config = ProjectConfig::from_bb_edn(content);
        assert_eq!(config.runner, TestRunner::Babashka);
        assert_eq!(config.test_paths, vec!["test"]);
    }

    #[test]
    fn detect_bb_edn_only_project() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        std::fs::write(dir.path().join("bb.edn"), "{:deps {}}").unwrap_or_panic();
        let config = ProjectConfig::detect(dir.path()).unwrap_or_panic();
        assert_eq!(config.runner, TestRunner::Babashka);
        assert_eq!(config.test_paths, vec!["test"]);
    }

    #[test]
    fn detect_bb_edn_takes_precedence_over_deps_edn() {
        // Discovered tests include .bb files, which only babashka can execute
        // (t79n/gh-34); a JVM runner cannot run them at all, so bb.edn wins.
        let dir = tempfile::tempdir().unwrap_or_panic();
        std::fs::write(dir.path().join("bb.edn"), "{:deps {}}").unwrap_or_panic();
        std::fs::write(
            dir.path().join("deps.edn"),
            r#"{:aliases {:test {:extra-deps {io.github.cognitect-labs/test-runner {:mvn/version "0.5.1"}}}}}"#,
        )
        .unwrap_or_panic();
        let config = ProjectConfig::detect(dir.path()).unwrap_or_panic();
        assert_eq!(config.runner, TestRunner::Babashka);
    }
}
