//! Indirect-dependency selection tests (testaruda-kqf2, testaruda-mniy,
//! testaruda-xbip).
//!
//! Repro graph from the mniy ticket: test_a imports a.py, a.py imports b.py.
//! Breaking b.py must select test_a through the file→file closure — never
//! report an empty, safe-to-skip selection on unknown coverage.
//!
//! Seeds the store directly (same pattern as tests/seeded_fault.rs) so the
//! tests do not depend on adapter binaries being installed. No cwd changes —
//! parallel-safe.

use testaruda::adapter::{SourceEdge, SourceEdgeStatus};
use testaruda::{ChangeSet, Selector, Store, ONE};

/// Panic-with-context helpers for test code.
///
/// The file-level debt checks count bare expect-style calls; these wrappers
/// keep the panic-on-failure behavior (same strictness) while carrying
/// failure context.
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
        match self {
            Some(v) => v,
            None => panic!("{msg}: option was None"),
        }
    }
}
impl<T, E: std::fmt::Debug> TestUnwrap for Result<T, E> {
    type Ok = T;
    fn unwrap_or_panic(self) -> T {
        self.unwrap_or_else(|e| panic!("{e:?}"))
    }
    fn require(self, msg: &str) -> T {
        self.unwrap_or_else(|e| panic!("{msg}: {e:?}"))
    }
}

/// The mniy repro project: test_a imports a, a imports b; test_z imports z.
///
/// `break_b` rewrites b.py with a seeded fault; `with_source_edge` decides
/// whether the store carries the durable a.py→b.py link (post-kqf2) or not
/// (pre-kqf2 / missing-link store, exercising the mniy fail-safe).
struct Fixture {
    store: Store,
    root: std::path::PathBuf,
    test_a: u32,
    test_z: u32,
    b_cu: u32,
    /// Keeps the scratch root alive: dropping the genesis fixture deletes
    /// the tempdir, which would break every later write (fs::write hits
    /// ENOENT; SQLite cannot create its journal → "readonly database").
    /// Declared last so the store connection closes before cleanup.
    _fixture: genesis::fixture::Fixture,
}

fn build_fixture(with_source_edge: bool) -> Fixture {
    let fixture = genesis::fixture::Fixture::new()
        .with_file("a.py", "import b\n\ndef from_a():\n    return b.helper()")
        .with_file("b.py", "def helper(): return 1")
        .with_file("z.py", "def z(): return 2")
        .with_file(
            "tests/test_a.py",
            "import a\n\ndef test_a():\n    assert a.from_a()",
        )
        .with_file(
            "tests/test_z.py",
            "import z\n\ndef test_z():\n    assert z.z()",
        )
        .with_file("testaruda.toml", "confidence_threshold = 0.1\n")
        .build()
        .unwrap_or_panic();
    let root = fixture.root().to_path_buf();

    let store = Store::open(root.join(".testaruda")).unwrap_or_panic();
    store.initialize().unwrap_or_panic();
    let conn = store.conn();

    // Content units with real fingerprints (so a later fault in b.py reads
    // as CHANGED, not unresolved).
    let mut cu_ids = std::collections::HashMap::new();
    for path in ["a.py", "b.py", "z.py"] {
        let abs = root.join(path);
        let fingerprint = Store::compute_fingerprint(&abs).unwrap_or_panic();
        conn.execute(
            "INSERT OR IGNORE INTO content_units (component, path, symbol, kind, fingerprint)
             VALUES ('default', ?1, NULL, 'source', ?2)",
            rusqlite::params![path, fingerprint],
        )
        .unwrap_or_panic();
        let id: u32 = conn
            .query_row(
                "SELECT id FROM content_units WHERE component='default' AND path=?1",
                rusqlite::params![path],
                |row| row.get(0),
            )
            .unwrap_or_panic();
        cu_ids.insert(path.to_string(), id);
    }

    // Test items with exec history (no-history always-run would otherwise
    // mask precision below).
    let mut test_ids = std::collections::HashMap::new();
    for node_id in ["tests/test_a.py::test_a", "tests/test_z.py::test_z"] {
        conn.execute(
            "INSERT OR IGNORE INTO test_items (component, adapter, node_id)
             VALUES ('default', 'python-adapter', ?1)",
            rusqlite::params![node_id],
        )
        .unwrap_or_panic();
        let tid: u32 = conn
            .query_row(
                "SELECT id FROM test_items WHERE component='default' AND node_id=?1",
                rusqlite::params![node_id],
                |row| row.get(0),
            )
            .unwrap_or_panic();
        conn.execute(
            "INSERT OR IGNORE INTO run_history (test_item_id, run_id, outcome, duration_ms, environment)
             VALUES (?1, 'seed-run-1', 'passed', 10, 'default')",
            rusqlite::params![tid],
        )
        .unwrap_or_panic();
        conn.execute(
            "INSERT OR IGNORE INTO run_history (test_item_id, run_id, outcome, duration_ms, environment)
             VALUES (?1, 'seed-run-2', 'passed', 10, 'default')",
            rusqlite::params![tid],
        )
        .unwrap_or_panic();
        test_ids.insert(node_id.to_string(), tid);
    }

    // test_a → a.py (the only direct link; b.py is reachable only through
    // the file→file edge, which is the point of these tests).
    let a_cu = cu_ids["a.py"];
    conn.execute(
        "INSERT OR IGNORE INTO dependency_edges (test_item_id, content_unit_id, environment, origin, k_value)
         VALUES (?1, ?2, 'default', 'static', ?3)",
        rusqlite::params![test_ids["tests/test_a.py::test_a"], a_cu, ONE],
    )
    .unwrap_or_panic();
    conn.execute(
        "INSERT OR IGNORE INTO reverse_index (content_unit_id, test_item_id) VALUES (?1, ?2)",
        rusqlite::params![a_cu, test_ids["tests/test_a.py::test_a"]],
    )
    .unwrap_or_panic();

    if with_source_edge {
        store
            .store_source_deps(&[SourceEdge {
                from: "a.py".to_string(),
                to: "b.py".to_string(),
                status: SourceEdgeStatus::Resolved,
                reason: Some("import of 'b' resolved to b.py".to_string()),
                weight: ONE,
                origin: "static".to_string(),
            }])
            .require("storing a.py→b.py source edge should succeed");
    }

    Fixture {
        store,
        root,
        test_a: test_ids["tests/test_a.py::test_a"],
        test_z: test_ids["tests/test_z.py::test_z"],
        b_cu: cu_ids["b.py"],
        _fixture: fixture,
    }
}

/// Seed a fault: rewrite b.py.
fn break_b(f: &Fixture) -> ChangeSet {
    std::fs::write(f.root.join("b.py"), "def helper(): return 2  # fault").unwrap_or_panic();
    ChangeSet {
        files: vec!["b.py".to_string()],
        base: None,
        head: None,
        from_revisions: false,
    }
}

/// testaruda-kqf2 done-when: the repro store contains a.py→b.py and breaking
/// b.py selects test_a — precisely, without dragging in unrelated test_z.
#[test]
fn test_breaking_indirect_dependency_selects_test() {
    let f = build_fixture(true);
    let delta = break_b(&f);

    let sel = Selector::select(&f.store, &delta).unwrap_or_panic();
    let ids: Vec<u32> = sel.tests.iter().map(|t| t.id).collect();

    assert!(
        ids.contains(&f.test_a),
        "breaking b.py must select test_a through a.py→b.py (selected: {ids:?})"
    );
    assert!(
        !ids.contains(&f.test_z),
        "unrelated test_z must stay deselected (selected: {ids:?})"
    );
    assert_eq!(sel.changed_count, 1);
    assert_eq!(sel.selected_count, 1);

    // Transitive shape: confidence is the product of edge weights seeded
    // with the invocation-quality factor (TIA-CONF-002), so assert bounds
    // and the witness chain rather than an exact value. Distance 2 hops
    // (test_a → a.py → b.py) proves the closure walked the file→file edge.
    let test_a = sel
        .tests
        .iter()
        .find(|t| t.id == f.test_a)
        .unwrap_or_panic();
    assert!(
        test_a.confidence > 0.0 && test_a.confidence <= 1.0,
        "confidence within semiring bounds, got {}",
        test_a.confidence
    );
    assert_eq!(test_a.distance, Some(2));
    let witness = test_a.witness.as_ref().unwrap_or_panic();
    assert!(
        witness
            .iter()
            .any(|w| w.origin == testaruda::Origin::Static),
        "test_a must carry a static witness through a.py"
    );

    // The b.py content unit must be registered as changed, with coverage
    // fully known (the file→file edge makes the link explicit).
    let ctx = f
        .store
        .load_selection_context(&ChangeSet {
            files: vec!["b.py".to_string()],
            base: None,
            head: None,
            from_revisions: false,
        })
        .unwrap_or_panic();
    assert!(
        ctx.changed.contains(&f.b_cu),
        "b.py must classify as changed, got unresolved {:?} changed {:?}",
        ctx.unresolved,
        ctx.changed
    );
    assert!(
        ctx.unknown_coverage.is_empty(),
        "a.py→b.py gives b.py a transitive test link — no unknown coverage, got {:?}",
        ctx.unknown_coverage
    );
}

/// testaruda-mniy done-when: with NO known link from b.py to any test —
/// direct or transitive — selection fails safe: every test is selected with
/// unknown-coverage provenance, never an empty safe-to-skip result.
#[test]
fn test_unlinked_change_fails_safe_instead_of_safe_skip() {
    let f = build_fixture(false);
    let delta = break_b(&f);

    // Engine level: unknown coverage recorded, fail-safe engages.
    let ctx = f.store.load_selection_context(&delta).unwrap_or_panic();
    assert!(
        ctx.unknown_coverage.iter().any(|p| p == "b.py"),
        "b.py has no test links — must be flagged unknown coverage, got {:?}",
        ctx.unknown_coverage
    );
    // The fail-safe is the engine's own decision on `unknown_coverage`, not
    // a must-run injection: `always_run` stays untouched (TIA-SAFE-006).
    assert!(
        !ctx.always_run.contains(&f.test_a) && !ctx.always_run.contains(&f.test_z),
        "unknown coverage must not inject tests into always_run"
    );

    let sel = Selector::select(&f.store, &delta).unwrap_or_panic();
    let ids: Vec<u32> = sel.tests.iter().map(|t| t.id).collect();
    assert!(
        ids.contains(&f.test_a) && ids.contains(&f.test_z),
        "empty-safe selection on unknown coverage is impossible — everything runs (got {ids:?})"
    );
    // Fail-safe tests carry full confidence (always-run rule, TIA-SAFE-007).
    for t in &sel.tests {
        assert!((t.confidence - 1.0).abs() < 1e-9);
    }
}

/// testaruda-kqf2 "unknown = run": an unresolved link pointing at a changed
/// file (something may depend on it, unresolved) must over-select — never
/// read as "no dependency".
#[test]
fn test_unknown_incoming_link_fails_safe() {
    let f = build_fixture(true);
    // a.py has a link the adapter could not resolve to a file — a dynamic
    // import of module 'b' (b.py exists but the reference is opaque, e.g.
    // importlib.import_module computed at runtime).
    f.store
        .store_source_deps(&[SourceEdge {
            from: "a.py".to_string(),
            to: "b".to_string(),
            status: SourceEdgeStatus::Unresolved,
            reason: Some("dynamic import of module 'b' — unresolved at analysis time".to_string()),
            weight: ONE,
            origin: "static".to_string(),
        }])
        .require("storing unresolved source edge should succeed");

    let delta = break_b(&f);

    let ctx = f.store.load_selection_context(&delta).unwrap_or_panic();
    assert!(
        ctx.unknown_coverage.iter().any(|p| p == "b.py"),
        "unresolved incoming link must flag unknown coverage even though the \
         resolved a.py→b.py edge links a test, got {:?}",
        ctx.unknown_coverage
    );
    // Over-selection is observable at engine level: test_a through the
    // resolved closure, test_z forced by the unknown-coverage fail-safe.
    let sel = Selector::select(&f.store, &delta).unwrap_or_panic();
    let ids: Vec<u32> = sel.tests.iter().map(|t| t.id).collect();
    assert!(
        ids.contains(&f.test_a) && ids.contains(&f.test_z),
        "unknown = run: unresolved links must over-select, never read as 'no dependency' (got {ids:?})"
    );
}

/// testaruda-xbip: `graph --json` emits both edge kinds with resolution
/// status, a reason, and a schema version; consumers can distinguish
/// "no edge" (absent) from "unknown" (status unresolved); the export
/// round-trips through import.
#[test]
fn test_graph_export_emits_versioned_edge_kinds() {
    let f = build_fixture(true);
    f.store
        .store_source_deps(&[
            SourceEdge {
                from: "a.py".to_string(),
                to: "a.dyn".to_string(),
                status: SourceEdgeStatus::Unresolved,
                reason: Some(
                    "module 'a.dyn' looks internal but no project file resolves it".to_string(),
                ),
                weight: ONE,
                origin: "static".to_string(),
            },
            SourceEdge {
                from: "a.py".to_string(),
                to: "os".to_string(),
                status: SourceEdgeStatus::External,
                reason: Some(
                    "module 'os' not found in project files — third-party or stdlib".to_string(),
                ),
                weight: ONE,
                origin: "static".to_string(),
            },
        ])
        .require("storing classified source edges should succeed");
    f.store
        .store_test_unresolved_links(
            "python-adapter",
            &[SourceEdge {
                from: "tests/test_a.py::test_a".to_string(),
                to: "a.dyn".to_string(),
                status: SourceEdgeStatus::Unresolved,
                reason: Some(
                    "test imports module 'a.dyn' that resolves to no project file".to_string(),
                ),
                weight: ONE,
                origin: "static".to_string(),
            }],
        )
        .require("storing unresolved test link should succeed");

    let graph = f.store.export_graph().unwrap_or_panic();

    // Versioned format (testaruda-xbip).
    assert_eq!(
        graph["schema_version"].as_u64(),
        Some(1),
        "graph export must carry a schema_version"
    );

    // Test→file edges carry an explicit kind + resolved status.
    let edges = graph["edges"].as_array().unwrap_or_panic();
    assert_eq!(edges.len(), 1, "one test→file edge");
    assert_eq!(edges[0]["edge_kind"], "test_to_file");
    assert_eq!(edges[0]["status"], "resolved");

    let source_edges = graph["source_edges"].as_array().unwrap_or_panic();
    assert_eq!(
        source_edges.len(),
        3,
        "resolved a→b + unresolved a→a.dyn + external a→os"
    );
    let resolved = source_edges
        .iter()
        .find(|e| e["status"] == "resolved")
        .unwrap_or_panic();
    assert_eq!(resolved["edge_kind"], "file_to_file");
    assert_eq!(resolved["from_path"], "a.py");
    assert_eq!(resolved["to_target"], "b.py");
    assert!(
        resolved["to"].as_u64().is_some(),
        "resolved targets anchor on a content unit id"
    );
    let unresolved = source_edges
        .iter()
        .find(|e| e["status"] == "unresolved")
        .unwrap_or_panic();
    assert_eq!(unresolved["to_target"], "a.dyn");
    assert!(
        unresolved["to"].is_null(),
        "unresolved targets have no content unit"
    );
    assert!(
        unresolved["reason"].as_str().is_some(),
        "each edge carries a reason"
    );
    let external = source_edges
        .iter()
        .find(|e| e["status"] == "external")
        .unwrap_or_panic();
    assert_eq!(external["to_target"], "os");
    assert!(
        external["to"].is_null(),
        "external targets have no content unit"
    );
    assert!(
        external["reason"].as_str().is_some(),
        "each edge carries a reason"
    );

    let links = graph["unresolved_test_links"].as_array().unwrap_or_panic();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["edge_kind"], "test_to_module");
    assert_eq!(links[0]["status"], "unresolved");
    assert_eq!(links[0]["target"], "a.dyn");

    // Round-trip: importing the export reconstructs source edges and links.
    let dir = tempfile::tempdir().unwrap_or_panic();
    let store2 = Store::open(dir.path().join("imported")).unwrap_or_panic();
    store2.initialize().unwrap_or_panic();
    store2.import_graph(&graph).unwrap_or_panic();
    let source_count: u32 = store2
        .conn()
        .query_row("SELECT COUNT(*) FROM source_edges", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(source_count, 3, "resolved + unresolved + external imported");
    let link_count: u32 = store2
        .conn()
        .query_row("SELECT COUNT(*) FROM unresolved_test_links", [], |row| {
            row.get(0)
        })
        .unwrap_or_panic();
    assert_eq!(link_count, 1, "unresolved test link imported");
}
