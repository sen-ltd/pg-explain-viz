//! Pure analytics over a parsed [`crate::parser::Plan`] tree.
//!
//! Two questions we want to answer for every EXPLAIN ANALYZE output:
//!
//! 1. **Where did the planner guess wrong?** The single biggest source of
//!    bad query plans is bad row-count estimation. If `Plan Rows = 100`
//!    but `Actual Rows = 50_000`, the planner picked a strategy assuming
//!    a small input and is now executing it against a huge one. Conversely,
//!    `Plan Rows = 50_000` and `Actual Rows = 12` means a Bitmap Heap Scan
//!    when an Index Scan would have been fine. Either direction is worth
//!    surfacing.
//!
//! 2. **Which nodes are actually slow?** `Actual Total Time` is per-loop in
//!    Postgres' output, so total contribution is `time * loops`. We rank
//!    by that and show the top-N.
//!
//! Both functions are pure (`&Plan -> ...`) so they're trivial to test.

use crate::parser::Plan;

/// How an actual row count compares to the planner's estimate for a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Misestimate {
    /// Planner got it about right (within 2x in either direction).
    Ok,
    /// Planner guessed too few rows; reality was at least 2x bigger.
    /// This is the more dangerous direction — under-estimation is what
    /// causes nested loops over millions of rows.
    Under,
    /// Planner guessed too many rows; reality was at most half.
    Over,
    /// No actual data available (plain `EXPLAIN`, not `EXPLAIN ANALYZE`).
    Unknown,
}

/// Cutoff. Postgres folks use 10x as the "alarm" threshold but 2x is a
/// reasonable "raise an eyebrow" point and matches what `pgMustard` and
/// similar tools surface.
const RATIO_THRESHOLD: f64 = 2.0;

/// Compare planner estimate vs measured rows for one node.
///
/// Returns the ratio actual/estimated (1.0 = perfect, 10.0 = 10x under-estimate)
/// alongside the categorical verdict.
pub fn misestimate(plan: &Plan) -> (Misestimate, f64) {
    let actual = match plan.actual_rows {
        Some(r) => r,
        None => return (Misestimate::Unknown, 1.0),
    };

    // `Actual Rows` is per-loop in Postgres, the same as `Actual Total Time`.
    // Effective row count is rows * loops.
    let loops = plan.actual_loops.unwrap_or(1).max(1);
    let effective_actual = (actual as f64) * (loops as f64);

    // Avoid divide-by-zero. If the planner expected 0 rows we treat anything
    // > 0 as massive over-shoot. The typical cause is a CTE or LIMIT branch
    // the planner pruned.
    if plan.plan_rows == 0 {
        if effective_actual == 0.0 {
            return (Misestimate::Ok, 1.0);
        }
        return (Misestimate::Under, f64::INFINITY);
    }

    let ratio = effective_actual / (plan.plan_rows as f64);

    if ratio >= RATIO_THRESHOLD {
        (Misestimate::Under, ratio)
    } else if ratio <= (1.0 / RATIO_THRESHOLD) {
        (Misestimate::Over, ratio)
    } else {
        (Misestimate::Ok, ratio)
    }
}

/// One slow node, used in the "top N" summary.
#[derive(Debug, Clone)]
pub struct SlowNode<'a> {
    pub plan: &'a Plan,
    /// Actual time in milliseconds, accounting for loop multiplication.
    pub total_ms: f64,
    /// Path from the root, e.g. `["Hash Join", "Sort", "Seq Scan"]`. Useful
    /// when there are several `Seq Scan`s in one plan and you need to know
    /// which one we're talking about.
    pub path: Vec<String>,
}

/// Rank every node by `actual_time_ms * actual_loops` and return the top-N.
///
/// Returns an empty vec if the plan has no `Actual Total Time` data
/// (i.e. plain `EXPLAIN` rather than `EXPLAIN ANALYZE`).
pub fn slow_nodes<'a>(root: &'a Plan, n: usize) -> Vec<SlowNode<'a>> {
    let mut all = Vec::new();
    walk(root, &mut Vec::new(), &mut all);
    // Sort descending by total_ms. `total_cmp` because f64 isn't `Ord`.
    all.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms));
    all.truncate(n);
    all
}

fn walk<'a>(node: &'a Plan, path: &mut Vec<String>, out: &mut Vec<SlowNode<'a>>) {
    path.push(node.node_type.clone());

    if let Some(t) = node.actual_time_ms {
        let loops = node.actual_loops.unwrap_or(1).max(1);
        let total_ms = t * (loops as f64);
        out.push(SlowNode {
            plan: node,
            total_ms,
            path: path.clone(),
        });
    }

    for child in &node.children {
        walk(child, path, out);
    }

    path.pop();
}

/// Count nodes in the tree (used for sanity-display).
pub fn count_nodes(root: &Plan) -> usize {
    1 + root.children.iter().map(count_nodes).sum::<usize>()
}

/// Maximum depth of the tree (root is depth 1).
pub fn depth(root: &Plan) -> usize {
    1 + root.children.iter().map(depth).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::Plan;

    fn node(node_type: &str, plan_rows: u64) -> Plan {
        Plan {
            node_type: node_type.to_string(),
            label: None,
            startup_cost: 0.0,
            total_cost: 1.0,
            plan_rows,
            plan_width: 0,
            actual_time_ms: None,
            actual_rows: None,
            actual_loops: None,
            children: vec![],
        }
    }

    #[test]
    fn misestimate_unknown_when_no_actuals() {
        let p = node("Seq Scan", 100);
        assert_eq!(misestimate(&p).0, Misestimate::Unknown);
    }

    #[test]
    fn misestimate_ok_when_within_2x() {
        let mut p = node("Seq Scan", 100);
        p.actual_rows = Some(120);
        p.actual_loops = Some(1);
        assert_eq!(misestimate(&p).0, Misestimate::Ok);
    }

    #[test]
    fn misestimate_under_when_actual_much_higher() {
        let mut p = node("Seq Scan", 100);
        p.actual_rows = Some(5000);
        p.actual_loops = Some(1);
        let (verdict, ratio) = misestimate(&p);
        assert_eq!(verdict, Misestimate::Under);
        assert!((ratio - 50.0).abs() < 1e-9);
    }

    #[test]
    fn misestimate_over_when_actual_much_lower() {
        let mut p = node("Seq Scan", 100);
        p.actual_rows = Some(20);
        p.actual_loops = Some(1);
        assert_eq!(misestimate(&p).0, Misestimate::Over);
    }

    #[test]
    fn misestimate_accounts_for_loops() {
        // Inner side of a nested loop: the planner's Plan Rows is per-execution,
        // and Actual Rows is also per-loop, so without multiplying we'd think
        // the estimate was perfect when it's really 1000x off.
        let mut p = node("Index Scan", 1);
        p.actual_rows = Some(1);
        p.actual_loops = Some(1000);
        let (verdict, ratio) = misestimate(&p);
        assert_eq!(verdict, Misestimate::Under);
        assert!((ratio - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn misestimate_zero_planned_with_actual_is_under() {
        let mut p = node("Seq Scan", 0);
        p.actual_rows = Some(42);
        p.actual_loops = Some(1);
        assert_eq!(misestimate(&p).0, Misestimate::Under);
    }

    #[test]
    fn slow_nodes_returns_empty_without_analyze_data() {
        let p = node("Seq Scan", 100);
        assert!(slow_nodes(&p, 3).is_empty());
    }

    #[test]
    fn slow_nodes_ranks_descending_by_total_ms() {
        let mut root = node("Hash Join", 100);
        root.actual_time_ms = Some(50.0);
        root.actual_loops = Some(1);

        let mut a = node("Seq Scan", 50);
        a.actual_time_ms = Some(10.0);
        a.actual_loops = Some(1);

        let mut b = node("Seq Scan", 50);
        // 5ms * 100 loops = 500ms total — should be #1.
        b.actual_time_ms = Some(5.0);
        b.actual_loops = Some(100);

        root.children = vec![a, b];

        let top = slow_nodes(&root, 3);
        assert_eq!(top.len(), 3);
        assert!((top[0].total_ms - 500.0).abs() < 1e-9);
        assert!((top[1].total_ms - 50.0).abs() < 1e-9);
        assert!((top[2].total_ms - 10.0).abs() < 1e-9);
    }

    #[test]
    fn slow_nodes_path_records_ancestors() {
        let mut root = node("Hash Join", 1);
        root.actual_time_ms = Some(1.0);
        root.actual_loops = Some(1);
        let mut child = node("Seq Scan", 1);
        child.actual_time_ms = Some(2.0);
        child.actual_loops = Some(1);
        root.children = vec![child];

        let top = slow_nodes(&root, 5);
        assert_eq!(top[0].path, vec!["Hash Join", "Seq Scan"]);
        assert_eq!(top[1].path, vec!["Hash Join"]);
    }

    #[test]
    fn count_and_depth() {
        let mut root = node("a", 1);
        let mut mid = node("b", 1);
        mid.children = vec![node("c", 1), node("d", 1)];
        root.children = vec![mid, node("e", 1)];

        assert_eq!(count_nodes(&root), 5);
        assert_eq!(depth(&root), 3);
    }
}
