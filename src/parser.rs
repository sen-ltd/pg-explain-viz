//! Parser: PostgreSQL `EXPLAIN (FORMAT JSON)` → typed [`Plan`] tree.
//!
//! ## Shape of the input
//!
//! `EXPLAIN (FORMAT JSON)` returns a JSON **array** with a single element
//! (multi-statement EXPLAIN would return more, but no client uses that mode).
//! The element is an object whose `Plan` key is the root node:
//!
//! ```json
//! [
//!   {
//!     "Plan": {
//!       "Node Type": "Hash Join",
//!       "Total Cost": 34.50,
//!       "Plan Rows": 100,
//!       "Plans": [ { ... }, { ... } ]
//!     },
//!     "Planning Time": 0.123,
//!     "Execution Time": 12.45
//!   }
//! ]
//! ```
//!
//! When `EXPLAIN (ANALYZE, FORMAT JSON)` is used, each node also has
//! `"Actual Total Time"`, `"Actual Rows"`, and `"Actual Loops"`. Those are
//! the keys we look at in the analyzer to detect misestimation.
//!
//! ## Why we don't use `#[derive(Deserialize)]` directly
//!
//! Postgres puts node-type-specific keys in the same object as the generic
//! ones. A `Sort` has `"Sort Key"`, a `Seq Scan` has `"Relation Name"`, a
//! `Hash Join` has `"Hash Cond"`, and so on. Modeling every variant would be
//! a maintenance trap (Postgres adds keys between minor versions). Instead we
//! deserialize into [`serde_json::Value`] once, then pull the keys we
//! actually use into a [`Plan`] struct. Anything we don't recognize is just
//! ignored — forward compatible by construction.

use serde_json::Value;

/// One node of an EXPLAIN plan tree.
///
/// Field naming follows Postgres' EXPLAIN keys with the spaces stripped, so
/// that anybody who has read the Postgres docs can grep this file and find
/// what they expect.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub node_type: String,
    /// Optional human label such as the relation name on a `Seq Scan`, the
    /// index name on an `Index Scan`, or the join condition on a `Hash Join`.
    /// Used only for display.
    pub label: Option<String>,
    pub startup_cost: f64,
    pub total_cost: f64,
    pub plan_rows: u64,
    pub plan_width: u64,
    /// `Actual Total Time` in milliseconds. Only present under `EXPLAIN ANALYZE`.
    pub actual_time_ms: Option<f64>,
    pub actual_rows: Option<u64>,
    pub actual_loops: Option<u64>,
    pub children: Vec<Plan>,
}

/// Top-level explain document.
#[derive(Debug, Clone, PartialEq)]
pub struct Explain {
    pub root: Plan,
    pub planning_time_ms: Option<f64>,
    pub execution_time_ms: Option<f64>,
}

/// Errors produced while turning JSON into an [`Explain`].
#[derive(Debug)]
pub enum ParseError {
    Json(serde_json::Error),
    /// The top-level value was the wrong shape (e.g. not an array of one).
    Shape(&'static str),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "invalid JSON: {e}"),
            Self::Shape(msg) => write!(f, "unexpected EXPLAIN JSON shape: {msg}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse the given EXPLAIN JSON document into an [`Explain`].
///
/// Accepts both the top-level array form (`[ { "Plan": ... } ]`) and the
/// less common single-object form (`{ "Plan": ... }`) for tools that
/// pre-unwrap.
pub fn parse(input: &str) -> Result<Explain, ParseError> {
    let value: Value = serde_json::from_str(input).map_err(ParseError::Json)?;
    let obj = match value {
        Value::Array(mut xs) => {
            if xs.is_empty() {
                return Err(ParseError::Shape("empty top-level array"));
            }
            xs.remove(0)
        }
        Value::Object(_) => value,
        _ => return Err(ParseError::Shape("expected array or object at top level")),
    };

    let obj = obj
        .as_object()
        .ok_or(ParseError::Shape("top element is not an object"))?;

    let plan_value = obj
        .get("Plan")
        .ok_or(ParseError::Shape("missing \"Plan\" key"))?;

    let root = parse_node(plan_value)?;

    Ok(Explain {
        root,
        planning_time_ms: obj.get("Planning Time").and_then(Value::as_f64),
        execution_time_ms: obj.get("Execution Time").and_then(Value::as_f64),
    })
}

/// Recursive parser for one node and its children.
///
/// The recursion is fine: real EXPLAIN trees are at most a few dozen levels
/// deep even on hideous queries, nowhere near Rust's default stack budget.
fn parse_node(v: &Value) -> Result<Plan, ParseError> {
    let obj = v
        .as_object()
        .ok_or(ParseError::Shape("plan node is not an object"))?;

    let node_type = obj
        .get("Node Type")
        .and_then(Value::as_str)
        .ok_or(ParseError::Shape("plan node missing \"Node Type\""))?
        .to_string();

    // Pick the most useful single-line label for this node type. Postgres
    // splits the info across many keys so we have to know which ones go with
    // which node. We fall back gracefully when a key is missing.
    let label = pick_label(&node_type, obj);

    let startup_cost = obj
        .get("Startup Cost")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let total_cost = obj.get("Total Cost").and_then(Value::as_f64).unwrap_or(0.0);
    let plan_rows = obj.get("Plan Rows").and_then(Value::as_u64).unwrap_or(0);
    let plan_width = obj.get("Plan Width").and_then(Value::as_u64).unwrap_or(0);

    let actual_time_ms = obj.get("Actual Total Time").and_then(Value::as_f64);
    let actual_rows = obj.get("Actual Rows").and_then(Value::as_u64);
    let actual_loops = obj.get("Actual Loops").and_then(Value::as_u64);

    let children = match obj.get("Plans") {
        Some(Value::Array(xs)) => xs.iter().map(parse_node).collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };

    Ok(Plan {
        node_type,
        label,
        startup_cost,
        total_cost,
        plan_rows,
        plan_width,
        actual_time_ms,
        actual_rows,
        actual_loops,
        children,
    })
}

/// Pick a short human label depending on the node type.
fn pick_label(node_type: &str, obj: &serde_json::Map<String, Value>) -> Option<String> {
    let s = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);

    match node_type {
        // Scans
        "Seq Scan" | "Sample Scan" | "Tid Scan" | "Tid Range Scan" => s("Relation Name"),
        // Index ops carry both relation and index. Index name is more useful
        // because it's the thing the planner picked.
        "Index Scan" | "Index Only Scan" | "Bitmap Index Scan" => {
            s("Index Name").or_else(|| s("Relation Name"))
        }
        "Bitmap Heap Scan" => s("Relation Name"),
        // Joins
        "Hash Join" | "Merge Join" | "Nested Loop" => s("Hash Cond")
            .or_else(|| s("Merge Cond"))
            .or_else(|| s("Join Filter")),
        // Sort key (an array of strings) gets joined back together.
        "Sort" => obj.get("Sort Key").and_then(|v| v.as_array()).map(|xs| {
            xs.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        }),
        // Aggregates: GROUP BY columns
        "Aggregate" | "GroupAggregate" | "HashAggregate" => obj
            .get("Group Key")
            .and_then(|v| v.as_array())
            .map(|xs| {
                xs.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
        // Default: no extra label.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &str = r#"[
        {
          "Plan": {
            "Node Type": "Seq Scan",
            "Relation Name": "users",
            "Startup Cost": 0.00,
            "Total Cost": 10.00,
            "Plan Rows": 500,
            "Plan Width": 20
          }
        }
    ]"#;

    #[test]
    fn parses_minimal_seq_scan() {
        let e = parse(TINY).unwrap();
        assert_eq!(e.root.node_type, "Seq Scan");
        assert_eq!(e.root.label.as_deref(), Some("users"));
        assert_eq!(e.root.total_cost, 10.0);
        assert_eq!(e.root.plan_rows, 500);
        assert!(e.root.children.is_empty());
        assert!(e.root.actual_time_ms.is_none());
    }

    #[test]
    fn parses_nested_join() {
        let json = r#"[{"Plan":{
            "Node Type":"Hash Join","Total Cost":34.5,"Plan Rows":100,"Plan Width":40,
            "Hash Cond":"(u.id = p.user_id)",
            "Plans":[
              {"Node Type":"Seq Scan","Relation Name":"users","Total Cost":10.0,"Plan Rows":500,"Plan Width":20},
              {"Node Type":"Hash","Total Cost":5.0,"Plan Rows":100,"Plan Width":20,
                "Plans":[{"Node Type":"Seq Scan","Relation Name":"posts","Total Cost":5.0,"Plan Rows":100,"Plan Width":20}]
              }
            ]
        }}]"#;
        let e = parse(json).unwrap();
        assert_eq!(e.root.node_type, "Hash Join");
        assert_eq!(e.root.label.as_deref(), Some("(u.id = p.user_id)"));
        assert_eq!(e.root.children.len(), 2);
        assert_eq!(e.root.children[0].label.as_deref(), Some("users"));
        assert_eq!(e.root.children[1].children[0].label.as_deref(), Some("posts"));
    }

    #[test]
    fn parses_analyze_actuals() {
        let json = r#"[{"Plan":{
            "Node Type":"Seq Scan","Relation Name":"users",
            "Total Cost":10.0,"Plan Rows":500,"Plan Width":20,
            "Actual Total Time":12.345,"Actual Rows":498,"Actual Loops":1
        },"Planning Time":1.5,"Execution Time":13.0}]"#;
        let e = parse(json).unwrap();
        assert_eq!(e.root.actual_time_ms, Some(12.345));
        assert_eq!(e.root.actual_rows, Some(498));
        assert_eq!(e.root.actual_loops, Some(1));
        assert_eq!(e.planning_time_ms, Some(1.5));
        assert_eq!(e.execution_time_ms, Some(13.0));
    }

    #[test]
    fn rejects_non_json() {
        assert!(matches!(parse("not json"), Err(ParseError::Json(_))));
    }

    #[test]
    fn rejects_missing_plan_key() {
        assert!(matches!(parse("[{}]"), Err(ParseError::Shape(_))));
    }

    #[test]
    fn accepts_object_form() {
        // Some tools strip the outer array.
        let e = parse(r#"{"Plan":{"Node Type":"Result","Total Cost":0.0,"Plan Rows":1,"Plan Width":4}}"#).unwrap();
        assert_eq!(e.root.node_type, "Result");
    }

    #[test]
    fn sort_key_label_joins_columns() {
        let json = r#"[{"Plan":{
            "Node Type":"Sort","Sort Key":["a","b","c"],
            "Total Cost":1.0,"Plan Rows":1,"Plan Width":4
        }}]"#;
        let e = parse(json).unwrap();
        assert_eq!(e.root.label.as_deref(), Some("a, b, c"));
    }

    #[test]
    fn unknown_node_type_has_no_label() {
        let json = r#"[{"Plan":{"Node Type":"Brand New Node","Total Cost":1.0,"Plan Rows":1,"Plan Width":4}}]"#;
        let e = parse(json).unwrap();
        assert!(e.root.label.is_none());
    }
}
