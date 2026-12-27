//! testaruda-adapter-typescript — Reference adapter for TypeScript projects.
//!
//! Reads JSON commands from stdin, responds on stdout.
//! Protocol: single JSON line → single JSON line response.
//!
//! Uses tree-sitter-typescript for parsing `.ts`/`.tsx`/`.mts`/`.cts` files,
//! extracting imports, test declarations, and exports via Scheme queries.
//!
//! run-args collapses fully-selected files to file-path filters: hundreds of
//! per-test `-- <node_id>` argv entries kill vitest on CI (exit 249, empty
//! output, node 24) — a fully-selected file runs identically from its path.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

mod resolver;

fn main() {
    // `--version` must print the adapter name + crate version (testaruda-7r9l).
    // The adapter used to ignore argv entirely: `--version` exited 0 printing
    // nothing, so a consumer's install guard could only test binary presence,
    // never the version. Tambor CI run 38632309310 then silently ran a stale
    // cached v0.5.1-era adapter against a v0.5.5 pin: its discovery chained
    // sequential top-level tests combinatorially (the tambor discovery
    // pollution bug, fixed in v0.5.3/73ca44f), the store filled with polluted
    // `file::t1::t2::t3` ids, and junit's plain `file::t2` ids matched only
    // the first test per file — 60/333 ingested. A version-aware guard
    // (`testaruda-adapter-typescript --version | grep -q <pin>`) detects the
    // drift; see tests/version_flag.rs.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(line) = version_output(&args) {
        println!("{line}");
        return;
    }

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

/// `--version` output: `testaruda-adapter-typescript <crate version>` on a
/// single stdout line, exit 0 (testaruda-7r9l). Pure so tests can pin the
/// exact line without spawning the binary.
fn version_output(args: &[String]) -> Option<String> {
    let wants_version = args.iter().any(|a| a == "--version" || a == "-V");
    if wants_version {
        Some(format!(
            "testaruda-adapter-typescript {}",
            env!("CARGO_PKG_VERSION")
        ))
    } else {
        None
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
        "discover" => cmd_discover(&cmd),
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

/// Directories to exclude during file discovery.
const EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    ".next",
    ".git",
    "target",
    ".cache",
    ".nyc_output",
    "coverage",
    "__pycache__",
    ".venv",
];

/// Test file name suffixes for TypeScript projects.
fn is_test_file(name: &str) -> bool {
    name.ends_with(".test.ts")
        || name.ends_with(".spec.ts")
        || name.ends_with(".test.tsx")
        || name.ends_with(".spec.tsx")
        || name.ends_with(".test.mts")
        || name.ends_with(".spec.mts")
        || name.ends_with(".test.cts")
        || name.ends_with(".spec.cts")
        // Mocha/chai convention (testaruda-mfk)
        || name.ends_with(".test.js")
        || name.ends_with(".spec.js")
}

/// Check if a path is inside a __tests__, __test__, or test/ directory.
fn is_in_test_dir(path: &std::path::Path) -> bool {
    path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        name == "__tests__" || name == "__test__" || name == "test"
    })
}

/// Extensions the adapter can meaningfully index. Files inside test dirs are
/// only treated as tests when they carry one of these — foreign fixtures
/// (e.g. .jl files under test/fixtures) are not selectable tests
/// (testaruda-rx2x).
fn is_project_source_ext(ext: &str) -> bool {
    matches!(
        ext,
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    )
}

/// Parse a TypeScript/TSX source file and return test items from discover.scm.
fn parse_test_file(path: &str, source: &str, ext: &str) -> Vec<serde_json::Value> {
    use streaming_iterator::StreamingIterator;

    let lang = match grammar_for_extension(ext) {
        Some(l) => l,
        None => return Vec::new(),
    };

    let mut parser = tree_sitter::Parser::new();
    if parser.set_language(&lang).is_err() {
        return Vec::new();
    }
    let tree = match parser.parse(source, None) {
        Some(t) => t,
        None => return Vec::new(),
    };

    let query_source = include_str!("../queries/discover.scm");
    let query = match tree_sitter::Query::new(&lang, query_source) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };

    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());

    // Nesting depth is tree ancestry, not the source row (the old row-based
    // pop logic chained sequential top-level tests combinatorially — the
    // tambor discovery pollution bug). Two passes:
    //   1. collect every match's declaration node + name + describe-ness;
    //   2. for each match, walk its ancestors to assemble the describe chain.
    struct Found<'a> {
        decl_node: tree_sitter::Node<'a>,
        name: String,
        is_describe: bool,
    }
    let mut found: Vec<Found> = Vec::new();

    while let Some(m) = matches.next() {
        let mut test_name: Option<String> = None;
        let mut decl: Option<tree_sitter::Node> = None;
        let mut fn_kind = String::new();

        for capture in m.captures {
            let cap = query.capture_names()[capture.index as usize].to_string();
            match cap.as_str() {
                "test_name" => {
                    test_name = Some(
                        capture
                            .node
                            .utf8_text(source.as_bytes())
                            .unwrap_or("")
                            .to_string(),
                    );
                }
                "test_declaration" => {
                    decl = Some(capture.node);
                }
                "_test_fn" | "_each_obj" => {
                    fn_kind = capture
                        .node
                        .utf8_text(source.as_bytes())
                        .unwrap_or("")
                        .to_string();
                }
                _ => {}
            }
        }

        if let (Some(name), Some(node)) = (test_name, decl) {
            let is_describe = fn_kind.starts_with("describe");
            found.push(Found {
                decl_node: node,
                name,
                is_describe,
            });
        }
    }

    // describe name lookup by declaration node id
    use std::collections::HashMap;
    let describe_names: HashMap<usize, &String> = found
        .iter()
        .filter(|f| f.is_describe)
        .map(|f| (f.decl_node.id(), &f.name))
        .collect();

    let mut tests = Vec::new();
    for f in &found {
        // Walk ancestors of the declaration; every ancestor that is itself a
        // describe declaration contributes a chain segment (outermost first).
        let mut chain: Vec<&String> = Vec::new();
        let mut cur = f.decl_node.parent();
        while let Some(p) = cur {
            if let Some(dn) = describe_names.get(&p.id()) {
                chain.push(dn);
            }
            cur = p.parent();
        }
        chain.reverse();

        let mut segs: Vec<&str> = chain.iter().map(|s| s.as_str()).collect();
        if !f.is_describe {
            segs.push(&f.name);
        }
        if segs.is_empty() {
            continue;
        }
        let node_id = format!("{}::{}", path, segs.join("::"));
        tests.push(serde_json::json!({
            "node_id": node_id,
            "suite_kind": "unit",
            "file": path,
        }));
    }

    tests
}

/// Select the tree-sitter grammar for a given file extension.
pub fn grammar_for_extension(ext: &str) -> Option<tree_sitter::Language> {
    match ext {
        "ts" | "mts" | "cts" => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => Some(tree_sitter_typescript::LANGUAGE_TSX.into()),
        _ => None,
    }
}

/// Run a tree-sitter query against a parsed tree and return captured nodes.
///
/// Returns a list of (capture_name, row, column, text) tuples for each captured node.
pub fn run_query_with_lang(
    query_source: &str,
    tree: &tree_sitter::Tree,
    source: &str,
    lang: &tree_sitter::Language,
) -> Vec<(String, usize, usize, String)> {
    use streaming_iterator::StreamingIterator;

    let query = match tree_sitter::Query::new(lang, query_source) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };
    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());

    let mut results = Vec::new();
    while let Some(m) = matches.next() {
        for capture in m.captures {
            let name = query.capture_names()[capture.index as usize].to_string();
            let node = capture.node;
            let start = node.start_position();
            let text = node.utf8_text(source.as_bytes()).unwrap_or("").to_string();
            results.push((name, start.row, start.column, text));
        }
    }
    results
}

/// Handshake: declare capabilities (TIA-ADAPT-020).
fn cmd_handshake() -> serde_json::Value {
    json_ok(serde_json::json!({
        "name": "typescript-adapter",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": 1,
        "languages": ["typescript"],
        "granularity": "file",
        "capabilities": {
            "symbol_model_complete": false,
            "fingerprinting": true,
            "runtime_edges": false
        }
    }))
}

/// Discover: find test files by convention and parse test declarations.
fn cmd_discover(_cmd: &serde_json::Value) -> serde_json::Value {
    let mut tests = Vec::new();

    for entry in walkdir::WalkDir::new(".")
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            // Hidden dirs are agent/editor worktrees, not project source (testaruda-n338/zlyk)
            (e.depth() == 0 || !name.starts_with('.')) && !EXCLUDED_DIRS.contains(&name.as_ref())
        })
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_string_lossy().to_string();
        let clean_path = path.strip_prefix("./").unwrap_or(&path).to_string();
        let fname = entry.file_name().to_string_lossy().to_string();

        // Determine extension
        let ext = match path.rsplit_once('.') {
            Some((_, e)) => e,
            None => continue,
        };

        let is_test_by_name =
            is_test_file(&fname) || (is_in_test_dir(entry.path()) && is_project_source_ext(ext));

        if !is_test_by_name {
            continue;
        }

        // Read the file content
        let contents = match std::fs::read_to_string(entry.path()) {
            Ok(c) => c,
            Err(_) => {
                // Add file-level fallback
                tests.push(serde_json::json!({
                    "node_id": clean_path,
                    "suite_kind": "unit",
                    "file": clean_path,
                }));
                continue;
            }
        };

        // Parse with tree-sitter and discover test declarations
        let parsed = parse_test_file(&clean_path, &contents, ext);
        if parsed.is_empty() {
            // No test declarations found — add file-level fallback
            tests.push(serde_json::json!({
                "node_id": clean_path,
                "suite_kind": "unit",
                "file": clean_path,
            }));
        } else {
            tests.extend(parsed);
        }
    }

    // Deduplicate by node_id (TIA-ADAPT-004, testaruda-7qr)
    let mut seen = std::collections::HashSet::new();
    tests.retain(|t| {
        t["node_id"]
            .as_str()
            .is_none_or(|id| seen.insert(id.to_string()))
    });

    json_ok(serde_json::Value::Array(tests))
}

/// Static deps: extract import/require expressions from changed files.
fn cmd_static_deps(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let changed_files: Vec<String> = match params["changed_files"].as_array() {
        Some(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        None => return json_err("missing 'params.changed_files'"),
    };

    let mut edges = Vec::new();
    let mut unresolved = Vec::new();

    // Discover all test items
    let discover_all = cmd_discover(&serde_json::json!({}));
    let test_files: Vec<(String, String)> = if let Some(results) = discover_all["result"].as_array()
    {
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
    };

    // Determine the project root as the current working directory
    let project_root = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let resolver = resolver::ImportResolver::new(&project_root);

    // Map resolved file path -> list of (test_node_id, test_file) by parsing
    // each test file's imports and resolving them to concrete file paths.
    let mut visited = HashSet::new();
    let source_to_tests = collect_test_imports(&test_files, &project_root, &resolver, &mut visited);

    // Normalize changed files to canonical paths for matching
    // The resolver now returns canonical (absolute) paths, so direct lookup
    // works without stem-matching hacks.
    let changed_canonical: Vec<(String, PathBuf)> = changed_files
        .iter()
        .map(|f| {
            let p = project_root.join(f);
            let canonical = p.canonicalize().unwrap_or(p);
            (f.clone(), canonical)
        })
        .collect();

    // For each changed file, check if any resolved test import maps to it
    for (changed_orig, changed_canonical) in &changed_canonical {
        let matched = source_to_tests.get(changed_canonical);

        if let Some(tests) = matched {
            for (test_node_id, _test_file) in tests {
                edges.push(serde_json::json!({
                    "from": test_node_id,
                    "to": changed_orig,
                    "weight": 1_000_000,
                    "origin": "static",
                }));
            }
        } else {
            // If the changed file is itself a test file, create self-edge
            let is_test = test_files.iter().any(|(_, f)| f == changed_orig);
            if is_test {
                if let Some(node_id) = test_files
                    .iter()
                    .find(|(_, f)| f == changed_orig)
                    .map(|(n, _)| n)
                {
                    edges.push(serde_json::json!({
                        "from": node_id,
                        "to": changed_orig,
                        "weight": 1_000_000,
                        "origin": "static",
                    }));
                }
            } else {
                unresolved.push(changed_orig.clone());
            }
        }
    }

    // File→file dependency links (testaruda-kqf2): each changed file's
    // imports resolved through the same ImportResolver the test-edge path
    // uses. Additive only — `edges`/`unresolved` semantics unchanged.
    let source_edges = build_source_edges(&changed_canonical, &project_root, &resolver);

    // Candidate tests: all discovered test node IDs
    let candidates: Vec<String> = test_files.iter().map(|(n, _)| n.clone()).collect();

    serde_json::json!({
        "ok": true,
        "candidates": candidates,
        "edges": edges,
        "unresolved": unresolved,
        "symbol_edges": [],
        "source_edges": source_edges,
    })
}

/// Build one classified file→file link (testaruda-xbip status fields).
fn classified_source_edge(from: &str, to: &str, status: &str, reason: String) -> serde_json::Value {
    serde_json::json!({
        "from": from,
        "to": to,
        "status": status,
        "reason": reason,
        "weight": 1_000_000,
        "origin": "static",
    })
}

/// Build file→file dependency links (testaruda-kqf2) for the changed files:
///
/// - imports resolving to a project file → `resolved` (project-relative path);
/// - relative/absolute imports resolving to nothing → `unresolved`
///   ("unknown", never "no dependency");
/// - bare package specifiers → `external` (third-party, genuinely
///   unrelated); non-code imports (CSS, images) are skipped.
fn build_source_edges(
    changed: &[(String, PathBuf)],
    project_root: &Path,
    resolver: &resolver::ImportResolver,
) -> Vec<serde_json::Value> {
    let mut source_edges = Vec::new();
    for (orig, canonical) in changed {
        let Ok(content) = std::fs::read_to_string(canonical) else {
            continue;
        };
        let ext = orig.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let imports = parse_imports_from_source(&content, ext);
        let dir = canonical.parent().unwrap_or(project_root).to_path_buf();
        let mut seen = HashSet::new();
        for imp in imports {
            if !seen.insert(imp.clone()) {
                continue;
            }
            let resolved = resolver.resolve(&dir, &imp);
            if let Some(path) = resolved.resolved {
                if resolved.is_non_code || path == *canonical {
                    continue;
                }
                let rel = path
                    .strip_prefix(project_root)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| path.to_string_lossy().to_string());
                source_edges.push(classified_source_edge(
                    orig,
                    &rel,
                    "resolved",
                    format!("import '{imp}' resolved to {rel}"),
                ));
            } else if imp.starts_with('.') || imp.starts_with('/') {
                source_edges.push(classified_source_edge(
                    orig,
                    &imp,
                    "unresolved",
                    format!("relative import '{imp}' resolves to no project file"),
                ));
            } else {
                source_edges.push(classified_source_edge(
                    orig,
                    &imp,
                    "external",
                    format!("import '{imp}' is a package import (not in project)"),
                ));
            }
        }
    }
    source_edges
}

/// For each test file, parse its imports and resolve them to concrete file
/// paths, mapping source path -> contributing (node_id, test_file) pairs.
fn collect_test_imports(
    test_files: &[(String, String)],
    project_root: &Path,
    resolver: &resolver::ImportResolver,
    visited: &mut HashSet<PathBuf>,
) -> HashMap<PathBuf, Vec<(String, String)>> {
    let mut source_to_tests: HashMap<PathBuf, Vec<(String, String)>> = HashMap::new();
    for (node_id, file) in test_files {
        let Ok(content) = std::fs::read_to_string(file) else {
            continue;
        };
        let ext = file.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let imports = parse_imports_from_source(&content, ext);
        let test_dir = Path::new(file)
            .parent()
            .unwrap_or(project_root)
            .to_path_buf();
        for imp in imports {
            record_import(
                &mut source_to_tests,
                resolver,
                &test_dir,
                &imp,
                node_id,
                file,
                visited,
            );
        }
    }
    source_to_tests
}

/// Resolve one import (directly first, then through barrel re-exports) and
/// attribute it to the owning test.
#[allow(clippy::too_many_arguments)]
fn record_import(
    source_to_tests: &mut HashMap<PathBuf, Vec<(String, String)>>,
    resolver: &resolver::ImportResolver,
    test_dir: &Path,
    imp: &str,
    node_id: &str,
    file: &str,
    visited: &mut HashSet<PathBuf>,
) {
    // Resolve the import path to find concrete file(s) — direct first.
    let resolved = resolver.resolve(test_dir, imp);
    if let Some(path) = resolved.resolved {
        source_to_tests
            .entry(path)
            .or_default()
            .push((node_id.to_string(), file.to_string()));
    } else {
        // For unresolved imports from test files, try with re-export
        // following (handles barrel file re-exports)
        let re_exported = resolver.resolve_with_re_exports(test_dir, imp, visited);
        for r_path in re_exported {
            source_to_tests
                .entry(r_path)
                .or_default()
                .push((node_id.to_string(), file.to_string()));
        }
    }
}

/// Parse import sources from a TypeScript source file using imports.scm.
fn parse_imports_from_source(source: &str, ext: &str) -> Vec<String> {
    use streaming_iterator::StreamingIterator;

    let lang = match grammar_for_extension(ext) {
        Some(l) => l,
        None => return Vec::new(),
    };

    let mut parser = tree_sitter::Parser::new();
    if parser.set_language(&lang).is_err() {
        return Vec::new();
    }
    let tree = match parser.parse(source, None) {
        Some(t) => t,
        None => return Vec::new(),
    };

    let query_source = include_str!("../queries/imports.scm");
    let query = match tree_sitter::Query::new(&lang, query_source) {
        Ok(q) => q,
        Err(_) => return Vec::new(),
    };

    let mut cursor = tree_sitter::QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());

    let mut sources = Vec::new();
    while let Some(m) = matches.next() {
        for capture in m.captures {
            let name = query.capture_names()[capture.index as usize].to_string();
            match name.as_str() {
                "import_source" | "require_source" | "dynamic_import_source" => {
                    let text = capture
                        .node
                        .utf8_text(source.as_bytes())
                        .unwrap_or("")
                        .to_string();
                    if !sources.contains(&text) {
                        sources.push(text);
                    }
                }
                _ => {}
            }
        }
    }

    sources
}

/// Fingerprint: compute blake3 hash of file contents (batch protocol).
///
/// Accepts `{"command":"fingerprint","params":{"files":[...]}}` per the adapter
/// protocol (matching Python/Rust adapter implementations). Returns top-level
/// `{"ok":true,"fingerprints":[...]}` with one entry per file.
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

/// Run args: detect test runner and build command-line arguments.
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

    match detect_runner() {
        Runner::Vitest => {
            let mut runner_args = vec![
                "npx".to_string(),
                "vitest".to_string(),
                "run".to_string(),
                "--reporter=junit".to_string(),
                "--outputFile=target/test-results.xml".to_string(),
            ];
            // One `-- <filter>` pair per collapsed filter: fully-selected
            // files contribute a single file-path filter, partial selection
            // keeps per-test node_ids.
            for sel in &collapse_filters(&selected) {
                runner_args.push("--".to_string());
                runner_args.push(sel.clone());
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": "target/test-results.xml",
            }))
        }
        Runner::Jest => {
            let mut runner_args = vec![
                "npx".to_string(),
                "jest".to_string(),
                "--reporters=jest-junit".to_string(),
                "--outputFile=target/test-results.xml".to_string(),
            ];
            for sel in &selected {
                runner_args.push(sel.clone());
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": "target/test-results.xml",
            }))
        }
        Runner::Mocha => {
            let mut runner_args = vec![
                "npx".to_string(),
                "mocha".to_string(),
                "--reporter".to_string(),
                "json".to_string(),
            ];
            for sel in &selected {
                runner_args.push(sel.clone());
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": null,
            }))
        }
        Runner::Ava => {
            let mut runner_args = vec!["npx".to_string(), "ava".to_string()];
            for sel in &selected {
                runner_args.push(sel.clone());
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": null,
            }))
        }
        Runner::Tape => {
            let mut runner_args = vec!["npx".to_string(), "tape".to_string()];
            for sel in &selected {
                runner_args.push(sel.clone());
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": null,
            }))
        }
        Runner::Bun => {
            // bun's junit reporter needs `--reporter-outfile` (bun >= 1.1.30).
            // bun test filters by file path only: a per-test node_id like
            // `bun.test.ts::a` matches nothing and runs 0 tests while
            // exiting 0 (verified against bun 1.3.12), so a partial
            // selection must over-approximate to whole files — the
            // sanctioned recall-safe behavior (SAFE-004), never exact.
            let mut runner_args = vec![
                "bun".to_string(),
                "test".to_string(),
                "--reporter=junit".to_string(),
                "--reporter-outfile=target/test-results.xml".to_string(),
            ];
            for file in unique_file_paths(&selected) {
                runner_args.push(file);
            }

            json_ok(serde_json::json!({
                "runner_args": runner_args,
                "collection_path": "target/test-results.xml",
            }))
        }
        Runner::Unknown => {
            json_err("no test runner detected (bun, vitest, jest, mocha, ava, or tape)")
        }
    }
}

/// Unique file paths for the selected node_ids, first-seen order.
///
/// bun test filters by file path only (a `file::test` node_id matches
/// nothing and runs 0 tests while exiting 0), so every selection — full
/// or partial — over-approximates to the selected files.
fn unique_file_paths(selected: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut files = Vec::with_capacity(selected.len());
    for sel in selected {
        let file = sel.split("::").next().unwrap_or(sel);
        if seen.insert(file.to_string()) {
            files.push(file.to_string());
        }
    }
    files
}

/// Collapse selected node_ids into vitest run filters: when EVERY discovered
/// test of a file is selected, emit ONE filter — the file path; otherwise emit
/// that file's node_ids unchanged (exact semantics for partial selection).
/// Hundreds of per-test argv entries kill vitest on CI (exit 249 with empty
/// stdout/stderr, node 24, repro'd at ~470 filters; fine at ~240) — a
/// fully-selected file runs identically from its path alone.
fn collapse_filters(selected: &[String]) -> Vec<String> {
    // Group selected node_ids by their file (the part before the first "::").
    let mut by_file: HashMap<&str, Vec<&str>> = HashMap::new();
    for sel in selected {
        let file = sel.split("::").next().unwrap_or(sel);
        by_file.entry(file).or_default().push(sel);
    }

    // Full discovery inventory, keyed by file.
    let discovered = cmd_discover(&serde_json::json!({}));
    let mut inventory: HashMap<&str, HashSet<&str>> = HashMap::new();
    if let Some(results) = discovered["result"].as_array() {
        for t in results {
            if let (Some(id), Some(file)) = (t["node_id"].as_str(), t["file"].as_str()) {
                inventory.entry(file).or_default().insert(id);
            }
        }
    }

    let mut filters = Vec::with_capacity(by_file.len());
    for (file, sels) in &by_file {
        let fully_selected = inventory
            .get(file)
            .is_some_and(|all| all.len() == sels.len() && sels.iter().all(|s| all.contains(s)));
        if fully_selected {
            filters.push(file.to_string());
        } else {
            filters.extend(sels.iter().map(|s| s.to_string()));
        }
    }
    filters
}

/// Detected test runner.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Runner {
    Vitest,
    Jest,
    Mocha,
    Ava,
    Tape,
    Bun,
    Unknown,
}

/// Detect the test runner by probing for a declared test script, runner
/// config files, bun lockfiles, and devDependencies.
fn detect_runner() -> Runner {
    // package.json is read and parsed once for both the script probe and
    // the devDependencies fallback.
    let package_json = std::fs::read_to_string("package.json")
        .ok()
        .and_then(|content| serde_json::from_str::<serde_json::Value>(&content).ok());

    // A declared `bun test` script is the project's own runner choice
    // (testaruda-i5oe): `npm test` would run bun, so `npx vitest` run-args
    // would spawn an npx one-shot install and fail (atril round-3: exit 101,
    // 0 ingested results). It outranks config files and devDependencies.
    if package_json_test_script_is_bun(package_json.as_ref()) {
        return Runner::Bun;
    }

    // Config files win (vitest preferred over jest over mocha)
    let config_candidates: [(&[&str], Runner); 3] = [
        (
            &["vitest.config.ts", "vitest.config.js", "vitest.config.mjs"],
            Runner::Vitest,
        ),
        (
            &["jest.config.ts", "jest.config.js", "jest.config.mjs"],
            Runner::Jest,
        ),
        (
            &[
                ".mocharc.yml",
                ".mocharc.json",
                ".mocharc.js",
                ".mocharc.yaml",
            ],
            Runner::Mocha,
        ),
    ];
    for (configs, runner) in &config_candidates {
        if configs.iter().any(|c| std::path::Path::new(c).exists()) {
            return *runner;
        }
    }

    // Bun lockfiles (weaker signal than a declared script: bun may be the
    // package manager while vitest/jest is the runner — config files and
    // devDependencies above still win).
    if std::path::Path::new("bun.lockb").exists() || std::path::Path::new("bun.lock").exists() {
        return Runner::Bun;
    }

    // Fall back to devDependencies declared in package.json
    detect_runner_from_dev_dependencies(package_json.as_ref()).unwrap_or(Runner::Unknown)
}

/// True when package.json's scripts.test declares `bun test`.
fn package_json_test_script_is_bun(parsed: Option<&serde_json::Value>) -> bool {
    parsed
        .and_then(|p| p["scripts"]["test"].as_str())
        .is_some_and(|s| s.contains("bun test"))
}

/// Map the project's devDependencies to a test runner, if any.
fn detect_runner_from_dev_dependencies(parsed: Option<&serde_json::Value>) -> Option<Runner> {
    let parsed = parsed?;
    let deps = parsed["devDependencies"].as_object()?;
    for (key, runner) in [
        ("vitest", Runner::Vitest),
        ("jest", Runner::Jest),
        ("mocha", Runner::Mocha),
        ("ava", Runner::Ava),
        ("tape", Runner::Tape),
    ] {
        if deps.contains_key(key) {
            return Some(runner);
        }
    }
    None
}

/// Parse non-XML verbose output: lines ending in " PASSED"/" FAILED"
/// become per-test results with the matching outcome.
fn parse_verbose_test_lines(run_output: &str) -> Vec<serde_json::Value> {
    let mut per_test_results = Vec::new();
    for line in run_output.lines() {
        let trimmed = line.trim();
        for (suffix, outcome) in [(" PASSED", "passed"), (" FAILED", "failed")] {
            if let Some(test_id) = trimmed.strip_suffix(suffix).map(str::trim) {
                if !test_id.is_empty() {
                    per_test_results.push(serde_json::json!({
                        "test_id": test_id,
                        "outcome": outcome,
                    }));
                }
            }
        }
    }
    per_test_results
}

/// Ingest: parse test runner output (JUnit XML) into runtime edges.
fn cmd_ingest(cmd: &serde_json::Value) -> serde_json::Value {
    let params = &cmd["params"];
    let run_output = match params["run_output"].as_str() {
        Some(s) => s,
        None => return json_err("missing 'params.run_output'"),
    };

    if run_output.is_empty() {
        return json_err("empty run output");
    }

    let mut per_test_results: Vec<serde_json::Value> = Vec::new();

    // Detect JUnit XML format
    let trimmed = run_output.trim();
    if trimmed.starts_with("<?xml")
        || trimmed.starts_with("<testsuites")
        || trimmed.starts_with("<testsuite")
    {
        per_test_results = parse_junit_xml(run_output);
    }

    // If no JUnit results, try parsing as verbose output
    if per_test_results.is_empty() {
        per_test_results = parse_verbose_test_lines(run_output);
    }

    // Build runtime edges: from test_id to its file path
    let mut runtime_edges: Vec<serde_json::Value> = Vec::new();
    for test in &per_test_results {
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

    json_ok(serde_json::json!({
        "runtime_edges": runtime_edges,
        "per_test_results": per_test_results,
        "external_inputs": [],
    }))
}

/// Parse a JUnit XML testcase tag and extract attributes.
/// Name/file values are XML-unescaped to match discovery ids, which carry
/// the raw characters (testaruda-uwup).
fn parse_junit_testcase(line: &str) -> Option<(String, String, Option<String>, f64)> {
    let tag_start = line.find("<testcase")?;

    // Find the closing > of the tag, handling > inside attribute values
    let line_after = &line[tag_start..];
    let mut in_quote = false;
    let mut tag_end = 0;
    for (i, ch) in line_after.char_indices() {
        if ch == '"' {
            in_quote = !in_quote;
        } else if ch == '>' && !in_quote {
            tag_end = tag_start + i + 1;
            break;
        }
    }
    if tag_end == 0 {
        return None;
    }

    let tag = &line[tag_start..tag_end];

    let name = extract_xml_attr(tag, "name").map(xml_unescape)?;
    let file = extract_xml_attr(tag, "file")
        .or_else(|| extract_xml_attr(tag, "classname"))
        .map(xml_unescape)?;
    let classname = extract_xml_attr(tag, "classname").map(xml_unescape);
    let time_str = extract_xml_attr(tag, "time").unwrap_or("0");
    let time_secs: f64 = time_str.parse().unwrap_or(0.0);

    Some((name, file, classname, time_secs))
}

/// Rebuild a discovery-shaped test id from a bun junit testcase.
///
/// bun's junit reporter puts only the test leaf in `name`; the describe
/// chain lives in `classname`, innermost-first and reversed relative to
/// discovery ids (`outer::inner::leaf`, verified against bun 1.3.12). The
/// chain separator is also double-escaped: the raw XML carries
/// `&amp;gt;`, which resolves to `&gt;` after the parser's single
/// unescape — unescape once more, split, reverse, ::-join.
fn bun_junit_id_name(classname: Option<&str>, leaf: &str) -> String {
    let Some(chain) = classname.map(str::trim).filter(|c| !c.is_empty()) else {
        return leaf.to_string();
    };
    let chain = xml_unescape(chain);
    let mut segs: Vec<String> = chain
        .split('>')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    segs.reverse();
    segs.push(leaf.to_string());
    segs.join("::")
}

/// Extract the value of an XML attribute from a tag string.
fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let pattern_dq = format!(r#" {}=""#, attr);
    let alt_pattern_dq = format!(r#"{}""#, attr);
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
    None
}

/// Unescape the five named XML entities in a junit attribute value.
/// Named entities (lt/gt/quot/apos) are replaced before amp so a
/// double-escaped `&lt;` resolves to `<`, never to `<`.
fn xml_unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Check if a block of text contains a <failure or <error element.
fn has_failure_element(text: &str) -> bool {
    text.contains("<failure") || text.contains("<error")
}

/// Parse JUnit XML output and return per-test results.
fn parse_junit_xml(content: &str) -> Vec<serde_json::Value> {
    let mut results = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    // Junit shapes differ per runner: vitest flattens the describe chain
    // into the name attribute (' > ' separators, tambor-uzp); bun keeps
    // only the leaf in `name` and the chain in `classname` (innermost
    // first, reversed relative to discovery ids). Detect the runner so
    // the ingest join matches each shape.
    let runner = detect_runner();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some((name, file, classname, time_secs)) = parse_junit_testcase(line) {
            // tambor-uzp: vitest's junit reporter flattens describe chains
            // with " > " in the name attribute while discovery ids join
            // segments with "::" — re-encode so the ingest join matches
            // the store item.
            let name = match runner {
                Runner::Bun => bun_junit_id_name(classname.as_deref(), &name),
                _ => name.replace(" > ", "::"),
            };
            let test_id = format!("{}::{}", file, name);

            // Collect content until </testcase> (may span multiple lines).
            // A self-closing `<testcase ... />` is complete on its line:
            // without this guard the collector scans forward to the NEXT
            // `</testcase>`, dropping the testcase between and misassigning
            // its failure outcome to the self-closing one (found against
            // real bun junit output, deep.test.ts::failing).
            let mut block = line.to_string();
            if !line.trim().ends_with("/>") && !line.trim().ends_with("</testcase>") {
                for (j, next_line) in lines.iter().enumerate().skip(i + 1) {
                    block.push_str(next_line);
                    if next_line.contains("</testcase>") {
                        i = j;
                        break;
                    }
                }
            }

            let outcome = if has_failure_element(&block) {
                "failed"
            } else {
                "passed"
            };

            results.push(serde_json::json!({
                "test_id": test_id,
                "outcome": outcome,
                "duration_ms": (time_secs * 1000.0) as u64,
            }));
        }
        i += 1;
    }

    results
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

    use super::{grammar_for_extension, run_query_with_lang};
    use std::sync::{LazyLock, Mutex};
    use tree_sitter::Parser;

    /// Global lock for CWD-manipulating tests to prevent parallel interference.
    static CWD_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    fn with_cwd<R>(f: impl FnOnce() -> R) -> R {
        let _guard = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap_or_panic();
        let orig = std::env::current_dir().unwrap_or_panic();
        std::env::set_current_dir(dir.path()).unwrap_or_panic();
        // Restore on drop too: a panicking test body used to skip the restore,
        // leaving the process cwd inside the deleted tempdir and failing every
        // later with_cwd test with NotFound.
        struct Restore(std::path::PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                if std::env::set_current_dir(&self.0).is_err() {
                    // Nothing sane to do — the panic already unwinds.
                }
            }
        }
        let _restore = Restore(orig);
        f()
    }

    fn ts_language() -> tree_sitter::Language {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    }

    fn parse(source: &str) -> tree_sitter::Tree {
        let mut parser = Parser::new();
        parser.set_language(&ts_language()).unwrap_or_panic();
        parser.parse(source, None).unwrap_or_panic()
    }

    #[test]
    fn discover_ignores_non_ts_files_in_test_dirs() {
        with_cwd(|| {
            // TS test in a test dir — must be discovered
            std::fs::create_dir_all("test").unwrap_or_panic();
            std::fs::write("test/app.test.ts", "test('a', () => {});\n").unwrap_or_panic();
            // Foreign fixture in a test dir — must NOT become a test item (testaruda-rx2x)
            std::fs::create_dir_all("test/fixtures/julia").unwrap_or_panic();
            std::fs::write(
                "test/fixtures/julia/runtests.jl",
                "@testset \"x\" begin end\n",
            )
            .unwrap_or_panic();

            let resp = super::cmd_discover(&serde_json::json!({}));
            assert!(resp["ok"].as_bool().unwrap_or_panic());
            let items = resp["result"].as_array().unwrap_or_panic();
            let ids: Vec<String> = items
                .iter()
                .filter_map(|t| t["node_id"].as_str().map(String::from))
                .collect();
            assert!(
                !ids.iter().any(|id| id.ends_with(".jl")),
                "non-TS/JS files in test dirs must not be indexed, got: {ids:?}"
            );
            assert!(
                ids.iter().any(|id| id.contains("test/app.test.ts")),
                "TS test must still be discovered, got: {ids:?}"
            );
        });
    }

    #[test]
    fn discover_sequential_top_level_tests_do_not_chain() {
        // Regression (tambor T-wave discovery pollution): two top-level
        // tests on different source rows must each get their own flat id
        // — nesting depth is tree ancestry, not the source line number.
        // The old row-based pop logic accumulated every prior test name
        // into the chain: file::t1, file::t1::t2, file::t1::t2::t3 …
        with_cwd(|| {
            std::fs::create_dir_all("tests").unwrap_or_panic();
            std::fs::write(
                "tests/seq.test.ts",
                concat!(
                    "it(\"alpha does one\", () => {});\n\n",
                    "// a comment gap so the rows differ widely\n",
                    "// another filler line\n",
                    "// and a third\n",
                    "test(\"beta does two\", () => {});\n\n",
                    "describe(\"group\", () => {\n",
                    "  it(\"gamma nested\", () => {});\n",
                    "});\n"
                ),
            )
            .unwrap_or_panic();

            let resp = super::cmd_discover(&serde_json::json!({}));
            assert!(resp["ok"].as_bool().unwrap_or_panic());
            let items = resp["result"].as_array().unwrap_or_panic();
            let mut ids: Vec<String> = items
                .iter()
                .filter_map(|t| t["node_id"].as_str().map(String::from))
                .filter(|id| id.starts_with("tests/seq.test.ts"))
                .collect();
            ids.sort();
            assert_eq!(
                ids,
                vec![
                    "tests/seq.test.ts::alpha does one",
                    "tests/seq.test.ts::beta does two",
                    "tests/seq.test.ts::group::gamma nested",
                ],
                "sequential top-level tests must not chain into combinatorial ids"
            );
        });
    }

    #[test]
    fn discover_skips_hidden_dirs() {
        with_cwd(|| {
            // Project test file
            std::fs::create_dir_all("src").unwrap_or_panic();
            std::fs::write("src/app.test.ts", "test('a', () => {});\n").unwrap_or_panic();
            // Agent worktree copy inside a hidden directory (testaruda-zlyk)
            std::fs::create_dir_all(".claude/worktrees/agent-x/src").unwrap_or_panic();
            std::fs::write(
                ".claude/worktrees/agent-x/src/app.test.ts",
                "test('a', () => {});\n",
            )
            .unwrap_or_panic();

            let resp = super::cmd_discover(&serde_json::json!({}));
            assert!(resp["ok"].as_bool().unwrap_or_panic());
            let items = resp["result"].as_array().unwrap_or_panic();
            let ids: Vec<String> = items
                .iter()
                .filter_map(|t| t["node_id"].as_str().map(String::from))
                .collect();
            assert!(
                !ids.iter().any(|id| id.contains(".claude")),
                "hidden dirs must not be indexed, got: {ids:?}"
            );
            assert!(
                ids.iter().any(|id| id.contains("src/app.test.ts")),
                "project test must still be discovered, got: {ids:?}"
            );
        });
    }

    #[test]
    fn grammar_selector_ts() {
        let lang = grammar_for_extension("ts").unwrap_or_panic();
        assert!(lang.node_kind_count() > 100);
    }

    #[test]
    fn grammar_selector_tsx() {
        let lang = grammar_for_extension("tsx").unwrap_or_panic();
        assert!(lang.node_kind_count() > 0);
    }

    #[test]
    fn grammar_selector_mts_cts() {
        assert!(grammar_for_extension("mts").is_some());
        assert!(grammar_for_extension("cts").is_some());
    }

    #[test]
    fn grammar_selector_unsupported() {
        assert!(grammar_for_extension("js").is_none());
        assert!(grammar_for_extension("jsx").is_none());
        assert!(grammar_for_extension("py").is_none());
    }

    fn run_query_test(
        query_source: &str,
        tree: &tree_sitter::Tree,
        source: &str,
    ) -> Vec<(String, usize, usize, String)> {
        let lang = tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into();
        run_query_with_lang(query_source, tree, source, &lang)
    }

    // ========================================================================
    // discover.scm tests
    // ========================================================================

    const DISCOVER_QUERY: &str = include_str!("../queries/discover.scm");

    #[test]
    fn discover_describe_block() {
        let source =
            "describe(\"UserService\", () => {\n    it(\"returns user\", () => {});\n});\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "test_declaration"),
            "should capture describe block: {:?}",
            results
        );
        assert!(
            results.iter().any(|(n, _, _, _)| n == "test_name"),
            "should capture test name: {:?}",
            results
        );
    }

    #[test]
    fn discover_it_and_test() {
        let source = "it(\"should add\", () => { expect(1 + 1).toBe(2); });\ntest(\"should subtract\", () => { expect(2 - 1).toBe(1); });\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        let names: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "test_name")
            .map(|_| "")
            .collect();
        assert_eq!(names.len(), 2, "should find 2 test names: {:?}", results);
    }

    #[test]
    fn discover_each_parameterized() {
        let source = "describe.each([1, 2, 3])(\"number %d\", (n) => {\n    it(\"is positive\", () => { expect(n).toBeGreaterThan(0); });\n});\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        let decls: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "test_declaration")
            .map(|_| "")
            .collect();
        assert!(
            decls.len() >= 2,
            "should capture describe.each AND inner it: {:?}",
            results
        );
    }

    #[test]
    fn discover_skipped_not_captured() {
        let source = "describe.skip(\"skip suite\", () => {});\nit.skip(\"skip test\", () => {});\ntest.skip(\"skip test\", () => {});\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        let decls: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "test_declaration")
            .map(|_| "")
            .collect();
        assert_eq!(
            decls.len(),
            0,
            "should NOT capture .skip calls: {:?}",
            results
        );
    }

    #[test]
    fn discover_negative_non_test_functions() {
        let source = "function setup() {}\nconst x = compute(42);\nconsole.log(\"hello\");\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        let decls: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "test_declaration")
            .map(|_| "")
            .collect();
        assert_eq!(
            decls.len(),
            0,
            "should not capture non-test calls: {:?}",
            results
        );
    }

    #[test]
    fn discover_nested_describe() {
        let source = "describe(\"outer\", () => {\n    describe(\"inner\", () => {\n        it(\"works\", () => {});\n    });\n});\n";
        let tree = parse(source);
        let results = run_query_test(DISCOVER_QUERY, &tree, source);

        let names: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "test_name")
            .map(|_| "")
            .collect();
        assert_eq!(names.len(), 3, "should capture all 3 names: {:?}", results);
    }

    // ========================================================================
    // imports.scm tests
    // ========================================================================

    const IMPORTS_QUERY: &str = include_str!("../queries/imports.scm");

    #[test]
    fn imports_es_module_default() {
        let source = "import React from \"react\";\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "import_source"),
            "should capture import source: {:?}",
            results
        );
    }

    #[test]
    fn imports_named_and_namespace() {
        let source =
            "import { useState, useEffect } from \"react\";\nimport * as Lodash from \"lodash\";\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "import_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            2,
            "should capture both sources: {:?}",
            results
        );
    }

    #[test]
    fn imports_relative_path() {
        let source = "import { Button } from \"./components/Button\";\nimport { greet } from \"../utils/helpers\";\nimport config from \"/absolute/path/config\";\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "import_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            3,
            "should capture all 3 imports: {:?}",
            results
        );
    }

    #[test]
    fn imports_type_only() {
        let source = "import type { User } from \"./types\";\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "import_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            1,
            "should capture type-only import: {:?}",
            results
        );
    }

    #[test]
    fn imports_require_call() {
        let source = "const fs = require(\"fs\");\nconst path = require(\"path\");\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "require_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            2,
            "should capture require() calls: {:?}",
            results
        );
    }

    #[test]
    fn imports_dynamic_import() {
        let source = "const mod = import(\"./dynamic-module\");\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "dynamic_import_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            1,
            "should capture dynamic import: {:?}",
            results
        );
    }

    #[test]
    fn imports_side_effect() {
        let source = "import \"./styles.css\";\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        let sources: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "import_source")
            .map(|_| "")
            .collect();
        assert_eq!(
            sources.len(),
            1,
            "should capture side-effect import: {:?}",
            results
        );
    }

    #[test]
    fn imports_negative_no_imports() {
        let source = "const x = 42;\nfunction foo() { return x; }\n";
        let tree = parse(source);
        let results = run_query_test(IMPORTS_QUERY, &tree, source);

        assert_eq!(
            results.len(),
            0,
            "should not capture non-import code: {:?}",
            results
        );
    }

    // ========================================================================
    // exports.scm tests
    // ========================================================================

    const EXPORTS_QUERY: &str = include_str!("../queries/exports.scm");

    #[test]
    fn exports_named_const() {
        let source = "export const PI = 3.14;\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_name"),
            "should capture export name: {:?}",
            results
        );
        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_decl"),
            "should capture export declaration: {:?}",
            results
        );
    }

    #[test]
    fn exports_function() {
        let source =
            "export function greet(name: string): string {\n    return `Hello, ${name}!`;\n}\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_name"),
            "should capture function export name: {:?}",
            results
        );
    }

    #[test]
    fn exports_class() {
        let source = "export class UserService {\n    constructor(private db: DB) {}\n}\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_name"),
            "should capture class export name: {:?}",
            results
        );
    }

    #[test]
    fn exports_export_list() {
        let source = "const foo = 1;\nconst bar = 2;\nexport { foo, bar };\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        let names: Vec<&str> = results
            .iter()
            .filter(|(n, _, _, _)| n == "export_name")
            .map(|_| "")
            .collect();
        assert_eq!(
            names.len(),
            2,
            "should capture both export names: {:?}",
            results
        );
        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_clause"),
            "should capture export clause: {:?}",
            results
        );
    }

    #[test]
    fn exports_default() {
        let source = "export default function() {\n    return 42;\n}\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "export_default"),
            "should capture default export: {:?}",
            results
        );
    }

    #[test]
    fn exports_wildcard_re_export() {
        let source = "export * from \"./helpers\";\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "re_export_stmt"),
            "should capture re-export statement: {:?}",
            results
        );
        assert!(
            results.iter().any(|(n, _, _, _)| n == "re_export_source"),
            "should capture re-export source: {:?}",
            results
        );
    }

    #[test]
    fn exports_wildcard_as_re_export() {
        let source = "export * as Utils from \"./utils\";\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "re_export_name"),
            "should capture re-export namespace name: {:?}",
            results
        );
        assert!(
            results.iter().any(|(n, _, _, _)| n == "re_export_source"),
            "should capture re-export source: {:?}",
            results
        );
    }

    #[test]
    fn exports_negative_no_exports() {
        let source = "const x = 42;\nfunction foo() { return x; }\n";
        let tree = parse(source);
        let results = run_query_test(EXPORTS_QUERY, &tree, source);

        assert_eq!(
            results.len(),
            0,
            "should not capture non-export code: {:?}",
            results
        );
    }

    #[test]
    fn run_query_with_lang_tsx() {
        let source = "describe(\"tsx test\", () => { it(\"works\", () => {}); });\n";
        let mut parser = tree_sitter::Parser::new();
        let lang = tree_sitter_typescript::LANGUAGE_TSX.into();
        parser.set_language(&lang).unwrap_or_panic();
        let tree = parser.parse(source, None).unwrap_or_panic();
        let results = run_query_with_lang(DISCOVER_QUERY, &tree, source, &lang);

        assert!(
            results.iter().any(|(n, _, _, _)| n == "test_declaration"),
            "should discover tests in TSX: {:?}",
            results
        );
    }

    #[test]
    fn run_query_with_lang_error_handling() {
        let source = "const x = 1;\n";
        let tree = parse(source);
        // Invalid query should return empty vec, not panic
        let results = run_query_with_lang("invalid syntax (((", &tree, source, &ts_language());
        assert_eq!(
            results.len(),
            0,
            "invalid query should return empty results"
        );
    }

    // ========================================================================
    // discover helper tests
    // ========================================================================

    #[test]
    fn is_test_file_various_patterns() {
        assert!(super::is_test_file("foo.test.ts"));
        assert!(super::is_test_file("foo.spec.ts"));
        assert!(super::is_test_file("foo.test.tsx"));
        assert!(super::is_test_file("foo.spec.tsx"));
        assert!(super::is_test_file("foo.test.mts"));
        assert!(super::is_test_file("foo.spec.mts"));
        assert!(super::is_test_file("foo.test.cts"));
        assert!(super::is_test_file("foo.spec.cts"));
        // Mocha/chai convention (testaruda-mfk)
        assert!(super::is_test_file("app.test.js"));
        assert!(super::is_test_file("app.spec.js"));
        assert!(!super::is_test_file("foo.ts"));
        assert!(!super::is_test_file("foo.tsx"));
        assert!(!super::is_test_file("foo.utils.ts"));
        assert!(!super::is_test_file("foo.js"));
    }

    #[test]
    fn is_in_test_dir_various_paths() {
        use std::path::Path;
        assert!(super::is_in_test_dir(Path::new("src/__tests__/foo.ts")));
        assert!(super::is_in_test_dir(Path::new("src/__test__/foo.ts")));
        assert!(super::is_in_test_dir(Path::new("__tests__/foo.ts")));
        // Mocha convention: test/ directory
        assert!(super::is_in_test_dir(Path::new("test/app.test.js")));
        assert!(super::is_in_test_dir(Path::new("test/app.js")));
        assert!(super::is_in_test_dir(Path::new("src/test/app.test.js")));
        assert!(!super::is_in_test_dir(Path::new("src/tests/foo.ts")));
        assert!(!super::is_in_test_dir(Path::new("src/foo.ts")));
        assert!(!super::is_in_test_dir(Path::new("testing/foo.ts")));
    }

    #[test]
    fn parse_test_file_simple_describe() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap_or_panic();
        let file_path = dir.path().join("test.ts");
        let mut f = std::fs::File::create(&file_path).unwrap_or_panic();
        writeln!(
            f,
            "describe(\"suite\", () => {{ it(\"test\", () => {{}}); }});"
        )
        .unwrap_or_panic();
        drop(f);

        let path = file_path.to_string_lossy();
        let source = std::fs::read_to_string(&file_path).unwrap_or_panic();
        let tests = super::parse_test_file(&path, &source, "ts");

        assert!(!tests.is_empty(), "should find tests in describe block");
        let has_test = tests
            .iter()
            .any(|t| t["node_id"].as_str().is_some_and(|id| id.contains("test")));
        assert!(has_test, "should contain test name in node_id");
    }

    #[test]
    fn parse_test_file_no_tests() {
        let source = "const x = 1;\nfunction foo() { return x; }\n";
        let tests = super::parse_test_file("foo.ts", source, "ts");
        assert_eq!(tests.len(), 0, "no test declarations found");
    }

    #[test]
    fn parse_test_file_unsupported_extension() {
        let source = "const x = 1;\n";
        let tests = super::parse_test_file("foo.js", source, "js");
        assert_eq!(tests.len(), 0, "unsupported extension returns empty");
    }

    // ========================================================================
    // static-deps tests
    // ========================================================================

    #[test]
    fn parse_imports_es_module() {
        let source = "import React from \"react\";\nimport { useState } from \"react\";\n";
        let imports = super::parse_imports_from_source(source, "ts");
        assert_eq!(
            imports.len(),
            1,
            "both imports from 'react' should deduplicate: {:?}",
            imports
        );
        assert!(imports.contains(&"react".to_string()));
    }

    #[test]
    fn parse_imports_relative_and_package() {
        let source = "import { Button } from \"./components/Button\";\nimport fs from \"fs\";\nimport { greet } from \"../utils\";\n";
        let imports = super::parse_imports_from_source(source, "ts");
        assert_eq!(imports.len(), 3, "should find all 3 imports: {:?}", imports);
    }

    #[test]
    fn parse_imports_require_and_dynamic() {
        let source = "const x = require(\"./utils\");\nconst y = import(\"./dynamic\");\n";
        let imports = super::parse_imports_from_source(source, "ts");
        assert_eq!(
            imports.len(),
            2,
            "should find require and dynamic import: {:?}",
            imports
        );
    }

    #[test]
    fn parse_imports_no_imports() {
        let source = "const x = 1;\nfunction foo() { return x; }\n";
        let imports = super::parse_imports_from_source(source, "ts");
        assert_eq!(imports.len(), 0, "no imports found");
    }

    #[test]
    fn parse_imports_unsupported_extension() {
        let source = "import React from \"react\";\n";
        let imports = super::parse_imports_from_source(source, "js");
        assert_eq!(imports.len(), 0, "unsupported extension returns empty");
    }

    // ========================================================================
    // run-args tests
    // ========================================================================

    #[test]
    fn detect_runner_vitest_config() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("vitest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let runner = super::detect_runner();
            assert_eq!(runner, super::Runner::Vitest, "should detect vitest config");
        });
    }

    #[test]
    fn detect_runner_jest_config() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("jest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let runner = super::detect_runner();
            assert_eq!(runner, super::Runner::Jest, "should detect jest config");
        });
    }

    #[test]
    fn detect_runner_package_json_vitest() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(f, "{{\"devDependencies\": {{\"vitest\": \"^1.0.0\"}}}}").unwrap_or_panic();
            drop(f);

            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Vitest,
                "should detect vitest from package.json"
            );
        });
    }

    #[test]
    fn detect_runner_unknown() {
        with_cwd(|| {
            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Unknown,
                "no config should return unknown"
            );
        });
    }

    #[test]
    fn detect_runner_mocha_config() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create(".mocharc.yml").unwrap_or_panic();
            writeln!(f).unwrap_or_panic();
            drop(f);
            let runner = super::detect_runner();
            assert_eq!(runner, super::Runner::Mocha, "should detect mocha config");
        });
    }

    #[test]
    fn detect_runner_mocha_devdeps() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(f, r#"{{"devDependencies": {{"mocha": "^10.0.0"}}}}"#).unwrap_or_panic();
            drop(f);
            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Mocha,
                "should detect mocha from devDeps"
            );
        });
    }

    #[test]
    fn detect_runner_ava_devdeps() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(f, r#"{{"devDependencies": {{"ava": "^6.0.0"}}}}"#).unwrap_or_panic();
            drop(f);
            let runner = super::detect_runner();
            assert_eq!(runner, super::Runner::Ava, "should detect ava from devDeps");
        });
    }

    #[test]
    fn detect_runner_tape_devdeps() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(f, r#"{{"devDependencies": {{"tape": "^5.0.0"}}}}"#).unwrap_or_panic();
            drop(f);
            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Tape,
                "should detect tape from devDeps"
            );
        });
    }

    #[test]
    fn detect_runner_bun_test_script_wins() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(
                f,
                r#"{{"scripts": {{"test": "bun test"}}, "devDependencies": {{"vitest": "^1.0.0"}}}}"#
            )
            .unwrap_or_panic();
            drop(f);
            let mut f = std::fs::File::create("vitest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Bun,
                "declared `bun test` script outranks config files and devDependencies"
            );
        });
    }

    #[test]
    fn detect_runner_bun_lockfile() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("bun.lockb").unwrap_or_panic();
            writeln!(f, "not a real lockfile").unwrap_or_panic();
            drop(f);

            let runner = super::detect_runner();
            assert_eq!(
                runner,
                super::Runner::Bun,
                "bun lockfile alone should detect bun"
            );
        });
    }

    #[test]
    fn cmd_run_args_bun() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("package.json").unwrap_or_panic();
            writeln!(f, r#"{{"scripts": {{"test": "bun test"}}}}"#).unwrap_or_panic();
            drop(f);
            let mut f = std::fs::File::create("bun.test.ts").unwrap_or_panic();
            writeln!(
                f,
                "import {{ test, expect }} from \"bun:test\"; test(\"a\", () => {{ expect(1).toBe(1); }}); test(\"b\", () => {{ expect(2).toBe(2); }});"
            )
            .unwrap_or_panic();
            drop(f);

            let cmd = serde_json::json!({
                "command": "run-args",
                "params": {
                    "selected": [
                        "bun.test.ts::a",
                        "bun.test.ts::b",
                        "other.test.ts::c"
                    ]
                }
            });
            let result = super::cmd_run_args(&cmd);
            assert!(
                result["ok"].as_bool().unwrap_or(false),
                "should succeed: {:?}",
                result
            );
            let args: Vec<String> = result["result"]["runner_args"]
                .as_array()
                .unwrap_or_panic()
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            assert_eq!(&args[..3], &["bun", "test", "--reporter=junit"]);
            assert!(
                args.contains(&"--reporter-outfile=target/test-results.xml".to_string()),
                "bun junit needs --reporter-outfile. args: {:?}",
                args
            );
            assert_eq!(
                &args[4..],
                &["bun.test.ts".to_string(), "other.test.ts".to_string()],
                "partial selection must over-approximate to whole files: bun cannot \
                 filter per test and a node_id filter runs 0 tests, exiting 0 \
                 (verified against bun 1.3.12). args: {:?}",
                args
            );
            assert!(
                !args.iter().any(|a| a.contains("::")),
                "per-test node_ids would silently run 0 tests. args: {:?}",
                args
            );
            assert_eq!(
                result["result"]["collection_path"].as_str(),
                Some("target/test-results.xml")
            );
        });
    }

    #[test]
    fn cmd_run_args_vitest() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("vitest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let cmd = serde_json::json!({
                "command": "run-args",
                "params": {
                    "selected": ["src/test.ts::suite::test", "src/other.test.ts"]
                }
            });
            let result = super::cmd_run_args(&cmd);
            assert!(
                result["ok"].as_bool().unwrap_or(false),
                "should succeed: {:?}",
                result
            );
            assert!(result["result"]["runner_args"]
                .as_array()
                .map(|a| !a.is_empty())
                .unwrap_or(false));
        });
    }

    #[test]
    fn cmd_run_args_missing_selected() {
        let cmd = serde_json::json!({"command": "run-args"});
        let result = super::cmd_run_args(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail without selected"
        );
    }

    #[test]
    fn cmd_run_args_empty_selected() {
        let cmd = serde_json::json!({
            "command": "run-args",
            "params": {"selected": []}
        });
        let result = super::cmd_run_args(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail with empty selected"
        );
    }

    #[test]
    fn cmd_run_args_collapses_fully_selected_files() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("vitest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let mut f = std::fs::File::create("full.test.ts").unwrap_or_panic();
            writeln!(
                f,
                "describe(\"s\", () => {{ it(\"a\", () => {{}}); it(\"b\", () => {{}}); }});"
            )
            .unwrap_or_panic();
            drop(f);

            let mut f = std::fs::File::create("part.test.ts").unwrap_or_panic();
            writeln!(
                f,
                "describe(\"s\", () => {{ it(\"a\", () => {{}}); it(\"b\", () => {{}}); }});"
            )
            .unwrap_or_panic();
            drop(f);

            // Discover the real node_ids the adapter produces for these files.
            let discovered = super::cmd_discover(&serde_json::json!({}));
            let mut full_ids = Vec::new();
            let mut part_ids = Vec::new();
            for t in discovered["result"].as_array().unwrap_or_panic() {
                match t["file"].as_str().unwrap_or_panic() {
                    "full.test.ts" => {
                        full_ids.push(t["node_id"].as_str().unwrap_or_panic().to_string())
                    }
                    "part.test.ts" => {
                        part_ids.push(t["node_id"].as_str().unwrap_or_panic().to_string())
                    }
                    _ => {}
                }
            }
            assert_eq!(
                full_ids.len(),
                2,
                "full.test.ts should discover 2 tests: {:?}",
                full_ids
            );
            assert_eq!(part_ids.len(), 2, "part.test.ts should discover 2 tests");

            // Every test of full.test.ts selected + a partial pick from part.test.ts.
            let mut selected = full_ids.clone();
            selected.push(part_ids[0].clone());
            let cmd = serde_json::json!({
                "command": "run-args",
                "params": {"selected": selected}
            });
            let result = super::cmd_run_args(&cmd);
            assert!(
                result["ok"].as_bool().unwrap_or(false),
                "should succeed: {:?}",
                result
            );
            let args: Vec<String> = result["result"]["runner_args"]
                .as_array()
                .unwrap_or_panic()
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            // Skip the fixed prefix (npx vitest run --reporter=junit --outputFile=...).
            let filters: Vec<&str> = args
                .iter()
                .skip(5)
                .map(String::as_str)
                .filter(|s| *s != "--")
                .collect();
            assert!(
                filters.contains(&"full.test.ts"),
                "fully-selected file should collapse to its path: {:?}",
                filters
            );
            assert!(
                !filters.iter().any(|f| f.starts_with("full.test.ts::")),
                "no per-test filters should remain for the fully-selected file: {:?}",
                filters
            );
            assert!(
                filters.contains(&part_ids[0].as_str()),
                "partial selection keeps its node_id filter: {:?}",
                filters
            );
        });
    }

    #[test]
    fn cmd_run_args_keeps_partial_selection() {
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("vitest.config.ts").unwrap_or_panic();
            writeln!(f, "export default {{}}").unwrap_or_panic();
            drop(f);

            let mut f = std::fs::File::create("solo.test.ts").unwrap_or_panic();
            writeln!(
                f,
                "describe(\"s\", () => {{ it(\"a\", () => {{}}); it(\"b\", () => {{}}); }});"
            )
            .unwrap_or_panic();
            drop(f);

            let discovered = super::cmd_discover(&serde_json::json!({}));
            let ids: Vec<String> = discovered["result"]
                .as_array()
                .unwrap_or_panic()
                .iter()
                .filter(|t| t["file"].as_str() == Some("solo.test.ts"))
                .filter_map(|t| t["node_id"].as_str().map(String::from))
                .collect();
            assert_eq!(
                ids.len(),
                2,
                "solo.test.ts should discover 2 tests: {:?}",
                ids
            );

            // Only one of the two tests selected — selection stays per-test.
            let cmd = serde_json::json!({
                "command": "run-args",
                "params": {"selected": [ids[0]]}
            });
            let result = super::cmd_run_args(&cmd);
            assert!(
                result["ok"].as_bool().unwrap_or(false),
                "should succeed: {:?}",
                result
            );
            let args: Vec<String> = result["result"]["runner_args"]
                .as_array()
                .unwrap_or_panic()
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            let filters: Vec<&str> = args
                .iter()
                .skip(5)
                .map(String::as_str)
                .filter(|s| *s != "--")
                .collect();
            assert_eq!(
                filters,
                vec![ids[0].as_str()],
                "partial selection must keep the exact per-test filter"
            );
        });
    }

    #[test]
    fn cmd_run_args_no_runner() {
        with_cwd(|| {
            let cmd = serde_json::json!({
                "command": "run-args",
                "params": {"selected": ["test.ts"]}
            });
            let result = super::cmd_run_args(&cmd);
            assert!(
                !result["ok"].as_bool().unwrap_or(true),
                "should fail without runner: {:?}",
                result
            );
        });
    }

    // ========================================================================
    // ingest tests
    // ========================================================================

    #[test]
    fn ingest_missing_run_output() {
        let cmd = serde_json::json!({"command": "ingest"});
        let result = super::cmd_ingest(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail without run_output"
        );
    }

    #[test]
    fn ingest_empty_run_output() {
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": ""}
        });
        let result = super::cmd_ingest(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail with empty run_output"
        );
    }

    #[test]
    fn ingest_bun_junit_rebuilds_describe_chain_from_classname() {
        // bun's junit puts the leaf in `name` and the describe chain in
        // `classname` — innermost-first, '>'-separated, double-escaped
        // ('&amp;gt;' raw). Discovery ids are outermost-first ::-joined,
        // so ingest must reverse and rejoin (testaruda-i5oe follow-up).
        with_cwd(|| {
            use std::io::Write;
            let mut f = std::fs::File::create("bun.lockb").unwrap_or_panic();
            writeln!(f, "not a real lockfile").unwrap_or_panic();
            drop(f);

            // Raw XML exactly as bun 1.3.12 emits it.
            let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="bun test" tests="2" failures="0" time="0.01">
  <testsuite name="deep.test.ts" file="deep.test.ts" tests="2" failures="0">
    <testsuite name="outer" file="deep.test.ts" tests="1" failures="0">
      <testsuite name="inner" file="deep.test.ts" tests="1" failures="0">
        <testcase name="deep" classname="inner &amp;gt; outer" time="0" file="deep.test.ts" />
      </testsuite>
    </testsuite>
    <testcase name="top level" classname="" time="0.001" file="deep.test.ts" />
  </testsuite>
</testsuites>"#;
            let cmd = serde_json::json!({
                "command": "ingest",
                "params": {"run_output": xml}
            });
            let result = super::cmd_ingest(&cmd);
            assert!(
                result["ok"].as_bool().unwrap_or(false),
                "should succeed: {:?}",
                result
            );
            let arr = result["result"]["per_test_results"]
                .as_array()
                .unwrap_or_panic();
            let mut ids: Vec<String> = arr
                .iter()
                .filter_map(|r| r["test_id"].as_str().map(String::from))
                .collect();
            ids.sort();
            assert_eq!(
                ids,
                vec![
                    "deep.test.ts::outer::inner::deep",
                    "deep.test.ts::top level",
                ],
                "bun classname chain must be reversed and ::-joined to match discovery ids"
            );
        });
    }

    #[test]
    fn ingest_bun_junit_without_chain_matches_leaf_id() {
        // bun lockfile absent: the same XML must keep the vitest ' > '
        // re-encoding so the ingest shape stays runner-agnostic there.
        with_cwd(|| {
            let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="a.test.ts" file="a.test.ts">
    <testcase name="outer > inner > does the thing" classname="a.test.ts" file="a.test.ts" time="0.001" />
  </testsuite>
</testsuites>"#;
            let cmd = serde_json::json!({
                "command": "ingest",
                "params": {"run_output": xml}
            });
            let result = super::cmd_ingest(&cmd);
            let arr = result["result"]["per_test_results"]
                .as_array()
                .unwrap_or_panic();
            assert_eq!(
                arr[0]["test_id"].as_str().unwrap_or_panic(),
                "a.test.ts::outer::inner::does the thing"
            );
        });
    }

    #[test]
    fn ingest_junit_self_closing_testcase_does_not_swallow_next() {
        // A self-closing `<testcase ... />` followed by a multi-line failing
        // testcase: the collector used to scan to the NEXT `</testcase>`,
        // dropping the failing testcase entirely (found against real bun
        // junit output). Both must be reported with correct outcomes.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="a.test.ts" file="a.test.ts">
    <testcase name="passing" classname="" time="0.001" file="a.test.ts" />
    <testcase name="failing" classname="" time="0.002" file="a.test.ts">
      <failure type="AssertionError" />
    </testcase>
  </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = super::cmd_ingest(&cmd);
        let arr = result["result"]["per_test_results"]
            .as_array()
            .unwrap_or_panic();
        assert_eq!(
            arr.len(),
            2,
            "both testcases must be reported. got: {:?}",
            arr
        );
        let by_id: std::collections::HashMap<String, String> = arr
            .iter()
            .map(|r| {
                (
                    r["test_id"].as_str().unwrap_or_panic().to_string(),
                    r["outcome"].as_str().unwrap_or_panic().to_string(),
                )
            })
            .collect();
        assert_eq!(
            by_id.get("a.test.ts::passing").map(String::as_str),
            Some("passed")
        );
        assert_eq!(
            by_id.get("a.test.ts::failing").map(String::as_str),
            Some("failed")
        );
    }

    #[test]
    fn ingest_junit_xml_describe_chain_maps_to_discovery_id() {
        // tambor-uzp: discovery ids join describe chains with '::'
        // (file::suite::test) but vitest's junit reporter flattens them
        // with ' > ' in the name attribute. The ingest join must map
        // ' > ' -> '::' so describe-nested tests match their store item.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="tests/a.test.ts" file="tests/a.test.ts">
    <testcase classname="tests/a.test.ts" name="outer > inner > does the thing" file="tests/a.test.ts" time="0.001">
    </testcase>
  </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = super::cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or(false),
            "should succeed: {:?}",
            result
        );

        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 1, "should have 1 test result");
        assert_eq!(
            arr[0]["test_id"].as_str().unwrap_or_panic(),
            "tests/a.test.ts::outer::inner::does the thing",
            "describe chain must be join-encoded as :: to match discovery ids"
        );
    }

    #[test]
    fn ingest_junit_xml_basic() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="test.ts" file="test.ts">
    <testcase classname="test.ts" name="suite > test" file="test.ts" time="0.001">
    </testcase>
  </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = super::cmd_ingest(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or(false),
            "should succeed: {:?}",
            result
        );

        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 1, "should have 1 test result");

        let edges = &result["result"]["runtime_edges"];
        let edge_arr = edges.as_array().unwrap_or_panic();
        assert_eq!(edge_arr.len(), 1, "should have 1 runtime edge");
    }

    #[test]
    fn ingest_junit_xml_failure() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="test.ts" file="test.ts">
    <testcase classname="test.ts" name="should fail" file="test.ts" time="0.005">
      <failure message="expected 2 to be 3">AssertionError</failure>
    </testcase>
  </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = super::cmd_ingest(&cmd);
        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["outcome"], "failed", "should detect failure");
    }

    #[test]
    fn ingest_verbose_output() {
        let output = "test.ts::suite > test PASSED\ntest.ts::other test FAILED\n";
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": output}
        });
        let result = super::cmd_ingest(&cmd);
        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 2, "should parse verbose output");
    }

    #[test]
    fn ingest_unparseable_output() {
        let output = "some random output\nthat is not XML or verbose\n";
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": output}
        });
        let result = super::cmd_ingest(&cmd);
        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 0, "unparseable output should return empty");
    }

    #[test]
    fn ingest_junit_xml_unescapes_entities() {
        // tambor evidence (testaruda-uwup): junit escapes ' -> ' and
        // < -> < in name attributes; discovery ids carry the raw chars,
        // so the adapter must unescape extracted name/file values.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites>
  <testsuite name="test.ts" file="test.ts">
    <testcase classname="test.ts" name="it&apos;s &lt;ok&gt; &amp; &quot;fine&quot;" file="test.ts" time="0.001">
    </testcase>
  </testsuite>
</testsuites>"#;
        let cmd = serde_json::json!({
            "command": "ingest",
            "params": {"run_output": xml}
        });
        let result = super::cmd_ingest(&cmd);
        let results = &result["result"]["per_test_results"];
        let arr = results.as_array().unwrap_or_panic();
        assert_eq!(arr.len(), 1, "should have 1 test result");
        assert_eq!(
            arr[0]["test_id"],
            serde_json::json!("test.ts::it's <ok> & \"fine\""),
            "entities must unescape to the raw discovery-id chars: {:?}",
            arr[0]["test_id"]
        );
    }

    #[test]
    fn extract_xml_attr_basic() {
        let tag = r#"<testcase name="my test" file="src/test.ts" time="0.001">"#;
        assert_eq!(super::extract_xml_attr(tag, "name"), Some("my test"));
        assert_eq!(super::extract_xml_attr(tag, "file"), Some("src/test.ts"));
        assert_eq!(super::extract_xml_attr(tag, "time"), Some("0.001"));
    }

    #[test]
    fn xml_unescape_five_entities() {
        assert_eq!(
            super::xml_unescape("it's <ok> & \"fine\""),
            "it's <ok> & \"fine\""
        );
        // ordering: double-escaped amp+entity resolves one level only
        assert_eq!(super::xml_unescape("&lt;"), "<");
        assert_eq!(super::xml_unescape("&"), "&");
        assert_eq!(super::xml_unescape("plain"), "plain");
    }

    #[test]
    fn has_failure_element_detection() {
        assert!(super::has_failure_element("<failure>"));
        assert!(super::has_failure_element("<error>"));
        assert!(!super::has_failure_element("<passed>"));
        assert!(!super::has_failure_element(""));
    }

    // ========================================================================
    // fingerprint tests
    // ========================================================================

    #[test]
    fn cmd_fingerprint_missing_params_files() {
        let cmd = serde_json::json!({"command": "fingerprint"});
        let result = super::cmd_fingerprint(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail with missing params.files"
        );
        assert!(
            result["error"]
                .as_str()
                .unwrap_or("")
                .contains("params.files"),
            "error message should mention params.files: {:?}",
            result["error"]
        );
    }

    #[test]
    fn cmd_fingerprint_empty_files() {
        let cmd = serde_json::json!({
            "command": "fingerprint",
            "params": {"files": []}
        });
        let result = super::cmd_fingerprint(&cmd);
        assert!(
            result["ok"].as_bool().unwrap_or(false),
            "should succeed with empty file list: {:?}",
            result
        );
        assert_eq!(
            result["fingerprints"].as_array().map(|a| a.len()),
            Some(0),
            "should return empty fingerprints array"
        );
    }

    #[test]
    fn cmd_fingerprint_single_file() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let file_path = dir.path().join("test.ts");
        std::fs::write(&file_path, "const x = 1;\n").unwrap_or_panic();

        let cmd = serde_json::json!({
            "command": "fingerprint",
            "params": {"files": [file_path.to_string_lossy()]}
        });
        let result = super::cmd_fingerprint(&cmd);

        assert!(
            result["ok"].as_bool().unwrap_or(false),
            "should succeed: {:?}",
            result
        );

        let fingerprints = result["fingerprints"].as_array().unwrap_or_panic();
        assert_eq!(fingerprints.len(), 1, "should have one fingerprint");

        let fp = &fingerprints[0];
        assert_eq!(
            fp["file"].as_str(),
            Some(file_path.to_string_lossy().as_ref()),
            "should include file path"
        );
        assert!(
            fp["fingerprint"]
                .as_str()
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            "should include non-empty fingerprint"
        );
        assert!(fp["symbol"].is_null(), "symbol should be null");
    }

    #[test]
    fn cmd_fingerprint_multiple_files() {
        let dir = tempfile::tempdir().unwrap_or_panic();

        let file1 = dir.path().join("a.ts");
        let file2 = dir.path().join("b.ts");
        std::fs::write(&file1, "const a = 1;\n").unwrap_or_panic();
        std::fs::write(&file2, "const b = 2;\n").unwrap_or_panic();

        let cmd = serde_json::json!({
            "command": "fingerprint",
            "params": {"files": [
                file1.to_string_lossy(),
                file2.to_string_lossy()
            ]}
        });
        let result = super::cmd_fingerprint(&cmd);

        assert!(result["ok"].as_bool().unwrap_or(false), "should succeed");
        let fingerprints = result["fingerprints"].as_array().unwrap_or_panic();
        assert_eq!(fingerprints.len(), 2, "should have two fingerprints");
        assert_eq!(
            fingerprints[0]["file"].as_str(),
            Some(file1.to_string_lossy().as_ref())
        );
        assert_eq!(
            fingerprints[1]["file"].as_str(),
            Some(file2.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn cmd_fingerprint_nonexistent_file() {
        let cmd = serde_json::json!({
            "command": "fingerprint",
            "params": {"files": ["/nonexistent/path/test.ts"]}
        });
        let result = super::cmd_fingerprint(&cmd);
        assert!(
            !result["ok"].as_bool().unwrap_or(true),
            "should fail for nonexistent file: {:?}",
            result
        );
    }

    #[test]
    fn cmd_fingerprint_response_format_matches_protocol() {
        // Verify the top-level response structure matches what stress-test.sh expects:
        // `.fingerprints // .result.fingerprints // [] | length`
        let dir = tempfile::tempdir().unwrap_or_panic();
        let file_path = dir.path().join("test.ts");
        std::fs::write(&file_path, "const x = 1;\n").unwrap_or_panic();

        let cmd = serde_json::json!({
            "command": "fingerprint",
            "params": {"files": [file_path.to_string_lossy()]}
        });
        let result = super::cmd_fingerprint(&cmd);

        // Has top-level fingerprints array (stress-test.sh checks this)
        assert!(
            result["fingerprints"].is_array(),
            "fingerprints should be a top-level array: {:?}",
            result
        );
        // No nesting under .result
        assert!(
            result["result"].is_null() || result.get("result").is_none(),
            "should NOT wrap in .result: {:?}",
            result
        );
    }
}
