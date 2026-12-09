//! The one rule all searches compare text by, unless case-sensitive: commit search, find in a file, find across files.
//!
//! Folding makes these equal:
//! - letters stored composed or decomposed (Hangul or accented letters written on macOS often come decomposed),
//! - upper and lower case, fully (`ß` = `ss`, `Σ`/`ς` = `σ`),
//! - letters with and without accents (`é` = `e`, `ö` = `o`) — the marks of the Combining Diacritical Marks block
//!   only, so kana voicing marks (`が` ≠ `か`) and Hangul stay distinct,
//! - full-width and half-width forms and compatibility characters (`Ａ` = `A`, `ｶﾞ` = `ガ`, `ﬁ` = `fi`).
//!
//! A match covers whole characters of the original text: text is folded in clusters (a character and the marks —
//! general category M, the same test as `src/fold.ts` — or conjoining jamo that follow it), and a match has to start and end on a cluster's edge.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Whether `c` belongs with the character before it.
fn continues(c: char) -> bool {
    matches!(c, '\u{1160}'..='\u{11FF}' | '\u{D7B0}'..='\u{D7FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}' | '\u{200D}')
        || c.nfkd().next().is_some_and(is_combining_mark)
}

/// Splits text into clusters, as byte ranges.
fn clusters(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (start, _) = chars.next()?;
        while chars.next_if(|&(_, c)| continues(c)).is_some() {}
        Some((start, chars.peek().map_or(text.len(), |&(i, _)| i)))
    })
}

fn fold_cluster(cluster: &str, out: &mut String) {
    if cluster.is_ascii() {
        out.extend(cluster.chars().map(|c| c.to_ascii_lowercase()));
        return;
    }
    let bare: String = cluster.nfkd().collect::<String>().to_lowercase().chars().filter(|c| !matches!(c, '\u{0300}'..='\u{036F}')).collect();
    for c in bare.nfc() {
        match c {
            'ß' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'ſ' => out.push('s'),
            _ => out.push(c),
        }
    }
}

/// `text` folded.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (start, end) in clusters(text) {
        fold_cluster(&text[start..end], &mut out);
    }
    out
}

/// A search term, prepared once and matched against many lines.
pub struct Needle {
    case_sensitive: bool,
    query: String,
    folded: Vec<char>,
}

impl Needle {
    pub fn new(query: &str, case_sensitive: bool) -> Self {
        let folded = if case_sensitive { Vec::new() } else { fold(query).chars().collect() };
        Self { case_sensitive, query: query.to_owned(), folded }
    }

    pub fn is_empty(&self) -> bool {
        if self.case_sensitive { self.query.is_empty() } else { self.folded.is_empty() }
    }

    pub fn is_match(&self, text: &str) -> bool {
        if self.is_empty() {
            return false;
        }
        if self.case_sensitive {
            return text.contains(self.query.as_str());
        }
        // `find` keeps a cluster index per character — many times the line's size. Most lines don't match at all, and
        // the folded text (about the line's size) is enough to tell; only a possible match is checked in full.
        if !text.is_ascii() {
            let needle: String = self.folded.iter().collect();
            if !fold(text).contains(&needle) {
                return false;
            }
        }
        !self.find(text).is_empty()
    }

    /// Where it occurs in `text`, as byte ranges. Matches don't overlap — what is replaced must be what was found.
    pub fn find(&self, text: &str) -> Vec<(usize, usize)> {
        if self.is_empty() {
            return Vec::new();
        }
        if self.case_sensitive {
            return text.match_indices(self.query.as_str()).map(|(i, m)| (i, i + m.len())).collect();
        }
        if text.is_ascii() {
            return self.find_ascii(text);
        }
        // Folded characters, each with the cluster it came from; `edge` marks the first character of a cluster.
        let mut chars: Vec<char> = Vec::with_capacity(text.len());
        let mut owner: Vec<usize> = Vec::with_capacity(text.len());
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut buf = String::new();
        for (start, end) in clusters(text) {
            buf.clear();
            fold_cluster(&text[start..end], &mut buf);
            chars.extend(buf.chars());
            owner.extend(std::iter::repeat_n(spans.len(), buf.chars().count()));
            spans.push((start, end));
        }
        let n = self.folded.len();
        let mut out = Vec::new();
        let mut i = 0;
        while i + n <= chars.len() {
            let starts_cluster = i == 0 || owner[i - 1] != owner[i];
            let ends_cluster = i + n == chars.len() || owner[i + n - 1] != owner[i + n];
            if starts_cluster && ends_cluster && chars[i..i + n] == self.folded[..] {
                out.push((spans[owner[i]].0, spans[owner[i + n - 1]].1));
                i += n;
            } else {
                i += 1;
            }
        }
        out
    }

    /// ASCII text folds to itself in lower case, one byte per character.
    fn find_ascii(&self, text: &str) -> Vec<(usize, usize)> {
        let Some(needle) = self.folded.iter().map(|&c| c.is_ascii().then_some(c as u8)).collect::<Option<Vec<u8>>>() else {
            return Vec::new();
        };
        let hay = text.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            if hay[i..i + needle.len()].iter().zip(&needle).all(|(a, b)| a.to_ascii_lowercase() == *b) {
                out.push((i, i + needle.len()));
                i += needle.len();
            } else {
                i += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
        Needle::new(query, false).find(text).into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    #[test]
    fn case_is_folded_fully() {
        assert_eq!(found("Die Straße", "STRASSE"), ["Straße"]);
        assert_eq!(found("STRASSE", "straße"), ["STRASSE"]);
        assert_eq!(found("ΣΟΦΟΣ σοφος", "σοφοσ"), ["ΣΟΦΟΣ", "σοφος"]);
        assert_eq!(found("İstanbul", "istanbul"), ["İstanbul"]);
    }

    #[test]
    fn accents_are_ignored() {
        assert_eq!(found("Un café, une Œuvre", "cafe"), ["café"]);
        assert_eq!(found("cafe", "CAFÉ"), ["cafe"]);
        assert_eq!(found("zwölf Boxkämpfer", "kampfer"), ["kämpfer"]);
        // Decomposed: e + U+0301.
        assert_eq!(found("cafe\u{301} noir", "café"), ["cafe\u{301}"]);
        assert_eq!(found("Ещё раз", "еще"), ["Ещё"]);
        assert_eq!(found("señor", "senor"), ["señor"]);
    }

    #[test]
    fn widths_and_compatibility_forms_are_folded() {
        assert_eq!(found("ＡＢＣ１２３", "abc123"), ["ＡＢＣ１２３"]);
        assert_eq!(found("ｶﾞｲﾄﾞ", "ガイド"), ["ｶﾞｲﾄﾞ"]);
        assert_eq!(found("ﬁle", "file"), ["ﬁle"]);
    }

    #[test]
    fn distinct_letters_stay_distinct() {
        assert!(found("がっこう", "か").is_empty(), "kana voicing marks are not accents");
        assert_eq!(found("がっこう かな", "か"), ["か"]);
        assert!(found("한글", "하").is_empty());
        assert!(found("ｶﾞ", "カ").is_empty(), "a match never splits a character from its mark");
    }

    #[test]
    fn hangul_composed_and_decomposed_match() {
        let decomposed: String = "한글 문서".nfd().collect();
        assert_eq!(found(&decomposed, "한글").len(), 1);
        assert_eq!(found("한글 문서", &"한글".nfd().collect::<String>()), ["한글"]);
    }

    #[test]
    fn case_sensitive_is_exact() {
        let needle = Needle::new("café", true);
        assert_eq!(needle.find("café cafe CAFÉ").len(), 1);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(found("aaaa", "aa").len(), 2);
        assert_eq!(found("ßß", "ss"), ["ß", "ß"]);
    }
}
