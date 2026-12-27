//! Graph export/import tests (TIA-STORE-003).
//! Extracted from store.rs: the inline test module pushed the file past
//! the pretender 5000-file-lines gate (same remedy as
//! store_calibration_tests.rs).

use crate::store::Store;

/// Panic-with-context helpers for test code (re-exported trait import).
use crate::test_util::TestUnwrap;

// ── Graph export/import tests (TIA-STORE-003) ──

#[test]
fn test_graph_export_roundtrip() {
    let dir = tempfile::tempdir().unwrap_or_panic();
    let store = Store::open(dir.path().join(".testaruda")).unwrap_or_panic();
    store.initialize().unwrap_or_panic();

    let conn = store.conn();

    // Seed some data
    conn.execute(
        "INSERT INTO content_units (component, path, symbol, kind, fingerprint)
             VALUES ('default', 'src/lib.rs', NULL, 'source', 'abc123')",
        [],
    )
    .unwrap_or_panic();
    conn.execute(
        "INSERT INTO test_items (component, adapter, node_id) VALUES ('default', 'test', 'test_a')",
        [],
    )
    .unwrap_or_panic();
    let tid: u32 = conn
        .query_row("SELECT id FROM test_items", [], |row| row.get(0))
        .unwrap_or_panic();
    let cu_id: u32 = conn
        .query_row("SELECT id FROM content_units", [], |row| row.get(0))
        .unwrap_or_panic();
    conn.execute(
        "INSERT INTO dependency_edges (test_item_id, content_unit_id, environment, origin, k_value)
             VALUES (?1, ?2, 'default', 'static', 1000000)",
        rusqlite::params![tid, cu_id],
    )
    .unwrap_or_panic();
    conn.execute(
        "INSERT INTO reverse_index (content_unit_id, test_item_id) VALUES (?1, ?2)",
        rusqlite::params![cu_id, tid],
    )
    .unwrap_or_panic();
    conn.execute(
        "INSERT INTO run_history (test_item_id, run_id, outcome, duration_ms, environment)
             VALUES (?1, 'r1', 'passed', 10, 'default')",
        rusqlite::params![tid],
    )
    .unwrap_or_panic();

    // Export
    let graph = store.export_graph().unwrap_or_panic();

    // Verify format
    assert_eq!(graph["format"], "testaruda-graph-v1");
    assert!(graph["content_units"].as_array().unwrap_or_panic().len() == 1);
    assert!(graph["test_items"].as_array().unwrap_or_panic().len() == 1);
    assert!(graph["edges"].as_array().unwrap_or_panic().len() == 1);
    assert!(graph["run_history"].as_array().unwrap_or_panic().len() == 1);

    let cu = &graph["content_units"][0];
    assert_eq!(cu["path"], "src/lib.rs");
    assert_eq!(cu["kind"], "source");
    assert_eq!(cu["fingerprint"], "abc123");

    let ti = &graph["test_items"][0];
    assert_eq!(ti["node_id"], "test_a");
    assert_eq!(ti["quarantined"], false);

    // Verify edge details
    let edge = &graph["edges"][0];
    assert_eq!(edge["origin"], "static");
    assert_eq!(edge["k"], 1000000);

    // Verify run history details
    let run = &graph["run_history"][0];
    assert_eq!(run["outcome"], "passed");
    assert_eq!(run["duration_ms"], 10);
}

#[test]
fn test_graph_import_reconstructs_state() {
    let dir = tempfile::tempdir().unwrap_or_panic();
    let store = Store::open(dir.path().join(".testaruda")).unwrap_or_panic();
    store.initialize().unwrap_or_panic();

    // Import a graph
    let graph = serde_json::json!({
        "format": "testaruda-graph-v1",
        "content_units": [
            {"id": 1, "component": "default", "path": "src/lib.rs", "symbol": null, "kind": "source", "fingerprint": "abc123"}
        ],
        "test_items": [
            {"id": 10, "component": "default", "adapter": "test", "node_id": "test_a", "quarantined": false}
        ],
        "edges": [
            {"from": 10, "to": 1, "from_node_id": "test_a", "to_path": "src/lib.rs", "environment": "default", "origin": "static", "k": 1000000}
        ],
        "run_history": [
            {"test_item_id": 10, "node_id": "test_a", "run_id": "r1", "outcome": "passed", "duration_ms": 10, "environment": "default"}
        ]
    });

    store.import_graph(&graph).unwrap_or_panic();

    // Verify content unit was created
    let cu_count: u32 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM content_units", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(cu_count, 1, "should import 1 content unit");

    // Verify test item was created
    let ti_count: u32 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM test_items", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(ti_count, 1, "should import 1 test item");

    // Verify edge was created
    let edge_count: u32 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM dependency_edges", [], |row| {
            row.get(0)
        })
        .unwrap_or_panic();
    assert_eq!(edge_count, 1, "should import 1 edge");

    // Verify reverse index was created
    let ri_count: u32 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM reverse_index", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(ri_count, 1, "should import 1 reverse index entry");

    // Verify run history was created
    let rh_count: u32 = store
        .conn()
        .query_row("SELECT COUNT(*) FROM run_history", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(rh_count, 1, "should import 1 run history entry");
}

#[test]
fn test_graph_import_unknown_format_rejected() {
    let dir = tempfile::tempdir().unwrap_or_panic();
    let store = Store::open(dir.path().join(".testaruda")).unwrap_or_panic();
    store.initialize().unwrap_or_panic();

    let graph = serde_json::json!({"format": "unknown-format", "nodes": []});
    let result = store.import_graph(&graph);
    assert!(result.is_err(), "unknown format should be rejected");
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Unknown graph format"),
        "error should mention unknown format"
    );
}

#[test]
fn test_graph_export_import_roundtrip() {
    // Export from one store, import into another, verify identical state
    let dir = tempfile::tempdir().unwrap_or_panic();

    let store1 = Store::open(dir.path().join("store1")).unwrap_or_panic();
    store1.initialize().unwrap_or_panic();
    let conn1 = store1.conn();

    conn1
        .execute(
            "INSERT INTO content_units (component, path, symbol, kind, fingerprint)
             VALUES ('default', 'src/app.rs', NULL, 'source', 'def456')",
            [],
        )
        .unwrap_or_panic();
    let cu_id: u32 = conn1
        .query_row("SELECT id FROM content_units", [], |row| row.get(0))
        .unwrap_or_panic();
    conn1.execute(
        "INSERT INTO test_items (component, adapter, node_id) VALUES ('default', 'test', 'test_b')",
        [],
    ).unwrap_or_panic();
    let tid: u32 = conn1
        .query_row("SELECT id FROM test_items", [], |row| row.get(0))
        .unwrap_or_panic();
    conn1.execute(
        "INSERT INTO dependency_edges (test_item_id, content_unit_id, environment, origin, k_value)
             VALUES (?1, ?2, 'default', 'runtime', 500000)",
        rusqlite::params![tid, cu_id],
    ).unwrap_or_panic();
    conn1
        .execute(
            "INSERT INTO reverse_index (content_unit_id, test_item_id) VALUES (?1, ?2)",
            rusqlite::params![cu_id, tid],
        )
        .unwrap_or_panic();

    // Export
    let graph = store1.export_graph().unwrap_or_panic();

    // Import into a second store
    let store2 = Store::open(dir.path().join("store2")).unwrap_or_panic();
    store2.initialize().unwrap_or_panic();
    store2.import_graph(&graph).unwrap_or_panic();

    // Verify both stores have the same data
    let cu_count2: u32 = store2
        .conn()
        .query_row("SELECT COUNT(*) FROM content_units", [], |row| row.get(0))
        .unwrap_or_panic();
    assert_eq!(cu_count2, 1, "store2 should have 1 content unit");

    let edge_count2: u32 = store2
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM dependency_edges WHERE origin='runtime'",
            [],
            |row| row.get(0),
        )
        .unwrap_or_panic();
    assert_eq!(edge_count2, 1, "store2 should have 1 runtime edge");
}
