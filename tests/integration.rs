//! Integration tests that exercise the full parse → analyze → render path
//! against committed fixture files. Kept separate from the per-module unit
//! tests so a fixture rename can't silently disable a unit test elsewhere.

use std::fs;
use std::process::Command;

use pg_explain_viz::analyzer::{misestimate, slow_nodes, Misestimate};
use pg_explain_viz::color::Palette;
use pg_explain_viz::parser::parse;
use pg_explain_viz::render::{render_dot, render_json, render_text};

fn fixture(name: &str) -> String {
    fs::read_to_string(format!("tests/fixtures/{name}")).expect("fixture missing")
}

#[test]
fn explain_fixture_parses() {
    let raw = fixture("explain.json");
    let e = parse(&raw).expect("parse");
    assert_eq!(e.root.node_type, "Hash Join");
    assert_eq!(e.root.children.len(), 2);
    // No analyze data → no slow nodes ranking.
    assert!(slow_nodes(&e.root, 5).is_empty());
}

#[test]
fn explain_analyze_fixture_has_actuals_and_slow_summary() {
    let raw = fixture("explain-analyze.json");
    let e = parse(&raw).expect("parse");
    assert_eq!(e.root.node_type, "Sort");
    assert!(e.root.actual_time_ms.is_some());
    let slow = slow_nodes(&e.root, 3);
    assert_eq!(slow.len(), 3);
    // Sort sits at the root with the largest cumulative time.
    assert_eq!(slow[0].plan.node_type, "Sort");
}

#[test]
fn misestimate_fixture_flags_inner_loop_as_under() {
    let raw = fixture("misestimate.json");
    let e = parse(&raw).expect("parse");

    // Inner Index Scan: planner predicted 2 rows/loop, reality was 35 rows/loop
    // over 5217 loops. With loop multiplication that's ~91k actual vs 2 planned
    // — orders of magnitude under-estimate.
    let inner = &e.root.children[1];
    assert_eq!(inner.node_type, "Index Scan");
    let (verdict, ratio) = misestimate(inner);
    assert_eq!(verdict, Misestimate::Under);
    assert!(ratio > 100.0);
}

#[test]
fn text_render_of_analyze_fixture_includes_actual_and_summary() {
    let raw = fixture("explain-analyze.json");
    let e = parse(&raw).expect("parse");
    let s = render_text(&e, &Palette::new(false));
    assert!(s.contains("Sort"));
    assert!(s.contains("Hash Join"));
    assert!(s.contains("[actual="));
    assert!(s.contains("Top 3 slowest nodes:"));
    assert!(s.contains("Execution Time:"));
}

#[test]
fn text_render_no_color_palette_emits_no_escape_codes() {
    let raw = fixture("explain-analyze.json");
    let e = parse(&raw).expect("parse");
    let s = render_text(&e, &Palette::new(false));
    assert!(!s.contains('\x1b'));
}

#[test]
fn text_render_color_palette_emits_escape_codes() {
    let raw = fixture("explain-analyze.json");
    let e = parse(&raw).expect("parse");
    let s = render_text(&e, &Palette::new(true));
    assert!(s.contains('\x1b'));
}

#[test]
fn json_render_round_trips_through_serde() {
    let raw = fixture("explain.json");
    let e = parse(&raw).expect("parse");
    let s = render_json(&e);
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["plan"]["node_type"], "Hash Join");
    assert_eq!(v["plan"]["children"].as_array().unwrap().len(), 2);
    assert_eq!(v["node_count"], 4);
    assert_eq!(v["depth"], 3);
}

#[test]
fn dot_render_is_valid_graphviz_skeleton() {
    let raw = fixture("explain.json");
    let e = parse(&raw).expect("parse");
    let s = render_dot(&e);
    assert!(s.starts_with("digraph plan {"));
    assert!(s.trim_end().ends_with('}'));
    // 4 nodes total in the explain.json fixture.
    assert_eq!(s.matches(" [label=").count(), 4);
}

#[test]
fn binary_runs_against_explain_fixture() {
    // CARGO_BIN_EXE_<bin> is set by Cargo at test compile time so we don't
    // have to guess paths.
    let bin = env!("CARGO_BIN_EXE_pg-explain-viz");
    let out = Command::new(bin)
        .args(["tests/fixtures/explain.json", "--no-color"])
        .output()
        .expect("spawn");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("Hash Join"));
    assert!(stdout.contains("Seq Scan on users"));
}

#[test]
fn binary_exit_code_1_on_parse_error() {
    let bin = env!("CARGO_BIN_EXE_pg-explain-viz");
    // Write a temp bad file instead of using stdin so the test doesn't depend
    // on shell features.
    let path = std::env::temp_dir().join("pg-explain-viz-bad.json");
    fs::write(&path, "not json at all").unwrap();
    let out = Command::new(bin)
        .arg(&path)
        .output()
        .expect("spawn");
    assert_eq!(out.status.code(), Some(1));
    let _ = fs::remove_file(&path);
}

#[test]
fn binary_exit_code_2_on_missing_file() {
    let bin = env!("CARGO_BIN_EXE_pg-explain-viz");
    let out = Command::new(bin)
        .arg("/this/path/does/not/exist.json")
        .output()
        .expect("spawn");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn binary_dot_format_against_misestimate_fixture() {
    let bin = env!("CARGO_BIN_EXE_pg-explain-viz");
    let out = Command::new(bin)
        .args(["tests/fixtures/misestimate.json", "--format", "dot", "--no-color"])
        .output()
        .expect("spawn");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("digraph plan"));
    // Misestimated Index Scan should be drawn in tomato.
    assert!(stdout.contains("tomato"));
}
