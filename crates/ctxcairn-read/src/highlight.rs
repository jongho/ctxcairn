//! Syntax highlighting. Shared by the file viewer and the diff viewer.
//!
//! Parsing carries state line by line from the top. Viewing the middle of a file would mean
//! parsing everything before it, so the state is saved every so many lines (`checkpoints`) and
//! parsing resumes from there. The goal is to compute only the visible range.
//!
//! The result is a **kind** (comment, string, keyword, …), not a color. Colors come from the UI theme.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::text::LineIndex;

/// Text larger than this is not highlighted; parsing could not keep up with scrolling.
pub const MAX_TEXT_BYTES: usize = 5 * 1024 * 1024;
/// Lines longer than this are skipped (minified JS and the like). The regexes are sensitive to line length.
pub const MAX_LINE_BYTES: usize = 5000;
const STEP: usize = 200;

/// Token kinds. Paired with the UI's `tok-<number>` classes.
pub mod kind {
    pub const PLAIN: u32 = 0;
    pub const COMMENT: u32 = 1;
    pub const STRING: u32 = 2;
    pub const NUMBER: u32 = 3;
    pub const KEYWORD: u32 = 4;
    pub const TYPE: u32 = 5;
    pub const FUNCTION: u32 = 6;
    pub const CONSTANT: u32 = 7;
    pub const PARAMETER: u32 = 8;
    pub const TAG: u32 = 9;
    pub const ATTRIBUTE: u32 = 10;
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Unpacking the syntax set takes tens of ms on first use, so it is preloaded at app start.
pub fn warm_up() {
    syntaxes();
}

pub struct Highlighter {
    syntax: &'static SyntaxReference,
    /// `checkpoints[k]` is the state just before parsing line `k * STEP`.
    checkpoints: Vec<(ParseState, ScopeStack)>,
    kinds: HashMap<Scope, u32>,
}

impl Highlighter {
    /// Finds the syntax by extension, then file name, then first line (`#!/bin/sh`). None for unknown formats.
    pub fn for_path(path: &str, first_line: &str) -> Option<Self> {
        let set = syntaxes();
        let name = path.rsplit('/').next().unwrap_or(path);
        let extension = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
        // Formats missing from the default syntax set are mapped to the closest syntax.
        let alias = match extension.as_str() {
            "ts" | "tsx" | "mts" | "cts" | "jsx" | "mjs" | "cjs" => "js",
            "jsonc" | "json5" => "json",
            "yml" => "yaml",
            "hpp" | "hh" | "cc" | "cxx" => "cpp",
            "zsh" | "bash" => "sh",
            other => other,
        };
        let syntax = set
            .find_syntax_by_extension(alias)
            .or_else(|| set.find_syntax_by_extension(name))
            .or_else(|| set.find_syntax_by_first_line(first_line))?;
        Some(Self { syntax, checkpoints: vec![(ParseState::new(syntax), ScopeStack::new())], kinds: HashMap::new() })
    }

    pub fn language(&self) -> &str {
        &self.syntax.name
    }

    /// Tokens for the lines in `range`. Each line is `[length, kind, length, kind, …]`, with lengths in UTF-16 units
    /// (to match UI string indices). Line endings are not counted.
    pub fn tokens(&mut self, text: &str, index: &LineIndex, range: Range<usize>) -> Vec<Vec<u32>> {
        let end = range.end.min(index.len());
        let start = range.start.min(end);
        let set = syntaxes();

        // Resume from the nearest earlier checkpoint. If there is none, build forward from the last one saved.
        let from = (start / STEP).min(self.checkpoints.len() - 1);
        let (mut state, mut stack) = self.checkpoints[from].clone();
        let mut out = Vec::with_capacity(end - start);
        for i in from * STEP..end {
            if i > 0 && i % STEP == 0 && i / STEP == self.checkpoints.len() {
                self.checkpoints.push((state.clone(), stack.clone()));
            }
            let raw = index.raw_line(text, i);
            let visible = index.line(text, i).len();
            let mut tokens: Vec<u32> = Vec::new();
            if raw.len() <= MAX_LINE_BYTES
                && let Ok(ops) = state.parse_line(raw, set)
            {
                let mut last = 0;
                for (offset, op) in ops {
                    if i >= start {
                        push(&mut tokens, &raw[last.min(visible)..offset.min(visible)], self.kind(&stack));
                    }
                    last = offset;
                    let _ = stack.apply(&op);
                }
                if i >= start {
                    push(&mut tokens, &raw[last.min(visible)..visible], self.kind(&stack));
                }
            }
            if i >= start {
                out.push(tokens);
            }
        }
        out
    }

    /// Looks at the scope stack from the innermost scope out and picks the first meaningful kind.
    fn kind(&mut self, stack: &ScopeStack) -> u32 {
        for scope in stack.as_slice().iter().rev() {
            let k = *self.kinds.entry(*scope).or_insert_with(|| classify(&scope.build_string()));
            if k != u32::MAX {
                return k;
            }
        }
        kind::PLAIN
    }
}

fn push(tokens: &mut Vec<u32>, segment: &str, kind: u32) {
    if segment.is_empty() {
        return;
    }
    let len = segment.encode_utf16().count() as u32;
    match tokens.len() {
        n if n >= 2 && tokens[n - 1] == kind => tokens[n - 2] += len,
        _ => tokens.extend([len, kind]),
    }
}

/// Scope name to kind. `u32::MAX` means "this scope has no meaning, look at the outer scope".
fn classify(scope: &str) -> u32 {
    const RULES: &[(&str, u32)] = &[
        ("comment", kind::COMMENT),
        ("string", kind::STRING),
        ("constant.numeric", kind::NUMBER),
        ("constant", kind::CONSTANT),
        ("keyword", kind::KEYWORD),
        ("storage", kind::KEYWORD),
        ("entity.name.function", kind::FUNCTION),
        ("support.function", kind::FUNCTION),
        ("variable.function", kind::FUNCTION),
        ("entity.name.tag", kind::TAG),
        ("entity.other.attribute-name", kind::ATTRIBUTE),
        ("entity.name", kind::TYPE),
        ("entity.other.inherited-class", kind::TYPE),
        ("support.type", kind::TYPE),
        ("support.class", kind::TYPE),
        ("variable.parameter", kind::PARAMETER),
        ("variable.language", kind::CONSTANT),
    ];
    RULES
        .iter()
        .find(|(prefix, _)| scope == *prefix || scope.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.')))
        .map_or(u32::MAX, |r| r.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_of(path: &str, text: &str, line: usize) -> Vec<(String, u32)> {
        let index = LineIndex::new(text);
        let mut h = Highlighter::for_path(path, index.line(text, 0)).expect("a syntax exists");
        let tokens = &h.tokens(text, &index, line..line + 1)[0];
        let units: Vec<u16> = index.line(text, line).encode_utf16().collect();
        let mut at = 0;
        tokens
            .chunks(2)
            .map(|t| {
                let piece = String::from_utf16_lossy(&units[at..at + t[0] as usize]);
                at += t[0] as usize;
                (piece, t[1])
            })
            .collect()
    }

    #[test]
    fn rust_line_has_keyword_string_and_comment() {
        let got = kinds_of("a.rs", "fn main() { let s = \"한글\"; } // 주석\n", 0);
        let find = |needle: &str| got.iter().find(|(p, _)| p.contains(needle)).map(|(_, k)| *k);
        assert_eq!(find("fn"), Some(kind::KEYWORD));
        assert_eq!(find("한글"), Some(kind::STRING));
        assert_eq!(find("주석"), Some(kind::COMMENT));
        // Lengths are UTF-16 units, so they match the full line length even with Hangul mixed in.
        let total: usize = got.iter().map(|(p, _)| p.encode_utf16().count()).sum();
        assert_eq!(total, "fn main() { let s = \"한글\"; } // 주석".encode_utf16().count());
    }

    #[test]
    fn state_carries_across_lines_and_checkpoints() {
        // A block comment runs over 400 lines. Asking from the middle must still yield a comment.
        let mut text = String::from("/*\n");
        for i in 0..450 {
            text.push_str(&format!("line {i}\n"));
        }
        text.push_str("*/\nint x = 1;\n");
        assert_eq!(kinds_of("a.c", &text, 430), vec![("line 429".to_owned(), kind::COMMENT)]);
        let after = kinds_of("a.c", &text, 452);
        assert!(after.iter().any(|(p, k)| p.contains("int") && *k == kind::KEYWORD), "{after:?}");
    }

    #[test]
    fn unknown_extension_has_no_highlighter() {
        assert!(Highlighter::for_path("data.unknownext", "plain").is_none());
        assert!(Highlighter::for_path("run", "#!/bin/sh").is_some());
    }
}
