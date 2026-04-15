//! Command-line argument parsing.
//!
//! Kept in its own module so `main.rs` is a thin glue layer and the parser
//! can be exercised from integration tests without spawning a subprocess.

use clap::{Parser, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Dot,
}

/// pg-explain-viz: render PostgreSQL `EXPLAIN (FORMAT JSON)` as a tree.
///
/// Pass a path to a JSON file, or `-` to read from stdin. The default
/// output format is a colored Unicode tree with per-node cost/rows/time,
/// misestimation hints (when `ANALYZE` is present), and a top-3 slow-node
/// summary.
#[derive(Debug, Parser)]
#[command(
    name = "pg-explain-viz",
    version,
    about = "Render PostgreSQL EXPLAIN (FORMAT JSON) as a tree, locally",
    long_about = "Reads `EXPLAIN (FORMAT JSON)` or `EXPLAIN (ANALYZE, FORMAT JSON)` \
                  output from a file or stdin and renders an indented tree with \
                  cost / row / time annotations, misestimation highlighting, and a \
                  ranked list of the slowest nodes. \n\n\
                  Why local: existing visualizers (explain.depesz.com, \
                  explain.dalibo.com) are great but require uploading the query \
                  plan, which often contains sensitive table and column names. \
                  pg-explain-viz runs offline and reads from stdin so you can pipe \
                  psql straight into it."
)]
pub struct Cli {
    /// Path to an EXPLAIN (FORMAT JSON) file, or `-` to read from stdin.
    pub input: String,

    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,

    /// Disable ANSI color output even when stdout is a terminal.
    #[arg(long)]
    pub no_color: bool,
}

impl Cli {
    /// Test helper: parse from any iterator of args. Used by integration
    /// tests so we don't have to spawn the binary every time.
    pub fn parse_from_args<I, T>(args: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        <Self as Parser>::parse_from(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_text_format() {
        let c = Cli::parse_from_args(["pg-explain-viz", "file.json"]);
        assert_eq!(c.format, Format::Text);
        assert!(!c.no_color);
        assert_eq!(c.input, "file.json");
    }

    #[test]
    fn parses_format_dot() {
        let c = Cli::parse_from_args(["pg-explain-viz", "-", "--format", "dot"]);
        assert_eq!(c.format, Format::Dot);
        assert_eq!(c.input, "-");
    }

    #[test]
    fn parses_no_color_flag() {
        let c = Cli::parse_from_args(["pg-explain-viz", "x.json", "--no-color"]);
        assert!(c.no_color);
    }
}
