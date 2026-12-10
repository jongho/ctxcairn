//! Shows an HTML file as a clean reading view, the same way a Markdown document is shown.
//!
//! The file may have been written by someone else, so **none of its markup reaches the screen as written.** Only its
//! structure and text survive: every tag in the output is rebuilt here from a fixed list and carries no attribute from the
//! file. Scripts, styles, forms and embedded frames are dropped along with their content. Link and image addresses follow
//! Markdown's rules: they go into `data-` attributes, never `href` or `src`, so opening the file never connects anywhere.

use crate::markdown::{Heading, Rendered, Target, escape, target};

/// Whether a path is a web page that opens in this reading view.
pub fn is_html(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".xhtml")
}

/// Elements whose content is dropped along with them. The first group holds raw text, which ends only at the matching end tag.
const RAW: &[&str] = &["script", "style", "textarea", "title", "xmp", "noembed", "noframes", "iframe", "plaintext"];
const HIDDEN: &[&str] = &["head", "template", "svg", "math", "select", "object", "video", "audio", "canvas", "map", "frameset", "dialog"];

/// How deep elements nest at most. Deeper ones keep their text but not their element: what each tag checks against
/// the open ones then stays bounded, however many a page opens without closing (`<b>` a million times).
const MAX_OPEN: usize = 256;

/// Elements that never have content or an end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Elements kept as themselves, without their attributes. Anything not listed here or in [`block`] is dropped while
/// its content stays (`span`, `font`, `form`, `label`, …).
const KEPT: &[&str] = &[
    "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "dl", "dt", "dd", "blockquote", "pre", "code", "kbd", "samp",
    "var", "em", "strong", "b", "i", "u", "s", "del", "ins", "mark", "small", "sub", "sup", "q", "cite", "table", "thead",
    "tbody", "tfoot", "tr", "th", "td", "caption", "details", "summary", "figure", "figcaption", "div",
];

/// Layout sections all become a plain `div`.
fn block(name: &str) -> Option<&'static str> {
    match name {
        "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "address" | "hgroup" | "center" => Some("div"),
        "strike" => Some("s"),
        "tt" => Some("code"),
        "listing" => Some("pre"),
        _ => KEPT.iter().find(|&&k| k == name).copied(),
    }
}

/// Blocks that get a source-line marker, so view and edit can keep the same spot.
fn marked(name: &str) -> bool {
    matches!(name, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "table" | "blockquote" | "dl" | "details" | "figure")
}

fn heading_level(name: &str) -> Option<u8> {
    match name {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

/// Length of a character reference at the start of `s` (which begins with `&`), if it is well formed. Such references
/// are passed through: they can only ever stand for a character, never for markup.
fn entity_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let body = |from: usize, ok: fn(&u8) -> bool| {
        let n = b[from..].iter().take(32).take_while(|c| ok(c)).count();
        (n > 0 && b.get(from + n) == Some(&b';')).then_some(from + n + 1)
    };
    match b.get(1) {
        Some(b'#') if matches!(b.get(2), Some(b'x' | b'X')) => body(3, u8::is_ascii_hexdigit),
        Some(b'#') => body(2, u8::is_ascii_digit),
        Some(c) if c.is_ascii_alphabetic() => body(1, u8::is_ascii_alphanumeric),
        _ => None,
    }
}

/// Puts text on screen as text: well-formed character references kept, everything else escaped.
fn push_text(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some(i) = rest.find(['&', '<', '>', '"', '\'']) {
        out.push_str(&rest[..i]);
        match entity_len(&rest[i..]).filter(|_| rest.as_bytes()[i] == b'&') {
            Some(n) => {
                out.push_str(&rest[i..i + n]);
                rest = &rest[i + n..];
            }
            None => {
                out.push_str(&escape(&rest[i..i + 1]));
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
}

/// Decodes character references, for attribute values and the outline's plain text. Unknown names are left as written.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(n) = entity_len(tail) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..n - 1];
        let ch = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = name.strip_prefix('#') {
            dec.parse().ok().and_then(char::from_u32)
        } else {
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "middot" => Some('·'),
                "hellip" => Some('…'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                _ => None,
            }
        };
        match ch {
            Some(ch) => out.push(ch),
            None => out.push_str(&tail[..n]),
        }
        rest = &tail[n..];
    }
    out.push_str(rest);
    out
}

/// One tag as written: its lowercased name, whether it is an end tag, and its attributes with values decoded.
struct Tag {
    name: String,
    end: bool,
    attrs: Vec<(String, String)>,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// Reads a tag starting just after `<`. Returns it and the length read, through the closing `>`; quoted values may hold `>`.
fn read_tag(s: &str) -> (Tag, usize) {
    let b = s.as_bytes();
    let mut i = 0;
    let end = b.first() == Some(&b'/');
    if end {
        i += 1;
    }
    let start = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    let name = s[start..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if b[i] == b'>' {
            i += 1;
            break;
        }
        let from = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'>' | b'=' | b'/') {
            i += 1;
        }
        // A stray character that can't start a name would never be consumed; step over it.
        if i == from {
            i += 1;
            continue;
        }
        let key = s[from..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let close = s[i + 1..].find(q as char).map_or(b.len(), |n| i + 1 + n);
                    value = decode(&s[i + 1..close]);
                    i = (close + 1).min(b.len());
                }
                _ => {
                    let from = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = decode(&s[from..i]);
                }
            }
        }
        attrs.push((key, value));
    }
    (Tag { name, end, attrs }, i)
}

/// Where an ASCII-case-insensitive `</name` next appears in `s` as that end tag: followed by a space, `/`, `>`, or the
/// end. `</scripture` doesn't end a `<script>`.
fn find_end_tag(s: &str, name: &str) -> Option<usize> {
    let needle = format!("</{name}");
    let b = s.as_bytes();
    (0..b.len().saturating_sub(needle.len() - 1)).find(|&i| {
        b[i..i + needle.len()].eq_ignore_ascii_case(needle.as_bytes())
            && b.get(i + needle.len()).is_none_or(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')
    })
}

/// Converts an HTML file into the same kind of screen HTML [`crate::markdown::render`] makes.
pub fn render(source: &str) -> Rendered {
    let mut rendered = Rendered::default();
    let mut out = String::with_capacity(source.len() / 2);
    // Open kept elements, innermost last, as they were written out.
    let mut open: Vec<&'static str> = Vec::new();
    // Inside a hidden element: its name and how deeply it nests in itself.
    let mut hidden: Option<(String, usize)> = None;
    // Nesting depth inside SVG or MathML (even within another hidden element), where `/>` closes the tag.
    let mut foreign = 0usize;
    // The heading being written: its index in `rendered.headings` and its text so far.
    let mut heading: Option<(usize, String)> = None;
    let mut in_pre = 0usize;
    // Lines are counted forward; the source is scanned once.
    let mut counted = (0usize, 0usize);
    let mut line_at = |offset: usize| {
        let (at, line) = &mut counted;
        *line += source.as_bytes()[*at..offset].iter().filter(|&&b| b == b'\n').count();
        *at = offset;
        *line
    };

    let mut pos = 0;
    while pos < source.len() {
        let rest = &source[pos..];
        let Some(lt) = rest.find('<') else {
            if hidden.is_none() {
                push_text(&mut out, rest);
                if let Some((_, text)) = &mut heading {
                    text.push_str(rest);
                }
            }
            break;
        };
        if lt > 0 {
            if hidden.is_none() {
                push_text(&mut out, &rest[..lt]);
                if let Some((_, text)) = &mut heading {
                    text.push_str(&rest[..lt]);
                }
            }
            pos += lt;
            continue;
        }
        // At `<`.
        let after = &rest[1..];
        let skip_to = |from: &str, close: &str| from.find(close).map_or(rest.len(), |n| 1 + n + close.len());
        if after.starts_with("!--") {
            pos += skip_to(after, "-->");
            continue;
        }
        if after.starts_with("![CDATA[") {
            pos += skip_to(after, "]]>");
            continue;
        }
        if after.starts_with('!') || after.starts_with('?') {
            pos += skip_to(after, ">");
            continue;
        }
        let starts_tag = match after.as_bytes() {
            [b'/', c, ..] | [c, ..] => c.is_ascii_alphabetic(),
            [] => false,
        };
        if !starts_tag {
            if hidden.is_none() {
                out.push_str("&lt;");
            }
            pos += 1;
            continue;
        }
        let (tag, len) = read_tag(after);
        let tag_at = pos;
        pos += 1 + len;
        let name = tag.name.as_str();
        let is_foreign = name == "svg" || name == "math";

        // Inside SVG or MathML (even when nested in another hidden element), `/>` closes the tag; in HTML the slash is ignored.
        let self_closed = (foreign > 0 || is_foreign) && !tag.end && source[tag_at..pos].trim_end_matches('>').ends_with('/');
        if !tag.end && RAW.contains(&name) && !self_closed {
            // Raw text ends only at its own end tag; nothing inside is markup — also inside a hidden element, where a
            // script's `'</head>'` must not end the hiding early.
            let body = &source[pos..];
            pos += find_end_tag(body, name).map_or(body.len(), |n| n + 2 + name.len());
            // An end tag cut off by the end of the file ends there.
            pos = source[pos..].find('>').map_or(source.len(), |gt| pos + gt + 1);
            continue;
        }
        if is_foreign && !self_closed {
            if !tag.end {
                foreign += 1;
            } else {
                foreign = foreign.saturating_sub(1);
            }
        }
        if let Some((hid, depth)) = &mut hidden {
            if name == hid.as_str() && !VOID.contains(&name) && !self_closed {
                if !tag.end {
                    *depth += 1;
                } else if *depth == 0 {
                    hidden = None;
                    foreign = 0;
                } else {
                    *depth -= 1;
                }
            }
            continue;
        }
        if !tag.end && HIDDEN.contains(&name) {
            if !self_closed {
                hidden = Some((name.to_owned(), 0));
            }
            continue;
        }

        match (name, tag.end) {
            ("br", false) => out.push_str("<br>"),
            ("hr", false) => {
                out.push_str(&format!("<span class=\"md-src\" data-line=\"{}\"></span><hr>", line_at(tag_at)));
            }
            ("img", false) => image(&tag, &mut out),
            ("a", false) => {
                let href = tag.attr("href").unwrap_or_default();
                let title = match tag.attr("title") {
                    Some(t) if !t.is_empty() => format!(" title=\"{}\"", escape(t)),
                    _ => String::new(),
                };
                if open.len() >= MAX_OPEN {
                    continue;
                }
                // A link inside a link, or one with no address, keeps only its text.
                let kind = if open.contains(&"a") || href.trim().is_empty() { Target::Refused } else { target(href) };
                match kind {
                    Target::Outside => {
                        out.push_str(&format!("<a class=\"md-link out\" data-href=\"{}\"{title}>", escape(href)));
                        open.push("a");
                    }
                    Target::Inside => {
                        if !href.starts_with('#') {
                            rendered.links.push(href.to_owned());
                        }
                        out.push_str(&format!("<a class=\"md-link in\" data-path=\"{}\"{title}>", escape(href)));
                        open.push("a");
                    }
                    Target::Refused => {
                        out.push_str("<span class=\"md-link refused\">");
                        open.push("span");
                    }
                }
            }
            ("a", true) => close(&mut open, &mut out, |n| n == "a" || n == "span"),
            (_, false) => {
                let Some(kept) = block(name) else { continue };
                if VOID.contains(&name) || open.len() >= MAX_OPEN {
                    continue;
                }
                if marked(kept) && in_pre == 0 {
                    out.push_str(&format!("<span class=\"md-src\" data-line=\"{}\"></span>", line_at(tag_at)));
                }
                match heading_level(kept) {
                    Some(level) if heading.is_none() => {
                        let id = format!("h-{}", rendered.headings.len() + 1);
                        out.push_str(&format!("<{kept} id=\"{id}\">"));
                        heading = Some((rendered.headings.len(), String::new()));
                        rendered.headings.push(Heading { level, text: String::new(), id });
                    }
                    _ => {
                        out.push('<');
                        out.push_str(kept);
                        out.push('>');
                    }
                }
                if kept == "li" && in_pre == 0 {
                    out.push_str(&format!("<span class=\"md-src\" data-line=\"{}\"></span>", line_at(tag_at)));
                }
                open.push(kept);
            }
            (_, true) => {
                let Some(kept) = block(name) else { continue };
                close(&mut open, &mut out, |n| n == kept);
            }
        }
        // A heading ends when its element is no longer open.
        if let Some((index, text)) = &heading
            && !open.iter().any(|n| heading_level(n).is_some())
        {
            rendered.headings[*index].text = decode(text).split_whitespace().collect::<Vec<_>>().join(" ");
            heading = None;
        }
        in_pre = open.iter().filter(|n| **n == "pre").count();
    }
    if let Some((index, text)) = heading {
        rendered.headings[index].text = decode(&text).split_whitespace().collect::<Vec<_>>().join(" ");
    }
    for name in open.drain(..).rev() {
        out.push_str(&format!("</{name}>"));
    }
    rendered.html = out;
    rendered
}

/// Closes, innermost first, everything up to and including the nearest open element `is` accepts. Does nothing if none is open.
fn close(open: &mut Vec<&'static str>, out: &mut String, is: impl Fn(&str) -> bool) {
    let Some(at) = open.iter().rposition(|n| is(n)) else { return };
    for name in open.drain(at..).rev() {
        out.push_str(&format!("</{name}>"));
    }
}

/// Same rules as a Markdown image: one in the repository is filled in by the screen, an internet one is shown as its
/// address, and anything else (including `data:`) as its description.
fn image(tag: &Tag, out: &mut String) {
    let src = tag.attr("src").unwrap_or_default();
    let label = tag.attr("alt").filter(|a| !a.is_empty()).or(tag.attr("title")).unwrap_or_default();
    match target(src) {
        _ if src.trim().is_empty() => out.push_str(&escape(label)),
        Target::Inside => out.push_str(&format!("<img class=\"md-image\" data-path=\"{}\" alt=\"{}\">", escape(src), escape(label))),
        Target::Outside => out.push_str(&format!("<span class=\"md-remote-image\">{} ({})</span>", escape(label), escape(src))),
        Target::Refused => out.push_str(&escape(label)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_nesting_is_capped_and_quick() {
        let source = "<b>".repeat(200_000) + "x";
        let started = std::time::Instant::now();
        let r = render(&source);
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(r.html.matches("<b>").count() <= MAX_OPEN, "{}", r.html.matches("<b>").count());
        assert!(r.html.contains('x'));
    }

    /// The start of every tag in the output, through its name and attributes.
    fn tags(html: &str) -> Vec<&str> {
        html.split('<').skip(1).map(|t| t.split('>').next().unwrap_or_default()).collect()
    }

    #[test]
    fn raw_text_ends_only_at_its_own_end_tag() {
        // `</scripture` isn't `</script>`; a script inside `<head>` that writes `</head>` doesn't end the head.
        let html = render("<head><script>document.write('</head><p>head-leak</p>')</script></head><script>x='</scripture><p>script-leak</p>'</script><p>shown</p>").html;
        assert!(!html.contains("leak"), "{html}");
        assert!(html.contains("shown"), "{html}");
    }

    #[test]
    fn nothing_in_a_page_can_run_or_connect() {
        let nasty = r#"<!DOCTYPE html><html><head><title>t</title><style>body{}</style>
<script>alert(1)</script><link rel=stylesheet href="https://example.test/x.css"><meta http-equiv=refresh content="0;url=https://example.test/"></head>
<body onload="alert(2)"><h1 style="color:red" onclick="alert(3)">제목</h1>
<p>문단 <b onclick="alert(4)">굵게</b> <a href="javascript:alert(5)">링크</a> <a href="java&#115;cript:alert(6)">숨김</a></p>
<img src=x onerror="alert(7)"><img src="data:image/svg+xml,<svg onload=alert(8)>" alt="그림">
<iframe src="https://example.test/"><p>안</p></iframe><svg><script>alert(9)</script></svg>
<form action="https://example.test/"><input value="x"><button onclick="alert(10)">보내기</button></form>
<object data="x.swf"><embed src="x.swf"></object><template><script>alert(11)</script></template>
<SCRIPT>alert(12)</SCRIPT ><scr<script>ipt>alert(13)</script>
<div style="background:url(https://example.test/)" ><details ontoggle=alert(14) open>x</details></div>
"#;
        let html = render(nasty).html;
        for tag in tags(&html) {
            for attribute in [" href=", " src=", " on", " style=", " action=", " content="] {
                assert!(!tag.contains(attribute), "<{tag}> has {attribute}:\n{html}");
            }
            let name = tag.trim_start_matches('/').split([' ', '>']).next().unwrap_or_default();
            assert!(
                ["h1", "p", "b", "span", "img", "div", "details", "a"].contains(&name),
                "<{tag}> survived as a tag:\n{html}"
            );
        }
        for gone in ["alert(1)", "alert(9)", "alert(11)", "alert(12)", "body{}", "안"] {
            assert!(!html.contains(gone), "{gone} survived:\n{html}");
        }
        // Text that looked like markup stays text.
        assert!(html.contains("ipt&gt;alert(13)"), "{html}");
        // Buttons and other form parts leave their words.
        assert!(html.contains("보내기"), "{html}");
        // A `data:` image is shown as its description; a relative one becomes a repository image filled in by the screen.
        assert!(html.contains("그림") && !html.contains("data-path=\"data:"), "{html}");
        assert!(html.contains("<img class=\"md-image\" data-path=\"x\" alt=\"\">"), "{html}");
        // The decoded `javascript:` is caught too.
        assert!(!html.contains("data-href=\"java"), "{html}");
    }

    #[test]
    fn structure_links_and_outline() {
        let page = "<body>\n<h1>Guide &amp; <em>Notes</em></h1>\n<p>See <a href=\"other.html\" title=\"Other\">the other page</a>\nor <a href=\"https://example.test/\">the site</a>.</p>\n<ul><li>one<li>two</ul>\n<h2>Next</h2><p>unclosed <b>bold\n<img src=\"img/a.png\" alt=\"A &lt;b&gt;\">";
        let r = render(page);
        assert_eq!(r.headings.iter().map(|h| (h.level, h.text.as_str(), h.id.as_str())).collect::<Vec<_>>(), [
            (1, "Guide & Notes", "h-1"),
            (2, "Next", "h-2")
        ]);
        assert_eq!(r.links, ["other.html"]);
        let html = &r.html;
        assert!(html.contains("<h1 id=\"h-1\">Guide &amp; <em>Notes</em></h1>"), "{html}");
        assert!(html.contains("<a class=\"md-link in\" data-path=\"other.html\" title=\"Other\">the other page</a>"), "{html}");
        assert!(html.contains("<a class=\"md-link out\" data-href=\"https://example.test/\">the site</a>"), "{html}");
        assert!(html.contains("<img class=\"md-image\" data-path=\"img/a.png\" alt=\"A &lt;b&gt;\">"), "{html}");
        // Lines are marked for keeping the spot between view and edit.
        assert!(html.contains("<span class=\"md-src\" data-line=\"1\"></span><h1"), "{html}");
        assert!(html.contains("<span class=\"md-src\" data-line=\"2\"></span><p>"), "{html}");
        // What the page left open is closed at the end.
        assert!(html.ends_with("</b></p>"), "{html}");
    }

    #[test]
    fn text_keeps_its_characters() {
        let html = render("<pre>if a < b && c > d { &lt;x&gt; }</pre>&copy; 5 &bogus x").html;
        assert!(html.contains("<pre>if a &lt; b &amp;&amp; c &gt; d { &lt;x&gt; }</pre>"), "{html}");
        assert!(html.ends_with("&copy; 5 &amp;bogus x"), "{html}");
    }

    #[test]
    fn self_closed_svg_children_and_cut_off_end_tags_hide_nothing_after_them() {
        let html = render(r#"<svg><title/><style/><path d="M0 0"/></svg><p>Visible</p>"#).html;
        assert!(html.contains("Visible"), "{html}");
        // Foreign content inside another hidden element also honors self-closing tags.
        let html = render("<object><svg><title/></svg></object><p>Visible</p>").html;
        assert!(html.contains("Visible"), "{html}");
        let html = render("<template><svg><style/></svg></template><p>Visible</p>").html;
        assert!(html.contains("Visible"), "{html}");
        // Self-closing `<svg/>` / `<math/>` never opens or deepens a hidden block.
        let html = render("<svg><svg/></svg><p>Visible</p>").html;
        assert!(html.contains("Visible"), "{html}");
        let html = render("<p>a<svg/></p><p>b</p>").html;
        assert!(html.contains("a") && html.contains("b"), "{html}");
        let html = render("<p>a<math/></p><p>b</p>").html;
        assert!(html.contains("a") && html.contains("b"), "{html}");
        // An unclosed foreign tag inside an outer hidden element does not leak foreign mode past the outer end tag.
        let html = render("<object><svg><rect/></object><title/>Hidden</title><p>Shown</p>").html;
        assert!(!html.contains("Hidden") && html.contains("Shown"), "{html}");
        // In HTML the slash means nothing: `<title/>` still runs to `</title>`.
        let html = render("<title/>Hidden</title><p>Shown</p>").html;
        assert!(!html.contains("Hidden") && html.contains("Shown"), "{html}");
        let html = render("<p>a</p><script>x()</script trailing").html;
        assert!(!html.contains("trailing"), "{html}");
    }

    #[test]
    fn html_paths() {
        assert!(is_html("docs/Index.HTML") && is_html("a.htm") && is_html("b.xhtml"));
        assert!(!is_html("a.md") && !is_html("html") && !is_html("a.html.txt"));
    }
}
