//! ANSI color helper using the Palette pattern.
//!
//! See the comment in `hexview/src/color.rs` for the full rationale; the
//! short version is: branch once at construction time on `enabled`, then
//! every getter returns either an ANSI escape code or an empty string. The
//! call sites stay completely free of `if color { ... } else { ... }`.

use std::io::IsTerminal;

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";

/// Decide whether color should be used. CLI flag wins, then `NO_COLOR`,
/// then "is stdout a tty".
pub fn should_use_color(force_no_color: bool) -> bool {
    if force_no_color {
        return false;
    }
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    std::io::stdout().is_terminal()
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    enabled: bool,
}

impl Palette {
    pub const fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    #[inline]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    #[inline]
    pub fn reset(&self) -> &'static str {
        if self.enabled { RESET } else { "" }
    }

    /// Tree branch glyphs and surrounding "structural" text.
    #[inline]
    pub fn dim(&self) -> &'static str {
        if self.enabled { DIM } else { "" }
    }

    /// The node type name itself (e.g. `Hash Join`).
    #[inline]
    pub fn node(&self) -> &'static str {
        if self.enabled { BOLD } else { "" }
    }

    /// Severe under-estimate. Red because under-estimates are the
    /// dangerous direction — they cause nested loops over giant inputs.
    #[inline]
    pub fn bad(&self) -> &'static str {
        if self.enabled { RED } else { "" }
    }

    /// Mild trouble (over-estimate). Yellow because it usually only
    /// wastes memory rather than wrecking latency.
    #[inline]
    pub fn warn(&self) -> &'static str {
        if self.enabled { YELLOW } else { "" }
    }

    /// Used for the "Actual" annotations that came from EXPLAIN ANALYZE.
    #[inline]
    pub fn good(&self) -> &'static str {
        if self.enabled { GREEN } else { "" }
    }

    /// Used for cost/row figures.
    #[inline]
    pub fn metric(&self) -> &'static str {
        if self.enabled { CYAN } else { "" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_palette_emits_only_empty_strings() {
        let p = Palette::new(false);
        for s in [
            p.reset(), p.dim(), p.node(), p.bad(), p.warn(), p.good(), p.metric(),
        ] {
            assert_eq!(s, "");
        }
    }

    #[test]
    fn enabled_palette_emits_escape_codes() {
        let p = Palette::new(true);
        assert!(p.reset().starts_with("\x1b["));
        assert!(p.bad().starts_with("\x1b["));
        assert!(p.warn().starts_with("\x1b["));
        assert_ne!(p.bad(), p.warn());
    }

    #[test]
    fn force_no_color_overrides_tty() {
        // We can't easily mock IsTerminal but we can test the explicit path.
        assert!(!should_use_color(true));
    }
}
