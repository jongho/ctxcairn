//! Search text with operators, shared by finding (marking matches) and filtering (keeping only them).
//!
//! - Words separated by spaces must all match. `OR` (or `|`) between two words lets either match, and binds tighter
//!   than the spaces around it: `fix author:hana OR author:min` is `fix` and (`hana` or `min`).
//! - `-word` leaves out what matches. `"two words"` matches the words together, spaces included.
//! - `author:` (`a:`), `title:` / `subject:` (`s:`) and `id:` look in one place only. A plain word looks in the
//!   subject and author, and at the start of the commit id.
//! - `is:merge` is a commit with more than one parent. `after:2026-12-01` is that day or later, `before:2026-12-01`
//!   is before that day, both in the time zone the UI reports.
//!
//! Nothing is ever an error. Whatever doesn't read as an operator — an unknown key, a date that isn't one, a stray
//! `OR` — is searched for as plain text, so `fix:` or `http://` still find what they say.

use ctxcairn_graph::History;

use crate::texts::{Texts, fold};

#[derive(Debug, Clone, PartialEq)]
enum Test {
    /// Subject or author contains it, or the commit id starts with it.
    Text(String),
    Author(String),
    Subject(String),
    Id(String),
    Merge,
    /// At or after this time (Unix seconds).
    After(i64),
    /// Before this time (Unix seconds).
    Before(i64),
}

#[derive(Debug, Clone, PartialEq)]
struct Atom {
    not: bool,
    test: Test,
}

/// A parsed search. Every clause must match; a clause matches when any of its atoms does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    clauses: Vec<Vec<Atom>>,
}

/// One piece of the input: an operator-looking word, a phrase, or `OR`.
#[derive(Debug)]
enum Token {
    /// `OR` or `|`, as typed.
    Or(String),
    /// `raw` is the text as typed, searched for as is when the word isn't a valid operator.
    Word { raw: String, not: bool, key: Option<String>, value: String },
}

impl Query {
    /// `offset` is the UI's time zone, minutes east of UTC, for reading `after:` and `before:` dates.
    pub fn parse(input: &str, offset: i32) -> Self {
        let tokens = tokenize(input);
        let mut clauses: Vec<Vec<Atom>> = Vec::new();
        // An `OR` joins the atom before it to the one after it. Anywhere else it's just the word "or".
        let mut join = false;
        for (k, token) in tokens.iter().enumerate() {
            let atom = match token {
                Token::Or(raw) => {
                    let before = k > 0 && !matches!(tokens[k - 1], Token::Or(_)) && !clauses.is_empty();
                    let after = matches!(tokens.get(k + 1), Some(Token::Word { .. }));
                    if before && after && !join {
                        join = true;
                        continue;
                    }
                    Some(Atom { not: false, test: Test::Text(fold(raw)) })
                }
                Token::Word { raw, not, key, value } => atom(raw, *not, key.as_deref(), value, offset),
            };
            let Some(atom) = atom else { continue };
            if join && let Some(last) = clauses.last_mut() {
                last.push(atom);
            } else {
                clauses.push(vec![atom]);
            }
            join = false;
        }
        Self { clauses }
    }

    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    /// Whether the subject and author index is needed. Ids, merges and dates are known without it.
    pub fn needs_texts(&self) -> bool {
        self.clauses.iter().flatten().any(|a| matches!(a.test, Test::Text(_) | Test::Author(_) | Test::Subject(_)))
    }

    /// Commit `i` of `history`. `texts` must be given when [`Self::needs_texts`].
    pub fn matches(&self, history: &History, texts: Option<&Texts>, i: usize) -> bool {
        self.clauses.iter().all(|clause| clause.iter().any(|a| a.not != test(&a.test, history, texts, i)))
    }
}

fn test(test: &Test, history: &History, texts: Option<&Texts>, i: usize) -> bool {
    let subject = || texts.map_or("", |t| t.subject(i));
    let author = || texts.map_or("", |t| t.author(i));
    match test {
        Test::Text(s) => subject().contains(s.as_str()) || author().contains(s.as_str()) || crate::session::id_starts_with(&history.ids[i], s),
        Test::Author(s) => author().contains(s.as_str()),
        Test::Subject(s) => subject().contains(s.as_str()),
        Test::Id(s) => crate::session::id_starts_with(&history.ids[i], s),
        // Counting parents not read yet too: while history is still loading, a merge's second parent may not be.
        Test::Merge => history.parent_count(i) > 1,
        Test::After(t) => history.time[i] >= *t,
        Test::Before(t) => history.time[i] < *t,
    }
}

/// What a word means, or `None` for a word that leaves nothing to look for (a lone `-`).
fn atom(raw: &str, not: bool, key: Option<&str>, value: &str, offset: i32) -> Option<Atom> {
    let plain = |text: &str| {
        let text = fold(text);
        (!text.is_empty()).then_some(Atom { not: false, test: Test::Text(text) })
    };
    let Some(key) = key else {
        let value = fold(value);
        return (!value.is_empty()).then_some(Atom { not, test: Test::Text(value) });
    };
    let folded = fold(value);
    let test = match key.to_ascii_lowercase().as_str() {
        _ if folded.is_empty() => None,
        "author" | "a" => Some(Test::Author(folded)),
        "title" | "subject" | "s" => Some(Test::Subject(folded)),
        "id" if folded.bytes().all(|b| b.is_ascii_hexdigit()) => Some(Test::Id(folded)),
        "is" if folded == "merge" => Some(Test::Merge),
        "after" => day_start(&folded, offset).map(Test::After),
        "before" => day_start(&folded, offset).map(Test::Before),
        _ => None,
    };
    match test {
        Some(test) => Some(Atom { not, test }),
        // Not an operator after all: look for the word as typed, a leading `-` included.
        None => plain(raw),
    }
}

/// `2026-12-01` (or `2026-12`, `2026`) as the Unix time its first moment starts, in the given time zone.
fn day_start(text: &str, offset: i32) -> Option<i64> {
    let mut parts = text.split('-');
    let year: i64 = parts.next()?.parse().ok().filter(|y| (1970..=9999).contains(y))?;
    let month: u32 = parts.next().map_or(Some(1), |m| m.parse().ok().filter(|m| (1..=12).contains(m)))?;
    let day: u32 = parts.next().map_or(Some(1), |d| d.parse().ok().filter(|d| (1..=days_in(year, month)).contains(d)))?;
    if parts.next().is_some() {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 - i64::from(offset) * 60)
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut k = 0;
    while k < chars.len() {
        if chars[k].is_whitespace() {
            k += 1;
            continue;
        }
        let start = k;
        if chars[k] == '|' {
            tokens.push(Token::Or("|".into()));
            k += 1;
            continue;
        }
        let not = chars[k] == '-' && k + 1 < chars.len() && !chars[k + 1].is_whitespace();
        if not {
            k += 1;
        }
        // A phrase in quotes. One never closed runs to the end.
        if chars[k] == '"' {
            let (value, end) = quoted(&chars, k);
            k = end;
            tokens.push(Token::Word { raw: chars[start..k].iter().collect(), not, key: None, value });
            continue;
        }
        let word_start = k;
        while k < chars.len() && !chars[k].is_whitespace() && chars[k] != '"' && chars[k] != ':' && chars[k] != '|' {
            k += 1;
        }
        let mut key = None;
        let value;
        if k < chars.len() && chars[k] == ':' && k > word_start && chars[word_start..k].iter().all(|c| c.is_ascii_alphabetic()) {
            key = Some(chars[word_start..k].iter().collect::<String>());
            k += 1;
            if k < chars.len() && chars[k] == '"' {
                let (v, end) = quoted(&chars, k);
                value = v;
                k = end;
            } else {
                let value_start = k;
                // `|` ends the value as it ends a plain word: `author:hana|author:min` is two alternatives.
                while k < chars.len() && !chars[k].is_whitespace() && chars[k] != '|' {
                    k += 1;
                }
                value = chars[value_start..k].iter().collect();
            }
        } else {
            // Not a key: the word runs to the next space, colons and quotes included.
            while k < chars.len() && !chars[k].is_whitespace() && chars[k] != '|' {
                k += 1;
            }
            value = chars[word_start..k].iter().collect();
        }
        let raw: String = chars[start..k].iter().collect();
        if key.is_none() && !not && raw == "OR" {
            tokens.push(Token::Or(raw));
        } else {
            tokens.push(Token::Word { raw, not, key, value });
        }
    }
    tokens
}

/// The text inside quotes starting at `chars[at]`, and where reading stops.
fn quoted(chars: &[char], at: usize) -> (String, usize) {
    let mut k = at + 1;
    while k < chars.len() && chars[k] != '"' {
        k += 1;
    }
    let value = chars[at + 1..k].iter().collect();
    (value, (k + 1).min(chars.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Atom {
        Atom { not: false, test: Test::Text(s.into()) }
    }

    #[test]
    fn words_must_all_match_and_or_joins_neighbours() {
        let q = Query::parse("fix a:Hana OR a:min", 0);
        assert_eq!(
            q.clauses,
            vec![
                vec![text("fix")],
                vec![Atom { not: false, test: Test::Author("hana".into()) }, Atom { not: false, test: Test::Author("min".into()) }],
            ]
        );
        assert_eq!(Query::parse("a | b c", 0).clauses, vec![vec![text("a"), text("b")], vec![text("c")]]);
    }

    #[test]
    fn phrases_and_left_out_words() {
        let q = Query::parse(r#""Merge pull" -is:merge author:"Hana Kim""#, 0);
        assert_eq!(
            q.clauses,
            vec![
                vec![text("merge pull")],
                vec![Atom { not: true, test: Test::Merge }],
                vec![Atom { not: false, test: Test::Author("hana kim".into()) }],
            ]
        );
        // A quote never closed runs to the end.
        assert_eq!(Query::parse(r#"s:"half open"#, 0).clauses, vec![vec![Atom { not: false, test: Test::Subject("half open".into()) }]]);
    }

    #[test]
    fn what_is_not_an_operator_is_plain_text() {
        assert_eq!(Query::parse("fix: crash", 0).clauses, vec![vec![text("fix:")], vec![text("crash")]]);
        assert_eq!(Query::parse("http://example.test", 0).clauses, vec![vec![text("http://example.test")]]);
        assert_eq!(Query::parse("is:open", 0).clauses, vec![vec![text("is:open")]]);
        assert_eq!(Query::parse("after:yesterday", 0).clauses, vec![vec![text("after:yesterday")]]);
        assert_eq!(Query::parse("id:xyz", 0).clauses, vec![vec![text("id:xyz")]]);
        assert_eq!(Query::parse("a:", 0).clauses, vec![vec![text("a:")]]);
        // `OR` with nothing on one side, and a lone dash.
        assert_eq!(Query::parse("OR fix", 0).clauses, vec![vec![text("or")], vec![text("fix")]]);
        assert_eq!(Query::parse("fix OR", 0).clauses, vec![vec![text("fix")], vec![text("or")]]);
        assert_eq!(Query::parse("a - b", 0).clauses, vec![vec![text("a")], vec![text("-")], vec![text("b")]]);
        // Lowercase "or" is a word.
        assert_eq!(Query::parse("this or that", 0).clauses.len(), 3);
    }

    #[test]
    fn hangul_is_matched_however_it_was_composed() {
        let decomposed: String = unicode_normalization::UnicodeNormalization::nfd("작성자:한글").collect();
        assert_eq!(Query::parse(&decomposed, 0).clauses, vec![vec![text(&fold("작성자:한글"))]]);
        let decomposed: String = unicode_normalization::UnicodeNormalization::nfd("한글").collect();
        assert_eq!(Query::parse(&format!("a:{decomposed}"), 0).clauses, vec![vec![Atom { not: false, test: Test::Author("한글".into()) }]]);
    }

    #[test]
    fn dates_start_at_midnight_in_the_given_zone() {
        assert_eq!(day_start("1970-01-01", 0), Some(0));
        assert_eq!(day_start("2026-12-08", 0), Some(1_796_688_000));
        // Seoul is 9 hours ahead, so its midnight comes 9 hours earlier.
        assert_eq!(day_start("2026-12-08", 540), Some(1_796_688_000 - 9 * 3600));
        assert_eq!(day_start("2026-12", 0), day_start("2026-12-01", 0));
        assert_eq!(day_start("2024-02-29", 0), Some(1_709_164_800));
        assert_eq!(day_start("2026-02-29", 0), None);
        assert_eq!(day_start("2026-13-01", 0), None);
        assert_eq!(day_start("2026-12-08-01", 0), None);
        assert_eq!(Query::parse("after:2026-12-08 before:2026-12-09", 0).clauses.len(), 2);
    }
}
