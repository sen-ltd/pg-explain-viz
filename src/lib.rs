//! Library entrypoint for `pg-explain-viz`.
//!
//! Modules are intentionally split so each one can be tested in isolation
//! without touching stdin, argv, or the file system:
//!
//! - [`parser`]   — `serde_json::Value` → strongly typed [`parser::Plan`] tree
//! - [`analyzer`] — pure analytics over a `Plan` tree (misestimation, slow nodes)
//! - [`render`]   — `text` / `json` / `dot` output formats
//! - [`color`]    — ANSI palette (Palette pattern: branch once at construction)
//! - [`cli`]      — clap argument parsing

pub mod analyzer;
pub mod cli;
pub mod color;
pub mod parser;
pub mod render;
