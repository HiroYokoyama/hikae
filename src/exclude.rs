//! Exclusion patterns.
//!
//! `*.tmp` and `node_modules` match a name at any depth. A pattern containing
//! `/` is anchored to the mirrored folder (`docs/draft`). A trailing `/` limits
//! the pattern to folders (`build/`). Matching ignores case.
//!
//! Patterns become regular expressions that work on characters rather than bytes,
//! so `?`, `[...]` and letter case also hold for names outside ASCII.

use crate::i18n::tr;
use regex::{escape, RegexSet, RegexSetBuilder};

#[derive(Clone)]
pub struct Excludes {
    any: RegexSet,
    dirs: RegexSet,
    empty: bool,
}

/// Reads a `[...]` class whose `[` is already taken. It never matches `/`.
fn class(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<String> {
    let negated = chars.next_if(|c| matches!(c, '!' | '^')).is_some();
    let mut members = Vec::new();
    loop {
        match chars.next()? {
            ']' if !members.is_empty() => break,
            c => members.push(c),
        }
    }
    let mut out = String::from(if negated { "[[^" } else { "[[" });
    let last = members.len() - 1;
    for (i, c) in members.iter().enumerate() {
        if *c == '-' && i != 0 && i != last {
            out.push('-');
        } else {
            out.push_str(&format!("\\x{{{:X}}}", u32::from(*c)));
        }
    }
    out.push_str("]&&[^/]]");
    Some(out)
}

/// Translates a pattern that covers the whole relative path.
fn to_regex(glob: &str) -> Result<String, &'static str> {
    let mut out = String::from("^");
    let mut rest = glob;
    if glob == "**" {
        return Ok("^.*$".into());
    }
    while let Some(after) = rest.strip_prefix("**/") {
        out.push_str("(?:.*/)?");
        rest = after;
    }
    let (body, tail) = match rest.strip_suffix("/**") {
        Some(body) => (body, "/.*"),
        None => (rest, ""),
    };
    let mut depth = 0usize;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.clone().take(3).eq("**/".chars()) => {
                chars.nth(2);
                out.push_str("/(?:.*/)?");
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => out.push_str(
                &class(&mut chars).ok_or(tr("`[` is not closed", "`[` が閉じていません"))?,
            ),
            '{' => {
                depth += 1;
                out.push_str("(?:");
            }
            '}' if depth > 0 => {
                depth -= 1;
                out.push(')');
            }
            '}' => return Err(tr("`}` has no `{`", "`}` に対応する `{` がありません")),
            ',' if depth > 0 => out.push('|'),
            c => out.push_str(&escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    if depth > 0 {
        return Err(tr("`{` is not closed", "`{` が閉じていません"));
    }
    out.push_str(tail);
    out.push('$');
    Ok(out)
}

fn build(patterns: &[String]) -> Result<RegexSet, regex::Error> {
    RegexSetBuilder::new(patterns)
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
}

impl Excludes {
    pub fn new(patterns: &[String]) -> Result<Self, String> {
        let mut any = Vec::new();
        let mut dirs = Vec::new();
        for raw in patterns {
            let trimmed = raw.trim().replace('\\', "/");
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let body = trimmed.trim_end_matches('/');
            let glob = if body.contains('/') {
                body.trim_start_matches('/').to_string()
            } else {
                format!("**/{body}")
            };
            let invalid = |e: String| {
                crate::trf!(
                    "Invalid exclusion pattern `{raw}`: {e}",
                    "除外パターン `{raw}` が不正です: {e}"
                )
            };
            let regex = to_regex(&glob).map_err(|e| invalid(e.to_owned()))?;
            // Checked one by one, so that an error names the pattern at fault.
            build(std::slice::from_ref(&regex)).map_err(|e| invalid(e.to_string()))?;
            if trimmed.ends_with('/') {
                dirs.push(regex);
            } else {
                any.push(regex);
            }
        }
        let finish = |list: &[String]| {
            build(list)
                .map_err(|e| crate::trf!("Exclusion pattern error: {e}", "除外パターンエラー: {e}"))
        };
        Ok(Self {
            empty: any.is_empty() && dirs.is_empty(),
            any: finish(&any)?,
            dirs: finish(&dirs)?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    /// `rel` uses `/` as its separator.
    pub fn matches(&self, rel: &str, is_dir: bool) -> bool {
        self.any.is_match(rel) || (is_dir && self.dirs.is_match(rel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(pattern: &str, rel: &str) -> bool {
        Excludes::new(&[pattern.to_owned()])
            .unwrap()
            .matches(rel, false)
    }

    #[test]
    fn names_match_at_any_depth_and_paths_are_anchored() {
        assert!(hit("*.tmp", "a.tmp"));
        assert!(hit("*.tmp", "x/y/a.TMP"));
        assert!(!hit("*.tmp", "a.tmp/b"));
        assert!(!hit("*.tmp", "atmp"));
        assert!(hit("docs/draft", "docs/draft"));
        assert!(!hit("docs/draft", "x/docs/draft"));
        assert!(hit(r"\docs\*.txt", "docs/a.txt"));
        assert!(!hit("docs/*.txt", "docs/x/a.txt"));
        assert!(hit("$RECYCLE.BIN", "$recycle.bin"));
        assert!(hit("a+(1).txt", "a+(1).txt"));
    }

    #[test]
    fn double_stars_cross_folders() {
        assert!(hit("**/draft/x", "draft/x"));
        assert!(hit("**/draft/x", "a/b/draft/x"));
        assert!(!hit("**/draft/x", "a/bdraft/x"));
        assert!(hit("a/**/z", "a/z"));
        assert!(hit("a/**/z", "a/b/c/z"));
        assert!(!hit("a/**/z", "ab/z"));
        assert!(hit("a/**", "a/b/c"));
        assert!(!hit("a/**", "a"));
    }

    #[test]
    fn classes_and_alternatives() {
        assert!(hit("[a-c].txt", "b.txt"));
        assert!(!hit("[!a-c].txt", "b.txt"));
        assert!(hit("[!a-c].txt", "x/d.txt"));
        assert!(!hit("a[!b]c/d", "a/c/d"));
        assert!(hit("[]-].x", "-.x"));
        assert!(hit("*.{jpg,p[n]g}", "a.png"));
        assert!(!hit("*.{jpg,png}", "a.gif"));
        for bad in ["[a", "{a", "a}", "[z-a]"] {
            assert!(Excludes::new(&[bad.to_owned()]).is_err(), "{bad}");
        }
    }

    #[test]
    fn characters_outside_ascii_count_as_one() {
        assert!(hit("?.tmp", "あ.tmp"));
        assert!(!hit("?.tmp", "ああ.tmp"));
        assert!(hit("[あい].log", "い.log"));
        assert!(!hit("[あい].log", "う.log"));
        assert!(hit("É.txt", "é.txt"));
        assert!(hit("ＡＢＣ", "ａｂｃ"));
    }
}
