//! Binary entrypoint. All the actual logic lives in the library; this file
//! is just argv → file/stdin → render → stdout, with three exit codes:
//!
//! - `0` success
//! - `1` parse error (input wasn't valid EXPLAIN JSON)
//! - `2` bad arguments / I/O error / unreadable file
//!
//! Exit `2` matches what clap itself emits on argument errors, so the
//! semantics line up cleanly.

use std::io::Read;
use std::process::ExitCode;

use clap::Parser;
use pg_explain_viz::cli::{Cli, Format};
use pg_explain_viz::color::{should_use_color, Palette};
use pg_explain_viz::parser::{parse, ParseError};
use pg_explain_viz::render::{render_dot, render_json, render_text};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Error::Parse(e)) => {
            eprintln!("pg-explain-viz: {e}");
            ExitCode::from(1)
        }
        Err(Error::Io(e)) => {
            eprintln!("pg-explain-viz: {e}");
            ExitCode::from(2)
        }
    }
}

enum Error {
    Parse(ParseError),
    Io(String),
}

fn run(cli: Cli) -> Result<(), Error> {
    let raw = read_input(&cli.input).map_err(Error::Io)?;
    let explain = parse(&raw).map_err(Error::Parse)?;

    let palette = Palette::new(should_use_color(cli.no_color));
    let out = match cli.format {
        Format::Text => render_text(&explain, &palette),
        Format::Json => render_json(&explain),
        Format::Dot => render_dot(&explain),
    };
    print!("{out}");
    if !out.ends_with('\n') {
        println!();
    }
    Ok(())
}

fn read_input(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("stdin: {e}"))?;
        Ok(buf)
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    }
}
