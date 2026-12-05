//! Converts Markdown into HTML to put on screen.
//!
//! Documents in a repository may have been written by someone else. So **HTML inside a document is shown as
//! text, not kept as tags.** This leaves no path at all for scripts, event attributes, or iframes to reach the screen.
//! Link and image addresses are not put in a tag's `href` or `src` either — they are written to `data-` attributes and
//! the screen decides what to do on click. So merely opening a document never connects anywhere.

use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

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

fn escape(text: &str) -> String {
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
enum Target {
    /// `http` · `https` · `mailto`
    Outside,
    /// A path in the repository or a spot in the document (`#heading`).
    Inside,
    /// Things like `javascript:`, `data:`, `file:`. Never made into links.
    Refused,
}

fn target(dest: &str) -> Target {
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

fn emit_inline_event<'a>(
    event: Event<'a>,
    iter: &mut dyn Iterator<Item = Event<'a>>,
    out: &mut Vec<Event<'a>>,
    links: &mut Vec<String>,
    in_link: bool,
) {
    match event {
        Event::Html(text) | Event::InlineHtml(text) => out.push(Event::Text(text)),
        Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
        Event::Start(Tag::Link { dest_url, title, .. }) => emit_link(iter, &dest_url, &title, out, links, in_link),
        Event::Start(Tag::Image { dest_url, title, .. }) => emit_image(iter, &dest_url, &title, out, in_link),
        other => out.push(other),
    }
}

fn emit_link<'a>(
    iter: &mut dyn Iterator<Item = Event<'a>>,
    dest_url: &str,
    title: &str,
    out: &mut Vec<Event<'a>>,
    links: &mut Vec<String>,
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
                out.push(raw(format!("<a class=\"md-link in\" data-path=\"{}\"{title}>", escape(dest_url))));
            }
            // An unaccepted address is left as plain text, not a link.
            Target::Refused => out.push(raw("<span class=\"md-link refused\">".to_owned())),
        }
    }
    while let Some(e) = iter.next() {
        if matches!(e, Event::End(TagEnd::Link)) {
            break;
        }
        emit_inline_event(e, iter, out, links, true);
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
    match target(dest_url) {
        // An image in the repository. The screen fetches the content from the core — the address is not put in `src` here.
        Target::Inside => out.push(raw(format!(
            "<img class=\"md-image\" data-path=\"{}\" alt=\"{}\">",
            escape(dest_url),
            escape(&label)
        ))),
        // Internet images are not loaded. The address is shown as text.
        Target::Outside if in_link => out.push(raw(format!(
            "<span class=\"md-remote-image\">{} ({})</span>",
            escape(&label),
            escape(dest_url)
        ))),
        Target::Outside => out.push(raw(format!(
            "<a class=\"md-link out md-remote-image\" data-href=\"{}\">{} ({})</a>",
            escape(dest_url),
            escape(&label),
            escape(dest_url)
        ))),
        Target::Refused => out.push(Event::Text(CowStr::from(label))),
    }
}

pub fn render(source: &str) -> Rendered {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_WIKILINKS);

    let mut out: Vec<Event> = Vec::new();
    let mut rendered = Rendered::default();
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
            Event::Start(Tag::Paragraph | Tag::Heading { .. } | Tag::CodeBlock(_) | Tag::Table(_) | Tag::BlockQuote(_))
            | Event::Rule => out.push(mark(line_at(offset))),
            Event::Start(Tag::Item) => {
                let line = line_at(offset);
                out.push(event);
                out.push(mark(line));
                continue;
            }
            _ => {}
        }
        match event {
            // HTML in the document is shown as text.
            Event::Html(text) | Event::InlineHtml(text) => out.push(Event::Text(text)),
            Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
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
                    emit_inline_event(e, &mut iter, &mut out, &mut rendered.links, false);
                }
                out.push(raw(format!("</h{n}>\n")));
            }
            Event::Start(Tag::Link { dest_url, title, .. }) => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_link(&mut iter, &dest_url, &title, &mut out, &mut rendered.links, false);
            }
            Event::Start(Tag::Image { dest_url, title, .. }) => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_image(&mut iter, &dest_url, &title, &mut out, false);
            }
            other => {
                let mut iter = (&mut parser).map(|(e, _)| e);
                emit_inline_event(other, &mut iter, &mut out, &mut rendered.links, false);
            }
        }
    }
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
            assert!(["h1", "p", "span", "a"].contains(&name), "<{tag}> survived as a tag:\n{html}");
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
        assert_eq!(html.matches("md-link refused").count(), 3, "{html}");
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

    /// Tags in the HTML (inside angle brackets). A `&lt;` turned into text is not a tag.
    fn tags(html: &str) -> Vec<&str> {
        html.split('<').skip(1).filter_map(|rest| rest.split_once('>').map(|(tag, _)| tag)).collect()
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
