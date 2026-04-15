//! Rendering: turn an [`Explain`] into one of three output formats.
//!
//! - [`render_text`] — the default, an indented Unicode tree with cost,
//!   row counts, optional actuals, and misestimation hints. Honors the
//!   provided [`Palette`] so it works both colored (terminal) and plain
//!   (pipe to a file).
//! - [`render_json`] — round-trippable JSON, useful in CI or for piping
//!   to `jq`.
//! - [`render_dot`] — Graphviz `dot` source. The escape hatch when you
//!   actually want a picture.

use crate::analyzer::{depth, misestimate, slow_nodes, Misestimate, SlowNode};
use crate::color::Palette;
use crate::parser::{Explain, Plan};

/// Render the explain document as a colored indented tree plus a slow-node
/// summary. The summary is omitted when there's no `EXPLAIN ANALYZE` data.
pub fn render_text(explain: &Explain, palette: &Palette) -> String {
    let mut out = String::new();
    render_node(&explain.root, "", true, true, palette, &mut out);

    // Footer: planning + execution time, top slow nodes if available.
    if let Some(t) = explain.planning_time_ms {
        out.push_str(&format!(
            "\n{}Planning Time:{} {:.3} ms\n",
            palette.dim(),
            palette.reset(),
            t
        ));
    }
    if let Some(t) = explain.execution_time_ms {
        out.push_str(&format!(
            "{}Execution Time:{} {:.3} ms\n",
            palette.dim(),
            palette.reset(),
            t
        ));
    }

    let slow = slow_nodes(&explain.root, 3);
    if !slow.is_empty() {
        out.push('\n');
        out.push_str(&format!(
            "{}Top {} slowest nodes:{}\n",
            palette.node(),
            slow.len(),
            palette.reset()
        ));
        for (i, sn) in slow.iter().enumerate() {
            out.push_str(&format_slow(i + 1, sn, palette));
            out.push('\n');
        }
    }

    out
}

/// Recursive tree walker. `prefix` is the accumulated branch glyphs from
/// the ancestors, `is_last` is whether this node is the last child of its
/// parent (so we draw `└──` instead of `├──`), and `is_root` skips the
/// branch glyph entirely.
fn render_node(
    plan: &Plan,
    prefix: &str,
    is_last: bool,
    is_root: bool,
    pal: &Palette,
    out: &mut String,
) {
    // Branch glyph for THIS node.
    if !is_root {
        out.push_str(prefix);
        out.push_str(pal.dim());
        out.push_str(if is_last { "└── " } else { "├── " });
        out.push_str(pal.reset());
    }

    // Node header: bold node type + label.
    out.push_str(pal.node());
    out.push_str(&plan.node_type);
    out.push_str(pal.reset());
    if let Some(lbl) = &plan.label {
        out.push_str(" on ");
        out.push_str(lbl);
    }

    // (cost=...) (rows=...) (width=...)
    out.push_str(&format!(
        " {}(cost={:.2}..{:.2} rows={} width={}){}",
        pal.metric(),
        plan.startup_cost,
        plan.total_cost,
        plan.plan_rows,
        plan.plan_width,
        pal.reset()
    ));

    // Actuals + misestimation hint (only on EXPLAIN ANALYZE).
    if let Some(t) = plan.actual_time_ms {
        let loops = plan.actual_loops.unwrap_or(1);
        let rows = plan.actual_rows.unwrap_or(0);
        out.push_str(&format!(
            " {}[actual={:.3}ms rows={} loops={}]{}",
            pal.good(),
            t,
            rows,
            loops,
            pal.reset()
        ));

        let (verdict, ratio) = misestimate(plan);
        match verdict {
            Misestimate::Under => {
                out.push_str(&format!(
                    " {}[{:.1}x under]{}",
                    pal.bad(),
                    ratio,
                    pal.reset()
                ));
            }
            Misestimate::Over => {
                out.push_str(&format!(
                    " {}[{:.1}x over]{}",
                    pal.warn(),
                    ratio,
                    pal.reset()
                ));
            }
            Misestimate::Ok | Misestimate::Unknown => {}
        }
    }

    out.push('\n');

    // Recurse into children. The child prefix gets either a vertical bar
    // (we have more siblings below us) or a space (we don't).
    let n = plan.children.len();
    let child_prefix = if is_root {
        String::new()
    } else {
        let mut s = String::from(prefix);
        s.push_str(if is_last { "    " } else { "│   " });
        s
    };
    for (i, child) in plan.children.iter().enumerate() {
        render_node(child, &child_prefix, i + 1 == n, false, pal, out);
    }
}

/// Format one entry of the top-N slow node list for the footer.
fn format_slow(rank: usize, sn: &SlowNode<'_>, pal: &Palette) -> String {
    let path = sn.path.join(" → ");
    format!(
        "  {}#{}{}  {}{:.3} ms{}  {}",
        pal.metric(),
        rank,
        pal.reset(),
        pal.good(),
        sn.total_ms,
        pal.reset(),
        path
    )
}

/// Render as round-trippable JSON. Each node becomes an object with the
/// fields the analyzer cares about; misestimation is precomputed so
/// downstream tools don't need to redo the math.
pub fn render_json(explain: &Explain) -> String {
    let value = node_to_json(&explain.root);
    let mut top = serde_json::Map::new();
    top.insert("plan".to_string(), value);
    if let Some(t) = explain.planning_time_ms {
        top.insert("planning_time_ms".to_string(), serde_json::json!(t));
    }
    if let Some(t) = explain.execution_time_ms {
        top.insert("execution_time_ms".to_string(), serde_json::json!(t));
    }
    let slow = slow_nodes(&explain.root, 3)
        .into_iter()
        .map(|sn| {
            serde_json::json!({
                "node_type": sn.plan.node_type,
                "label": sn.plan.label,
                "total_ms": sn.total_ms,
                "path": sn.path,
            })
        })
        .collect::<Vec<_>>();
    if !slow.is_empty() {
        top.insert("slow_nodes".to_string(), serde_json::Value::Array(slow));
    }
    top.insert(
        "node_count".to_string(),
        serde_json::json!(crate::analyzer::count_nodes(&explain.root)),
    );
    top.insert("depth".to_string(), serde_json::json!(depth(&explain.root)));
    serde_json::to_string_pretty(&serde_json::Value::Object(top))
        .expect("serializing controlled JSON cannot fail")
}

fn node_to_json(plan: &Plan) -> serde_json::Value {
    let (verdict, ratio) = misestimate(plan);
    let verdict_str = match verdict {
        Misestimate::Ok => "ok",
        Misestimate::Under => "under",
        Misestimate::Over => "over",
        Misestimate::Unknown => "unknown",
    };
    serde_json::json!({
        "node_type": plan.node_type,
        "label": plan.label,
        "startup_cost": plan.startup_cost,
        "total_cost": plan.total_cost,
        "plan_rows": plan.plan_rows,
        "plan_width": plan.plan_width,
        "actual_time_ms": plan.actual_time_ms,
        "actual_rows": plan.actual_rows,
        "actual_loops": plan.actual_loops,
        "misestimate": verdict_str,
        "ratio": ratio,
        "children": plan.children.iter().map(node_to_json).collect::<Vec<_>>(),
    })
}

/// Render Graphviz `dot` source. Each node gets a unique integer ID and
/// is labeled with its type, optional label, and key metrics. Misestimated
/// nodes are colored.
pub fn render_dot(explain: &Explain) -> String {
    let mut out = String::new();
    out.push_str("digraph plan {\n");
    out.push_str("  rankdir=TB;\n");
    out.push_str("  node [shape=box, fontname=\"Helvetica\"];\n");
    let mut next_id: u32 = 0;
    emit_dot(&explain.root, &mut next_id, None, &mut out);
    out.push_str("}\n");
    out
}

fn emit_dot(plan: &Plan, next_id: &mut u32, parent: Option<u32>, out: &mut String) {
    let id = *next_id;
    *next_id += 1;

    let (verdict, ratio) = misestimate(plan);
    let color = match verdict {
        Misestimate::Under => "tomato",
        Misestimate::Over => "khaki",
        _ => "lightgray",
    };

    let mut label = plan.node_type.clone();
    if let Some(lbl) = &plan.label {
        label.push_str("\\n");
        label.push_str(&dot_escape(lbl));
    }
    label.push_str(&format!(
        "\\ncost={:.2} rows={}",
        plan.total_cost, plan.plan_rows
    ));
    if let Some(t) = plan.actual_time_ms {
        label.push_str(&format!("\\nactual={:.2}ms", t));
        if !matches!(verdict, Misestimate::Ok | Misestimate::Unknown) {
            label.push_str(&format!(" ({:.1}x)", ratio));
        }
    }

    out.push_str(&format!(
        "  n{} [label=\"{}\", style=filled, fillcolor={}];\n",
        id, label, color
    ));
    if let Some(p) = parent {
        out.push_str(&format!("  n{} -> n{};\n", p, id));
    }

    for child in &plan.children {
        emit_dot(child, next_id, Some(id), out);
    }
}

fn dot_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    const SIMPLE: &str = r#"[{"Plan":{
        "Node Type":"Hash Join","Total Cost":34.5,"Plan Rows":100,"Plan Width":40,
        "Hash Cond":"(u.id = p.user_id)",
        "Plans":[
          {"Node Type":"Seq Scan","Relation Name":"users","Total Cost":10.0,"Plan Rows":500,"Plan Width":20},
          {"Node Type":"Seq Scan","Relation Name":"posts","Total Cost":5.0,"Plan Rows":100,"Plan Width":20}
        ]
    }}]"#;

    #[test]
    fn text_uses_tree_glyphs() {
        let e = parse(SIMPLE).unwrap();
        let s = render_text(&e, &Palette::new(false));
        // Two children → first is ├──, last is └──.
        assert!(s.contains("├── Seq Scan on users"));
        assert!(s.contains("└── Seq Scan on posts"));
        assert!(s.contains("Hash Join"));
    }

    #[test]
    fn text_no_color_strips_ansi() {
        let e = parse(SIMPLE).unwrap();
        let s = render_text(&e, &Palette::new(false));
        assert!(!s.contains('\x1b'));
    }

    #[test]
    fn text_color_includes_ansi() {
        let e = parse(SIMPLE).unwrap();
        let s = render_text(&e, &Palette::new(true));
        assert!(s.contains('\x1b'));
    }

    #[test]
    fn text_with_actuals_shows_misestimate_hint() {
        let json = r#"[{"Plan":{
            "Node Type":"Seq Scan","Relation Name":"users",
            "Total Cost":10.0,"Plan Rows":100,"Plan Width":20,
            "Actual Total Time":5.0,"Actual Rows":5000,"Actual Loops":1
        }}]"#;
        let e = parse(json).unwrap();
        let s = render_text(&e, &Palette::new(false));
        assert!(s.contains("[actual=5.000ms"));
        assert!(s.contains("under]"));
    }

    #[test]
    fn text_includes_slow_node_summary_when_analyze() {
        let json = r#"[{"Plan":{
            "Node Type":"Hash Join","Total Cost":34.5,"Plan Rows":100,"Plan Width":40,
            "Actual Total Time":50.0,"Actual Rows":100,"Actual Loops":1,
            "Plans":[
              {"Node Type":"Seq Scan","Relation Name":"users","Total Cost":10.0,
               "Plan Rows":500,"Plan Width":20,"Actual Total Time":10.0,"Actual Rows":500,"Actual Loops":1}
            ]
        },"Execution Time":51.0}]"#;
        let e = parse(json).unwrap();
        let s = render_text(&e, &Palette::new(false));
        assert!(s.contains("Top 2 slowest nodes:"));
        assert!(s.contains("Execution Time:"));
    }

    #[test]
    fn json_round_trips_basic_shape() {
        let e = parse(SIMPLE).unwrap();
        let s = render_json(&e);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["plan"]["node_type"], "Hash Join");
        assert_eq!(v["plan"]["children"].as_array().unwrap().len(), 2);
        assert_eq!(v["node_count"], 3);
    }

    #[test]
    fn json_includes_misestimate_field() {
        let json = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"u",
            "Total Cost":1.0,"Plan Rows":10,"Plan Width":4,
            "Actual Total Time":1.0,"Actual Rows":1000,"Actual Loops":1}}]"#;
        let e = parse(json).unwrap();
        let s = render_json(&e);
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["plan"]["misestimate"], "under");
    }

    #[test]
    fn dot_is_well_formed() {
        let e = parse(SIMPLE).unwrap();
        let s = render_dot(&e);
        assert!(s.starts_with("digraph plan {"));
        assert!(s.trim_end().ends_with('}'));
        // Three nodes total.
        assert_eq!(s.matches(" [label=").count(), 3);
        // Two edges (root → each child).
        assert_eq!(s.matches(" -> ").count(), 2);
    }

    #[test]
    fn dot_escapes_quotes_in_labels() {
        let json = r#"[{"Plan":{"Node Type":"Hash Join","Total Cost":1.0,"Plan Rows":1,"Plan Width":4,
            "Hash Cond":"(\"u\".id = p.uid)"}}]"#;
        let e = parse(json).unwrap();
        let s = render_dot(&e);
        assert!(s.contains("\\\"u\\\""));
    }
}
