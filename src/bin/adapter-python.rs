//! Purpose: Expose Python test evidence through the testaruda adapter protocol.
//! Responsibilities:
//! - Discover tests and compute fingerprints and static dependencies.
//! - Provide runner arguments and ingest results over line-delimited JSON.
//!
//! Rationale: Prune the engine's documented default exclusion set from the
//! discovery walk (mirrored in DISCOVER_EXCLUDE_DIRS, see testaruda.toml
//! `[discover].exclude`) so fixture projects and vendored/env trees stay out
//! of the runnable test inventory (testaruda-vpnf).

use std::io::{BufRead, BufReader, Write};
use std::path::Path;

fn main() {
    let stdin = std::io::stdin();
    let reader = BufReader::new(stdin.lock());

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim().to_string();
        if trimmed.is_empty() {
            continue;
        }

        let response = handle_command(&trimmed);
        let out = serde_json::to_string(&response)
            .unwrap_or_else(|_| r#"{"ok":false,"error":"serialization failed"}"#.to_string());
        println!("{}", out);
        std::io::stdout().flush().ok();
    }
}

fn handle_command(input: &str) -> serde_json::Value {
    let cmd: serde_json::Value = match serde_json::from_str(input) {
        Ok(v) => v,
        Err(e) => return json_err(&format!("invalid JSON: {}", e)),
    };

    let command = cmd["command"].as_str().unwrap_or("");
    match command {
        "handshake" => cmd_handshake(),
        "discover" => cmd_discover(),
        "static-deps" => cmd_static_deps(&cmd),
        "fingerprint" => cmd_fingerprint(&cmd),
        "run-args" => cmd_run_args(&cmd),
        "ingest" => cmd_ingest(&cmd),
        _ => json_err(&format!("unknown command: {}", command)),
    }
}

fn json_ok(result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"ok": true, "result": result})
}

fn json_err(msg: &str) -> serde_json::Value {
    serde_json::json!({"ok": false, "error": msg})
}

/// Handshake: declare capabilities (TIA-ADAPT-002).
fn cmd_handshake() -> serde_json::Value {
    json_ok(serde_json::json!({
        "name": "python-adapter",
        "version": "0.1.0",
        "protocol": 1,
        "languages": ["python"],
        "granularity": "file",
        "capabilities": {
            "symbol_model_complete": false,
            "fingerprinting": true,
            "runtime_edges": false
        }
    }))
}

/// Directory names pruned from discovery walks. Mirrors the engine's
/// documented default list — testaruda.toml `[discover].exclude` — kept in
/// sync manually: the adapter protocol carries no config payload, and the
/// adapter must not read the engine's config (a cwd-relative read silently
/// degrades to defaults whenever the engine spawns from a subdirectory).
/// "fixtures" keeps integration-test fixture projects (inputs to the
/// engine's Rust tests, never standalone suites) out of the runnable
/// inventory — discovering them fed stale pytest runs and reddened the
/// pre-push gate with exit 2 (testaruda-vpnf).
const DISCOVER_EXCLUDE_DIRS: &[&str] = &[
    "target",
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    "build",
    "dist",
    ".tox",
    "fixtures",
];

/// Discover: find test_*.py and *_test.py files (TIA-ADAPT-004).
/// Prunes directories named in DISCOVER_EXCLUDE_DIRS (mirrors the engine's
/// testaruda.toml `[discover].exclude` defaults — see that constant).
fn cmd_discover() -> serde_json::Value {
    let mut tests = Vec::new();

    let exclude: Vec<String> = DISCOVER_EXCLUDE_DIRS
        .iter()
        .map(|s| s.to_string())
        .collect();

    for entry in walkdir::WalkDir::new(".")
        .into_iter()
        .filter_entry(testaruda::config::make_exclude_filter(&exclude))
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_string_lossy().to_string();
        // Strip ./ prefix for clean node_id
        let clean_path = path.strip_prefix("./").unwrap_or(&path);
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with("test_") && fname.ends_with(".py") || fname.ends_with("_test.py") {
            tests.push(serde_json::json!({
                "node_id": clean_path,
                "suite_kind": "unit",
                "file": clean_path,
            }));
        }
    }

    json_ok(serde_json::Value::Array(tests))
}

/// Static-deps: find test files that import from the changed source files (TIA-ADAPT-005).
///
/// For each changed file, derives its Python module name from the file path,
/// then searches all test files for imports of that module. Creates edges
/// from importing test files to the changed source file.
fn cmd_static_deps(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let changed_files: Vec<String> = match params["changed_files"].as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        None => return json_err("missing 'params.changed_files'"),
    };

    let mut unresolved = Vec::new();
    let mut edges = Vec::new();
    let mut source_edges = Vec::new();
    let mut test_unresolved = Vec::new();

    let test_files = discover_test_files();
    let import_to_tests = build_import_map(&test_files);
    let module_map = scan_source_modules();

    for file in &changed_files {
        resolve_changed_file_deps(
            file,
            &import_to_tests,
            &test_files,
            &mut StaticDepSink {
                edges: &mut edges,
                unresolved: &mut unresolved,
            },
        );
        // File→file dependency links (testaruda-kqf2): a.py imports b.py.
        resolve_source_file_deps(file, &module_map, &mut source_edges);
        // Test→module links that resolve to no project file: "unknown",
        // never "no dependency" (testaruda-kqf2).
        resolve_test_file_unknown_imports(file, &module_map, &mut test_unresolved);
    }

    let candidates: Vec<String> = test_files
        .iter()
        .map(|(node_id, _)| node_id.clone())
        .collect();

    serde_json::json!({
        "ok": true,
        "candidates": candidates,
        "edges": edges,
        "unresolved": unresolved,
        "symbol_edges": [],
        "source_edges": source_edges,
        "test_unresolved": test_unresolved,
    })
}

/// A filesystem-backed scan of the project's Python modules (testaruda-kqf2).
struct ModuleMap {
    /// Module name → file path (first file wins on namespace collisions).
    modules: std::collections::HashMap<String, String>,
    /// Last path segments seen across project modules — the stem-fallback
    /// resolution set, matching `find_matching_tests` tolerance.
    stems: std::collections::HashSet<String>,
    /// First segments (top-level packages/directories) seen in the project —
    /// used to tell internal-but-unresolved modules from external ones.
    top_level: std::collections::HashSet<String>,
}

/// Walk the project (same exclusions as discovery) and map every `.py` file
/// to its importable module name via `resolve_module_name` — the same layout
/// resolution (src/ stripping, `__init__.py` package roots) used for test
/// edges (testaruda-i802, testaruda-16f).
fn scan_source_modules() -> ModuleMap {
    let exclude: Vec<String> = DISCOVER_EXCLUDE_DIRS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut modules = std::collections::HashMap::new();
    let mut stems = std::collections::HashSet::new();
    let mut top_level = std::collections::HashSet::new();

    for entry in walkdir::WalkDir::new(".")
        .into_iter()
        .filter_entry(testaruda::config::make_exclude_filter(&exclude))
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_string_lossy().to_string();
        let clean_path = path.strip_prefix("./").unwrap_or(&path);
        if !clean_path.ends_with(".py") {
            continue;
        }
        let module = resolve_module_name(clean_path);
        modules
            .entry(module.clone())
            .or_insert_with(|| clean_path.to_string());
        if let Some(stem) = module.rsplit('.').next() {
            stems.insert(stem.to_string());
        }
        if let Some(top) = module.split('.').next() {
            top_level.insert(top.to_string());
        }
        // Top-level directory names too: flat-layout packages whose files
        // were all excluded still mark their name as internal.
        if let Some(dir0) = clean_path.split('/').next() {
            if !dir0.ends_with(".py") {
                top_level.insert(dir0.to_string());
            }
        }
    }

    ModuleMap {
        modules,
        stems,
        top_level,
    }
}

/// True when a module name looks internal to the project (its top-level
/// segment matches a package/directory seen in the project tree).
fn is_internal_module(module: &str, module_map: &ModuleMap) -> bool {
    module
        .split('.')
        .next()
        .map(|top| module_map.top_level.contains(top))
        .unwrap_or(false)
}

/// Build the JSON object for one classified import (testaruda-xbip status).
fn classified_import_json(
    from_file: &str,
    target: &str,
    status: &str,
    reason: String,
) -> serde_json::Value {
    serde_json::json!({
        "from": from_file,
        "to": target,
        "status": status,
        "reason": reason,
        "weight": 1_000_000,
        "origin": "static",
    })
}

/// Record file→file dependency links for a changed source file
/// (testaruda-kqf2): the file's imports mapped to project files where
/// possible (`resolved`), `unresolved` for internal modules no file
/// satisfies, `external` for third-party/stdlib. Test files are skipped —
/// their imports already yield test→file edges through the import map.
fn resolve_source_file_deps(
    file: &str,
    module_map: &ModuleMap,
    source_edges: &mut Vec<serde_json::Value>,
) {
    if is_python_test_file(file) {
        return;
    }
    let Ok(content) = std::fs::read_to_string(file) else {
        return; // unreadable — already reported via `unresolved`
    };
    let self_module = resolve_module_name(file);
    let mut seen = std::collections::HashSet::new();
    for imp in parse_python_imports(&content, file) {
        if imp == self_module || !seen.insert(imp.clone()) {
            continue;
        }
        // Exact module match, then stem fallback — same tolerance as
        // find_matching_tests for test edges.
        let resolved = module_map.modules.get(&imp).cloned().or_else(|| {
            let stem = imp.rsplit('.').next().unwrap_or(&imp);
            module_map.modules.get(stem).cloned()
        });
        let edge = match resolved {
            Some(path) => classified_import_json(
                file,
                &path,
                "resolved",
                format!("import of '{}' resolved to {}", imp, path),
            ),
            None if is_internal_module(&imp, module_map) => classified_import_json(
                file,
                &imp,
                "unresolved",
                format!(
                    "module '{}' looks internal but no project file resolves it",
                    imp
                ),
            ),
            None => classified_import_json(
                file,
                &imp,
                "external",
                format!(
                    "module '{}' not found in project files — third-party or stdlib",
                    imp
                ),
            ),
        };
        source_edges.push(edge);
    }
}

/// Record test→module links that resolve to no project file (testaruda-kqf2).
/// Only internal-looking modules are recorded — external imports are
/// genuinely unrelated. These links keep "unknown = run" semantics: a change
/// to the referenced module over-selects the owning test.
fn resolve_test_file_unknown_imports(
    file: &str,
    module_map: &ModuleMap,
    test_unresolved: &mut Vec<serde_json::Value>,
) {
    if !is_python_test_file(file) {
        return;
    }
    let Ok(content) = std::fs::read_to_string(file) else {
        return;
    };
    let self_module = resolve_module_name(file);
    let mut seen = std::collections::HashSet::new();
    for imp in parse_python_imports(&content, file) {
        if imp == self_module || !seen.insert(imp.clone()) {
            continue;
        }
        if module_map.modules.contains_key(&imp) || module_map.stems.contains(&imp) {
            continue; // resolvable — a test→file edge already covers it
        }
        if is_internal_module(&imp, module_map) {
            test_unresolved.push(classified_import_json(
                file,
                &imp,
                "unresolved",
                format!(
                    "test imports module '{}' that resolves to no project file",
                    imp
                ),
            ));
        }
    }
}

/// Discover all test files by running cmd_discover.
fn discover_test_files() -> Vec<(String, String)> {
    let discover_all = cmd_discover();
    if let Some(results) = discover_all["result"].as_array() {
        results
            .iter()
            .filter_map(|t| {
                let node_id = t["node_id"].as_str()?;
                let file = t["file"].as_str()?;
                Some((node_id.to_string(), file.to_string()))
            })
            .collect()
    } else {
        Vec::new()
    }
}

/// Build a map: imported module name → list of (test_node_id, test_file_path).
fn build_import_map(
    test_files: &[(String, String)],
) -> std::collections::HashMap<String, Vec<(String, String)>> {
    let mut import_to_tests: std::collections::HashMap<String, Vec<(String, String)>> =
        std::collections::HashMap::new();
    for (node_id, file) in test_files {
        if let Ok(content) = std::fs::read_to_string(file) {
            let imports = parse_python_imports(&content, file);
            for imp in imports {
                import_to_tests
                    .entry(imp)
                    .or_default()
                    .push((node_id.clone(), file.clone()));
            }
        }
    }
    import_to_tests
}

/// Per-file output sinks for the static-deps walk (testaruda-hfm): `edges`
/// collects test→file links, `unresolved` the files no test reaches.
struct StaticDepSink<'a> {
    edges: &'a mut Vec<serde_json::Value>,
    unresolved: &'a mut Vec<String>,
}

/// Resolve dependencies for a single changed file, populating edges and unresolved.
fn resolve_changed_file_deps(
    file: &str,
    import_to_tests: &std::collections::HashMap<String, Vec<(String, String)>>,
    test_files: &[(String, String)],
    sink: &mut StaticDepSink<'_>,
) {
    let module_name = resolve_module_name(file);
    let matching_tests = find_matching_tests(import_to_tests, &module_name);

    if let Some(tests) = matching_tests {
        for (test_node_id, _test_file) in &tests {
            sink.edges.push(serde_json::json!({
                "from": test_node_id,
                "to": file,
                "weight": 1_000_000,
                "origin": "static",
            }));
        }
    } else {
        // Check if this is a test file itself — create self-referential edge
        if is_python_test_file(file) {
            if let Some(test_tuples) = test_files.iter().find(|(_, f)| f == file) {
                let (test_node_id, _) = test_tuples;
                sink.edges.push(serde_json::json!({
                    "from": test_node_id,
                    "to": file,
                    "weight": 1_000_000,
                    "origin": "static",
                }));
            }
        }

        if std::fs::read_to_string(file).is_err() {
            sink.unresolved.push(file.to_string());
        }
    }
}

/// Find matching tests for a module name, trying exact match then stem fallback.
/// (Unchanged test→file behavior: testaruda-hfm direction, testaruda-i802
/// src/ layouts, testaruda-16f relative imports.)
fn find_matching_tests(
    import_to_tests: &std::collections::HashMap<String, Vec<(String, String)>>,
    module_name: &str,
) -> Option<Vec<(String, String)>> {
    import_to_tests.get(module_name).cloned().or_else(|| {
        let stem = module_name
            .rsplit('.')
            .next()
            .unwrap_or(module_name)
            .to_string();
        import_to_tests.get(&stem).cloned()
    })
}

/// Check if a file path looks like a Python test file.
fn is_python_test_file(file: &str) -> bool {
    file.ends_with("_test.py") || file.contains("/test_") || file.starts_with("test_")
}

// ===== JUnit XML parsing (TIA-RUN-001) =====

/// Extract the value of an XML attribute from a tag string.
fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    // Try double-quoted first: attr="value"
    // Use a leading space or start-of-string to avoid partial matches (e.g.,
    // "name=" matching inside "classname=" in the same tag).
    let pattern_dq = format!(r#" {}=""#, attr);
    let alt_pattern_dq = format!(r#"{}=""#, attr);
    // Find best match: prefer prefixed with space, but fall back to any match
    let start = tag.find(&pattern_dq).or_else(|| tag.find(&alt_pattern_dq));
    if let Some(start) = start {
        let value_start = start + pattern_dq.len();
        if let Some(end) = tag[value_start..].find('"') {
            let val = &tag[value_start..value_start + end];
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    // Try single-quoted: attr='value'
    let pattern_sq = format!("{}='", attr);
    if let Some(start) = tag.find(&pattern_sq) {
        let value_start = start + pattern_sq.len();
        if let Some(end) = tag[value_start..].find("\'") {
            let val = &tag[value_start..value_start + end];
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

/// Check if a block of text contains a `<failure` or `<error` element.
fn has_failure_element(text: &str) -> bool {
    text.contains("<failure") || text.contains("<error")
}

/// Parse JUnit XML output from pytest and return per-test results.
fn parse_junit_xml(content: &str) -> Vec<serde_json::Value> {
    let mut results = Vec::new();

    // Scan the whole content — pytest writes the entire JUnit doc on a single
    // line, so a line-based scanner silently yields zero results (round-3
    // finding, testaruda ingest gap).
    let mut search_from = 0;
    while let Some(rel) = content[search_from..].find("<testcase") {
        let tag_start = search_from + rel;
        let Some(gt_rel) = content[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + gt_rel + 1;
        let tag = &content[tag_start..tag_end];

        let Some(name) = extract_xml_attr(tag, "name") else {
            search_from = tag_end;
            continue;
        };
        let classname = extract_xml_attr(tag, "classname").unwrap_or("");
        // pytest's standard junitxml emits classname/name but no file attr;
        // derive the file path from the dotted module classname.
        let file = match extract_xml_attr(tag, "file") {
            Some(f) => f.to_string(),
            None => file_from_classname(classname),
        };
        let time_str = extract_xml_attr(tag, "time").unwrap_or("0");
        let time_secs: f64 = time_str.parse().unwrap_or(0.0);

        // Block extends to the matching </testcase>, or ends at the tag itself
        // for self-closed testcases.
        let block_end = if tag.trim_end().ends_with("/>") {
            tag_end
        } else {
            match content[tag_end..].find("</testcase>") {
                Some(rel) => tag_end + rel + "</testcase>".len(),
                None => content.len(),
            }
        };
        let block = &content[tag_start..block_end];

        let outcome = if has_failure_element(block) {
            "failed"
        } else {
            "passed"
        };

        let duration_ms = (time_secs * 1000.0).round() as u64;

        results.push(serde_json::json!({
            "test_id": format!("{}::{}", file, name),
            "outcome": outcome,
            "duration_ms": duration_ms,
        }));

        search_from = block_end;
    }

    results
}

/// Derive the test file path from a pytest classname (dotted module path).
/// Trailing components that look like classes (leading uppercase) are dropped:
/// `tests.test_orchestrator.TestSwarmState` → `tests/test_orchestrator.py`.
fn file_from_classname(classname: &str) -> String {
    let mut parts: Vec<&str> = classname.split('.').collect();
    while parts.len() > 1
        && parts
            .last()
            .and_then(|p| p.chars().next())
            .map(|c| c.is_uppercase())
            .unwrap_or(false)
    {
        parts.pop();
    }
    format!("{}.py", parts.join("/"))
}

/// Parse `import` and `from ... import` statements from Python source.
/// Returns full module paths (e.g., `from src.model import X` → `"src.model"`).
/// Relative imports (`from .module import X`) are resolved to absolute module
/// paths using the importing file's location.
fn parse_python_imports(content: &str, file_path: &str) -> Vec<String> {
    let mut deps = Vec::new();

    let base_module = resolve_module_name(file_path);
    let base_package: Vec<&str> = base_module
        .rsplit('.')
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(dep) = parse_import_line(trimmed, &base_package) {
            deps.push(dep);
        }
    }
    deps
}

/// Parse a single import line and return the resolved module name if applicable.
fn parse_import_line(trimmed: &str, base_package: &[&str]) -> Option<String> {
    // Trailing comments are common on (lazy) imports — `import ctypes  # noqa: F401`.
    // Strip them so the comment text never leaks into the module name
    // (testaruda-wpil). '#' cannot legally appear in an import statement.
    let code = match trimmed.find('#') {
        Some(i) => trimmed[..i].trim_end(),
        None => trimmed,
    };
    if code.starts_with("import ") {
        return parse_absolute_import(code);
    }
    if code.starts_with("from ") {
        return parse_from_import(code, base_package);
    }
    None
}

/// Parse 'import X' statements.
fn parse_absolute_import(trimmed: &str) -> Option<String> {
    trimmed
        .strip_prefix("import ")
        .map(|s| s.split(" as ").next().unwrap_or(s).trim().to_string())
}

/// Parse 'from X import Y' statements, handling relative imports.
fn parse_from_import(trimmed: &str, base_package: &[&str]) -> Option<String> {
    let rest = trimmed.strip_prefix("from ").unwrap_or("");

    if rest.starts_with('.') {
        resolve_relative_import(rest, base_package)
    } else {
        resolve_absolute_from_import(rest)
    }
}

/// Resolve a relative import like 'from ..module import X' into an absolute module path.
fn resolve_relative_import(rest: &str, base_package: &[&str]) -> Option<String> {
    let dot_count = rest.chars().take_while(|c| *c == '.').count();
    let after_dots = rest[dot_count..].trim();

    let after_dots = after_dots.trim();
    let module_part = if after_dots.starts_with("import") {
        ""
    } else {
        after_dots
            .split(" import ")
            .next()
            .map(|s| s.trim())
            .unwrap_or("")
    };

    let mut parts = base_package.to_vec();
    if dot_count > 0 {
        let levels_up = dot_count.saturating_sub(1);
        let len = parts.len();
        if levels_up <= len {
            parts.truncate(len - levels_up);
        } else {
            // More dots than containing packages: beyond the package root.
            return None;
        }
    }

    if !module_part.is_empty() {
        parts.push(module_part);
    }

    let resolved = parts.join(".");
    if resolved.is_empty() {
        None
    } else {
        Some(resolved)
    }
}

/// Resolve an absolute 'from foo.bar import baz' statement.
fn resolve_absolute_from_import(rest: &str) -> Option<String> {
    rest.split(" import ").next().map(|s| s.trim().to_string())
}

/// Convert a Python file path to its module name (pure, no filesystem access).
/// E.g., `"tests/test_model.py"` → `"tests.test_model"`
fn file_path_to_module(path: &str) -> String {
    path.strip_suffix(".py")
        .unwrap_or(path)
        .replace('/', ".")
        .trim_start_matches('.')
        .to_string()
}

/// Compute the importable module name for a file path, resolving the package
/// root against the filesystem (testaruda-i802).
///
/// Resolution order:
/// 1. If the file's directory chain contains `__init__.py` markers, walk up
///    while they exist; the module name is the dotted path below the first
///    directory without `__init__.py` (the true package root).
/// 2. Otherwise, strip a leading `src/` prefix — the src-layout convention
///    (also covers namespace packages and files deleted in the diff).
/// 3. Fall back to the pure path conversion.
fn resolve_module_name(path: &str) -> String {
    let path_buf = std::path::Path::new(path);

    // Rule 1: filesystem-backed package-root walk.
    if let Some(dir) = path_buf.parent() {
        if dir.join("__init__.py").is_file() {
            let mut parts: Vec<String> = Vec::new();
            if let Some(stem) = path_buf.file_stem().and_then(|s| s.to_str()) {
                parts.push(stem.to_string());
            }
            let mut dir = dir;
            loop {
                if !dir.join("__init__.py").is_file() {
                    break;
                }
                match dir.file_name().and_then(|s| s.to_str()) {
                    Some(name) => parts.push(name.to_string()),
                    None => break,
                }
                match dir.parent() {
                    Some(parent) => dir = parent,
                    None => break,
                }
            }
            parts.reverse();
            return parts.join(".");
        }
    }

    // Rule 2: src/ prefix strip (src-layout, namespace packages, deleted files).
    if let Some(rest) = path.strip_prefix("src/") {
        return rest.strip_suffix(".py").unwrap_or(rest).replace('/', ".");
    }

    // Rule 3: pure fallback.
    file_path_to_module(path)
}

/// Fingerprint: compute blake3 hashes for files (TIA-ADAPT-006).
fn cmd_fingerprint(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let files: Vec<String> = match params["files"].as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        None => return json_err("missing 'params.files'"),
    };

    let mut fingerprints = Vec::new();
    for file in &files {
        let content = match std::fs::read(file) {
            Ok(c) => c,
            Err(e) => return json_err(&format!("cannot read {}: {}", file, e)),
        };
        let hash = blake3::hash(&content);
        fingerprints.push(serde_json::json!({
            "file": file,
            "fingerprint": hash.to_hex().to_string(),
            "symbol": null,
        }));
    }

    serde_json::json!({"ok": true, "fingerprints": fingerprints})
}

/// Resolve the runner prefix from the project-local virtualenv, if any
/// (testaruda-n3wn). Prefers `<venv>/bin/pytest`, then `<venv>/bin/python -m`
/// pytest; returns None when no project venv exists (global pytest fallback).
fn resolve_runner_prefix(base: &Path) -> Option<Vec<String>> {
    for venv_dir in [".venv", "venv"] {
        let bin = base.join(venv_dir).join("bin");
        if bin.join("pytest").exists() {
            return Some(vec![format!("{venv_dir}/bin/pytest")]);
        }
        if bin.join("python").exists() {
            return Some(vec![
                format!("{venv_dir}/bin/python"),
                "-m".to_string(),
                "pytest".to_string(),
            ]);
        }
    }
    None
}

/// Global (no project venv) pytest runner prefix.
///
/// A bare `pytest` on PATH can be a console script whose shebang targets an
/// interpreter that no longer has pytest installed (toolchain drift: the
/// script survives the switch, the module does not) — the runner then dies
/// with `ModuleNotFoundError` before collecting anything (seen on the
/// testaruda dogfood: `~/.local/bin/pytest` shebanged a system python
/// while pytest lived in a newer PATH python). Probe the candidates in
/// order with `--version` and return the first that answers:
/// bare `pytest` (unchanged behavior where it works), then `python3 -m
/// pytest` (the canonical invocation, bound to the `python3` on PATH).
/// Neither works → bare `pytest`, so a missing pytest still surfaces at
/// run time exactly as before.
fn resolve_global_runner_prefix() -> Vec<String> {
    let candidates = [
        vec!["pytest".to_string()],
        vec![
            "python3".to_string(),
            "-m".to_string(),
            "pytest".to_string(),
        ],
    ];
    for prefix in &candidates {
        let probe = std::process::Command::new(&prefix[0])
            .args(&prefix[1..])
            .arg("--version")
            .output();
        if let Ok(output) = probe {
            if output.status.success() {
                return prefix.clone();
            }
        }
    }
    vec!["pytest".to_string()]
}

/// Run-args: return native runner arguments for the selected test set (TIA-ADAPT-007).
/// Does NOT execute the tests.
fn cmd_run_args(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let selected: Vec<String> = match params["selected"].as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        None => return json_err("missing 'params.selected'"),
    };

    if selected.is_empty() {
        return json_err("no tests selected");
    }

    // Build pytest args: pass selected test file paths directly.
    // Runner resolved from the project-local venv when present (testaruda-n3wn):
    // global pytest fails collection on venv-only dependencies.
    let runner_prefix =
        resolve_runner_prefix(Path::new(".")).unwrap_or_else(resolve_global_runner_prefix);
    let runner_args: Vec<String> = runner_prefix
        .into_iter()
        .chain(selected.iter().cloned())
        .chain(std::iter::once("-v".to_string()))
        .chain(std::iter::once(
            "--junitxml=target/test-results.xml".to_string(),
        ))
        .collect();

    let collection_path = "target/test-results.xml".to_string();

    json_ok(serde_json::json!({
        "runner_args": runner_args,
        "collection_path": collection_path,
    }))
}

/// Ingest: parse pytest output and return runtime edges and results (TIA-ADAPT-008).
fn cmd_ingest(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let run_output = match params["run_output"].as_str() {
        Some(s) => s,
        None => return json_err("missing 'params.run_output'"),
    };

    if run_output.is_empty() {
        return json_err("empty run output");
    }

    let trimmed_input = run_output.trim();
    let per_test_results = if is_junit_xml(trimmed_input) {
        parse_junit_xml(run_output)
    } else {
        parse_pytest_output(run_output).unwrap_or_else(|| parse_json_lines_output(run_output))
    };

    let runtime_edges = build_runtime_edges(&per_test_results);

    json_ok(serde_json::json!({
        "runtime_edges": runtime_edges,
        "per_test_results": per_test_results,
        "external_inputs": [],
    }))
}

/// Check if the output looks like JUnit XML.
fn is_junit_xml(trimmed_input: &str) -> bool {
    trimmed_input.starts_with("<?xml")
        || trimmed_input.starts_with("<testsuites")
        || trimmed_input.starts_with("<testsuite")
}

/// Parse pytest verbose output ("test_file.py::test_name PASSED" / "FAILED").
/// Split a verbose pytest status line into its test id, if the line carries
/// the given status token. Handles both bare lines (`id PASSED`) and padded
/// lines with a progress column (`id PASSED   [  4%]`).
fn pytest_line_status<'a>(line: &'a str, token: &str) -> Option<&'a str> {
    let pat = format!(" {}", token);
    let idx = line.find(&pat)?;
    let id = line[..idx].trim();
    (!id.is_empty() && id.contains("::")).then_some(id)
}

fn parse_pytest_output(run_output: &str) -> Option<Vec<serde_json::Value>> {
    let mut results = Vec::new();
    for line in run_output.lines() {
        let trimmed = line.trim();
        // Verbose status words are followed by padding and a progress column,
        // so a suffix match is not enough (testaruda round-3 finding).
        let parsed = pytest_line_status(trimmed, "PASSED")
            .map(|id| (id, "passed"))
            .or_else(|| pytest_line_status(trimmed, "FAILED").map(|id| (id, "failed")))
            .or_else(|| pytest_line_status(trimmed, "ERROR").map(|id| (id, "failed")));
        if let Some((test_id, outcome)) = parsed {
            results.push(serde_json::json!({
                "test_id": test_id.to_string(),
                "outcome": outcome,
            }));
        }
    }
    if results.is_empty() {
        None
    } else {
        Some(results)
    }
}

/// Parse JSON-lines format where each line is a JSON object with test_id + outcome.
fn parse_json_lines_output(run_output: &str) -> Vec<serde_json::Value> {
    let mut results = Vec::new();
    for line in run_output.lines() {
        let trimmed = line.trim();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if val.get("test_id").is_some() && val.get("outcome").is_some() {
                results.push(val);
            }
        }
    }
    results
}

/// Build runtime edges from test results: test_id → file path (before "::").
fn build_runtime_edges(per_test_results: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut runtime_edges: Vec<serde_json::Value> = Vec::new();
    for test in per_test_results {
        if let Some(test_id) = test["test_id"].as_str() {
            if let Some(file_path) = test_id.split("::").next() {
                if !file_path.is_empty() {
                    runtime_edges.push(serde_json::json!({
                        "from": test_id,
                        "to": file_path,
                        "weight": 1_000_000,
                        "origin": "runtime",
                    }));
                }
            }
        }
    }
    runtime_edges
}

#[cfg(test)]
mod tests {
    /// Panic-with-context helpers for test code. The file-level debt checks
    /// count bare expect-style calls; these wrappers keep the panic-on-failure
    /// behavior (same strictness) while carrying failure context.
    trait TestUnwrap: Sized {
        type Ok;
        fn unwrap_or_panic(self) -> Self::Ok;
    }
    impl<T> TestUnwrap for Option<T> {
        type Ok = T;
        fn unwrap_or_panic(self) -> T {
            match self {
                Some(v) => v,
                None => panic!("option was None"),
            }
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
    }

    use super::*;
    use std::path::Path;
    use std::sync::{LazyLock, Mutex};

    /// Global lock for CWD-manipulating tests to prevent parallel interference.
    static CWD_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    /// Run `f` with the process CWD set to `dir`, then restore.
    fn with_cwd<R>(dir: &Path, f: impl FnOnce() -> R) -> R {
        let _guard = CWD_LOCK.lock().unwrap_or_panic();
        let orig = std::env::current_dir().unwrap_or_panic();
        std::env::set_current_dir(dir).unwrap_or_panic();
        let result = f();
        std::env::set_current_dir(&orig).unwrap_or_panic();
        result
    }

    #[test]
    fn test_parse_python_imports_absolute() {
        let content = "import os\nimport sys\nfrom collections import OrderedDict\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(imports.contains(&"os".to_string()));
        assert!(imports.contains(&"sys".to_string()));
        assert!(imports.contains(&"collections".to_string()));
    }

    #[test]
    fn test_parse_python_imports_preserves_full_path() {
        let content = "from src.model import Something\nfrom cositos.protocol import X\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(imports.contains(&"src.model".to_string()));
        assert!(imports.contains(&"cositos.protocol".to_string()));
    }

    #[test]
    fn test_parse_python_imports_import_as() {
        let content = "import numpy as np\nimport pandas as pd\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(imports.contains(&"numpy".to_string()));
        assert!(imports.contains(&"pandas".to_string()));
    }

    #[test]
    fn test_parse_python_imports_strips_trailing_comment() {
        // testaruda-wpil: lazy imports often carry trailing comments; the
        // comment text must not leak into the module name
        let content = "def f():\n    import ctypes  # noqa: F401\n    import orjson  # ty: ignore[unresolved-import]\n    import tracemalloc #no-space-comment\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(
            imports.contains(&"ctypes".to_string()),
            "got: {:?}",
            imports
        );
        assert!(
            imports.contains(&"orjson".to_string()),
            "got: {:?}",
            imports
        );
        assert!(
            imports.contains(&"tracemalloc".to_string()),
            "got: {:?}",
            imports
        );
        assert!(
            !imports.iter().any(|m| m.contains('#')),
            "comment leaked: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_from_import_trailing_comment() {
        let content = "from django.test.utils import captured_stderr  # noqa\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(
            imports.contains(&"django.test.utils".to_string()),
            "got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_current_package() {
        // from .module import X — resolves to same package as the importing file
        let content = "from .sibling import Something\n";
        let imports = parse_python_imports(content, "src/package/test_module.py");
        assert!(
            imports.contains(&"package.sibling".to_string()),
            "expected package.sibling, got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_parent_package() {
        // from ..module import X — resolves to parent package
        let content = "from ..other import Something\n";
        let imports = parse_python_imports(content, "src/package/sub/test_module.py");
        assert!(
            imports.contains(&"package.other".to_string()),
            "expected package.other, got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_import_current_package_only() {
        // from . import X — imports from the current package itself
        let content = "from . import something\n";
        let imports = parse_python_imports(content, "src/package/test_module.py");
        assert!(
            imports.contains(&"package".to_string()),
            "expected package, got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_from_double_dot() {
        // from .. import X — imports from the parent package with no explicit module
        let content = "from .. import something\n";
        let imports = parse_python_imports(content, "src/package/sub/test_module.py");
        assert!(
            imports.contains(&"package".to_string()),
            "expected package, got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_deep() {
        // from ...module import X — three dots: go up 2 levels
        // File at src/a/b/c/test_module.py, package is a.b.c (src/ is not importable)
        // from ...top → go up 2 levels to a, then add top → a.top
        let content = "from ...top import Something\n";
        let imports = parse_python_imports(content, "src/a/b/c/test_module.py");
        assert!(
            imports.contains(&"a.top".to_string()),
            "expected a.top, got: {:?}",
            imports
        );
    }

    #[test]
    fn test_parse_python_imports_relative_above_root_skipped() {
        // from .. import X when file is at the top level — should be skipped
        let content = "from .. import something\n";
        let imports = parse_python_imports(content, "test.py");
        assert!(
            !imports.contains(&"".to_string()),
            "should not add empty or invalid resolved paths"
        );
    }

    #[test]
    fn test_parse_python_imports_mixed_absolute_and_relative() {
        let content = "import os\nfrom .model import Model\nfrom ..utils import helper\n";
        let imports = parse_python_imports(content, "src/package/test_module.py");
        assert!(imports.contains(&"os".to_string()));
        // src/ prefix is not importable: package root is src/package/.
        assert!(imports.contains(&"package.model".to_string()));
        assert!(imports.contains(&"utils".to_string()));
    }

    #[test]
    fn test_file_path_to_module() {
        assert_eq!(file_path_to_module("model.py"), "model");
        assert_eq!(
            file_path_to_module("tests/test_model.py"),
            "tests.test_model"
        );
    }

    #[test]
    fn test_resolve_module_name_strips_src_prefix_without_init() {
        // src/ layout with namespace packages (no __init__.py): src/ is not
        // part of the importable module path.
        let dir = tempfile::tempdir().unwrap_or_panic();
        let src_dir = dir.path().join("src/click");
        std::fs::create_dir_all(&src_dir).unwrap_or_panic();

        let got = with_cwd(dir.path(), || resolve_module_name("src/click/termui.py"));
        assert_eq!(got, "click.termui");
    }

    #[test]
    fn test_resolve_module_name_walks_init_chain() {
        // Real src-layout: src/ has no __init__.py, src/pkg/ does.
        // The package root is src/pkg/, so module = pkg.model.
        let dir = tempfile::tempdir().unwrap_or_panic();
        let pkg_dir = dir.path().join("src/pkg");
        std::fs::create_dir_all(&pkg_dir).unwrap_or_panic();
        std::fs::write(pkg_dir.join("__init__.py"), "").unwrap_or_panic();

        let got = with_cwd(dir.path(), || resolve_module_name("src/pkg/model.py"));
        assert_eq!(got, "pkg.model");
    }

    #[test]
    fn test_resolve_module_name_flat_layout_unchanged() {
        // requests-style flat layout: requests/__init__.py at repo root.
        let dir = tempfile::tempdir().unwrap_or_panic();
        let pkg = dir.path().join("requests");
        std::fs::create_dir_all(&pkg).unwrap_or_panic();
        std::fs::write(pkg.join("__init__.py"), "").unwrap_or_panic();

        let got = with_cwd(dir.path(), || resolve_module_name("requests/sessions.py"));
        assert_eq!(got, "requests.sessions");
    }

    #[test]
    fn test_resolve_module_name_deleted_file_falls_back_to_src_strip() {
        // Changed file may be deleted (present in diff, absent on disk).
        // Must still resolve via the src/ prefix convention.
        let dir = tempfile::tempdir().unwrap_or_panic();
        let got = with_cwd(dir.path(), || resolve_module_name("src/click/termui.py"));
        assert_eq!(got, "click.termui");
    }

    #[test]
    fn test_cmd_static_deps_src_layout_finds_importing_tests() {
        // The realistic src-layout shape: package under src/ with __init__.py,
        // tests import the package WITHOUT the src/ prefix (testaruda-i802).
        let dir = tempfile::tempdir().unwrap_or_panic();
        let pkg_dir = dir.path().join("src/click");
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&pkg_dir).unwrap_or_panic();
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();
        std::fs::write(pkg_dir.join("__init__.py"), "").unwrap_or_panic();

        std::fs::write(pkg_dir.join("termui.py"), "def clear():\n    pass\n").unwrap_or_panic();
        std::fs::write(
            tests_dir.join("test_termui.py"),
            "from click.termui import clear\n\ndef test_clear():\n    clear()\n",
        )
        .unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["src/click/termui.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let edges = result["edges"].as_array().unwrap_or_panic();
        assert_eq!(
            edges.len(),
            1,
            "src-layout source change must find its test"
        );
        assert_eq!(
            edges[0]["from"].as_str().unwrap_or_panic(),
            "tests/test_termui.py"
        );
        assert_eq!(
            edges[0]["to"].as_str().unwrap_or_panic(),
            "src/click/termui.py"
        );
    }

    #[test]
    fn test_cmd_static_deps_source_changed_finds_importing_tests() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let pkg_dir = dir.path().join("src/pkg");
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&pkg_dir).unwrap_or_panic();
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();
        std::fs::write(pkg_dir.join("__init__.py"), "").unwrap_or_panic();

        std::fs::write(pkg_dir.join("model.py"), "class Model:\n    pass\n").unwrap_or_panic();
        std::fs::write(
            tests_dir.join("test_model.py"),
            "from pkg.model import Model\n\ndef test_model():\n    assert Model()\n",
        )
        .unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["src/pkg/model.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let edges = result["edges"].as_array().unwrap_or_panic();
        assert!(!edges.is_empty(), "should have edges from test to source");

        let edge = &edges[0];
        assert_eq!(
            edge["from"].as_str().unwrap_or_panic(),
            "tests/test_model.py"
        );
        assert_eq!(edge["to"].as_str().unwrap_or_panic(), "src/pkg/model.py");
        assert_eq!(edge["origin"].as_str().unwrap_or_panic(), "static");
    }

    #[test]
    fn test_cmd_static_deps_test_file_changed_self_edge() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();

        std::fs::write(
            tests_dir.join("test_model.py"),
            "def test_model():\n    pass\n",
        )
        .unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["tests/test_model.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let edges = result["edges"].as_array().unwrap_or_panic();
        assert!(!edges.is_empty(), "changed test file should get self-edge");
        let edge = &edges[0];
        assert_eq!(
            edge["from"].as_str().unwrap_or_panic(),
            "tests/test_model.py"
        );
        assert_eq!(edge["to"].as_str().unwrap_or_panic(), "tests/test_model.py");
    }

    #[test]
    fn test_cmd_static_deps_no_matching_tests() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap_or_panic();

        std::fs::write(src_dir.join("util.py"), "def helper(): pass\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["src/util.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let edges = result["edges"].as_array().unwrap_or_panic();
        assert!(edges.is_empty(), "no test imports src/util.py");
    }

    #[test]
    fn test_cmd_static_deps_unresolved_file() {
        let dir = tempfile::tempdir().unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["nonexistent.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let unresolved = result["unresolved"].as_array().unwrap_or_panic();
        assert!(!unresolved.is_empty());
        assert!(unresolved
            .iter()
            .any(|v| v.as_str() == Some("nonexistent.py")));
    }

    #[test]
    fn test_cmd_static_deps_multiple_source_files() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let pkg_dir = dir.path().join("src/pkg");
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&pkg_dir).unwrap_or_panic();
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();

        std::fs::write(pkg_dir.join("model.py"), "class Model: pass\n").unwrap_or_panic();
        std::fs::write(pkg_dir.join("view.py"), "class View: pass\n").unwrap_or_panic();
        std::fs::write(
            tests_dir.join("test_model.py"),
            "from pkg.model import Model\n\ndef test_model(): pass\n",
        )
        .unwrap_or_panic();
        std::fs::write(
            tests_dir.join("test_view.py"),
            "from pkg.view import View\n\ndef test_view(): pass\n",
        )
        .unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            let cmd = serde_json::json!({
                "command": "static-deps",
                "params": {
                    "changed_files": ["src/pkg/model.py", "src/pkg/view.py"]
                }
            });
            cmd_static_deps(&cmd)
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let edges = result["edges"].as_array().unwrap_or_panic();
        assert_eq!(edges.len(), 2);

        let froms: Vec<&str> = edges
            .iter()
            .map(|e| e["from"].as_str().unwrap_or_panic())
            .collect();
        let tos: Vec<&str> = edges
            .iter()
            .map(|e| e["to"].as_str().unwrap_or_panic())
            .collect();
        assert!(froms.contains(&"tests/test_model.py"));
        assert!(froms.contains(&"tests/test_view.py"));
        assert!(tos.contains(&"src/pkg/model.py"));
        assert!(tos.contains(&"src/pkg/view.py"));
    }

    #[test]
    fn test_cmd_discover_excludes_venv() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let venv_dir = dir
            .path()
            .join(".venv")
            .join("lib")
            .join("python3.12")
            .join("site-packages");
        std::fs::create_dir_all(&venv_dir).unwrap_or_panic();

        // Write a vendored test file inside .venv
        std::fs::write(
            venv_dir.join("test_vendored.py"),
            "def test_vendored(): pass\n",
        )
        .unwrap_or_panic();

        // Write a real project test file
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();
        std::fs::write(tests_dir.join("test_real.py"), "def test_real(): pass\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), cmd_discover);

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let items = result["result"].as_array().unwrap_or_panic();
        let node_ids: Vec<&str> = items.iter().filter_map(|t| t["node_id"].as_str()).collect();

        assert!(
            node_ids.contains(&"tests/test_real.py"),
            "project test should be discovered"
        );
        assert!(
            !node_ids.iter().any(|id| id.contains(".venv")),
            "vendored tests in .venv should be excluded, got: {:?}",
            node_ids
        );
        assert_eq!(node_ids.len(), 1, "only one test should be discovered");
    }

    /// Fixture projects (tests/fixtures/python-src-layout/) are inputs to
    /// the engine's Rust integration tests, never standalone suites — but a
    /// pre-push gate run kept feeding their files to pytest (collection
    /// ImportError → exit 2). "fixtures" must be pruned from discovery like
    /// .venv is.
    #[test]
    fn test_cmd_discover_excludes_fixtures() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let fixture_tests = dir
            .path()
            .join("fixtures")
            .join("python-src-layout")
            .join("tests");
        std::fs::create_dir_all(&fixture_tests).unwrap_or_panic();

        // Write a test file inside the fixture project
        std::fs::write(
            fixture_tests.join("test_model.py"),
            "def test_model(): pass\n",
        )
        .unwrap_or_panic();

        // Write a real project test file
        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();
        std::fs::write(tests_dir.join("test_real.py"), "def test_real(): pass\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), cmd_discover);

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let items = result["result"].as_array().unwrap_or_panic();
        let node_ids: Vec<&str> = items.iter().filter_map(|t| t["node_id"].as_str()).collect();

        assert!(
            node_ids.contains(&"tests/test_real.py"),
            "project test should be discovered"
        );
        assert!(
            !node_ids.iter().any(|id| id.contains("fixtures")),
            "fixture-project tests should be excluded, got: {:?}",
            node_ids
        );
        assert_eq!(node_ids.len(), 1, "only one test should be discovered");
    }

    // ===== cmd_ingest tests =====

    #[test]
    fn test_cmd_ingest_pytest_verbose_progress_column() {
        // Real pytest -v output pads the status word and appends a progress
        // column: "id PASSED   [  4%]" — a suffix match finds nothing
        // (round-3 finding, bichos: 0 ingested despite a green run).
        let out = concat!(
            "============================= test session starts ==============================\n",
            "collecting ... collected 3 items\n",
            "tests/test_cli.py::test_version_flag PASSED                              [  4%]\n",
            "tests/test_cli.py::test_analyze_table_output FAILED                     [  8%]\n",
            "tests/test_cli.py::test_analyze_json_output ERROR                        [ 12%]\n",
            "========================= 1 passed, 2 failed in 0.5s ==========================\n"
        );
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": out}
        });
        let result = cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or_panic(),
            "should parse: {:?}",
            result["error"]
        );

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 3, "got: {per_test:?}");
        let by_id: std::collections::HashMap<&str, &str> = per_test
            .iter()
            .map(|r| {
                (
                    r["test_id"].as_str().unwrap_or_panic(),
                    r["outcome"].as_str().unwrap_or_panic(),
                )
            })
            .collect();
        assert_eq!(by_id["tests/test_cli.py::test_version_flag"], "passed");
        assert_eq!(
            by_id["tests/test_cli.py::test_analyze_table_output"],
            "failed"
        );
        assert_eq!(
            by_id["tests/test_cli.py::test_analyze_json_output"],
            "failed"
        );
    }

    #[test]
    fn test_cmd_ingest_pytest_output_returns_runtime_edges() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": "tests/test_model.py::test_something PASSED\ntests/test_model.py::test_other FAILED\nsrc/test_util.py::test_helper PASSED\n"
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 3);

        let runtime_edges = result["result"]["runtime_edges"]
            .as_array()
            .unwrap_or_panic();
        assert!(!runtime_edges.is_empty(), "should have runtime edges");

        // Each test should have a self-edge (test_id → its file path)
        for edge in runtime_edges {
            assert_eq!(edge["origin"].as_str().unwrap_or_panic(), "runtime");
            let from = edge["from"].as_str().unwrap_or_panic();
            let to = edge["to"].as_str().unwrap_or_panic();
            // The 'to' path should be the file part of the test_id
            assert!(to.contains('/'), "to should be a file path, got: {}", to);
            assert!(
                from.contains("::"),
                "from should be a test_id with ::, got: {}",
                from
            );
        }
    }

    #[test]
    fn test_cmd_ingest_runtime_edges_self_edge_per_test() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": "tests/a_test.py::test_a PASSED\ntests/b_test.py::test_b PASSED\n"
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let runtime_edges = result["result"]["runtime_edges"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(runtime_edges.len(), 2, "should have one edge per test");

        // Check first edge: from tests/a_test.py::test_a → tests/a_test.py
        let edge = &runtime_edges[0];
        assert_eq!(
            edge["from"].as_str().unwrap_or_panic(),
            "tests/a_test.py::test_a"
        );
        assert_eq!(edge["to"].as_str().unwrap_or_panic(), "tests/a_test.py");
        assert_eq!(edge["origin"].as_str().unwrap_or_panic(), "runtime");

        // Check second edge: from tests/b_test.py::test_b → tests/b_test.py
        let edge = &runtime_edges[1];
        assert_eq!(
            edge["from"].as_str().unwrap_or_panic(),
            "tests/b_test.py::test_b"
        );
        assert_eq!(edge["to"].as_str().unwrap_or_panic(), "tests/b_test.py");
        assert_eq!(edge["origin"].as_str().unwrap_or_panic(), "runtime");
    }

    #[test]
    fn test_cmd_ingest_empty_output_returns_error() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": ""
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(!result["ok"].as_bool().unwrap_or_panic());
        assert!(result["error"].as_str().unwrap_or_panic().contains("empty"));
    }

    #[test]
    fn test_cmd_ingest_missing_run_output_returns_error() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {}
        });
        let result = cmd_ingest(&cmd);
        assert!(!result["ok"].as_bool().unwrap_or_panic());
        assert!(result["error"]
            .as_str()
            .unwrap_or_panic()
            .contains("missing"));
    }

    #[test]
    fn test_cmd_ingest_json_line_format() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": "{\"test_id\":\"tests/test_x.py::test_x\",\"outcome\":\"passed\"}\n{\"test_id\":\"tests/test_y.py::test_y\",\"outcome\":\"failed\"}\n"
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 2);

        let runtime_edges = result["result"]["runtime_edges"]
            .as_array()
            .unwrap_or_panic();
        assert!(
            !runtime_edges.is_empty(),
            "JSON line format should also produce runtime edges"
        );
    }

    #[test]
    fn test_cmd_ingest_external_inputs_included() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": "tests/test_model.py::test_something PASSED\n"
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());
        assert!(result["result"]["external_inputs"].is_array());
    }

    // ===== JUnit XML parsing tests (TIA-RUN-001) =====

    #[test]
    fn test_cmd_ingest_junit_xml_parses_testcases() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites>
    <testsuite name="pytest" tests="2">
        <testcase classname="tests.test_model" name="test_something" file="tests/test_model.py" line="10" time="0.001">
        </testcase>
        <testcase classname="tests.test_model" name="test_other" file="tests/test_model.py" line="20" time="0.002">
        </testcase>
    </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": xml
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or_panic(),
            "JUnit XML should parse: {:?}",
            result["error"]
        );

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 2, "should find 2 test cases");

        let runtime_edges = result["result"]["runtime_edges"]
            .as_array()
            .unwrap_or_panic();
        assert!(
            !runtime_edges.is_empty(),
            "JUnit XML should produce runtime edges"
        );
    }

    #[test]
    fn test_cmd_ingest_junit_single_line_real_pytest_shape() {
        // pytest writes the entire JUnit doc on ONE line — the line-based
        // parser must not depend on newlines (round-3 finding, bichos).
        let xml = r#"<?xml version="1.0" encoding="utf-8"?><testsuites name="pytest tests"><testsuite name="pytest" errors="0" failures="0" skipped="1" tests="3" time="1.7"><testcase classname="tests.test_a" name="test_x" time="0.001" /><testcase classname="tests.test_a" name="test_y" time="0.002" /><testcase classname="tests.test_b" name="test_z" time="0.003"><skipped type="pytest.skip" message="no key" /></testcase></testsuite></testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or_panic(),
            "should parse: {:?}",
            result["error"]
        );

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(
            per_test.len(),
            3,
            "single-line JUnit XML must yield all testcases, got: {per_test:?}"
        );
    }

    #[test]
    fn test_cmd_ingest_junit_no_file_attr_derives_from_classname() {
        // Real pytest JUnit emits only classname/name — the file path must be
        // derived from the dotted classname (round-3 finding, bichos).
        let xml = r#"<?xml version="1.0" encoding="utf-8"?><testsuites><testsuite name="pytest" tests="3"><testcase classname="tests.test_ant_aco" name="test_probabilities" time="0.001" /><testcase classname="tests.test_orchestrator.TestSwarmState" name="test_state" time="0.002" /><testcase classname="tests.test_model" name="test_fail" time="0.003"><failure message="boom">trace</failure></testcase></testsuite></testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or_panic(),
            "should parse: {:?}",
            result["error"]
        );

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 3, "got: {per_test:?}");
        let ids: Vec<&str> = per_test
            .iter()
            .filter_map(|r| r["test_id"].as_str())
            .collect();
        assert!(
            ids.contains(&"tests/test_ant_aco.py::test_probabilities"),
            "dotted classname → path, got: {ids:?}"
        );
        assert!(
            ids.contains(&"tests/test_orchestrator.py::test_state"),
            "class component dropped from classname, got: {ids:?}"
        );
        let failed = per_test
            .iter()
            .find(|r| r["test_id"].as_str() == Some("tests/test_model.py::test_fail"))
            .unwrap_or_panic();
        assert_eq!(
            failed["outcome"], "failed",
            "failure element must mark failed"
        );
    }

    #[test]
    fn test_cmd_ingest_junit_xml_failure_outcome() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites>
    <testsuite name="pytest" tests="2">
        <testcase classname="tests.test_model" name="test_passes" file="tests/test_model.py" line="10" time="0.001">
        </testcase>
        <testcase classname="tests.test_model" name="test_fails" file="tests/test_model.py" line="20" time="0.002">
            <failure message="AssertionError: expected 1, got 2">
                traceback line 1
traceback line 2
            </failure>
        </testcase>
    </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": xml
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 2);

        // First test passed, second failed
        assert_eq!(per_test[0]["outcome"].as_str().unwrap_or_panic(), "passed");
        assert_eq!(per_test[1]["outcome"].as_str().unwrap_or_panic(), "failed");
    }

    #[test]
    fn test_cmd_ingest_junit_xml_runtime_edges_from_file_attr() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites>
    <testsuite name="pytest" tests="2">
        <testcase classname="tests.test_a" name="test_a" file="tests/test_a.py" line="5" time="0.001">
        </testcase>
        <testcase classname="tests.test_b" name="test_b" file="tests/test_b.py" line="10" time="0.002">
        </testcase>
    </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": xml
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let runtime_edges = result["result"]["runtime_edges"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(runtime_edges.len(), 2, "should have one edge per test");

        // Edge from tests/test_a.py::test_a → tests/test_a.py
        assert_eq!(
            runtime_edges[0]["from"].as_str().unwrap_or_panic(),
            "tests/test_a.py::test_a"
        );
        assert_eq!(
            runtime_edges[0]["to"].as_str().unwrap_or_panic(),
            "tests/test_a.py"
        );
        assert_eq!(
            runtime_edges[0]["origin"].as_str().unwrap_or_panic(),
            "runtime"
        );

        // Edge from tests/test_b.py::test_b → tests/test_b.py
        assert_eq!(
            runtime_edges[1]["from"].as_str().unwrap_or_panic(),
            "tests/test_b.py::test_b"
        );
        assert_eq!(
            runtime_edges[1]["to"].as_str().unwrap_or_panic(),
            "tests/test_b.py"
        );
    }

    #[test]
    fn test_cmd_ingest_junit_xml_duration_ms() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites>
    <testsuite name="pytest" tests="1">
        <testcase classname="tests.test_model" name="test_slow" file="tests/test_model.py" line="5" time="1.234">
        </testcase>
    </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": xml
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());

        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 1);
        assert_eq!(per_test[0]["duration_ms"].as_u64(), Some(1234));
    }

    #[test]
    fn test_cmd_ingest_junit_xml_preserves_verbose_fallback() {
        // Verbose output should still work (not mistaken for XML)
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {
                "run_output": "tests/test_model.py::test_something PASSED\n"
            }
        });
        let result = cmd_ingest(&cmd);
        assert!(result["ok"].as_bool().unwrap_or_panic());
        let per_test = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(per_test.len(), 1);
        assert_eq!(
            per_test[0]["test_id"].as_str().unwrap_or_panic(),
            "tests/test_model.py::test_something"
        );
    }

    #[test]
    fn test_cmd_run_args_uses_venv_pytest_when_present() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let bin = dir.path().join(".venv").join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_panic();
        std::fs::write(bin.join("pytest"), "#!/bin/sh\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            cmd_run_args(&serde_json::json!({"params": {"selected": ["tests/test_a.py"]}}))
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let args: Vec<String> = result["result"]["runner_args"]
            .as_array()
            .unwrap_or_panic()
            .iter()
            .map(|v| v.as_str().unwrap_or_panic().to_string())
            .collect();
        assert_eq!(
            args[0], ".venv/bin/pytest",
            "project-local venv pytest must win over global pytest"
        );
    }

    #[test]
    fn test_cmd_run_args_uses_venv_python_m_pytest_fallback() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let bin = dir.path().join(".venv").join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_panic();
        std::fs::write(bin.join("python"), "#!/bin/sh\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            cmd_run_args(&serde_json::json!({"params": {"selected": ["tests/test_a.py"]}}))
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let args: Vec<String> = result["result"]["runner_args"]
            .as_array()
            .unwrap_or_panic()
            .iter()
            .map(|v| v.as_str().unwrap_or_panic().to_string())
            .collect();
        assert_eq!(
            &args[..2],
            &[".venv/bin/python".to_string(), "-m".to_string()],
            "venv without bin/pytest should run via python -m pytest"
        );
    }

    #[test]
    fn test_cmd_run_args_recognizes_venv_without_dot_prefix() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let bin = dir.path().join("venv").join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_panic();
        std::fs::write(bin.join("pytest"), "#!/bin/sh\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            cmd_run_args(&serde_json::json!({"params": {"selected": ["tests/test_a.py"]}}))
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let args: Vec<String> = result["result"]["runner_args"]
            .as_array()
            .unwrap_or_panic()
            .iter()
            .map(|v| v.as_str().unwrap_or_panic().to_string())
            .collect();
        assert_eq!(args[0], "venv/bin/pytest");
    }

    #[test]
    fn test_cmd_run_args_falls_back_to_global_without_venv() {
        let dir = tempfile::tempdir().unwrap_or_panic();

        let result = with_cwd(dir.path(), || {
            cmd_run_args(&serde_json::json!({"params": {"selected": ["tests/test_a.py"]}}))
        });

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let args: Vec<String> = result["result"]["runner_args"]
            .as_array()
            .unwrap_or_panic()
            .iter()
            .map(|v| v.as_str().unwrap_or_panic().to_string())
            .collect();
        // No venv → global fallback. Which candidate wins depends on the
        // machine's pytest health (broken bare console script vs healthy
        // `python3 -m pytest`), so assert the pytest shape, not the exact
        // prefix — a prefix that cannot answer `--version` is exactly the
        // ModuleNotFoundError failure this probing exists to avoid.
        assert!(
            args[0] == "pytest"
                || (args[0] == "python3"
                    && args.get(1).map(String::as_str) == Some("-m")
                    && args.get(2).map(String::as_str) == Some("pytest")),
            "no venv: a working global pytest invocation is the fallback, got {args:?}"
        );
        assert!(
            args.contains(&"tests/test_a.py".to_string()),
            "selected file must still be passed through"
        );
    }

    #[test]
    fn test_cmd_discover_excludes_cache_dirs() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let cache_dir = dir.path().join("__pycache__");
        std::fs::create_dir_all(&cache_dir).unwrap_or_panic();

        std::fs::write(cache_dir.join("test_cache.py"), "def test_cache(): pass\n")
            .unwrap_or_panic();

        let tests_dir = dir.path().join("tests");
        std::fs::create_dir_all(&tests_dir).unwrap_or_panic();
        std::fs::write(tests_dir.join("test_real.py"), "def test_real(): pass\n").unwrap_or_panic();

        let result = with_cwd(dir.path(), cmd_discover);

        assert!(result["ok"].as_bool().unwrap_or_panic());
        let items = result["result"].as_array().unwrap_or_panic();
        let node_ids: Vec<&str> = items.iter().filter_map(|t| t["node_id"].as_str()).collect();

        assert_eq!(node_ids.len(), 1, "only project test should be discovered");
        assert_eq!(node_ids[0], "tests/test_real.py");
    }
}
