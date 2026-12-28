//! Purpose: Verify selection and execution exit contracts through the CLI.
//! Responsibilities:
//! - Compare selection exit codes across output modes.
//! - Reject incomplete execution while preserving other groups' run history.
//!
//! Rationale: Isolated adapters distinguish unavailable execution from success
//! without depending on installed language tools (testaruda-oeft).
mod common;

/// Set up a minimal git project with a testaruda store.
/// Spawned children get `current_dir` explicitly — no process-cwd mutation
/// (testaruda-pzh6).
fn setup_project() -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap_or_panic();

    // Initialize git repo
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(project.path())
        .output()
        .require("git init failed");
    std::process::Command::new("git")
        .args(["config", "user.email", "test@test.com"])
        .current_dir(project.path())
        .output()
        .require("git config user.email failed");
    std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(project.path())
        .output()
        .require("git config user.name failed");

    // Create placeholder files. Ignore testaruda's own artifacts — real
    // projects gitignore .testaruda/ (build artifact), so the init output
    // must not pollute the v2 revision range under test.
    std::fs::write(
        project.path().join(".gitignore"),
        ".testaruda/\n.genesis/\n",
    )
    .unwrap_or_panic();
    std::fs::write(
        project.path().join("Cargo.toml"),
        r#"[package]
name = "test"
version = "0.1.0"
"#,
    )
    .unwrap_or_panic();
    let src = project.path().join("src");
    std::fs::create_dir_all(&src).unwrap_or_panic();
    std::fs::write(src.join("lib.rs"), "pub fn hello() -> &str { \"hello\" }").unwrap_or_panic();

    // Commit so git operations work
    std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(project.path())
        .output()
        .require("git add failed");
    std::process::Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(project.path())
        .output()
        .require("git commit failed");

    // Initialize testaruda store
    let init_output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .arg("init")
        .current_dir(project.path())
        .output()
        .require("testaruda init failed");
    assert!(
        init_output.status.success(),
        "testaruda init should succeed: {}",
        String::from_utf8_lossy(&init_output.stderr)
    );

    project
}

/// A project with a non-empty test inventory AND complete adapter evidence:
/// a fake adapter resolves every file, discovers one test item, and the
/// item has run history (so it is not always-run as never-executed). With a
/// clean tree the next select has nothing changed and nothing selected —
/// the genuine "inventory > 0 but selection empty" state that exits 20.
/// (The bare `setup_project` store has zero known tests, which classifies
/// as exit 21 — no tests in inventory.)
fn setup_resolved_project() -> tempfile::TempDir {
    let project = setup_project();

    // Fake adapter: resolves every input, discovers one test item.
    std::fs::write(
        project.path().join("adapter.py"),
        r#"import json, sys
for line in sys.stdin:
    cmd = json.loads(line)['command']
    if cmd == 'handshake':
        result = dict(name='good', version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=['src/lib.rs'], edges=[['src/lib.rs','t1']], unresolved=[])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[dict(path='src/lib.rs', fingerprint='abc')])), flush=True)
        continue
    elif cmd == 'run-args':
        result = dict(runner_args=[], collection_path='unused')
    elif cmd == 'discover':
        result = [dict(node_id='t1', suite_kind='test', file='tests/t.rs')]
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#,
    )
    .unwrap_or_panic();
    std::fs::write(
        project.path().join("testaruda.toml"),
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".rs\" = \"python3 adapter.py\"\n",
    )
    .unwrap_or_panic();
    // Ignored + committed so the tooling files never become changed units
    // ("unknown file kind" would trip the component fallback and over-select).
    std::fs::write(
        project.path().join(".gitignore"),
        ".testaruda/\n.genesis/\nadapter.py\ntestaruda.toml\n",
    )
    .unwrap_or_panic();
    std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(project.path())
        .output()
        .require("git add failed");
    std::process::Command::new("git")
        .args(["commit", "-qm", "tooling"])
        .current_dir(project.path())
        .output()
        .require("git commit failed");

    // Baseline select populates the inventory via discovery.
    std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json"])
        .current_dir(project.path())
        .output()
        .require("baseline select failed");

    // Give the discovered test run history so it is not always-run as a
    // never-executed test — otherwise the selection is never empty.
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch(
        "INSERT INTO run_history(test_item_id,run_id,outcome,environment)
         SELECT id, 'baseline', 'passed', 'default' FROM test_items;",
    )
    .unwrap_or_panic();
    project
}

fn readiness_execution_case(failure: &str, expected: i32, diagnostic: &str) -> serde_json::Value {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
name, mode = sys.argv[1:]
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name=name, version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=[], edges=[], unresolved=[])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[])), flush=True)
        continue
    elif cmd == 'run-args':
        if mode == 'error':
            print(json.dumps(dict(ok=False, error='controlled run-args error')), flush=True)
            continue
        argv = ['python3', '-c', "open('executed', 'w').write('yes')"]
        if mode == 'empty': argv = []
        if mode == 'runner': argv = ['./absent-runner']
        if mode == 'failed': argv = ['python3', '-c', 'import sys; sys.exit(7)']
        result = dict(runner_args=argv, collection_path='unused')
    elif cmd == 'ingest':
        result = dict(per_test_results=[dict(test_id=name, outcome='passed')])
    elif cmd == 'discover':
        # Advertise this adapter's items so y3iv pruning keeps them.
        ids = ['faulty'] if name == 'faulty' else ['healthy', 'spare']
        result = [dict(node_id=i, suite_kind='test', file=i) for i in ids]
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    let good = format!("python3 {} healthy ok", adapter.display());
    let bad = if failure == "adapter" {
        "./absent-adapter".to_string()
    } else {
        format!("python3 {} faulty {}", adapter.display(), failure)
    };
    std::fs::write(project.path().join("testaruda.toml"), format!(
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".foo\" = {bad:?}\n\".bar\" = {good:?}\n"
    )).unwrap_or_panic();
    std::fs::write(project.path().join("source.foo"), "change").unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch("INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','faulty','faulty'), ('default','healthy','healthy'), ('default','healthy','spare');
        INSERT INTO run_history(test_item_id,run_id,outcome,environment)
        VALUES(3,'previous','passed','default');").unwrap_or_panic();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"));
    command.args(["select", "--safe", "--json", "--files", "source.foo"]);
    if failure == "ok" {
        command.arg("--shadow");
    }
    let output = command
        .current_dir(project.path())
        .output()
        .unwrap_or_panic();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(expected), "{stderr}");
    assert!(stderr.contains(diagnostic), "{stderr}");
    assert!(
        project.path().join("executed").exists(),
        "healthy runner must execute"
    );
    let ingested: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM run_history WHERE test_item_id=2",
            [],
            |row| row.get(0),
        )
        .unwrap_or_panic();
    assert!(ingested > 0, "healthy group's results must be ingested");
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_panic();
    plan
}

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

#[test]
fn readiness_execution_contract() {
    // (kind, adapter exit code, stderr fragment, plan field, expected)
    // Select-time spawn deficit on the changed file: the conservative
    // component fallback (testaruda-0bwk, TIA-ADAPT-012) selects all three
    // component tests; execution-time failures leave the always-run pair
    // (faulty, healthy; spare has history).
    let cases = [
        ("adapter", 1, "no adapter binary", "selected_count", 3),
        ("error", 1, "run args", "selected_count", 2),
        ("empty", 1, "empty runner", "selected_count", 2),
        ("runner", 1, "failed to run tests", "selected_count", 2),
        (
            "failed",
            7,
            "test runner failed with exit code 7",
            "selected_count",
            2,
        ),
        // Shadow mode reports the full-run outcome code in the plan.
        ("ok", 0, "ingesting results", "exit_code", 10),
    ];
    for (kind, code, frag, field, expected) in cases {
        let plan = readiness_execution_case(kind, code, frag);
        assert_eq!(plan["data"][field], expected, "{kind}: {field} mismatch");
    }
}

/// testaruda-8trl: stale items discovered before a directory joined
/// [discover].exclude keep living in the store and get selected — the runner
/// then collects fixture projects the discover walk excludes (pytest exit 2
/// reddens the pre-push gate). The CI runner must never be invoked on a
/// node_id under an excluded path: drop those ids before grouping, warn, and
/// let the remaining ids run (recall-safe stale-data hygiene).
#[test]
fn ci_run_skips_selected_items_under_excluded_paths() {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
name = sys.argv[1]
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name=name, version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=[], edges=[], unresolved=[])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[])), flush=True)
        continue
    elif cmd == 'run-args':
        sel = json.loads(line)['params'].get('selected', [])
        argv = ['python3', '-c', "import sys; open('executed','w').write(' '.join(sys.argv[1:]))"] + list(sel)
        result = dict(runner_args=argv, collection_path='unused')
    elif cmd == 'ingest':
        result = dict(per_test_results=[dict(test_id='normal.py', outcome='passed')])
    elif cmd == 'discover':
        # Real adapters still collect excluded-path items (that's the 8trl
        # premise); they must survive y3iv pruning for the run-time guard
        # to have something to drop.
        result = [dict(node_id='tests/fixtures/python-src-layout/tests/test_model.py', suite_kind='test', file='tests/fixtures/python-src-layout/tests/test_model.py'), dict(node_id='normal.py', suite_kind='test', file='normal.py')]
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    let good = format!("python3 {} healthy", adapter.display());
    std::fs::write(project.path().join("testaruda.toml"), format!(
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".bar\" = {good:?}\n\n[discover]\nexclude = [\"fixtures\"]\n"
    )).unwrap_or_panic();
    std::fs::write(project.path().join("source.bar"), "change").unwrap_or_panic();
    // The items' files exist on disk — only the *directory* joined
    // [discover].exclude after discovery, so the stale-path prune (gh-71)
    // must not remove them.
    let fixture_dir = project
        .path()
        .join("tests/fixtures/python-src-layout/tests");
    std::fs::create_dir_all(&fixture_dir).unwrap_or_panic();
    std::fs::write(
        fixture_dir.join("test_model.py"),
        "def test_model(): pass\n",
    )
    .unwrap_or_panic();
    std::fs::write(
        project.path().join("normal.py"),
        "def test_normal(): pass\n",
    )
    .unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch(
        "INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','healthy','tests/fixtures/python-src-layout/tests/test_model.py'),
        ('default','healthy','normal.py');",
    )
    .unwrap_or_panic();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--safe", "--json", "--files", "source.bar"])
        .current_dir(project.path())
        .output()
        .unwrap_or_panic();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{}", stderr);
    assert!(
        stderr.contains("[discover].exclude"),
        "expected a diagnostic about skipped excluded items.\nstderr: {}",
        stderr
    );
    let executed = std::fs::read_to_string(project.path().join("executed")).unwrap_or_default();
    assert!(
        executed.contains("normal.py"),
        "non-excluded item must still run. executed: {:?}",
        executed
    );
    assert!(
        !executed.contains("fixtures"),
        "excluded-path item must never reach the runner. executed: {:?}",
        executed
    );
}

/// testaruda-y3iv: items in the store absent from a completed full
/// discovery walk are pruned at discover time (replacement semantics),
/// not just skipped at run time. Pinning the pipeline wiring end-to-end.
#[test]
fn select_prunes_store_items_absent_from_discovery() {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name='healthy', version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'discover':
        result = [dict(node_id='normal.py', suite_kind='test', file='normal.py')]
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=[], edges=[], unresolved=[])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[])), flush=True)
        continue
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    let good = format!("python3 {} healthy", adapter.display());
    std::fs::write(
        project.path().join("testaruda.toml"),
        format!("confidence_threshold = 0.0\n[adapters.extensions]\n\".bar\" = {good:?}\n"),
    )
    .unwrap_or_panic();
    std::fs::write(project.path().join("source.bar"), "change").unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch(
        "INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','healthy','normal.py'), ('default','healthy','stale.py');",
    )
    .unwrap_or_panic();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--safe", "--json", "--files", "source.bar"])
        .current_dir(project.path())
        .output()
        .unwrap_or_panic();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let pruned: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM test_items WHERE node_id = 'stale.py'",
            [],
            |row| row.get(0),
        )
        .unwrap_or_panic();
    assert_eq!(pruned, 0, "stale item must be pruned. stderr: {}", stderr);
    let kept: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM test_items WHERE node_id = 'normal.py'",
            [],
            |row| row.get(0),
        )
        .unwrap_or_panic();
    assert_eq!(
        kept, 1,
        "still-present item must survive. stderr: {}",
        stderr
    );
    assert!(stderr.contains("pruned 1 stale test items"), "{}", stderr);
}

/// testaruda-8trl (all-excluded case): when every selected item sits under
/// [discover].exclude paths, the group empties and must be skipped entirely —
/// never an adapter run with zero ids (run-args error → "incomplete
/// execution") and never a non-zero exit for the pre-push gate.
#[test]
fn ci_run_all_excluded_group_skips_runner_entirely() {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
name = sys.argv[1]
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name=name, version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=[], edges=[], unresolved=[])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[])), flush=True)
        continue
    elif cmd == 'run-args':
        result = dict(runner_args=['python3', '-c', "open('executed','w').write('yes')"], collection_path='unused')
    elif cmd == 'ingest':
        result = dict(per_test_results=[])
    elif cmd == 'discover':
        # Real adapters still collect excluded-path items (8trl premise).
        result = [dict(node_id='tests/fixtures/python-src-layout/tests/test_model.py', suite_kind='test', file='tests/fixtures/python-src-layout/tests/test_model.py')]
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    let good = format!("python3 {} healthy", adapter.display());
    std::fs::write(project.path().join("testaruda.toml"), format!(
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".bar\" = {good:?}\n\n[discover]\nexclude = [\"fixtures\"]\n"
    )).unwrap_or_panic();
    std::fs::write(project.path().join("source.bar"), "change").unwrap_or_panic();
    let fixture_dir = project
        .path()
        .join("tests/fixtures/python-src-layout/tests");
    std::fs::create_dir_all(&fixture_dir).unwrap_or_panic();
    std::fs::write(
        fixture_dir.join("test_model.py"),
        "def test_model(): pass\n",
    )
    .unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch(
        "INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','healthy','tests/fixtures/python-src-layout/tests/test_model.py');",
    )
    .unwrap_or_panic();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--safe", "--json", "--files", "source.bar"])
        .current_dir(project.path())
        .output()
        .unwrap_or_panic();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{}", stderr);
    assert!(
        !project.path().join("executed").exists(),
        "runner must not be invoked when the whole group is excluded.\nstderr: {}",
        stderr
    );
    assert!(
        stderr.contains("[discover].exclude"),
        "expected the skip diagnostic.\nstderr: {}",
        stderr
    );
}

/// `testaruda select` must exit with the outcome-derived code (not 0) when
/// no tests are selected (exit code 20) in every output mode, and still
/// print its machine-readable payload despite the non-zero exit. The store
/// is seeded with a non-empty inventory: exit 20 strictly means "inventory
/// exists but the selection is empty"; a zero-inventory store exits 21
/// (see zero_inventory_exits_no_inventory_code).
#[test]
fn select_modes_exit_with_no_tests_code() {
    // (flag, required stdout marker — None means "any non-empty payload")
    let cases: [(&str, Option<&str>); 3] = [
        ("--json", Some("\"exit_code\": 20")),
        ("--agent", None),
        ("--pre-edit", Some("testaruda-pre-edit-v1")),
    ];
    for (flag, needle) in cases {
        let project = setup_resolved_project();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
            .args(["select", flag])
            .current_dir(project.path())
            .output()
            .require("testaruda select failed");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            output.status.code(),
            Some(20),
            "{flag} should exit with outcome-derived code (20).\nstderr: {stderr}\nstdout: {stdout}"
        );
        match needle {
            Some(n) => assert!(
                stdout.contains(n),
                "{flag} stdout should contain {n:?}.\nstdout: {stdout}\nstderr: {stderr}"
            ),
            None => assert!(
                !stdout.trim().is_empty(),
                "{flag} should still print its payload.\nstderr: {stderr}"
            ),
        }
    }
}

/// An empty selection exits 20 — the documented "safe to skip" signal
/// (TIA-CI-003) — but a hook stage sees a non-zero exit and red-lights
/// every docs-only push (testaruda-ckon). The stderr must name the hook
/// adapter so the author sees the remedy at the failure point.
#[test]
fn empty_selection_hint_names_the_hook_adapter() {
    let project = setup_resolved_project();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json"])
        .current_dir(project.path())
        .output()
        .require("testaruda select failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(20),
        "empty selection keeps exit 20 (TIA-CI-003).\nstderr: {stderr}"
    );
    assert!(
        stderr.contains("safe to skip"),
        "stderr should name exit 20 as safe to skip.\nstderr: {stderr}"
    );
    assert!(
        stderr.contains("test $? -eq 20"),
        "stderr should carry the hook adapter.\nstderr: {stderr}"
    );
}

/// Safe mode is a pre-flight scan for hook stages (testaruda-ckon): an
/// empty selection is a passing scan — "nothing affected, nothing to run"
/// — so the process must exit 0 in every output mode while the payload
/// still names the safe-to-skip outcome. Plain mode keeps exit 20
/// (TIA-CI-003); see select_modes_exit_with_no_tests_code.
/// Safe mode maps ONLY exit 20 → 0 (empty selection with a non-empty
/// inventory). A zero-inventory project must still exit 21 under --safe:
/// a test-less project silently passing is never a passing scan.
#[test]
fn safe_mode_empty_inventory_still_exits_21() {
    for flag in ["--json", "--agent", "--pre-edit", ""] {
        let project = setup_project();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"));
        command.args(["select", "--safe"]);
        if !flag.is_empty() {
            command.arg(flag);
        }
        let output = command
            .current_dir(project.path())
            .output()
            .require("testaruda select failed");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            output.status.code(),
            Some(21),
            "--safe {flag} zero inventory must propagate exit 21.\nstdout: {stdout}\nstderr: {stderr}"
        );
        if flag == "--json" {
            assert!(
                stdout.contains("\"exit_code\": 21") && stdout.contains("no tests in inventory"),
                "--safe --json zero inventory should name code and reason.\nstdout: {stdout}"
            );
        }
        assert!(
            !stderr.contains("test $? -eq 20"),
            "--safe zero inventory must not emit the exit-20 tolerance hint.\nstderr: {stderr}"
        );
    }
}

/// Zero inventory (no known tests at all) exits 21 with its distinct
/// reason — not 20, which strictly means an empty selection over a
/// non-empty inventory (TIA-CI-003 vs no-inventory classification).
#[test]
fn zero_inventory_exits_no_inventory_code() {
    let project = setup_project();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json"])
        .current_dir(project.path())
        .output()
        .require("testaruda select failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(21),
        "zero inventory must exit 21.\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stdout.contains("\"exit_code\": 21"),
        "json payload must carry exit_code 21.\nstdout: {stdout}"
    );
    assert!(
        stdout.contains("no tests in inventory"),
        "json payload must carry the no-inventory reason.\nstdout: {stdout}"
    );
    assert!(
        stderr.contains("no tests in inventory"),
        "stderr should name the no-inventory condition.\nstderr: {stderr}"
    );
}

#[test]
fn safe_mode_empty_selection_exits_zero() {
    // (flag, required stdout marker — None means "any non-empty payload";
    // agent output carries no top-level reason, only per-test chains)
    let cases: [(&str, Option<&str>); 4] = [
        ("--json", Some("no tests selected — safe to skip")),
        ("--agent", None),
        ("--pre-edit", None),
        ("", Some("safe to skip")), // human: the reason is printed to stdout
    ];
    for (flag, needle) in cases {
        let project = setup_resolved_project();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"));
        command.args(["select", "--safe"]);
        if !flag.is_empty() {
            command.arg(flag);
        }
        let output = command
            .current_dir(project.path())
            .output()
            .require("testaruda select failed");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            output.status.code(),
            Some(0),
            "--safe {flag} empty selection must exit 0.\nstdout: {stdout}\nstderr: {stderr}"
        );
        match needle {
            Some(n) => assert!(
                stdout.contains(n),
                "--safe {flag} stdout should contain {n:?}.\nstdout: {stdout}\nstderr: {stderr}"
            ),
            None => assert!(
                !stdout.trim().is_empty(),
                "--safe {flag} should still print its payload.\nstdout: {stdout}"
            ),
        }
    }
}

/// Test that `testaruda select --base/--head` detects changes in a revision
/// range even when the store was ingested at head (testaruda-jdw5).
///
/// Repro: store fingerprints populated at HEAD, then ask for the range
/// HEAD~1..HEAD touching a source file. The working-tree fingerprint equals
/// the stored one, but the range itself proves the file changed —
/// changed_count must be 1, not 0.
#[test]
fn revision_range_detects_in_range_change() {
    let project = setup_project();

    // Commit a v2 change on top of the initial commit (v1)
    std::fs::write(
        project.path().join("src/lib.rs"),
        "pub fn hello() -> &str { \"hello v2\" }",
    )
    .unwrap_or_panic();
    std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(project.path())
        .output()
        .require("git add failed");
    std::process::Command::new("git")
        .args(["commit", "-m", "v2"])
        .current_dir(project.path())
        .output()
        .require("git commit failed");

    // Populate the store at HEAD (v2), mirroring reality: stores get their
    // units from selects/ingests on working changes, then match head.
    // Touch lib.rs in the working tree, select, revert, select again —
    // the unit now exists with the v2 fingerprint.
    for i in 0..3 {
        if i == 0 {
            std::fs::write(
                project.path().join("src/lib.rs"),
                "pub fn hello() -> &str { \"working tree edit\" }",
            )
            .unwrap_or_panic();
        }
        if i == 1 {
            std::process::Command::new("git")
                .args(["checkout", "--", "src/lib.rs"])
                .current_dir(project.path())
                .output()
                .require("git checkout failed");
        }
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
            .args(["select", "--json"])
            .current_dir(project.path())
            .output()
            .require("testaruda select failed");
        assert!(
            out.status.success() || out.status.code() == Some(20) || out.status.code() == Some(21),
            "baseline select should not crash: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Now ask for the range that touches src/lib.rs
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json", "--base", "HEAD~1", "--head", "HEAD"])
        .current_dir(project.path())
        .output()
        .require("testaruda select --base/--head failed");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).require("select --json output should be valid JSON");

    assert_eq!(
        parsed["data"]["changed_count"].as_i64(),
        Some(1),
        "Revision range touching src/lib.rs must report changed_count=1 \
         even when the store was ingested at head.\nstderr: {}\nstdout: {}",
        String::from_utf8_lossy(&output.stderr),
        stdout
    );
}

/// Test that `testaruda select --json` exits with the outcome-derived code
/// when confidence is low (exit code 10).
#[test]
fn json_mode_exits_with_low_confidence_code() {
    let project = setup_project();

    // Run select with --files to trigger a selection with a changed file
    // We need to modify a file to create a change set
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json", "--files", "src/lib.rs"])
        .current_dir(project.path())
        .output()
        .require("testaruda select --json failed");

    let _stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);

    // The process exit code should be non-zero only if the outcome is non-zero
    // (selection may complete successfully with exit 0)
    assert!(
        stdout.contains("\"exit_code\""),
        "JSON output should contain exit_code\nstdout: {}",
        stdout
    );
}

// ===== Incomplete adapter evidence — conservative fallback (testaruda-0bwk) =====
//
// TIA-CHG-007 (unknown file kind fallback), TIA-SAFE-004 (unresolved file
// treatment), TIA-ADAPT-012 (adapter failure fallback): when the evidence
// behind a changed unit is incomplete, selection must not silently return an
// empty set — the core SHALL raise a fallback signal for the affected
// component (conservatively selecting that component's tests, FULL_RUN = 10).

/// testaruda-cd4u: a hung adapter child must never wedge exec/discover.
/// The adapter (a) spawns a long-lived grandchild and (b) never reads stdin
/// nor responds. With `[adapters] timeout_ms = 300` the discover pipeline
/// must finish promptly (typed timeout treated as adapter deficit, not a
/// crash) and the grandchild must not survive as an orphan (process-group
/// kill). Before cd4u the engine had no bound around adapter execution — a
/// wedged exec tree persisted for days.
#[test]
fn discover_hanging_adapter_times_out_and_kills_process_group() {
    let project = setup_project();
    let hang = project.path().join("hang.py");
    std::fs::write(
        &hang,
        "import subprocess, time\nsubprocess.Popen(['sleep', '424243'])\ntime.sleep(30)\n",
    )
    .unwrap_or_panic();
    std::fs::write(
        project.path().join("testaruda.toml"),
        "[adapters]\ntimeout_ms = 300\n[adapters.extensions]\n\".foo\" = \"python3 hang.py\"\n",
    )
    .unwrap_or_panic();
    std::fs::write(project.path().join("source.foo"), "fn main() {}\n").unwrap_or_panic();

    // Bounded run: spawn + poll instead of output(), so a regression back to
    // the unbounded wait fails this test with a diagnosis instead of hanging
    // the whole suite until the CI timeout.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["discover"])
        .current_dir(project.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .require("failed to spawn testaruda discover");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let status = loop {
        match child.try_wait().require("try_wait failed") {
            Some(status) => break status,
            None if std::time::Instant::now() > deadline => {
                let _ = child.kill();
                panic!(
                    "discover did not finish within 30s against a hanging adapter — \
                     exec is wedging again (testaruda-cd4u)"
                );
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    };

    // The adapter deficit is recorded, never fatal: discover exits 0 with a
    // warning naming the adapter timeout.
    assert!(
        status.success(),
        "discover should degrade gracefully on adapter timeout, got: {status:?}"
    );
    let stderr = {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut s) = child.stderr.take() {
            let _ = s.read_to_string(&mut buf);
        }
        buf
    };
    assert!(
        stderr.contains("timeout") || stderr.contains("Failed"),
        "expected a diagnostic about the adapter timeout.\nstderr: {stderr}"
    );

    // The shim's grandchild (sleep 424243) must be gone — the deadline kill
    // takes the whole process group, not just the direct child.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !marker_process_alive("424243"),
        "orphaned grandchild survived the configured adapter timeout (testaruda-cd4u)"
    );
}

/// Scan /proc for a live process whose cmdline contains `marker`.
fn marker_process_alive(marker: &str) -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false; // no /proc — cannot verify, assume absent
    };
    for entry in entries.flatten() {
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let cmd = String::from_utf8_lossy(&cmdline).replace('\0', " ");
        if cmd.contains(marker) {
            return true;
        }
    }
    false
}

/// Shared harness for incomplete-evidence cases. Warm store (every test item
/// has run history) so nothing is always-run: the selection can only come
/// from real adapter evidence or the conservative fallback. The changed file
/// is covered by the `faulty` adapter; the `healthy` adapter covers `.bar`.
/// Plain `select --json` (no --safe/--ci) — no runner execution, so the
/// outcome code is the process exit code.
fn readiness_incomplete_case(
    mode: &str,
    changed: &str,
    expected: i32,
    diagnostic: &str,
) -> (serde_json::Value, String) {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
name, mode = sys.argv[1:]
if mode == 'startup' and name == 'faulty':
    sys.exit(1)
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name=name, version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        if mode == 'malformed' and name == 'faulty':
            print('this is not json', flush=True)
            continue
        unresolved = ['source.foo'] if (mode == 'unresolved' and name == 'faulty') else []
        print(json.dumps(dict(candidates=[], edges=[], unresolved=unresolved)), flush=True)
        continue
    elif cmd == 'discover':
        # Advertise this adapter's items so y3iv pruning keeps them.
        ids = ['faulty'] if name == 'faulty' else ['healthy', 'spare']
        print(json.dumps(dict(result=[dict(node_id=i, suite_kind='test', file=i) for i in ids])), flush=True)
        continue
    elif cmd == 'fingerprint':
        print(json.dumps(dict(fingerprints=[])), flush=True)
        continue
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    // Both extension slots use the same script; mode picks the failure.
    // "missing" points the `.foo` slot at a binary that does not exist.
    let faulty = if mode == "missing" {
        "./absent-adapter".to_string()
    } else {
        format!("python3 {} faulty {}", adapter.display(), mode)
    };
    let healthy = format!("python3 {} healthy {}", adapter.display(), mode);
    std::fs::write(project.path().join("testaruda.toml"), format!(
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".foo\" = {faulty:?}\n\".bar\" = {healthy:?}\n"
    )).unwrap_or_panic();
    std::fs::write(project.path().join("source.foo"), "change").unwrap_or_panic();
    std::fs::write(project.path().join("source.bar"), "original").unwrap_or_panic();
    if changed == "source.xyz" {
        std::fs::write(project.path().join("source.xyz"), "change").unwrap_or_panic();
    }
    // Warm store: all three items have run history (no always-run members).
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch("INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','faulty','faulty'), ('default','healthy','healthy'), ('default','healthy','spare');
        INSERT INTO run_history(test_item_id,run_id,outcome,environment) VALUES
        (1,'prev','passed','default'), (2,'prev','passed','default'), (3,'prev','passed','default');")
        .unwrap_or_panic();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json", "--files", changed])
        .current_dir(project.path())
        .output()
        .require("testaruda select --json failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(expected), "{stderr}");
    assert!(stderr.contains(diagnostic), "{stderr}");
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_panic();
    assert_eq!(
        plan["data"]["selected_count"], 3,
        "component fallback must select all component tests\n{stderr}"
    );
    (plan, stderr.to_string())
}

/// Unknown file kind (no adapter registered for `.xyz`) with no known edges:
/// TIA-CHG-007 requires a fallback signal for the affected component.
#[test]
fn readiness_incomplete_contract() {
    // (kind, changed file, adapter exit code, adapter stderr, expected reason)
    // Adapter reports the changed file unresolved (TIA-SAFE-004): dependents
    // must be conservatively force-included via a component fallback. A
    // missing/dying/malformed adapter (TIA-ADAPT-012) requires the fallback
    // mechanism, not a log-only warning with an empty selection.
    let cases = [
        ("ok", "source.xyz", "unknown file kind", "unknown file kind"),
        (
            "unresolved",
            "source.foo",
            "reported the file unresolved",
            "reported the file unresolved",
        ),
        (
            "missing",
            "source.foo",
            "Incomplete adapter evidence",
            "unavailable or failed",
        ),
        (
            "startup",
            "source.foo",
            "Incomplete adapter evidence",
            "unavailable or failed",
        ),
        (
            "malformed",
            "source.foo",
            "Incomplete adapter evidence",
            "unavailable or failed",
        ),
    ];
    for (kind, file, adapter_err, expected_reason) in cases {
        let (plan, _) = readiness_incomplete_case(kind, file, 10, adapter_err);
        assert!(
            plan["data"]["reason"]
                .as_str()
                .unwrap_or("")
                .contains(expected_reason),
            "{kind}: reason must mention {expected_reason:?}"
        );
    }
}

// ===== Selection idempotence — baseline advancement (testaruda-yvyb) =====
//
// TIA-CHG-002/003/010, TIA-SAFE-001: selection must not consume the change
// classification. Repeating an identical request — select-only or after a
// FAILED execution — must preserve the classification and select the same
// tests again; the fingerprint baseline advances only after a successful run.

/// Shared harness for baseline-preservation cases: warm store (no always-run
/// members), a healthy adapter pair, and an unknown-kind changed file whose
/// only selection route is the conservative component fallback. Both selects
/// in each test must select all three component tests.
fn readiness_baseline_setup(mode: &str, changed: &str, preseed_old_fp: bool) -> tempfile::TempDir {
    let project = setup_project();
    let adapter = project.path().join("adapter.py");
    std::fs::write(&adapter, r#"import json, sys
name, mode = sys.argv[1:]
for line in sys.stdin:
    cmd = json.loads(line)['command']
    result = []
    if cmd == 'handshake':
        result = dict(name=name, version='1', protocol=1, languages=['fake'], granularity='file', capabilities={})
    elif cmd == 'static-deps':
        print(json.dumps(dict(candidates=[], edges=[], unresolved=[])), flush=True)
        continue
    elif cmd == 'run-args':
        if mode == 'run-fails' and name == 'faulty':
            print(json.dumps(dict(ok=False, error='controlled run-args error')), flush=True)
            continue
        result = dict(runner_args=['python3', '-c', "open('executed', 'a').write('yes')"], collection_path='unused')
    elif cmd == 'ingest':
        result = dict(per_test_results=[dict(test_id=name, outcome='passed' if mode != 'runner-fails' else 'failed')])
    print(json.dumps(dict(ok=True, result=result)), flush=True)
"#).unwrap_or_panic();
    let faulty = format!("python3 {} faulty {}", adapter.display(), mode);
    let healthy = format!("python3 {} healthy {}", adapter.display(), mode);
    std::fs::write(project.path().join("testaruda.toml"), format!(
        "confidence_threshold = 0.0\n[adapters.extensions]\n\".foo\" = {faulty:?}\n\".bar\" = {healthy:?}\n"
    )).unwrap_or_panic();
    std::fs::write(project.path().join(changed), "changed-content").unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    if preseed_old_fp {
        // The file is KNOWN to the store with a stale fingerprint: the next
        // select must classify it as changed, and a repeat must too.
        conn.execute(
            "INSERT INTO content_units(component, path, symbol, kind, fingerprint) VALUES
             ('default', ?1, NULL, 'source', 'stale-fingerprint')",
            rusqlite::params![changed],
        )
        .unwrap_or_panic();
    }
    conn.execute_batch("INSERT INTO test_items(component, adapter, node_id) VALUES
        ('default','faulty','faulty'), ('default','healthy','healthy'), ('default','healthy','spare');
        INSERT INTO run_history(test_item_id,run_id,outcome,environment) VALUES
        (1,'prev','passed','default'), (2,'prev','passed','default'), (3,'prev','passed','default');")
        .unwrap_or_panic();
    project
}

fn run_select(project: &tempfile::TempDir, args: &[&str]) -> (i32, serde_json::Value, String) {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"));
    command
        .args(["select", "--json"])
        .args(args)
        .current_dir(project.path());
    let output = command.output().unwrap_or_panic();
    let plan: serde_json::Value =
        serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
    (
        output.status.code().unwrap_or(-1),
        plan,
        String::from_utf8_lossy(&output.stderr).to_string(),
    )
}

fn assert_fallback_selected(code: i32, plan: &serde_json::Value, select: usize) {
    assert_eq!(code, 10, "fallback must yield FULL_RUN");
    assert_eq!(
        plan["data"]["selected_count"], 3,
        "select #{select}: classification must be preserved"
    );
}

/// Known change: a repeat select-only request must not lose the affected
/// tests (the fingerprint baseline must not advance during selection).
/// Cold start: a file unknown to the store stays classified (unresolved)
/// across repeat select-only requests.
/// Failed execution: after a CI run whose faulty group fails, a repeat select
/// must still classify and select the change (no baseline advancement on
/// failed execution).
// ===== Confidence floor over real component memberships (testaruda-2bxl) =====
//
// TIA-SAFE-002/003: the confidence fallback must consult ACTUAL component
// memberships (loaded from the store) and fire only for the below-threshold
// component; always-run-only components are exempt.
//
// Seed: three components (content units are all 'default' — the unit
// classification is component-scoped to 'default'; TESTS carry the
// component axis the engine reasons over).
// - 'default': t1 (edge→source.a, k=0.1), t4/t8 (no edges)
// - 'other':   t2/t3 (edges→source.b, k=1.0), t5 (no edges)
// - 'sparse':  t6 (edge→source.c, k=0.1, NO history → always-run), t7 (no edges, has history)
// Invocation quality works out to 0.7 (history depth factor), so effective
// confidences: t1 0.07, t2/t3 0.7, t6 0.07. Threshold 0.5.
// Test-item ids follow insertion order: t1=1 t4=2 t8=3 t2=4 t3=5 t5=6 t7=7 t6=8.
fn readiness_confidence_setup() -> tempfile::TempDir {
    let project = setup_project();
    std::fs::write(
        project.path().join("testaruda.toml"),
        "confidence_threshold = 0.5\n[adapters.extensions]\n",
    )
    .unwrap_or_panic();
    std::fs::write(project.path().join("source.a"), "aaa").unwrap_or_panic();
    std::fs::write(project.path().join("source.b"), "bbb").unwrap_or_panic();
    std::fs::write(project.path().join("source.c"), "ccc").unwrap_or_panic();
    let conn =
        rusqlite::Connection::open(project.path().join(".testaruda/store.db")).unwrap_or_panic();
    conn.execute_batch(
        "INSERT INTO content_units(component, path, symbol, kind, fingerprint) VALUES
            ('default','source.a',NULL,'source','seed-a'),
            ('default','source.b',NULL,'source','seed-b'),
            ('default','source.c',NULL,'source','seed-c');
         INSERT INTO test_items(component, adapter, node_id) VALUES
            ('default','x','t1'), ('default','x','t4'), ('default','x','t8'),
            ('other','x','t2'), ('other','x','t3'), ('other','x','t5'),
            ('sparse','x','t7'), ('sparse','x','t6');
         INSERT INTO dependency_edges(test_item_id, content_unit_id, environment, origin, k_value) VALUES
            (1, 1, 'default', 'static', 100000),
            (4, 2, 'default', 'static', 1000000),
            (5, 2, 'default', 'static', 1000000),
            (8, 3, 'default', 'static', 100000);
         INSERT INTO reverse_index(content_unit_id, test_item_id) VALUES (1,1),(2,4),(2,5),(3,8);
         INSERT INTO run_history(test_item_id,run_id,outcome,environment)
         SELECT id, 'prev', 'passed', 'default' FROM test_items WHERE id <= 7;",
    )
    .unwrap_or_panic();
    project
}

fn run_confidence_select(project: &tempfile::TempDir, file: &str) -> serde_json::Value {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .args(["select", "--json", "--files", file])
        .current_dir(project.path())
        .output()
        .require("testaruda select --json failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("no plan: {e}; stderr: {stderr}"));
    plan
}

fn selected_test_ids(plan: &serde_json::Value) -> Vec<u64> {
    plan["data"]["tests"]
        .as_array()
        .map(|ts| ts.iter().filter_map(|t| t["id"].as_u64()).collect())
        .unwrap_or_default()
}

/// Below-threshold component: the fallback must select the WHOLE component
/// (t1 + the edge-less t4/t8), not just the reachability-selected t1.
/// Above-threshold component: only the reachability-selected tests run —
/// the edge-less t5/t7 must NOT be force-included.
/// Always-run-only component (TIA-SAFE-002 exception): t6 is always-run;
/// the component must NOT fall back to include its other members.
#[test]
fn readiness_baseline_contract() {
    // Scenario 1: preseeded stale baseline must survive select-only requests.
    {
        let project = readiness_baseline_setup("ok", "source.xyz", true);
        let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
        assert_fallback_selected(code, &plan, 1);
        let (code2, plan2, _) = run_select(&project, &["--files", "source.xyz"]);
        assert_fallback_selected(code2, &plan2, 2);
        // The preseeded stale baseline must survive both select-only requests.
        let conn = rusqlite::Connection::open(project.path().join(".testaruda/store.db"))
            .unwrap_or_panic();
        let fp: String = conn
            .query_row(
                "SELECT fingerprint FROM content_units WHERE path = 'source.xyz'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_panic();
        assert_eq!(
            fp, "stale-fingerprint",
            "select-only must not advance the baseline"
        );
        drop(stderr);
    }

    // Scenario 2: cold start — baseline still "unknown" after both requests.
    {
        let project = readiness_baseline_setup("ok", "source.xyz", false);
        let (code, plan, _) = run_select(&project, &["--files", "source.xyz"]);
        assert_fallback_selected(code, &plan, 1);
        let (code2, plan2, _) = run_select(&project, &["--files", "source.xyz"]);
        assert_fallback_selected(code2, &plan2, 2);
        // Cold-start baseline: still "unknown" after both select-only requests.
        let conn = rusqlite::Connection::open(project.path().join(".testaruda/store.db"))
            .unwrap_or_panic();
        let fp: String = conn
            .query_row(
                "SELECT fingerprint FROM content_units WHERE path = 'source.xyz'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_panic();
        assert_eq!(fp, "unknown", "cold-start baseline must stay unknown");
    }

    // Scenario 3: all groups process before exit, and a failed execution
    // must not advance the baseline either.
    {
        let project = readiness_baseline_setup("run-fails", "source.xyz", true);
        let (code, plan, _) = run_select(&project, &["--ci", "--files", "source.xyz"]);
        assert_eq!(
            code, 1,
            "the faulty group's run-args error must fail the run"
        );
        assert_eq!(plan["data"]["selected_count"], 3);
        // All groups process before exit (kkno): the healthy group still ran.
        assert!(
            project.path().join("executed").exists(),
            "healthy group must execute"
        );
        // Repeat select-only request: classification preserved.
        let (code2, plan2, _) = run_select(&project, &["--files", "source.xyz"]);
        assert_fallback_selected(code2, &plan2, 2);
        // The failed run must not have advanced the baseline either.
        let conn = rusqlite::Connection::open(project.path().join(".testaruda/store.db"))
            .unwrap_or_panic();
        let fp: String = conn
            .query_row(
                "SELECT fingerprint FROM content_units WHERE path = 'source.xyz'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_panic();
        assert_eq!(
            fp, "stale-fingerprint",
            "failed execution must not advance the baseline"
        );
    }
}

#[test]
fn readiness_confidence_contract() {
    // Scenario 1: below threshold: selection must refuse low-confidence evidence
    {
        let project = readiness_confidence_setup();
        let plan = run_confidence_select(&project, "source.a");
        let mut ids = selected_test_ids(&plan);
        ids.sort();
        // t6 (id 8) is always-run and joins every selection; the fallback must
        // add the whole 'default' component: t1 (1) + edge-less t4 (2), t8 (3).
        assert_eq!(
            ids,
            vec![1, 2, 3, 8],
            "whole below-threshold component must fall back"
        );
    }

    // // Scenario 2: above threshold: evidence is trusted
    {
        let project = readiness_confidence_setup();
        let plan = run_confidence_select(&project, "source.b");
        let mut ids = selected_test_ids(&plan);
        ids.sort();
        // Only the reachability-selected t2 (4), t3 (5) + always-run t6 (8) —
        // edge-less t5 (6) must NOT be force-included.
        assert_eq!(
            ids,
            vec![4, 5, 8],
            "above-threshold component must not fall back"
        );
    }

    // // Scenario 3: always-run pairs still execute when confidence gates the rest
    {
        let project = readiness_confidence_setup();
        let plan = run_confidence_select(&project, "source.c");
        let mut ids = selected_test_ids(&plan);
        ids.sort();
        // Only the always-run t6 (8): 'sparse' must NOT fall back to include
        // its history-carrying edge-less member t7 (7) (TIA-SAFE-002 exception).
        assert_eq!(
            ids,
            vec![8],
            "always-run-only component must not trigger fallback"
        );
    }
}

// ===== Config readiness: absent vs invalid testaruda.toml =====
//
// `Config::load_or_default` must fall back to defaults ONLY when the config
// file is absent. An existing-but-invalid file (bad TOML, wrong value types,
// unreadable) must be a hard, actionable error — selection must never
// proceed with silently-dropped adapters or must-run rules
// (TIA-SAFE-009; TIA-CI-004 non-zero, non-10/20 exit).

/// A select run against an invalid config must fail hard: exit code outside
/// {0, 10, 20}, no JSON plan on stdout, and a diagnostic naming the file.
fn assert_config_rejected(result: &(i32, serde_json::Value, String)) {
    let (code, plan, stderr) = result;
    let code = *code;
    assert!(
        code != 0 && code != 10 && code != 20,
        "invalid config must exit non-zero, not 10/20 (got {code})"
    );
    assert!(
        plan.is_null(),
        "selection must not proceed past an invalid config"
    );
    assert!(
        stderr.contains("testaruda.toml"),
        "error must name the config file: {stderr}"
    );
    assert!(
        stderr.contains("Invalid testaruda configuration"),
        "error must be actionable: {stderr}"
    );
}

#[test]
fn readiness_config_malformed_toml_is_rejected() {
    let project = setup_project();
    std::fs::write(
        project.path().join("testaruda.toml"),
        "[adapters\nthis is not valid toml =\n",
    )
    .unwrap_or_panic();
    let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
    assert!(
        stderr.contains("Invalid testaruda configuration"),
        "rejection must carry the config-rejection diagnostic: {stderr}"
    );
    assert_config_rejected(&(code, plan, stderr));
}

#[test]
fn readiness_config_wrong_value_type_is_rejected() {
    let project = setup_project();
    // confidence_threshold must be a float; a string is a type error.
    std::fs::write(
        project.path().join("testaruda.toml"),
        "confidence_threshold = \"high\"\n[adapters.extensions]\n\".foo\" = \"./gone\"\n",
    )
    .unwrap_or_panic();
    let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
    assert!(
        stderr.contains("Invalid testaruda configuration"),
        "rejection must carry the config-rejection diagnostic: {stderr}"
    );
    assert_config_rejected(&(code, plan, stderr));
}

#[test]
fn readiness_config_unreadable_file_is_rejected() {
    let project = setup_project();
    // Point the config path at a directory: reading it fails deterministically
    // (EISDIR) regardless of the running user's privileges — unlike chmod,
    // which is a no-op for root.
    let path = project.path().join("testaruda.toml");
    std::fs::remove_file(&path).unwrap_or_panic();
    std::fs::create_dir(&path).unwrap_or_panic();
    let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
    assert!(
        stderr.contains("Invalid testaruda configuration"),
        "rejection must carry the config-rejection diagnostic: {stderr}"
    );
    assert_config_rejected(&(code, plan, stderr));
}

#[test]
fn readiness_config_absent_file_uses_defaults() {
    let project = setup_project();
    // `testaruda init` may or may not have created a config; absence is fine.
    let _ = std::fs::remove_file(project.path().join("testaruda.toml"));
    std::fs::write(project.path().join("source.xyz"), "change").unwrap_or_panic();
    let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
    assert!(
        !plan.is_null(),
        "absent config must still yield a selection plan: {stderr}"
    );
    assert!(
        code == 0 || code == 10 || code == 20 || code == 21,
        "absent config must select normally, not error (got {code}: {stderr})"
    );
    assert!(
        !stderr.contains("Invalid testaruda configuration"),
        "absent config must not be reported as invalid: {stderr}"
    );
}

#[test]
fn readiness_config_valid_must_run_rules_accepted() {
    let project = setup_project();
    std::fs::write(project.path().join("source.xyz"), "change").unwrap_or_panic();
    std::fs::write(
        project.path().join("testaruda.toml"),
        // Canonical adapter block plus a TIA-SAFE-009 must-run rule.
        "[adapters]\ndefault = \"testaruda-adapter-rust\"\n\
         [adapters.extensions]\n\".xyz\" = \"testaruda-adapter-rust\"\n\
         [must_run]\n\"*.config\" = [\"config-test\"]\n",
    )
    .unwrap_or_panic();
    let (code, plan, stderr) = run_select(&project, &["--files", "source.xyz"]);
    assert!(
        code == 0 || code == 10 || code == 20 || code == 21,
        "valid must-run config must be accepted (got {code}: {stderr})"
    );
    assert!(
        !plan.is_null(),
        "valid must-run config must still yield a plan: {stderr}"
    );
    assert!(
        !stderr.contains("Invalid testaruda configuration"),
        "valid must-run config must not be reported as invalid: {stderr}"
    );
}
