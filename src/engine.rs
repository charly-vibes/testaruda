//! Core engine — Ascent-embedded selection query.
//!
//! See TIA-ARCH-001 through TIA-ARCH-010 and TIA-ENG-001 through TIA-ENG-016
//! for the full design constraints.

use ascent::{ascent, Dual};

use crate::change::ChangeSet;
use crate::store::Store;

/// Selection ordering mode.
///
/// Controls how the selected test set is ordered before being returned.
/// Selection ordering strategy (TIA-SEL-005..007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
#[clap(rename_all = "kebab_case")]
pub enum TestOrdering {
    /// No specific ordering — results in Ascent's internal iteration order.
    #[default]
    Default,
    /// Byte-stable ordering: sort by test ID (TIA-SEL-005).
    ///
    /// Guarantees identical output for identical inputs and store state.
    Deterministic,
    /// Order by descending recorded mean duration (TIA-SEL-006).
    ///
    /// Tests with no recorded history are placed at the end.
    #[clap(name = "duration")]
    ByDuration,
    /// Order by descending historical failure rate (TIA-SEL-007).
    ///
    /// Tests with the highest failure rate are placed first.
    /// Tests with no recorded history are placed at the end.
    Predictive,
}

impl std::fmt::Display for TestOrdering {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TestOrdering::Default => write!(f, "default"),
            TestOrdering::Deterministic => write!(f, "deterministic"),
            TestOrdering::ByDuration => write!(f, "duration"),
            TestOrdering::Predictive => write!(f, "predictive"),
        }
    }
}

/// Origin of a dependency edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Origin {
    Static,
    Runtime,
    Manual,
}

/// Confidence constant: represents 1.0 in ppm (parts-per-million) integer space.
pub const ONE: u32 = 1_000_000;

ascent! {
    // ===== EDB: facts loaded from the store =====

    /// Changed content units (from diff)
    relation changed(u32);
    /// Unresolved files (over-approximate — TIA-SAFE-004)
    relation unresolved(u32);
    /// Content-unit dependency: (dependent, dependency, origin, confidence)
    relation cu_dep(u32, u32, Origin, u32);
    /// Test-to-content-unit dependency: (test, content_unit, origin, confidence)
    relation test_dep(u32, u32, Origin, u32);
    /// Tests that must always run (TIA-SAFE-007)
    relation always_run(u32);
    /// Components with forced fallback
    relation comp_fallback(u32);
    /// Test-to-component mapping
    relation test_comp(u32, u32);
    /// Quarantined tests (TIA-SAFE-010)
    relation quarantined(u32);
    /// Invocation-level quality multiplier in ppm (TIA-CONF-002)
    relation invocation_quality(u32);

    // ===== Boolean selection = reverse reachability (ARCH-004/005, SEL-001) =====

    /// Content units impacted (directly or transitively) by the change set
    relation impacted(u32);
    /// Tests affected by the change
    relation affected(u32);

    impacted(c) <-- changed(c);
    impacted(c) <-- unresolved(c);                          // over-approximate (SAFE-004)
    impacted(a) <-- cu_dep(a, b, _, _), impacted(b);
    affected(t) <-- test_dep(t, c, _, _), impacted(c);
    affected(t) <-- always_run(t);                          // SAFE-007 union
    affected(t) <-- comp_fallback(k), test_comp(t, k);      // fallback

    // ===== Confidence (Viterbi: lub = max, product along path) =====
    // Invocation-level quality factor multiplies the base confidence
    // (TIA-CONF-002: effective confidence reflects dependency evidence quality).

    lattice impact_conf(u32, u32);
    lattice test_conf(u32, u32);
    // The floor judges EDGE evidence, not statistical quality (testaruda-1m6y):
    // seeding the lattice with invocation_quality multiplied a young store's
    // sparse-history penalty (0.42 < 0.5 threshold) into a component fallback
    // that swept precisely-evidenced selections into a full run. Quality stays
    // a REPORT-time multiplier — applied in collect_selection_results — so
    // TIA-CONF-002's effective-confidence contract survives in the output
    // while the fallback decision rests on 0bwk evidence deficits and the
    // mniy unknown-coverage fail-safe.
    impact_conf(c, ONE) <-- changed(c);
    impact_conf(c, ONE) <-- unresolved(c);
    impact_conf(a, ((*w as u64 * *d as u64) / ONE as u64) as u32) <-- cu_dep(a, b, _, w), impact_conf(b, d);
    test_conf(t, ((*w as u64 * *d as u64) / ONE as u64) as u32) <-- test_dep(t, c, _, w), impact_conf(c, d);
    test_conf(t, ONE) <-- always_run(t);

    // ===== Distance (tropical min-plus: Dual flips lub to min) =====

    lattice impact_dist(u32, Dual<u32>);
    lattice test_dist(u32, Dual<u32>);
    impact_dist(c, Dual(0)) <-- changed(c);
    impact_dist(c, Dual(0)) <-- unresolved(c);
    impact_dist(a, Dual(d.saturating_add(1))) <-- cu_dep(a, b, _, _), impact_dist(b, ?Dual(d));
    test_dist(t, Dual(d.saturating_add(1))) <-- test_dep(t, c, _, _), impact_dist(c, ?Dual(d));

    // ===== Minimal-witness predecessors (TIA-ENG-009) =====

    relation cu_pred(u32, u32, Origin);
    relation test_pred(u32, u32, Origin);
    cu_pred(a, b, o) <-- cu_dep(a, b, o, _), impact_dist(a, ?Dual(da)), impact_dist(b, ?Dual(db)), if *da == db.saturating_add(1);
    test_pred(t, c, o) <-- test_dep(t, c, o, _), test_dist(t, ?Dual(dt)), impact_dist(c, ?Dual(dc)), if *dt == dc.saturating_add(1);
}

/// The reference selection engine, borrowing a store.
pub struct Engine<'a> {
    store: &'a Store,
}

impl<'a> Engine<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// Run the selection query against the given change set with default ordering.
    pub fn select(&self, delta: &ChangeSet) -> miette::Result<Selection> {
        self.select_with_ordering(delta, TestOrdering::Default)
    }

    /// Run the selection query against the given change set with a specific ordering.
    pub fn select_with_ordering(
        &self,
        delta: &ChangeSet,
        ordering: TestOrdering,
    ) -> miette::Result<Selection> {
        let ctx = self.store.load_selection_context(delta)?;
        self.select_with_context(ctx, ordering)
    }

    /// Run the selection query with a pre-loaded selection context.
    ///
    /// Useful when the caller needs the selection context for additional
    /// processing (e.g., agent output format) and wants to avoid a second
    /// `load_selection_context` call that would see stale fingerprints.
    pub fn select_with_context(
        &self,
        ctx: crate::store::SelectionContext,
        ordering: TestOrdering,
    ) -> miette::Result<Selection> {
        let mut comp_fallback_start: Vec<(u32,)> =
            ctx.comp_fallback.iter().map(|&k| (k,)).collect();

        let mut prog = build_ascent_program(&ctx, &comp_fallback_start);
        prog.run();

        // Confidence floor & fallback (TIA-SAFE-002, TIA-SAFE-003)
        let needs_fallback = compute_confidence_floor(&ctx, &prog);
        if !needs_fallback.is_empty() {
            prog = rerun_with_fallback(&ctx, &mut comp_fallback_start, &needs_fallback);
        }

        let mut affected = collect_selection_results(&prog);
        // Unknown-coverage fail-safe (testaruda-mniy): a changed/unresolved
        // file with no test links — direct or transitive — selects
        // EVERYTHING, here at the single point every select/exec path
        // funnels through.
        if !ctx.unknown_coverage.is_empty() {
            force_full_selection(&mut affected, self.store, &ctx)?;
        }
        apply_ordering(&mut affected, ordering, self.store)?;

        Ok(Selection {
            changed_count: ctx.changed.len(),
            selected_count: affected.len(),
            tests: affected,
        })
    }
}

/// Build an AscentProgram from the selection context.
fn build_ascent_program(
    ctx: &crate::store::SelectionContext,
    comp_fallback: &[(u32,)],
) -> AscentProgram {
    AscentProgram {
        changed: ctx.changed.iter().map(|&c| (c,)).collect(),
        unresolved: ctx.unresolved.iter().map(|&c| (c,)).collect(),
        cu_dep: ctx.cu_deps.clone(),
        test_dep: ctx.test_deps.clone(),
        always_run: ctx.always_run.iter().map(|&t| (t,)).collect(),
        comp_fallback: comp_fallback.to_vec(),
        test_comp: ctx.test_comp.clone(),
        quarantined: ctx.quarantined.iter().map(|&t| (t,)).collect(),
        invocation_quality: vec![(ctx.invocation_quality,)],
        ..Default::default()
    }
}

/// Compute which components need fallback based on confidence floor.
fn compute_confidence_floor(
    ctx: &crate::store::SelectionContext,
    prog: &AscentProgram,
) -> Vec<u32> {
    let always_run_ids: std::collections::HashSet<u32> = ctx.always_run.iter().copied().collect();
    let mut comp_confs: std::collections::HashMap<u32, Vec<f64>> = std::collections::HashMap::new();

    for &(t, c) in &prog.test_conf {
        if always_run_ids.contains(&t) {
            continue;
        }
        if !prog.test_pred.iter().any(|&(tid, _, _)| tid == t) {
            continue;
        }
        // Bind the component key (second element) — the tuple is
        // (test_id, component_key); binding (k, _) wrongly keyed the floor
        // map by test id, so membership never resolved (testaruda-2bxl).
        if let Some(&(_, k)) = prog.test_comp.iter().find(|&&(tid, _)| tid == t) {
            let conf = c as f64 / ONE as f64;
            comp_confs.entry(k).or_default().push(conf);
        }
    }

    let mut needs_fallback = Vec::new();
    let threshold = ctx.confidence_threshold as f64 / ONE as f64;
    for (comp, confs) in &comp_confs {
        let min_conf = confs.iter().cloned().fold(f64::MAX, f64::min);
        if min_conf < threshold {
            needs_fallback.push(*comp);
        }
    }
    needs_fallback
}

/// Re-run the Ascent program with extended comp_fallback.
fn rerun_with_fallback(
    ctx: &crate::store::SelectionContext,
    comp_fallback: &mut Vec<(u32,)>,
    needs_fallback: &[u32],
) -> AscentProgram {
    for comp in needs_fallback {
        if !comp_fallback.iter().any(|&(k,)| k == *comp) {
            comp_fallback.push((*comp,));
        }
    }
    let mut prog2 = build_ascent_program(ctx, comp_fallback);
    prog2.run();
    prog2
}

/// Collect selection results from the Ascent program's `affected` relation.
fn collect_selection_results(prog: &AscentProgram) -> Vec<SelectedTest> {
    // TIA-CONF-002 report-time multiplier (testaruda-1m6y): the invocation
    // quality factor scales the REPORTED confidence; the selection decision
    // (floor vs threshold) runs on base edge confidence.
    let quality = prog
        .invocation_quality
        .iter()
        .find(|&(q,)| *q > 0)
        .map(|&(q,)| q as f64 / ONE as f64)
        .unwrap_or(1.0);
    let mut affected: Vec<SelectedTest> = Vec::new();

    for &(t,) in &prog.affected {
        // Always-run selections are safety nets, not evidence-derived: they
        // report 1.0 regardless of quality (test_always_run_confidence_immune_
        // to_quality). Only edge-path confidence carries the multiplier.
        let is_always_run = prog.always_run.iter().any(|&(at,)| at == t);
        let conf = prog
            .test_conf
            .iter()
            .find(|&&(tid, _)| tid == t)
            .map(|&(_, c)| (c as f64 / ONE as f64) * quality)
            .filter(|_| !is_always_run)
            .unwrap_or(if is_always_run { 1.0 } else { 0.0 });

        let dist = prog
            .test_dist
            .iter()
            .find(|&&(tid, _)| tid == t)
            .map(|&(_, Dual(d))| d);

        let witness: Vec<WitnessEdge> = prog
            .test_pred
            .iter()
            .filter(|&&(tid, _, _)| tid == t)
            .map(|&(_, c, o)| WitnessEdge {
                content_unit: c,
                origin: o,
            })
            .collect();

        let is_quarantined = prog.quarantined.iter().any(|&(qt,)| qt == t);

        affected.push(SelectedTest {
            id: t,
            confidence: conf,
            distance: dist,
            witness: if witness.is_empty() {
                None
            } else {
                Some(witness)
            },
            quarantined: is_quarantined,
        });
    }
    affected
}

/// Unknown-coverage fail-safe (testaruda-mniy): top a selection up to the
/// full test inventory. A changed/unresolved file that no test links to —
/// directly or transitively — is a coverage hole; reporting an empty,
/// safe-to-skip selection on it is a recall violation (TIA-SAFE-001). This
/// is the engine's own decision on `ctx.unknown_coverage`, deliberately not
/// a must-run injection into `ctx.always_run` (TIA-SAFE-006 keeps must-run
/// glob-scoped). Already-selected tests keep their edge-derived confidence,
/// distance and witness; the rest enter with full confidence (TIA-SAFE-007),
/// no distance and no witness — the same shape the always-run rule yields —
/// so downstream consumers (agent mode's always-run inference) see a
/// consistent fact.
fn force_full_selection(
    affected: &mut Vec<SelectedTest>,
    store: &Store,
    ctx: &crate::store::SelectionContext,
) -> miette::Result<()> {
    let selected: std::collections::HashSet<u32> = affected.iter().map(|t| t.id).collect();
    let mut stmt = store
        .conn()
        .prepare("SELECT id FROM test_items")
        .map_err(|e| miette::miette!("Failed to query test items: {}", e))?;
    let all: Vec<u32> = stmt
        .query_map([], |row| row.get::<_, u32>(0))
        .map_err(|e| miette::miette!("Failed to list test items: {}", e))?
        .filter_map(|r| r.ok())
        .collect();
    for id in all {
        if !selected.contains(&id) {
            affected.push(SelectedTest {
                id,
                confidence: 1.0,
                distance: None,
                witness: None,
                quarantined: ctx.quarantined.contains(&id),
            });
        }
    }
    Ok(())
}

/// Apply test ordering (TIA-SEL-005, TIA-SEL-006, TIA-SEL-007).
fn apply_ordering(
    affected: &mut [SelectedTest],
    ordering: TestOrdering,
    store: &crate::store::Store,
) -> miette::Result<()> {
    match ordering {
        TestOrdering::Default => {}
        TestOrdering::Deterministic => {
            affected.sort_by_key(|t| t.id);
        }
        TestOrdering::ByDuration => {
            let durations = store.load_mean_durations()?;
            affected.sort_by(|a, b| {
                let da = durations.get(&a.id).copied().unwrap_or(0);
                let db = durations.get(&b.id).copied().unwrap_or(0);
                db.cmp(&da).then_with(|| a.id.cmp(&b.id))
            });
        }
        TestOrdering::Predictive => {
            let failure_rates = store.load_failure_rates()?;
            affected.sort_by(|a, b| {
                let ra = failure_rates.get(&a.id).copied().unwrap_or(0.0);
                let rb = failure_rates.get(&b.id).copied().unwrap_or(0.0);
                rb.partial_cmp(&ra)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
    }
    Ok(())
}

/// A node in the witness chain.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WitnessEdge {
    pub content_unit: u32,
    pub origin: Origin,
}

/// A single selected test with its metadata.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SelectedTest {
    pub id: u32,
    pub confidence: f64,
    pub distance: Option<u32>,
    pub witness: Option<Vec<WitnessEdge>>,
    /// Whether this test is quarantined (TIA-SAFE-010).
    /// Quarantined tests are selected-and-run but their outcome is
    /// excluded from pass/fail trust calculations.
    pub quarantined: bool,
}

/// The full selection result.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Selection {
    pub changed_count: usize,
    pub selected_count: usize,
    pub tests: Vec<SelectedTest>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ascent_program_compiles() {
        let prog = AscentProgram::default();
        assert!(prog.changed.is_empty());
        assert!(prog.affected.is_empty());
    }

    /// The confidence floor judges EDGE evidence, not statistical quality
    /// (testaruda-1m6y): a young store's sparse-history invocation-quality
    /// penalty must not drag a direct, maximum-k binding below the floor and
    /// sweep the whole component into a fallback full run. The quality factor
    /// stays a report-time multiplier — the affected SET stays precise.
    #[test]
    fn test_low_invocation_quality_does_not_trigger_component_fallback() {
        // Store shape mirroring the espectacular L2 fixture: two tests bound
        // one-to-one to their files via the import, plus a lib→module source
        // edge; history thin (2 runs / 2 tests), several fingerprint-unknown
        // units — the exact shape whose quality factor measured ~0.42 < 0.5.
        let ctx = crate::store::SelectionContext {
            changed: vec![1],
            unresolved: vec![],
            cu_deps: vec![(5, 1, Origin::Static, 1_000_000)],
            test_deps: vec![
                (1, 1, Origin::Static, 1_000_000),
                (2, 2, Origin::Static, 1_000_000),
            ],
            always_run: vec![],
            comp_fallback: vec![],
            test_comp: vec![(1, 0), (2, 0)],
            quarantined: vec![],
            unknown_coverage: vec![],
            current_environment: "default".to_string(),
            invocation_quality: 420_000, // 0.42 < the 0.5 threshold
            confidence_threshold: 500_000,
        };

        let mut prog = build_ascent_program(&ctx, &[]);
        prog.run();

        let affected: std::collections::HashSet<u32> =
            prog.affected.iter().map(|&(t,)| t).collect();
        assert!(
            affected.contains(&1),
            "the directly-bound test must be selected"
        );
        assert!(
            !affected.contains(&2),
            "the sibling test must stay pruned: invocation quality is a \
             report-time factor, not a fallback trigger (testaruda-1m6y)"
        );

        // Report-time contract (TIA-CONF-002): the reported confidence still
        // carries the quality multiplier.
        let selected = collect_selection_results(&prog);
        let t1 = selected.iter().find(|s| s.id == 1).unwrap();
        assert!(
            (t1.confidence - 0.42).abs() < 0.01,
            "reported confidence must be quality-multiplied, got {}",
            t1.confidence
        );
    }

    /// Cyclic dependency graphs must converge to finite, correct distances
    /// (tropical min-plus) — no wrap-to-0 poisoning of the min lattice and
    /// no debug-build overflow panics. Regression context: the distance
    /// step uses saturating arithmetic (testaruda-vax) so a hypothetical
    /// u32::MAX distance can never wrap to 0, which min-plus would treat
    /// as the best (closest) distance and poison every downstream value.
    #[test]
    fn test_impact_distance_converges_on_cycles() {
        let ctx = crate::store::SelectionContext {
            changed: vec![1],
            unresolved: vec![],
            // 2-cycle: 1 → 2 → 1, plus a self-loop 3 → 3
            cu_deps: vec![
                (2, 1, Origin::Static, 0),
                (1, 2, Origin::Static, 0),
                (3, 3, Origin::Static, 0),
            ],
            test_deps: vec![(10, 1, Origin::Static, 0)],
            always_run: vec![],
            comp_fallback: vec![],
            test_comp: vec![(10, 1)],
            quarantined: vec![],
            unknown_coverage: vec![],
            current_environment: "default".to_string(),
            invocation_quality: 1_000_000,
            confidence_threshold: 500_000,
        };

        let mut prog = build_ascent_program(&ctx, &[]);
        prog.run();

        let impact: Vec<(u32, u32)> = prog
            .impact_dist
            .iter()
            .map(|&(c, Dual(d))| (c, d))
            .collect();
        // Unit 1 is changed → dist 0; unit 2 is one edge away → dist 1.
        // The self-looped unit 3 must NOT appear (never reached from change).
        assert!(
            impact.contains(&(1, 0)),
            "changed unit at dist 0: {:?}",
            impact
        );
        assert!(
            impact.contains(&(2, 1)),
            "cycle partner at dist 1: {:?}",
            impact
        );
        assert!(
            !impact.iter().any(|&(c, _)| c == 3),
            "unreachable unit excluded: {:?}",
            impact
        );

        let test: Vec<(u32, u32)> = prog.test_dist.iter().map(|&(t, Dual(d))| (t, d)).collect();
        assert!(
            test.contains(&(10, 1)),
            "test one hop from changed unit: {:?}",
            test
        );
    }
}
