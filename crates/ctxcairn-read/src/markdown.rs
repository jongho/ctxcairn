//! Converts Markdown into HTML to put on screen.
//!
//! Documents in a repository may have been written by someone else. So **HTML inside a document is shown as
//! text, not kept as tags** — except a short list of tags READMEs use for layout (`<img>`, `<picture>`, `<a>`,
//! `<p align>` …), and those are never passed through: each is rebuilt here from the few attributes it is allowed.
//! This leaves no path at all for scripts, event attributes, styles, or iframes to reach the screen.
//! Link and image addresses are not put in a tag's `href` or `src` either — they are written to `data-` attributes and
//! the screen decides what to do on click. So merely opening a document never connects anywhere.

use std::collections::HashMap;

use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, CowStr, Event, HeadingLevel, MetadataBlockKind, Options, Parser, Tag, TagEnd, html};

use crate::highlight::Highlighter;
use crate::text::LineIndex;

/// One heading of the document. Used for the outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// The `id` given to that heading in the body.
    pub id: String,
}

#[derive(Debug, Clone, Default)]
pub struct Rendered {
    pub html: String,
    pub headings: Vec<Heading>,
    /// Documents in the repository this document points to (wiki links and relative links). As written.
    pub links: Vec<String>,
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Kind of address. External ones open in the browser after confirmation on click; internal ones open in the app.
#[derive(PartialEq)]
pub(crate) enum Target {
    /// `http` · `https` · `mailto`
    Outside,
    /// A path in the repository or a spot in the document (`#heading`).
    Inside,
    /// Things like `javascript:`, `data:`, `file:`. Never made into links.
    Refused,
}

pub(crate) fn target(dest: &str) -> Target {
    let lower = dest.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        return Target::Outside;
    }
    // Starting with `letters:` means a scheme. Everything not accepted above is rejected.
    // (Things like `C:\path` are caught here too — paths in a repository are not written that way.)
    let scheme = lower.split(['/', '?', '#']).next().unwrap_or_default();
    if scheme.contains(':') || lower.starts_with("//") {
        return Target::Refused;
    }
    Target::Inside
}

/// Maps a code block's language name to an extension the syntax highlighter knows.
fn extension(lang: &str) -> String {
    let lang = lang.split([',', ' ', '{']).next().unwrap_or_default().trim().to_ascii_lowercase();
    match lang.as_str() {
        "rust" => "rs",
        "python" => "py",
        "javascript" | "node" => "js",
        "typescript" => "ts",
        "bash" | "shell" | "zsh" | "console" => "sh",
        "yaml" => "yml",
        "kotlin" => "kt",
        "ruby" => "rb",
        "markdown" => "md",
        "golang" => "go",
        "c++" => "cpp",
        "csharp" | "c#" => "cs",
        "dockerfile" => "Dockerfile",
        "" => "txt",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn code_block(lang: &str, code: &str) -> String {
    let mut out = format!("<pre class=\"md-code\" data-lang=\"{}\"><code>", escape(lang));
    let index = LineIndex::new(code);
    let first = if index.is_empty() { "" } else { index.line(code, 0) };
    let ext = extension(lang);
    let name = if ext.contains('.') || ext == "Dockerfile" { ext } else { format!("x.{ext}") };
    let tokens = (!lang.is_empty() && code.len() <= 200_000)
        .then(|| Highlighter::for_path(&name, first))
        .flatten()
        .map(|mut h| h.tokens(code, &index, 0..index.len()));
    for i in 0..index.len() {
        let line = index.line(code, i);
        match tokens.as_ref().and_then(|t| t.get(i)) {
            Some(spans) if !spans.is_empty() => {
                // Token lengths are in UTF-16 units. Cut while counting characters.
                let mut chars = line.chars().peekable();
                for pair in spans.chunks(2) {
                    let (mut left, kind) = (pair[0] as usize, pair.get(1).copied().unwrap_or(0));
                    let mut piece = String::new();
                    while left > 0 {
                        let Some(ch) = chars.next() else { break };
                        left = left.saturating_sub(ch.len_utf16());
                        piece.push(ch);
                    }
                    if kind == 0 {
                        out.push_str(&escape(&piece));
                    } else {
                        out.push_str(&format!("<span class=\"tok-{kind}\">{}</span>", escape(&piece)));
                    }
                }
                let rest: String = chars.collect();
                out.push_str(&escape(&rest));
            }
            _ => out.push_str(&escape(line)),
        }
        out.push('\n');
    }
    out.push_str("</code></pre>\n");
    out
}

fn level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Joins text that came as multiple lines or pieces into one line (headings, image descriptions).
fn plain(events: &[Event]) -> String {
    let mut out = String::new();
    for event in events {
        match event {
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => out.push_str(t),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }
    out.trim().to_owned()
}

/// Allowed tags still open, innermost last, each with whether it was opened by inline HTML (inside a paragraph-like block).
///
/// Tags opened by inline HTML are closed when that block ends, so an unmatched `<details>` written in prose cannot swallow
/// the rest of the document. Tags opened by an HTML block stay open across blocks, so the usual
/// `<details>` … Markdown … `</details>` layout keeps working. Anything still open is closed at the end of the document.
#[derive(Default)]
struct HtmlAllow {
    /// Tag name as written, the closing tag this converter emits for it (`<a>` refused as a link closes as `</span>`),
    /// and whether inline HTML opened it.
    open: Vec<(&'static str, &'static str, bool)>,
    /// Inside `<picture>`: the theme variants its `<source>` tags gave, waiting for the fallback `<img>` (and its alt text).
    picture: Option<Vec<(Theme, String)>>,
}

/// Which colour theme an image is for, from `<source media="(prefers-color-scheme: …)">`.
#[derive(Clone, Copy, PartialEq)]
enum Theme {
    Light,
    Dark,
}

impl Theme {
    fn class(self) -> &'static str {
        match self {
            Self::Light => "md-theme-light",
            Self::Dark => "md-theme-dark",
        }
    }
}

/// Cap on nested allowed HTML tags, matching `htmldoc.rs`.
const MAX_OPEN: usize = 256;

impl HtmlAllow {
    fn push(&mut self, name: &'static str, closer: &'static str, inline: bool) {
        if self.open.len() < MAX_OPEN {
            self.open.push((name, closer, inline));
        }
    }

    /// The closing tag to emit when `name` closes something open. Removes the innermost match.
    fn close(&mut self, name: &str) -> Option<&'static str> {
        let i = self.open.iter().rposition(|(n, ..)| *n == name)?;
        Some(self.open.remove(i).1)
    }

    fn in_link(&self) -> bool {
        self.open.iter().any(|(n, ..)| *n == "a")
    }

    fn push_closers(out: &mut Vec<Event<'_>>, closers: impl Iterator<Item = &'static str>) {
        for closer in closers {
            out.push(Event::Html(CowStr::Borrowed(closer)));
        }
    }

    /// Closes, innermost first, the tags inline HTML opened in the block that is ending.
    fn close_inline(&mut self, out: &mut Vec<Event<'_>>) {
        if self.open.iter().any(|(.., inline)| *inline) {
            Self::push_closers(out, self.open.iter().rev().filter(|(.., inline)| *inline).map(|(_, c, _)| *c));
            self.open.retain(|(.., inline)| !inline);
        }
    }

    fn close_remaining(&mut self, out: &mut Vec<Event<'_>>) {
        self.flush_picture(None, out);
        Self::push_closers(out, self.open.drain(..).rev().map(|(_, c, _)| c));
    }

    /// Ends a `<picture>`: one image per theme variant, and the fallback `<img>` for any theme no `<source>` covered.
    /// The screen shows the ones matching its current theme (see `.md-theme-*` in the styles).
    fn flush_picture(&mut self, fallback: Option<(&str, &str, Option<&str>)>, out: &mut Vec<Event<'_>>) {
        let Some(sources) = self.picture.take() else {
            if let Some((src, alt, width)) = fallback {
                out.push(Event::Html(CowStr::from(image_html(src, alt, width, None, self.in_link()))));
            }
            return;
        };
        let alt = fallback.map_or("", |(_, alt, _)| alt);
        let width = fallback.and_then(|(.., width)| width);
        for theme in [Theme::Light, Theme::Dark] {
            if let Some((_, src)) = sources.iter().find(|(t, _)| *t == theme) {
                out.push(Event::Html(CowStr::from(image_html(src, alt, width, Some(theme), self.in_link()))));
            }
        }
        if let Some((src, ..)) = fallback {
            let light = sources.iter().any(|(t, _)| *t == Theme::Light);
            let dark = sources.iter().any(|(t, _)| *t == Theme::Dark);
            let only = match (light, dark) {
                (true, true) => return,
                (false, true) => Some(Theme::Light),
                (true, false) => Some(Theme::Dark),
                (false, false) => None,
            };
            out.push(Event::Html(CowStr::from(image_html(src, alt, width, only, self.in_link()))));
        }
    }
}

/// Reads one tag's inside (`img src="a.png" alt=x`): its lowercased name and attributes. `None` for anything that
/// doesn't read as a tag. Values are kept as written; whatever is used from them is escaped where it is emitted.
fn parse_tag(inner: &str) -> Option<(String, Vec<(String, String)>)> {
    let inner = inner.trim().trim_end_matches('/').trim_end();
    let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
    let name = inner[..name_end].to_ascii_lowercase();
    if name.is_empty() || !name.trim_start_matches('/').chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let mut attributes = Vec::new();
    let mut rest = inner[name_end..].trim_start();
    while !rest.is_empty() {
        let key_end = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (text, left) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let end = body.find(quote)?;
                    (&body[..end], &body[end + 1..])
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = decode_entities(text);
            rest = left.trim_start();
        }
        if key.is_empty() {
            return None;
        }
        attributes.push((key, value));
    }
    Some((name, attributes))
}

/// The few named character references attribute values in READMEs use, and numeric ones (`&#106;`, `&#x6A;`), so a
/// link is judged by what the browser would read (`&#106;avascript:` is `javascript:`). Anything else is left as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // Only the next few bytes are looked at: a long run of `&` without `;` must not be scanned to its end each time.
        let end = rest.as_bytes()[1..rest.len().min(13)].iter().position(|&b| b == b';').map(|i| i + 1);
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "quot" => Some('"'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "apos" => Some('\''),
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok()?,
                        None if number.bytes().all(|b| b.is_ascii_digit()) => number.parse().ok()?,
                        _ => return None,
                    };
                    char::from_u32(code)
                }
            }?;
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attribute<'t>(attributes: &'t [(String, String)], key: &str) -> Option<&'t str> {
    attributes.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// A size such as `420` or `50%`. Nothing else is accepted, so no other text reaches the attribute.
fn size(value: Option<&str>) -> Option<&str> {
    let value = value?.trim();
    let digits = value.strip_suffix('%').unwrap_or(value);
    (!digits.is_empty() && digits.len() <= 5 && digits.chars().all(|c| c.is_ascii_digit())).then_some(value)
}

/// An image, written the same way whether the document used Markdown or `<img>`. A repository image becomes an
/// `<img>` the screen fills in from the core; an internet image is never loaded, only named.
fn image_html(dest: &str, label: &str, width: Option<&str>, theme: Option<Theme>, in_link: bool) -> String {
    let theme = theme.map_or(String::new(), |t| format!(" {}", t.class()));
    match target(dest) {
        Target::Inside => {
            let width = width.map_or(String::new(), |w| format!(" width=\"{w}\""));
            format!("<img class=\"md-image{theme}\" data-path=\"{}\" alt=\"{}\"{width}>", escape(dest), escape(label))
        }
        Target::Outside if in_link => {
            format!("<span class=\"md-remote-image{theme}\">{} ({})</span>", escape(label), escape(dest))
        }
        Target::Outside => format!(
            "<a class=\"md-link out md-remote-image{theme}\" data-href=\"{}\">{} ({})</a>",
            escape(dest),
            escape(label),
            escape(dest)
        ),
        Target::Refused => escape(label),
    }
}

/// Allows only known-safe, attribute-free formatting tags (`<br>`, `<kbd>`, `<sub>`, `<sup>`, `<details>`, `<summary>`),
/// plus the layout tags READMEs use, rebuilt from their allowed attributes (see [`emit_layout_tag`]). Everything else —
/// including any formatting tag carrying attributes like `onclick` or `ontoggle` — is kept as escaped text.
/// `inline` says the chunk is inline HTML inside a paragraph-like block rather than an HTML block.
fn emit_html_chunk<'a>(chunk: &str, out: &mut Vec<Event<'a>>, links: &mut Vec<String>, allow: &mut HtmlAllow, inline: bool) {
    let mut rest = chunk;
    while let Some(lt) = rest.find('<') {
        if lt > 0 {
            out.push(Event::Text(CowStr::from(rest[..lt].to_owned())));
        }
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            out.push(Event::Text(CowStr::from(rest[lt..].to_owned())));
            return;
        };
        let inner = &after[..gt];
        if inner.contains('<') {
            out.push(Event::Text(CowStr::Borrowed("<")));
            rest = after;
            continue;
        }
        if emit_layout_tag(inner, out, links, allow, inline) {
            rest = &after[gt + 1..];
            continue;
        }
        let tag = inner.trim().to_ascii_lowercase();
        let opening = match tag.as_str() {
            "kbd" => Some(("kbd", "<kbd>")),
            "sub" => Some(("sub", "<sub>")),
            "sup" => Some(("sup", "<sup>")),
            "details" => Some(("details", "<details>")),
            "details open" | "details open=\"\"" | "details open=\"open\"" => Some(("details", "<details open>")),
            "summary" => Some(("summary", "<summary>")),
            _ => None,
        };
        let allowed = if let Some((name, html)) = opening {
            allow.push(name, CLOSERS.iter().find(|(n, _)| *n == name).map_or("", |(_, c)| c), inline);
            Some(html)
        } else {
            match tag.as_str() {
                "br" | "br/" | "br /" => Some("<br>"),
                closing => closing
                    .strip_prefix('/')
                    .filter(|name| ["kbd", "sub", "sup", "details", "summary"].contains(name))
                    .and_then(|name| allow.close(name)),
            }
        };
        match allowed {
            Some(safe) => out.push(Event::Html(CowStr::Borrowed(safe))),
            None => out.push(Event::Text(CowStr::from(rest[lt..lt + 1 + gt + 1].to_owned()))),
        }
        rest = &after[gt + 1..];
    }
    if !rest.is_empty() {
        out.push(Event::Text(CowStr::from(rest.to_owned())));
    }
}

const CLOSERS: [(&str, &str); 5] =
    [("kbd", "</kbd>"), ("sub", "</sub>"), ("sup", "</sup>"), ("details", "</details>"), ("summary", "</summary>")];

/// The layout tags READMEs use, rebuilt rather than passed through. Returns whether the tag was one of them.
///
/// - `<img src alt width>` → an image as Markdown's `![alt](src)` makes, with a numeric width kept
/// - `<picture>` with `<source media="(prefers-color-scheme: dark|light)" srcset>` → one image per theme; the screen
///   shows the one for its theme. Other `<source>` conditions (screen widths …) are left to the fallback `<img>`
/// - `<a href>` → a link as Markdown's `[text](href)` makes, opened on click by the screen, never by the page
/// - `<p align>` / `<div align>` / `<p>` / `<div>` in an HTML block → a block, aligned by a class. Written inside a
///   paragraph they stay text: a block can't sit in a paragraph
fn emit_layout_tag(inner: &str, out: &mut Vec<Event<'_>>, links: &mut Vec<String>, allow: &mut HtmlAllow, inline: bool) -> bool {
    let Some((name, attributes)) = parse_tag(inner) else { return false };
    let raw = |text: String| Event::Html(CowStr::from(text));
    match name.as_str() {
        "img" => {
            let Some(src) = attribute(&attributes, "src") else { return false };
            let alt = attribute(&attributes, "alt").unwrap_or_default();
            let width = size(attribute(&attributes, "width"));
            if allow.picture.is_some() {
                allow.flush_picture(Some((src, alt, width)), out);
            } else {
                out.push(raw(image_html(src, alt, width, None, allow.in_link())));
            }
        }
        "picture" => allow.picture = Some(Vec::new()),
        "/picture" => allow.flush_picture(None, out),
        "source" => {
            let media = attribute(&attributes, "media").unwrap_or_default().to_ascii_lowercase().replace(' ', "");
            let theme = if media.contains("prefers-color-scheme:dark") {
                Theme::Dark
            } else if media.contains("prefers-color-scheme:light") {
                Theme::Light
            } else {
                return true;
            };
            // `srcset` lists candidates as `url [size], …`. The first URL stands for the set.
            let src = attribute(&attributes, "srcset").and_then(|set| set.split(',').next()).and_then(|c| c.split_whitespace().next());
            if let (Some(sources), Some(src)) = (allow.picture.as_mut(), src) {
                sources.push((theme, src.to_owned()));
            }
        }
        "a" => {
            // Links don't nest. A second `<a>` inside one stays text.
            if allow.in_link() {
                return false;
            }
            let Some(href) = attribute(&attributes, "href") else { return false };
            let title = attribute(&attributes, "title").map_or(String::new(), |t| format!(" title=\"{}\"", escape(t)));
            let (opening, closer) = match target(href) {
                Target::Outside => (format!("<a class=\"md-link out\" data-href=\"{}\"{title}>", escape(href)), "</a>"),
                Target::Inside => {
                    if !href.starts_with('#') {
                        links.push(href.to_owned());
                    }
                    (format!("<a class=\"md-link in\" data-path=\"{}\"{title}>", escape(href)), "</a>")
                }
                Target::Refused => ("<span class=\"md-link refused\">".to_owned(), "</span>"),
            };
            allow.push("a", closer, inline);
            out.push(raw(opening));
        }
        "p" | "div" if !inline => {
            let block: &'static str = if name == "p" { "p" } else { "div" };
            let align = attribute(&attributes, "align").map(str::to_ascii_lowercase);
            let class = match align.as_deref() {
                Some(side @ ("left" | "center" | "right")) => format!(" class=\"md-align-{side}\""),
                _ => String::new(),
            };
            allow.push(block, if block == "p" { "</p>" } else { "</div>" }, inline);
            out.push(raw(format!("<{block}{class}>")));
        }
        "/a" | "/p" | "/div" => match allow.close(&name[1..]) {
            Some(closer) => out.push(Event::Html(CowStr::Borrowed(closer))),
            None => return false,
        },
        _ => return false,
    }
    true
}

fn trim_autolink_tail(s: &str) -> &str {
    let mut end = s.len();
    // Counted once and kept up to date as `)` are dropped: recounting for each one would be quadratic in a run of them.
    let opens = s.bytes().filter(|&b| b == b'(').count();
    let mut closes = s.bytes().filter(|&b| b == b')').count();
    loop {
        let cur = &s[..end];
        let Some(last) = cur.chars().next_back() else { break };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"') {
            end -= last.len_utf8();
        } else if last == ')' && closes > opens {
            end -= 1;
            closes -= 1;
        } else {
            break;
        }
    }
    &s[..end]
}

fn valid_domain(host: &str) -> bool {
    let mut labels = host.split('.');
    let Some(first) = labels.next() else { return false };
    let mut count = 1;
    let valid_label = |l: &str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !valid_label(first) {
        return false;
    }
    let mut last = first;
    for label in labels {
        if !valid_label(label) {
            return false;
        }
        last = label;
        count += 1;
    }
    count >= 2 && last.bytes().any(|b| b.is_ascii_alphabetic())
}

fn match_autolink(s: &str) -> Option<(usize, String, usize)> {
    let scan_end = |slice: &str| slice.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(slice.len());
    if s.starts_with("https://") || s.starts_with("http://") {
        let raw = trim_autolink_tail(&s[..scan_end(s)]);
        let scheme_len = if raw.starts_with("https://") { 8 } else { 7 };
        let after = &raw[scheme_len..];
        let host = after.split(['/', '?', '#']).next().unwrap_or_default();
        if valid_domain(host) {
            return Some((raw.len(), raw.to_owned(), raw.len()));
        }
        return None;
    }
    if s.starts_with("www.") {
        let raw = trim_autolink_tail(&s[..scan_end(s)]);
        let host = raw.split(['/', '?', '#']).next().unwrap_or_default();
        if valid_domain(host) {
            return Some((raw.len(), format!("https://{raw}"), raw.len()));
        }
        return None;
    }
    let bytes = s.as_bytes();
    let mut local_end = 0;
    while local_end < bytes.len() && (bytes[local_end].is_ascii_alphanumeric() || matches!(bytes[local_end], b'.' | b'+' | b'-' | b'_')) {
        local_end += 1;
    }
    if local_end == 0 {
        return None;
    }
    if bytes.get(local_end) != Some(&b'@') {
        return Some((0, String::new(), local_end));
    }
    let rest = &s[local_end + 1..];
    let domain_end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')).unwrap_or(rest.len());
    let domain = rest[..domain_end].trim_end_matches('.');
    if valid_domain(domain) {
        let total = local_end + 1 + domain.len();
        let email = &s[..total];
        return Some((total, format!("mailto:{email}"), total));
    }
    Some((0, String::new(), local_end + 1))
}

fn emit_text_with_autolinks<'a>(text: CowStr<'a>, out: &mut Vec<Event<'a>>, in_link: bool) {
    if in_link || (!text.contains("http://") && !text.contains("https://") && !text.contains("www.") && !text.contains('@')) {
        out.push(Event::Text(text));
        return;
    }
    let s = text.as_ref();
    let mut cursor = 0;
    let mut i = 0;
    while i < s.len() {
        let at_boundary = i == 0
            || s[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '*' | '_' | '~'));
        if at_boundary && let Some((len, href, advance)) = match_autolink(&s[i..]) {
            if len > 0 {
                if i > cursor {
                    out.push(Event::Text(CowStr::from(s[cursor..i].to_owned())));
                }
                let shown = &s[i..i + len];
                out.push(Event::Html(CowStr::from(format!(
                    "<a class=\"md-link out\" data-href=\"{}\">{}</a>",
                    escape(&href),
                    escape(shown)
                ))));
                i += len;
                cursor = i;
                continue;
            }
            i += advance;
            continue;
        }
        i += s[i..].chars().next().map_or(1, char::len_utf8);
    }
    if cursor == 0 {
        out.push(Event::Text(text));
    } else if cursor < s.len() {
        out.push(Event::Text(CowStr::from(s[cursor..].to_owned())));
    }
}

fn alert_meta(kind: BlockQuoteKind) -> (&'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("note", "Note"),
        BlockQuoteKind::Tip => ("tip", "Tip"),
        BlockQuoteKind::Important => ("important", "Important"),
        BlockQuoteKind::Warning => ("warning", "Warning"),
        BlockQuoteKind::Caution => ("caution", "Caution"),
    }
}

fn emit_inline_event<'a>(
    event: Event<'a>,
    iter: &mut dyn Iterator<Item = Event<'a>>,
    out: &mut Vec<Event<'a>>,
    links: &mut Vec<String>,
    footnotes: &mut HashMap<String, usize>,
    allow: &mut HtmlAllow,
    in_link: bool,
) {
    match event {
        Event::Html(text) => emit_html_chunk(&text, out, links, allow, false),
        Event::InlineHtml(text) => emit_html_chunk(&text, out, links, allow, true),
        Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
        Event::Text(text) => emit_text_with_autolinks(text, out, in_link),
        Event::FootnoteReference(name) => {
            let next = footnotes.len() + 1;
            let num = *footnotes.entry(name.to_string()).or_insert(next);
            let id = escape(&name);
            if in_link {
                out.push(Event::Html(CowStr::from(format!("<sup class=\"footnote-reference\">[{num}]</sup>"))));
            } else {
                out.push(Event::Html(CowStr::from(format!(
                    "<sup class=\"footnote-reference\"><a class=\"md-link in\" data-path=\"#fn-{id}\">{num}</a></sup>"
                ))));
            }
        }
        Event::Start(Tag::Link { dest_url, title, link_type, .. }) => emit_link(iter, link_type, &dest_url, &title, out, links, footnotes, allow, in_link),
        Event::Start(Tag::Image { dest_url, title, .. }) => emit_image(iter, &dest_url, &title, out, in_link),
        other => out.push(other),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_link<'a>(
    iter: &mut dyn Iterator<Item = Event<'a>>,
    link_type: pulldown_cmark::LinkType,
    dest_url: &str,
    title: &str,
    out: &mut Vec<Event<'a>>,
    links: &mut Vec<String>,
    footnotes: &mut HashMap<String, usize>,
    allow: &mut HtmlAllow,
    in_link: bool,
) {
    let raw = |text: String| Event::Html(CowStr::from(text));
    let kind = target(dest_url);
    if !in_link {
        let title = if title.is_empty() { String::new() } else { format!(" title=\"{}\"", escape(title)) };
        match kind {
            Target::Outside => out.push(raw(format!("<a class=\"md-link out\" data-href=\"{}\"{title}>", escape(dest_url)))),
            Target::Inside => {
                if !dest_url.starts_with('#') {
                    links.push(dest_url.to_owned());
                }
                let wiki = if matches!(link_type, pulldown_cmark::LinkType::WikiLink { .. }) { " data-wiki" } else { "" };
                out.push(raw(format!("<a class=\"md-link in\" data-path=\"{}\"{wiki}{title}>", escape(dest_url))));
            }
            // An unaccepted address is left as plain text, not a link.
            Target::Refused => out.push(raw("<span class=\"md-link refused\">".to_owned())),
        }
    }
    while let Some(e) = iter.next() {
        if matches!(e, Event::End(TagEnd::Link)) {
            break;
        }
        emit_inline_event(e, iter, out, links, footnotes, allow, true);
    }
    if !in_link {
        out.push(raw(if kind == Target::Refused { "</span>" } else { "</a>" }.to_owned()));
    }
}

fn emit_image<'a>(
    iter: &mut dyn Iterator<Item = Event<'a>>,
    dest_url: &str,
    title: &str,
    out: &mut Vec<Event<'a>>,
    in_link: bool,
) {
    let raw = |text: String| Event::Html(CowStr::from(text));
    let mut inner: Vec<Event> = Vec::new();
    for e in iter {
        if matches!(e, Event::End(TagEnd::Image)) {
            break;
        }
        inner.push(e);
    }
    let alt = plain(&inner);
    let label = if alt.is_empty() { title.to_owned() } else { alt };
    out.push(raw(image_html(dest_url, &label, None, None, in_link)));
}

enum FmValue {
    Text(String),
    List(Vec<String>),
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn parse_inline_list(s: &str) -> Option<Vec<String>> {
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    let items: Vec<String> = inner.split(',').map(|p| unquote(p).to_owned()).filter(|p| !p.is_empty()).collect();
    Some(items)
}

fn dedent_lines(lines: &[&str]) -> Vec<String> {
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| if l.trim().is_empty() { String::new() } else { l.get(indent..).unwrap_or(l).to_owned() })
        .collect()
}

/// Parses flat `key: value` / `key = value` frontmatter entries (including inline and block lists and block scalars).
/// Returns `None` if the block contains syntax outside this subset so the caller can fall back to a code block.
fn parse_frontmatter(kind: MetadataBlockKind, text: &str) -> Option<Vec<(String, FmValue)>> {
    let sep = match kind {
        MetadataBlockKind::YamlStyle => ':',
        MetadataBlockKind::PlusesStyle => '=',
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut rows: Vec<(String, FmValue)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let (key, rest) = line.split_once(sep)?;
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        if kind == MetadataBlockKind::YamlStyle && !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return None;
        }
        let val = rest.trim();
        i += 1;
        let mut extra: Vec<&str> = Vec::new();
        while i < lines.len() {
            let next = lines[i];
            if next.trim().is_empty() {
                if lines.get(i + 1).is_some_and(|after| {
                    after.starts_with([' ', '\t']) || (kind == MetadataBlockKind::YamlStyle && val.is_empty() && after.starts_with("- "))
                }) {
                    extra.push("");
                    i += 1;
                    continue;
                }
                break;
            }
            if next.starts_with([' ', '\t']) || (kind == MetadataBlockKind::YamlStyle && val.is_empty() && next.starts_with("- ")) {
                extra.push(next);
                i += 1;
            } else {
                break;
            }
        }
        let value = if val.is_empty() && !extra.is_empty() {
            let non_empty: Vec<&str> = extra.iter().copied().filter(|l| !l.trim().is_empty()).collect();
            if !non_empty.is_empty() && non_empty.iter().all(|l| l.trim_start().starts_with("- ")) {
                let items = non_empty.into_iter().map(|l| unquote(l.trim_start().trim_start_matches("- ")).to_owned()).collect();
                FmValue::List(items)
            } else {
                FmValue::Text(dedent_lines(&extra).join("\n"))
            }
        } else if matches!(val, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
            let dedented = dedent_lines(&extra);
            let joined = if val.starts_with('>') {
                dedented.into_iter().map(|l| if l.is_empty() { "\n".to_owned() } else { l }).collect::<Vec<_>>().join(" ")
            } else {
                dedented.join("\n")
            };
            FmValue::Text(joined.trim().to_owned())
        } else if let Some(items) = parse_inline_list(val) {
            FmValue::List(items)
        } else if extra.is_empty() {
            FmValue::Text(unquote(val).to_owned())
        } else {
            let mut parts = vec![unquote(val).to_owned()];
            parts.extend(extra.into_iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()));
            FmValue::Text(parts.join(" "))
        };
        rows.push((key.to_owned(), value));
    }
    (!rows.is_empty()).then_some(rows)
}

fn frontmatter(kind: MetadataBlockKind, text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if let Some(rows) = parse_frontmatter(kind, text) {
        let mut out = String::from("<div class=\"md-frontmatter\"><dl class=\"md-fm-list\">\n");
        for (key, value) in rows {
            out.push_str("<div class=\"md-fm-row\"><dt class=\"md-fm-key\">");
            out.push_str(&escape(&key));
            match value {
                FmValue::Text(s) => {
                    out.push_str("</dt><dd class=\"md-fm-val\">");
                    out.push_str(&escape(&s));
                }
                FmValue::List(items) => {
                    out.push_str("</dt><dd class=\"md-fm-val md-fm-tags\">");
                    for item in items {
                        out.push_str("<span class=\"md-fm-tag\">");
                        out.push_str(&escape(&item));
                        out.push_str("</span>");
                    }
                }
            }
            out.push_str("</dd></div>\n");
        }
        out.push_str("</dl></div>\n");
        return Some(out);
    }
    let lang = match kind {
        MetadataBlockKind::YamlStyle => "yaml",
        MetadataBlockKind::PlusesStyle => "toml",
    };
    Some(code_block(lang, text))
}

pub fn render(source: &str) -> Rendered {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_WIKILINKS);
    options.insert(Options::ENABLE_GFM);
    options.insert(Options::ENABLE_DEFINITION_LIST);
    options.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    options.insert(Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS);

    let mut out: Vec<Event> = Vec::new();
    let mut rendered = Rendered::default();
    let mut footnotes: HashMap<String, usize> = HashMap::new();
    let mut html_allow = HtmlAllow::default();
    // Take offsets too — to tag each block with its line number in the source.
    let mut parser = Parser::new_ext(source, options).into_offset_iter().map(|(e, range)| (e, range.start));
    let raw = |text: String| Event::Html(CowStr::from(text));
    // Line numbers are counted forward. Offsets mostly only increase, so the source is scanned once.
    let mut counted = (0usize, 0usize);
    let mut line_at = |offset: usize| {
        let (at, line) = &mut counted;
        if offset < *at {
            *at = 0;
            *line = 0;
        }
        *line += source.as_bytes()[*at..offset.min(source.len())].iter().filter(|&&b| b == b'\n').count();
        *at = offset.min(source.len());
        *line
    };
    // Marker for syncing source and preview scrolling in side-by-side view. An empty `span`, so it is invisible and takes no space.
    let mark = |line: usize| Event::Html(CowStr::from(format!("<span class=\"md-src\" data-line=\"{line}\"></span>")));

    while let Some((event, offset)) = parser.next() {
        // List items get it inside `<li>`. Only `<li>` belongs directly under `<ul>`.
        match &event {
            Event::Start(
                Tag::Paragraph
                | Tag::Heading { .. }
                | Tag::CodeBlock(_)
                | Tag::Table(_)
                | Tag::BlockQuote(_)
                | Tag::DefinitionList,
            )
            | Event::Rule => out.push(mark(line_at(offset))),
            Event::Start(Tag::Item) => {
                let line = line_at(offset);
                out.push(event);
                out.push(mark(line));
                continue;
            }
            _ => {}
        }
        // A block ending closes what its inline HTML left open.
        if let Event::End(end) = &event
            && !matches!(
                end,
                TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough
                    | TagEnd::Superscript
                    | TagEnd::Subscript
                    | TagEnd::Link
                    | TagEnd::Image
                    | TagEnd::HtmlBlock
            )
        {
            html_allow.close_inline(&mut out);
        }
        match event {
            // HTML in the document is escaped unless it is a known-safe, attribute-free tag.
            Event::Html(text) => emit_html_chunk(&text, &mut out, &mut rendered.links, &mut html_allow, false),
            Event::InlineHtml(text) => emit_html_chunk(&text, &mut out, &mut rendered.links, &mut html_allow, true),
            Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
            Event::Start(Tag::BlockQuote(Some(kind))) => {
                let (cls, title) = alert_meta(kind);
                out.push(raw(format!("<blockquote class=\"md-alert md-alert-{cls}\"><p class=\"md-alert-title\">{title}</p>\n")));
            }
            Event::End(TagEnd::BlockQuote(Some(_))) => out.push(raw("</blockquote>\n".to_owned())),
            Event::Start(Tag::FootnoteDefinition(name)) => {
                let next = footnotes.len() + 1;
                let num = *footnotes.entry(name.to_string()).or_insert(next);
                out.push(raw(format!(
                    "<div class=\"footnote-definition\" id=\"fn-{}\"><sup class=\"footnote-definition-label\">{num}</sup>",
                    escape(&name)
                )));
            }
            Event::End(TagEnd::FootnoteDefinition) => out.push(raw("</div>\n".to_owned())),
            Event::Start(Tag::MetadataBlock(kind)) => {
                let mut text = String::new();
                for (inner, _) in parser.by_ref() {
                    match inner {
                        Event::End(TagEnd::MetadataBlock(_)) => break,
                        Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => text.push_str(&t),
                        _ => {}
                    }
                }
                if let Some(html) = frontmatter(kind, &text) {
                    out.push(mark(line_at(offset)));
                    out.push(raw(html));
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match &kind {
                    CodeBlockKind::Fenced(lang) => lang.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                let mut code = String::new();
                for (inner, _) in parser.by_ref() {
                    match inner {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => code.push_str(&t),
                        _ => {}
                    }
                }
                out.push(raw(code_block(&lang, &code)));
            }
            Event::Start(Tag::Heading { level: l, .. }) => {
                let mut raw_inner: Vec<Event> = Vec::new();
                for (e, _) in parser.by_ref() {
                    if matches!(e, Event::End(TagEnd::Heading(_))) {
                        break;
                    }
                    raw_inner.push(e);
                }
                let id = format!("h-{}", rendered.headings.len() + 1);
                let n = level(l);
                rendered.headings.push(Heading { level: n, text: plain(&raw_inner), id: id.clone() });
                out.push(raw(format!("<h{n} id=\"{id}\">")));
                let mut iter = raw_inner.into_iter();
                while let Some(e) = iter.next() {
                    emit_inline_event(e, &mut iter, &mut out, &mut rendered.links, &mut footnotes, &mut html_allow, false);
                }
                html_allow.close_inline(&mut out);
                out.push(raw(format!("</h{n}>\n")));
            }
            Event::Start(Tag::Link { dest_url, title, link_type, .. }) => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_link(&mut iter, link_type, &dest_url, &title, &mut out, &mut rendered.links, &mut footnotes, &mut html_allow, false);
            }
            Event::Start(Tag::Image { dest_url, title, .. }) => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_image(&mut iter, &dest_url, &title, &mut out, false);
            }
            other => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_inline_event(other, &mut iter, &mut out, &mut rendered.links, &mut footnotes, &mut html_allow, false);
            }
        }
    }
    html_allow.close_remaining(&mut out);
    html::push_html(&mut rendered.html, out.into_iter());
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_document_can_run() {
        let nasty = r#"# 제목 <script>alert(1)</script>

<script>alert(2)</script>

<img src=x onerror="alert(3)">

<iframe src="https://example.test/"></iframe>

문단 <b onclick="alert(4)">굵게</b> 와 <a href="javascript:alert(5)">링크</a>.

[눌러 봐](javascript:alert(6)) · [자료](data:text/html,<script>alert(7)</script>) · [파일](file:///etc/passwd)

![그림](javascript:alert(8))

<details ontoggle=alert(9)>x</details>
"#;
        let html = render(nasty).html;
        // The only surviving tags are the ones this converter made, and none of them has an address or event attribute.
        // (The document's `<script>` remains as the text `&lt;script&gt;`. An `onerror="…"` inside text is not an attribute.)
        for tag in tags(&html) {
            let name = tag.trim_start_matches('/').split([' ', '>']).next().unwrap_or_default();
            assert!(["h1", "p", "span", "a", "img"].contains(&name), "<{tag}> survived as a tag:\n{html}");
            for attribute in [" href=", " src=", " on", " style="] {
                assert!(!tag.contains(attribute), "<{tag}> has {attribute}");
            }
        }
        assert!(html.contains("&lt;script&gt;alert(2)"), "{html}");
        // Unaccepted addresses don't survive as data- attributes either.
        for scheme in ["javascript", "data:", "file:"] {
            assert!(!html.contains(&format!("data-href=\"{scheme}")), "{html}");
            assert!(!html.contains(&format!("data-path=\"{scheme}")), "{html}");
        }
        // Three Markdown links and the HTML `<a href="javascript:…">`.
        assert_eq!(html.matches("md-link refused").count(), 4, "{html}");
    }

    #[test]
    fn character_references_in_an_address_are_read_as_the_browser_would() {
        let html = render(r#"<a href="&#106;avascript:alert(1)">a</a> <a href="&#x6A;avascript:alert(2)">b</a>"#).html;
        assert_eq!(html.matches("md-link refused").count(), 2, "{html}");
        assert_eq!(decode_entities("a &amp; b &#xAC00; &#44032; &bogus; &"), "a & b 가 가 &bogus; &");
    }

    #[test]
    fn nested_links_and_images_are_sanitized() {
        let nasty = r#"# [눌러 봐](javascript:alert(10))

# ![그림](https://example.test/h.png)

[![배지](https://example.test/badge.png)](https://example.test/ci)

[![악성](javascript:alert(11))](javascript:alert(12))
"#;
        let html = render(nasty).html;
        for tag in tags(&html) {
            for attribute in [" href=", " src=", " on", " style="] {
                assert!(!tag.contains(attribute), "<{tag}> has {attribute}:\n{html}");
            }
        }
        assert!(!html.contains("<img"), "remote image must not emit <img>:\n{html}");
        assert!(!html.contains("javascript:"), "{html}");
        assert_eq!(html.matches("<a ").count(), 2, "only the heading remote-image link and outer badge link:\n{html}");
        assert_eq!(html.matches("</a>").count(), 2, "matching closing tags:\n{html}");
        assert!(html.contains("<span class=\"md-remote-image\">"), "{html}");
    }

    #[test]
    fn yaml_and_toml_frontmatter_render_as_property_cards_without_polluting_headings() {
        let doc = "---\nname: font-analysis\ndescription: Analyze <script>alert(1)</script> fonts\ntags:\n  - font\n  - obsidian\n---\n\n# 폰트 분석\n\n본문입니다.\n";
        let r = render(doc);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "폰트 분석");
        assert!(r.html.contains("class=\"md-frontmatter\""), "{}", r.html);
        assert!(r.html.contains("<dt class=\"md-fm-key\">name</dt><dd class=\"md-fm-val\">font-analysis</dd>"), "{}", r.html);
        assert!(r.html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{}", r.html);
        assert!(!r.html.contains("<script>"), "{}", r.html);
        assert!(r.html.contains("<span class=\"md-fm-tag\">font</span><span class=\"md-fm-tag\">obsidian</span>"), "{}", r.html);
        assert!(!r.html.contains("<h2"), "frontmatter must not turn into a setext heading:\n{}", r.html);

        let toml = "+++\ntitle = \"Demo\"\ntags = [\"a\", \"b\"]\n+++\n\n# 제목\n";
        let r = render(toml);
        assert_eq!(r.headings.len(), 1);
        assert!(r.html.contains("<dt class=\"md-fm-key\">title</dt><dd class=\"md-fm-val\">Demo</dd>"), "{}", r.html);
        assert!(r.html.contains("<span class=\"md-fm-tag\">a</span><span class=\"md-fm-tag\">b</span>"), "{}", r.html);
    }

    #[test]
    fn unclosed_inline_html_tags_close_with_their_block() {
        let r = render("Use <details> to fold, <sup>a <sub>b here.\n\n# Next\n\nAfter\n");
        let closed = r.html.find("<sub>b here.</sub></sup></details></p>").unwrap_or_else(|| panic!("{}", r.html));
        assert!(closed < r.html.find("<h1").unwrap(), "{}", r.html);
        assert_eq!(r.html.matches("</details>").count(), 1, "{}", r.html);

        // An HTML-block `<details>` still spans the Markdown inside it.
        let r = render("<details>\n<summary>More</summary>\n\nHidden **text**\n\n</details>\n\nShown\n");
        let hidden = r.html.find("<strong>text</strong>").unwrap();
        let end = r.html.find("</details>").unwrap();
        assert!(hidden < end && end < r.html.find("Shown").unwrap(), "{}", r.html);
        assert_eq!(r.html.matches("</details>").count(), 1, "{}", r.html);
    }

    #[test]
    fn gfm_alerts_autolinks_safe_html_and_definitions() {
        let doc = r#"> [!NOTE]
> 참고 내용

> [!TIP]
> 팁 내용

> [!IMPORTANT]
> 중요 내용

> [!WARNING]
> 경고 내용

> [!CAUTION]
> 주의 내용

주소 (https://example.test/a). 와 www.example.test/docs 그리고 hana@example.test 및 `https://code.example.test` 끝.

<kbd>Ctrl</kbd> + H<sub>2</sub>O + x<sup>2</sup><br>

<details><summary>더 보기</summary>

숨은 문단

</details>

<kbd onclick="alert(1)">차단</kbd>

용어
  : 뜻

각주[^n1]

[^n1]: 설명
"#;
        let r = render(doc);
        for cls in ["note", "tip", "important", "warning", "caution"] {
            assert!(r.html.contains(&format!("md-alert-{cls}")), "missing {cls}:\n{}", r.html);
        }
        assert!(r.html.contains("<a class=\"md-link out\" data-href=\"https://example.test/a\">https://example.test/a</a>)."), "{}", r.html);
        assert!(r.html.contains("<a class=\"md-link out\" data-href=\"https://www.example.test/docs\">www.example.test/docs</a>"), "{}", r.html);
        assert!(r.html.contains("<a class=\"md-link out\" data-href=\"mailto:hana@example.test\">hana@example.test</a>"), "{}", r.html);
        assert!(r.html.contains("<code>https://code.example.test</code>"), "code span must not be autolinked:\n{}", r.html);
        assert!(r.html.contains("<kbd>Ctrl</kbd>") && r.html.contains("<sub>2</sub>") && r.html.contains("<sup>2</sup>") && r.html.contains("<br>"), "{}", r.html);
        assert!(r.html.contains("<details><summary>더 보기</summary>"), "{}", r.html);
        assert!(r.html.contains("</details>"), "{}", r.html);
        assert!(r.html.contains("&lt;kbd onclick=\"alert(1)\"&gt;"), "{}", r.html);
        assert!(r.html.contains("<dl>") && r.html.contains("<dt>용어</dt>") && r.html.contains("<dd>뜻</dd>"), "{}", r.html);
        assert!(r.html.contains("data-path=\"#fn-n1\"") && r.html.contains("id=\"fn-n1\""), "{}", r.html);
        for tag in tags(&r.html) {
            assert!(!tag.contains(" href=") && !tag.contains(" on"), "<{tag}> in:\n{}", r.html);
        }
    }

    /// Tags in the HTML (inside angle brackets). A `&lt;` turned into text is not a tag.
    fn tags(html: &str) -> Vec<&str> {
        html.split('<').skip(1).filter_map(|rest| rest.split_once('>').map(|(tag, _)| tag)).collect()
    }

    #[test]
    fn readme_layout_html_is_rebuilt_not_passed_through() {
        let doc = r#"<p align="center">
  <img src="docs/logo.png" width="420" alt="Logo" onerror="alert(1)" style="x">
</p>

<p align="center">English | <a href="README.ko.md">한국어</a> | <a href="https://example.test/" onclick="alert(2)">site</a></p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/shot-dark.png">
  <img src="docs/shot-light.png" alt="Shot">
</picture>

<div align=right><a href="javascript:alert(3)">bad</a> <img src="https://example.test/x.png" alt="far"></div>
"#;
        let r = render(doc);
        let html = &r.html;
        assert!(html.contains("<p class=\"md-align-center\">"), "{html}");
        assert!(html.contains("<img class=\"md-image\" data-path=\"docs/logo.png\" alt=\"Logo\" width=\"420\">"), "{html}");
        assert!(html.contains("<a class=\"md-link in\" data-path=\"README.ko.md\">한국어</a>"), "{html}");
        assert!(html.contains("<a class=\"md-link out\" data-href=\"https://example.test/\">site</a>"), "{html}");
        assert_eq!(r.links, vec!["README.ko.md".to_owned()]);
        // One image per theme, both with the fallback's alt text.
        assert!(html.contains("<img class=\"md-image md-theme-light\" data-path=\"docs/shot-light.png\" alt=\"Shot\">"), "{html}");
        assert!(html.contains("<img class=\"md-image md-theme-dark\" data-path=\"docs/shot-dark.png\" alt=\"Shot\">"), "{html}");
        assert!(html.contains("<div class=\"md-align-right\"><span class=\"md-link refused\">bad</span>"), "{html}");
        assert!(html.contains("md-remote-image") && !html.contains("data-path=\"https"), "{html}");
        for tag in tags(html) {
            for attribute in [" href=", " src=", " on", " style=", "srcset", "media="] {
                assert!(!tag.contains(attribute), "<{tag}> has {attribute}");
            }
        }
        assert_eq!(html.matches("<p").count(), html.matches("</p>").count(), "{html}");
        assert_eq!(html.matches("<div").count(), html.matches("</div>").count(), "{html}");
    }

    #[test]
    fn picture_without_a_matching_source_shows_its_fallback_everywhere() {
        let html = render("<picture>\n<source media=\"(min-width: 600px)\" srcset=\"wide.png\">\n<img src=\"narrow.png\" alt=\"n\">\n</picture>\n").html;
        assert!(html.contains("<img class=\"md-image\" data-path=\"narrow.png\" alt=\"n\">"), "{html}");
        assert!(!html.contains("wide.png"), "{html}");
        // Only a dark variant: the fallback is the light one.
        let html = render("<picture>\n<source media=\"(prefers-color-scheme: dark)\" srcset=\"d.png 2x, d1.png 1x\">\n<img src=\"l.png\">\n</picture>\n").html;
        assert!(html.contains("md-theme-dark\" data-path=\"d.png\""), "{html}");
        assert!(html.contains("md-theme-light\" data-path=\"l.png\""), "{html}");
        // Blocks written inside a paragraph stay text; links don't nest.
        let html = render("Text <p align=center>x</p> and <a href=\"a.md\">one <a href=\"b.md\">two</a></a>\n").html;
        assert!(html.contains("&lt;p align=center&gt;"), "{html}");
        assert_eq!(html.matches("<a ").count(), 1, "{html}");
    }

    #[test]
    fn remote_images_are_never_loaded() {
        let r = render("![로고](https://example.test/logo.png) 와 ![안](docs/pic.png \"설명\") 와 ![](//cdn.example.test/x.png)");
        assert!(!r.html.contains("<img class=\"md-image\" data-path=\"http"), "{}", r.html);
        assert!(r.html.contains("md-remote-image"), "{}", r.html);
        assert!(r.html.contains("<img class=\"md-image\" data-path=\"docs/pic.png\" alt=\"안\">"), "{}", r.html);
        // An address starting with `//` and no scheme is also internet. Not made into an image.
        assert!(!r.html.contains("cdn.example.test/x.png\" alt"), "{}", r.html);
        assert_eq!(r.html.matches("<img").count(), 1);
    }

    #[test]
    fn blocks_carry_their_source_line() {
        let r = render("# 제목\n\n문단 하나\n둘째 줄\n\n- 가\n- 나\n\n```rs\nfn x() {}\n```\n\n---\n");
        let lines: Vec<usize> = r
            .html
            .split("data-line=\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap().parse().unwrap())
            .collect();
        // Heading 0, paragraph 2, list items 5 · 6, code 8, rule 12. Lines count from 0.
        assert_eq!(lines, [0, 2, 5, 6, 8, 12], "{}", r.html);
        // The item's marker is inside `<li>`.
        assert!(r.html.contains("<li><span class=\"md-src\" data-line=\"5\"></span>"), "{}", r.html);
    }

    #[test]
    fn gfm_tables_tasks_and_strikethrough() {
        let r = render("| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] 한 일\n- [ ] 할 일\n\n~~지움~~\n");
        assert!(r.html.contains("<table>") && r.html.contains("<td>1</td>"), "{}", r.html);
        assert_eq!(r.html.matches("type=\"checkbox\"").count(), 2, "{}", r.html);
        assert!(r.html.contains("<del>지움</del>"), "{}", r.html);
    }

    #[test]
    fn headings_get_ids_and_an_outline() {
        let r = render("# 처음\n\n글\n\n## 둘째 `코드`\n\n### 셋째 <b>x</b>\n");
        let outline: Vec<(u8, &str, &str)> = r.headings.iter().map(|h| (h.level, h.text.as_str(), h.id.as_str())).collect();
        assert_eq!(outline, [(1, "처음", "h-1"), (2, "둘째 코드", "h-2"), (3, "셋째 <b>x</b>", "h-3")]);
        assert!(r.html.contains("<h2 id=\"h-2\">둘째 <code>코드</code></h2>"), "{}", r.html);
        assert!(r.html.contains("&lt;b&gt;x&lt;/b&gt;"), "{}", r.html);
    }

    #[test]
    fn code_blocks_are_highlighted_and_escaped() {
        let r = render("```rust\nfn main() { let s = \"<b>\"; }\n```\n\n```\n<script>plain</script>\n```\n");
        assert!(r.html.contains("class=\"md-code\" data-lang=\"rust\""), "{}", r.html);
        assert!(r.html.contains("<span class=\"tok-"), "syntax highlighting is applied:\n{}", r.html);
        assert!(r.html.contains("&lt;b&gt;") && r.html.contains("&lt;script&gt;plain"), "{}", r.html);
        assert!(!r.html.contains("<script>"), "{}", r.html);
    }

    #[test]
    fn links_inside_and_outside_are_told_apart() {
        let r = render("[안](docs/guide.md#설치) · [밖](https://example.test/a?b=1&c=2) · [자리](#h-2) · [[위키 문서]] · [[다른|보이는 이름]]");
        assert!(r.html.contains("class=\"md-link in\" data-path=\"docs/guide.md#설치\""), "{}", r.html);
        assert!(r.html.contains("class=\"md-link out\" data-href=\"https://example.test/a?b=1&amp;c=2\""), "{}", r.html);
        assert!(r.html.contains("data-path=\"#h-2\""), "{}", r.html);
        assert_eq!(r.html.matches(" data-wiki").count(), 2);
        assert_eq!(r.links, ["docs/guide.md#설치", "위키 문서", "다른"]);
        assert!(r.html.contains(">보이는 이름</a>"), "{}", r.html);
    }

    #[test]
    fn a_megabyte_renders_quickly() {
        let block = "## 제목\n\n문단 하나에 **굵은 글** 과 `코드` 와 [링크](a.md) 가 있다. 그리고 조금 더 긴 글이 이어진다.\n\n- 목록 하나\n- 목록 둘\n\n";
        let source = block.repeat(1024 * 1024 / block.len() + 1);
        assert!(source.len() >= 1024 * 1024);
        let started = std::time::Instant::now();
        let r = render(&source);
        let ms = started.elapsed().as_millis();
        assert!(r.html.len() > source.len());
        // The budget is 150 ms (release). Tests also run on less-optimized builds, so allow plenty.
        assert!(ms < 1500, "converting 1 MB took {ms} ms");
        eprintln!("markdown 1MB: {ms} ms");
    }
}
