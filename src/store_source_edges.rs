//! Schema-v5 source-edge surface (testaruda-kqf2, testaruda-xbip,
//! testaruda-mniy): file→file `source_edges` + unresolved test→module links,
//! unknown-coverage detection, and their store/graph plumbing.
//!
//! Extracted from store.rs so the store core stays under the pretender
//! 5000-file-lines gate (same remedy as store_calibration_tests.rs,
//! tambor-cpd arc). The items stay `Store` methods under the same paths
//! their callers already use, so the public API surface is unchanged.

use super::{SelectionContext, Store};
#[cfg(test)]
use super::{SCHEMA_TABLE, SCHEMA_VERSION};
use crate::adapter::SourceEdge;
use crate::engine::Origin;

/// v5 tables (testaruda-kqf2, testaruda-xbip): file→file dependency edges
/// and unresolved test links.
///
/// Shared verbatim by fresh-schema initialization and the v4 → v5 migration;
/// every statement is idempotent (`IF NOT EXISTS`). `to_cu_id` is NULL for
/// external/unresolved targets: those have no project file, `to_target`
/// keeps the module/namespace name as written. External is genuinely
/// unrelated; unresolved is "unknown" and must over-approximate in
/// selection (never "no dependency").
pub(super) const SOURCE_EDGE_TABLES_DDL: &str = "CREATE TABLE IF NOT EXISTS source_edges (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    from_cu_id INTEGER NOT NULL REFERENCES content_units(id),
    to_cu_id INTEGER REFERENCES content_units(id),
    to_target TEXT NOT NULL,
    environment TEXT NOT NULL DEFAULT '',
    origin TEXT NOT NULL CHECK(origin IN ('static','runtime','manual')),
    status TEXT NOT NULL CHECK(status IN ('resolved','external','unresolved')),
    reason TEXT,
    k_value INTEGER NOT NULL DEFAULT 1000000,
    UNIQUE(from_cu_id, to_target, environment, origin)
);
CREATE INDEX IF NOT EXISTS idx_source_edges_from ON source_edges(from_cu_id);
CREATE INDEX IF NOT EXISTS idx_source_edges_to ON source_edges(to_cu_id);
CREATE TABLE IF NOT EXISTS unresolved_test_links (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    test_item_id INTEGER NOT NULL REFERENCES test_items(id),
    target TEXT NOT NULL,
    environment TEXT NOT NULL DEFAULT '',
    origin TEXT NOT NULL CHECK(origin IN ('static','runtime','manual')),
    reason TEXT,
    UNIQUE(test_item_id, target, environment, origin)
);";

impl Store {
    /// Load resolved file→file edges (testaruda-kqf2) into `ctx.cu_deps`.
    ///
    /// Only `resolved` rows participate in reachability: `external` targets
    /// are genuinely unrelated, and `unresolved` rows have no file to anchor
    /// a graph edge on — they are handled as "unknown" coverage by
    /// `detect_unknown_coverage` instead, never as "no dependency".
    pub(super) fn load_source_edges(&self, ctx: &mut SelectionContext) -> miette::Result<()> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT from_cu_id, to_cu_id, origin, k_value FROM source_edges
                 WHERE status = 'resolved' AND to_cu_id IS NOT NULL AND environment = ?1",
            )
            .map_err(|e| miette::miette!("Source edge query prep failed: {}", e))?;

        let rows: Vec<(u32, u32, String, u32)> = stmt
            .query_map(rusqlite::params![ctx.current_environment], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u32>(3)?,
                ))
            })
            .map_err(|e| miette::miette!("Source edge query failed: {}", e))?
            .filter_map(|r| r.ok())
            .collect();

        for (from, to, origin_str, k_val) in rows {
            let origin = match origin_str.as_str() {
                "runtime" => Origin::Runtime,
                "manual" => Origin::Manual,
                _ => Origin::Static,
            };
            ctx.cu_deps.push((from, to, origin, k_val));
        }
        Ok(())
    }

    /// Union backward closure over `ctx.cu_deps` for all changed + unresolved
    /// units: every content unit that transitively depends on the change set
    /// (dependents-of-dependents, cycles tolerated via the visited set).
    pub(super) fn dependent_closure(ctx: &SelectionContext) -> std::collections::HashSet<u32> {
        let mut dependents: std::collections::HashMap<u32, Vec<u32>> =
            std::collections::HashMap::new();
        for &(a, b, _, _) in &ctx.cu_deps {
            dependents.entry(b).or_default().push(a);
        }
        let mut reach: std::collections::HashSet<u32> = ctx
            .changed
            .iter()
            .chain(ctx.unresolved.iter())
            .copied()
            .collect();
        let mut frontier: Vec<u32> = reach.iter().copied().collect();
        while let Some(u) = frontier.pop() {
            if let Some(deps) = dependents.get(&u) {
                for &d in deps {
                    if reach.insert(d) {
                        frontier.push(d);
                    }
                }
            }
        }
        reach
    }

    /// Backward closure for a single unit: every unit that transitively
    /// depends on `from` (via file→file edges), `from` itself included.
    fn unit_closure(
        from: u32,
        dependents: &std::collections::HashMap<u32, Vec<u32>>,
    ) -> std::collections::HashSet<u32> {
        let mut reach = std::collections::HashSet::new();
        reach.insert(from);
        let mut frontier = vec![from];
        while let Some(u) = frontier.pop() {
            if let Some(deps) = dependents.get(&u) {
                for &d in deps {
                    if reach.insert(d) {
                        frontier.push(d);
                    }
                }
            }
        }
        reach
    }

    /// Detect changed units with unknown test coverage and fail safe on them
    /// (testaruda-mniy interim fix; durable via testaruda-kqf2).
    ///
    /// A CHANGED unit's coverage is "unknown" when:
    /// - no test links to it through dependency_edges — directly or through
    ///   the file→file closure (its change cannot be tied to any test), or
    /// - an adapter recorded an unresolved link pointing at it (something may
    ///   depend on it, but the adapter could not resolve to what — treated as
    ///   "unknown", never as "no dependency").
    ///
    /// Unresolved units (SAFE-004 cold-start over-approximation) qualify only
    /// via the second bullet: reachability already over-selects from them and
    /// the evidence fallback (testaruda-0bwk) owns adapter deficits — a
    /// never-ingested file must not force a full run on its own.
    ///
    /// The offending paths go to `ctx.unknown_coverage`; the CLI surfaces a
    /// provenance hint from them and the selection engine force-runs every
    /// test (its own fail-safe decision at selection — never a must-run
    /// injection into `ctx.always_run`, which stays glob-scoped per
    /// TIA-SAFE-006). An empty, safe-to-skip selection on unknown coverage
    /// is a recall violation (TIA-ARCH-005, TIA-SAFE-001).
    pub(super) fn detect_unknown_coverage(&self, ctx: &mut SelectionContext) -> miette::Result<()> {
        if ctx.changed.is_empty() && ctx.unresolved.is_empty() {
            return Ok(());
        }

        let mut dependents: std::collections::HashMap<u32, Vec<u32>> =
            std::collections::HashMap::new();
        for &(a, b, _, _) in &ctx.cu_deps {
            dependents.entry(b).or_default().push(a);
        }

        // Module/namespace names adapters flagged unresolved ("unknown" links).
        let mut unknown_targets: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT to_target FROM source_edges
                 WHERE status = 'unresolved' AND environment = ?1",
            )
            .map_err(|e| miette::miette!("Unknown target query prep failed: {}", e))?;
        let rows: Vec<String> = stmt
            .query_map(rusqlite::params![ctx.current_environment], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|e| miette::miette!("Unknown target query failed: {}", e))?
            .filter_map(|r| r.ok())
            .collect();
        unknown_targets.extend(rows);

        let mut tstmt = self
            .conn
            .prepare("SELECT DISTINCT target FROM unresolved_test_links WHERE environment = ?1")
            .map_err(|e| miette::miette!("Test link query prep failed: {}", e))?;
        let trows: Vec<String> = tstmt
            .query_map(rusqlite::params![ctx.current_environment], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|e| miette::miette!("Test link query failed: {}", e))?
            .filter_map(|r| r.ok())
            .collect();
        unknown_targets.extend(trows);

        let mut unknown: Vec<String> = Vec::new();
        // Changed units: coverage is unknown when no test reaches them —
        // direct or transitive (testaruda-mniy) — or when an adapter
        // recorded an unresolved link pointing at them.
        for cu in &ctx.changed {
            let reach = Self::unit_closure(*cu, &dependents);
            let linked = ctx.test_deps.iter().any(|&(_, c, _, _)| reach.contains(&c));
            let path = self
                .get_content_unit_path(*cu)
                .unwrap_or_else(|_| format!("<unit {}>", cu));
            let path = path.strip_prefix("./").unwrap_or(&path);
            if !linked || Self::path_matches_unknown_target(path, &unknown_targets) {
                unknown.push(path.to_string());
            }
        }
        // Unresolved units (SAFE-004 over-approximation, e.g. cold-start
        // files the store has never ingested) are not unknown coverage
        // merely for being unresolved: reachability already over-selects
        // from them and the evidence fallback (testaruda-0bwk) owns adapter
        // deficits. Flag them only when a link explicitly points at them
        // unresolved — that is "unknown", never "no dependency".
        for cu in &ctx.unresolved {
            let path = self
                .get_content_unit_path(*cu)
                .unwrap_or_else(|_| format!("<unit {}>", cu));
            let path = path.strip_prefix("./").unwrap_or(&path);
            if Self::path_matches_unknown_target(path, &unknown_targets) {
                unknown.push(path.to_string());
            }
        }

        if unknown.is_empty() {
            return Ok(());
        }

        ctx.unknown_coverage = unknown;
        // Fail safe (testaruda-mniy) fires at selection: the engine
        // force-selects every test for these files. Kept out of
        // `ctx.always_run` so must-run stays glob-scoped (TIA-SAFE-006).
        Ok(())
    }

    /// Dotted-module / stem candidates for a file path, used to match
    /// unresolved link targets recorded by adapters (python module names,
    /// rust crate paths).
    ///
    /// Conservative by design: a match forces over-selection, never
    /// exclusion.
    fn module_candidates_from_path(path: &str) -> std::collections::HashSet<String> {
        let p = path.strip_prefix("./").unwrap_or(path);
        let without_ext = p
            .rsplit_once('.')
            .filter(|(_, ext)| {
                matches!(
                    *ext,
                    "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "clj" | "cljc" | "ex" | "exs"
                )
            })
            .map(|(base, _)| base)
            .unwrap_or(p);
        let mut cands = std::collections::HashSet::new();
        let stripped = without_ext.strip_prefix("src/").unwrap_or(without_ext);
        for form in [without_ext, stripped] {
            cands.insert(form.replace('/', "."));
            if let Some(stem) = form.rsplit('/').next() {
                cands.insert(stem.to_string());
            }
        }
        cands
    }

    /// True when any dotted-module/stem candidate of `path` matches a target
    /// an adapter recorded as unresolved ("unknown" incoming link).
    fn path_matches_unknown_target(
        path: &str,
        targets: &std::collections::HashSet<String>,
    ) -> bool {
        if targets.is_empty() {
            return false;
        }
        Self::module_candidates_from_path(path)
            .iter()
            .any(|c| targets.contains(c))
    }

    /// Persist file→file dependency links from an adapter's static-deps
    /// response (testaruda-kqf2).
    ///
    /// - `resolved` links anchor both endpoints on content units;
    /// - `external` / `unresolved` links keep the module name as written in
    ///   `to_target` with `to_cu_id` NULL — they have no project file.
    ///   `external` is genuinely unrelated; `unresolved` is "unknown" and
    ///   makes selection over-approximate (never "no dependency").
    pub fn store_source_deps(&self, source_edges: &[SourceEdge]) -> miette::Result<usize> {
        let mut stored = 0usize;
        for edge in source_edges {
            let from_path = self.normalized_cu_path(&edge.from);
            let from_id = self
                .ensure_content_unit("default", &from_path, None, "source")
                .map_err(|e| miette::miette!("Failed to create content unit: {}", e))?;

            let (to_cu_id, to_target, status) = match edge.status {
                crate::adapter::SourceEdgeStatus::Resolved => {
                    let to_path = self.normalized_cu_path(&edge.to);
                    let to_id = self
                        .ensure_content_unit("default", &to_path, None, "source")
                        .map_err(|e| miette::miette!("Failed to create content unit: {}", e))?;
                    (Some(to_id), to_path, "resolved")
                }
                crate::adapter::SourceEdgeStatus::External => (None, edge.to.clone(), "external"),
                crate::adapter::SourceEdgeStatus::Unresolved => {
                    (None, edge.to.clone(), "unresolved")
                }
            };

            let origin = match edge.origin.as_str() {
                "runtime" => "runtime",
                "manual" => "manual",
                _ => "static",
            };

            self.conn
                .execute(
                    "INSERT OR IGNORE INTO source_edges
                     (from_cu_id, to_cu_id, to_target, environment, origin, status, reason, k_value)
                     VALUES (?1, ?2, ?3, 'default', ?4, ?5, ?6, ?7)",
                    rusqlite::params![
                        from_id,
                        to_cu_id,
                        to_target,
                        origin,
                        status,
                        edge.reason,
                        edge.weight
                    ],
                )
                .map_err(|e| miette::miette!("Failed to insert source edge: {}", e))?;
            stored += 1;
        }
        Ok(stored)
    }

    /// Persist test→module links an adapter could not resolve to a file
    /// (testaruda-kqf2).
    ///
    /// These record "unknown" dependencies: a change to the referenced
    /// module must over-select the owning test, never be read as
    /// "no dependency".
    pub fn store_test_unresolved_links(
        &self,
        adapter: &str,
        links: &[SourceEdge],
    ) -> miette::Result<usize> {
        let mut stored = 0usize;
        for link in links {
            let test_id = self.conn.query_row(
                "SELECT id FROM test_items WHERE component = 'default' AND adapter = ?1 AND node_id = ?2",
                rusqlite::params![adapter, link.from],
                |row| row.get::<_, u32>(0),
            );
            let Ok(tid) = test_id else {
                continue;
            };
            let origin = match link.origin.as_str() {
                "runtime" => "runtime",
                "manual" => "manual",
                _ => "static",
            };
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO unresolved_test_links
                     (test_item_id, target, environment, origin, reason)
                     VALUES (?1, ?2, 'default', ?3, ?4)",
                    rusqlite::params![tid, link.to, origin, link.reason],
                )
                .map_err(|e| miette::miette!("Failed to insert unresolved test link: {}", e))?;
            stored += 1;
        }
        Ok(stored)
    }

    /// File→file dependency edges for `export_graph` (testaruda-kqf2,
    /// testaruda-xbip): one row per stored link, with per-edge resolution
    /// status and reason.
    pub(super) fn export_source_edges(&self) -> miette::Result<Vec<serde_json::Value>> {
        let mut source_edges = Vec::new();
        let mut sestmt = self
            .conn
            .prepare(
                "SELECT se.from_cu_id, se.to_cu_id, se.to_target, se.environment,
                        se.origin, se.status, se.reason, se.k_value, cf.path
                 FROM source_edges se
                 JOIN content_units cf ON cf.id = se.from_cu_id",
            )
            .map_err(|e| miette::miette!("Source edge export failed: {}", e))?;
        let serows = sestmt
            .query_map([], |row| {
                Ok(serde_json::json!({
                    "edge_kind": "file_to_file",
                    "from": row.get::<_, u32>(0)?,
                    "to": row.get::<_, Option<u32>>(1)?,
                    "from_path": row.get::<_, String>(8)?,
                    "to_target": row.get::<_, String>(2)?,
                    "environment": row.get::<_, String>(3)?,
                    "origin": row.get::<_, String>(4)?,
                    "status": row.get::<_, String>(5)?,
                    "reason": row.get::<_, Option<String>>(6)?,
                    "k": row.get::<_, u32>(7)?,
                }))
            })
            .map_err(|e| miette::miette!("Source edge export exec failed: {}", e))?;
        for row in serows.flatten() {
            source_edges.push(row);
        }
        Ok(source_edges)
    }

    /// Test→module links the adapter could not resolve, for `export_graph`
    /// (testaruda-kqf2): exported with status "unresolved" so consumers can
    /// tell "unknown" from "no edge".
    pub(super) fn export_unresolved_test_links(&self) -> miette::Result<Vec<serde_json::Value>> {
        let mut unresolved_test_links = Vec::new();
        let mut utstmt = self
            .conn
            .prepare(
                "SELECT ut.test_item_id, ut.target, ut.environment, ut.origin, ut.reason,
                        ti.node_id
                 FROM unresolved_test_links ut
                 JOIN test_items ti ON ti.id = ut.test_item_id",
            )
            .map_err(|e| miette::miette!("Unresolved link export failed: {}", e))?;
        let utrows = utstmt
            .query_map([], |row| {
                Ok(serde_json::json!({
                    "edge_kind": "test_to_module",
                    "status": "unresolved",
                    "from": row.get::<_, u32>(0)?,
                    "from_node_id": row.get::<_, String>(5)?,
                    "target": row.get::<_, String>(1)?,
                    "environment": row.get::<_, String>(2)?,
                    "origin": row.get::<_, String>(3)?,
                    "reason": row.get::<_, Option<String>>(4)?,
                }))
            })
            .map_err(|e| miette::miette!("Unresolved link export exec failed: {}", e))?;
        for row in utrows.flatten() {
            unresolved_test_links.push(row);
        }
        Ok(unresolved_test_links)
    }

    /// Import file→file dependency edges from a graph export
    /// (testaruda-kqf2, testaruda-xbip).
    ///
    /// Resolved entries carry `to_path`; external/unresolved entries carry
    /// only `to_target` (module name).
    pub(super) fn import_graph_source_edges(
        &self,
        graph: &serde_json::Value,
    ) -> miette::Result<()> {
        if let Some(edges) = graph["source_edges"].as_array() {
            for edge in edges {
                let from_path = edge["from_path"].as_str().unwrap_or("");
                let to_target = edge["to_target"].as_str().unwrap_or("");
                if from_path.is_empty() || to_target.is_empty() {
                    continue;
                }
                let from_id = self
                    .ensure_content_unit("default", from_path, None, "source")
                    .map_err(|e| miette::miette!("Failed to import source edge: {}", e))?;
                let to_cu_id: Option<u32> = match edge["to_path"].as_str() {
                    Some(to_path) if !to_path.is_empty() => Some(
                        self.ensure_content_unit("default", to_path, None, "source")
                            .map_err(|e| miette::miette!("Failed to import source edge: {}", e))?,
                    ),
                    _ => None,
                };
                let environment = edge["environment"].as_str().unwrap_or("default");
                let origin = edge["origin"].as_str().unwrap_or("static");
                let status = edge["status"].as_str().unwrap_or({
                    if to_cu_id.is_some() {
                        "resolved"
                    } else {
                        "unresolved"
                    }
                });
                let reason = edge["reason"].as_str();
                let k = edge["k"].as_u64().unwrap_or(1_000_000) as u32;

                self.conn
                    .execute(
                        "INSERT OR IGNORE INTO source_edges
                         (from_cu_id, to_cu_id, to_target, environment, origin, status, reason, k_value)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        rusqlite::params![
                            from_id,
                            to_cu_id,
                            to_target,
                            environment,
                            origin,
                            status,
                            reason,
                            k
                        ],
                    )
                    .map_err(|e| miette::miette!("Failed to import source edge: {}", e))?;
            }
        }
        Ok(())
    }

    /// Import unresolved test→module links from a graph export
    /// (testaruda-xbip).
    ///
    /// Tests unknown to this store are skipped — a graph export may be
    /// imported into a store that has not discovered them yet.
    pub(super) fn import_graph_unresolved_test_links(
        &self,
        graph: &serde_json::Value,
    ) -> miette::Result<()> {
        if let Some(links) = graph["unresolved_test_links"].as_array() {
            for link in links {
                let node_id = link["from_node_id"].as_str();
                let target = link["target"].as_str().unwrap_or("");
                if target.is_empty() {
                    continue;
                }
                let test_item_id = match self.resolve_edge_from(node_id) {
                    Ok(id) => id,
                    Err(_) => continue,
                };
                let environment = link["environment"].as_str().unwrap_or("default");
                let origin = link["origin"].as_str().unwrap_or("static");
                let reason = link["reason"].as_str();

                self.conn
                    .execute(
                        "INSERT OR IGNORE INTO unresolved_test_links
                         (test_item_id, target, environment, origin, reason)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        rusqlite::params![test_item_id, target, environment, origin, reason],
                    )
                    .map_err(|e| miette::miette!("Failed to import unresolved test link: {}", e))?;
            }
        }
        Ok(())
    }
}

/// A changed path matches an unresolved target only through the candidate
/// set — and never when there are no targets at all (testaruda-kqf2).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TestUnwrap;

    /// v4 → v5 (testaruda-kqf2/xbip): migration must create the file→file
    /// edge tables on a store that predates them.
    #[test]
    fn test_schema_migration_v4_to_v5_creates_source_edge_tables() {
        let dir = tempfile::tempdir().unwrap_or_panic();
        let store_path = dir.path().join(".testaruda");

        // Simulate a v4 store: initialize, then rewind the recorded version
        // and drop the v5 tables.
        {
            let store = Store::open(store_path.clone()).unwrap_or_panic();
            store.initialize().unwrap_or_panic();
            store
                .conn
                .execute("DROP TABLE IF EXISTS source_edges", [])
                .unwrap_or_panic();
            store
                .conn
                .execute("DROP TABLE IF EXISTS unresolved_test_links", [])
                .unwrap_or_panic();
            store
                .conn
                .execute(&format!("DELETE FROM {}", SCHEMA_TABLE), [])
                .unwrap_or_panic();
            store
                .conn
                .execute(
                    &format!("INSERT INTO {} (version) VALUES (4)", SCHEMA_TABLE),
                    [],
                )
                .unwrap_or_panic();
        }

        // Reopen and re-initialize — should migrate v4 → v5.
        {
            let store = Store::open(store_path).unwrap_or_panic();
            store.initialize().unwrap_or_panic();
            let version: u32 = store
                .conn
                .query_row(
                    &format!("SELECT MAX(version) FROM {}", SCHEMA_TABLE),
                    [],
                    |row| row.get(0),
                )
                .unwrap_or_panic();
            assert_eq!(version, SCHEMA_VERSION);
            for table in ["source_edges", "unresolved_test_links"] {
                let n: u32 = store
                    .conn
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM sqlite_master WHERE name = '{}'",
                            table
                        ),
                        [],
                        |row| row.get(0),
                    )
                    .unwrap_or_panic();
                assert_eq!(n, 1, "table {} must exist after migration", table);
            }
            // The new tables accept rows (constraint shape intact).
            store
                .conn
                .execute(
                    "INSERT INTO content_units (component, path, symbol, kind, fingerprint)
                     VALUES ('default', 'a.py', NULL, 'source', 'x')",
                    [],
                )
                .unwrap_or_panic();
            let cu: u32 = store
                .conn
                .query_row(
                    "SELECT id FROM content_units WHERE path = 'a.py'",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or_panic();
            store
                .conn
                .execute(
                    "INSERT INTO source_edges (from_cu_id, to_cu_id, to_target, environment, origin, status, reason, k_value)
                     VALUES (?1, NULL, 'b', 'default', 'static', 'unresolved', 'unknown', 1000000)",
                    rusqlite::params![cu],
                )
                .unwrap_or_panic();
        }
    }

    /// Dotted-module/stem candidates drive unresolved-link matching
    /// (testaruda-kqf2): a match forces over-selection, so the candidate set
    /// must cover python module names (src-layout stripped) and bare stems.
    #[test]
    fn test_module_candidates_from_path() {
        let cands = Store::module_candidates_from_path("src/pkg/mod.py");
        assert!(cands.contains("pkg.mod"), "dotted src-stripped module");
        assert!(cands.contains("mod"), "bare stem fallback");
        assert!(cands.contains("src.pkg.mod"), "unstripped dotted variant");

        let flat = Store::module_candidates_from_path("b.py");
        assert!(flat.contains("b"));

        let rust = Store::module_candidates_from_path("src/store.rs");
        assert!(rust.contains("store"), "rust file stem matches crate names");

        let non_source = Store::module_candidates_from_path("docs/notes.md");
        assert!(
            !non_source.contains("notes"),
            "untracked extensions keep the full name"
        );
        assert!(non_source.contains("docs.notes.md"));
    }

    #[test]
    fn test_path_matches_unknown_target() {
        let targets: std::collections::HashSet<String> =
            ["b".to_string(), "pkg.a".to_string()].into_iter().collect();
        assert!(Store::path_matches_unknown_target("b.py", &targets));
        assert!(Store::path_matches_unknown_target("pkg/a.py", &targets));
        assert!(!Store::path_matches_unknown_target(
            "pkg/other.py",
            &targets
        ));
        assert!(!Store::path_matches_unknown_target(
            "b.py",
            &std::collections::HashSet::new()
        ));
    }
}
