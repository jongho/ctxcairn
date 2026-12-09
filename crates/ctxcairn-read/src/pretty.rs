//! Pretty-indents JSON and XML. **Display only — the file is never touched.**
//!
//! Values are not parsed and rewritten; the text is scanned and only line breaks and indentation are reinserted. So number
//! digits (`1.0`, `1e5`, very large integers), key order, and string escapes stay as in the original. Parsing and
//! rewriting would turn `1.0` into `1` and mangle large numbers — and the viewer would think the file says that.

const INDENT: &str = "  ";
/// Deeper nesting is indented no further. Each line's padding grows with depth, so a small file of thousands of nested
/// brackets would otherwise expand into gigabytes.
const MAX_LEVELS: usize = 40;
/// Past this the indented text isn't built — the file is shown as it is.
const MAX_OUT: usize = 32 * 1024 * 1024;
const TOO_LARGE: &str = "too large to indent";

fn pad(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth.min(MAX_LEVELS) {
        out.push_str(INDENT);
    }
}

/// Indents JSON. Also accepts comments (`//`, `/* */`). Returns the reason if brackets don't match.
pub fn json(source: &str) -> Result<String, String> {
    let mut out = String::with_capacity(source.len() + source.len() / 4);
    let mut depth = 0usize;
    let mut chars = source.chars().peekable();
    // Whether nothing has come yet after the bracket just opened. Checked to keep an empty `{}` or `[]` on one line.
    let mut just_opened = false;
    let mut stack: Vec<char> = Vec::new();
    while let Some(ch) = chars.next() {
        if out.len() > MAX_OUT {
            return Err(TOO_LARGE.to_owned());
        }
        match ch {
            '"' => {
                if just_opened {
                    pad(&mut out, depth);
                    just_opened = false;
                }
                out.push('"');
                let mut closed = false;
                while let Some(c) = chars.next() {
                    out.push(c);
                    if c == '\\' {
                        if let Some(escaped) = chars.next() {
                            out.push(escaped);
                        }
                    } else if c == '"' {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err("a string is never closed".to_owned());
                }
            }
            '{' | '[' => {
                if just_opened {
                    pad(&mut out, depth);
                }
                out.push(ch);
                stack.push(ch);
                depth += 1;
                just_opened = true;
            }
            '}' | ']' => {
                let open = stack.pop().ok_or_else(|| format!("unmatched `{ch}`"))?;
                if (open == '{') != (ch == '}') {
                    return Err(format!("`{open}` is closed by `{ch}`"));
                }
                depth -= 1;
                if !just_opened {
                    pad(&mut out, depth);
                }
                out.push(ch);
                just_opened = false;
            }
            ',' => {
                out.push(',');
                // A comma at the top level isn't JSON, but spacing the values apart reads better.
                pad(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '/' if matches!(chars.peek(), Some('/' | '*')) => {
                if just_opened {
                    pad(&mut out, depth);
                    just_opened = false;
                }
                out.push('/');
                if chars.next() == Some('/') {
                    out.push('/');
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                        if c != '\r' {
                            out.push(c);
                        }
                    }
                    pad(&mut out, depth);
                } else {
                    out.push('*');
                    let mut last = ' ';
                    for c in chars.by_ref() {
                        out.push(c);
                        if last == '*' && c == '/' {
                            break;
                        }
                        last = c;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                if just_opened {
                    pad(&mut out, depth);
                    just_opened = false;
                }
                out.push(c);
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("`{open}` is never closed"));
    }
    // A line break added after a comment may be left at the end.
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    Ok(out)
}

/// JSON with one value per line (`.jsonl`, `.ndjson`). Indents each line and separates them with a blank line.
pub fn json_lines(source: &str) -> Result<String, String> {
    let mut out = String::with_capacity((source.len() * 2).min(MAX_OUT));
    for (i, line) in source.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let formatted = json(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&formatted);
        // Each line is limited by itself; all of them together are limited the same.
        if out.len() > MAX_OUT {
            return Err(TOO_LARGE.to_owned());
        }
    }
    Ok(out)
}

enum Piece<'a> {
    /// `<?xml … ?>`, `<!-- … -->`, `<!DOCTYPE …>`, `<![CDATA[ … ]]>` — left as is.
    Verbatim(&'a str),
    Open(&'a str),
    Close(&'a str),
    /// `<a/>`
    Empty(&'a str),
    Text(&'a str),
}

fn pieces(source: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut out = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            out.push(Piece::Text(rest));
            break;
        };
        if at > 0 {
            out.push(Piece::Text(&rest[..at]));
        }
        rest = &rest[at..];
        let fenced = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")].into_iter().find(|(open, _)| rest.starts_with(open));
        let end = if let Some((open, close)) = fenced {
            rest[open.len()..].find(close).map(|i| open.len() + i + close.len()).ok_or_else(|| format!("`{open}` is never closed"))?
        } else {
            // A `>` inside an attribute value is not the end of the tag. The `[ … ]` inside DOCTYPE is skipped too.
            let mut quote = None;
            let mut bracket = 0;
            let mut end = None;
            for (i, c) in rest.char_indices().skip(1) {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, '"' | '\'') => quote = Some(c),
                    (None, '[') => bracket += 1,
                    (None, ']') => bracket -= 1,
                    (None, '>') if bracket <= 0 => {
                        end = Some(i + 1);
                        break;
                    }
                    _ => {}
                }
            }
            end.ok_or_else(|| "a tag is not terminated".to_owned())?
        };
        let tag = &rest[..end];
        out.push(if fenced.is_some() || tag.starts_with("<!") {
            Piece::Verbatim(tag)
        } else if tag.starts_with("</") {
            Piece::Close(tag)
        } else if tag.ends_with("/>") {
            Piece::Empty(tag)
        } else {
            Piece::Open(tag)
        });
        rest = &rest[end..];
    }
    Ok(out)
}

/// Indents XML. Elements containing only text (`<a>text</a>`) stay on one line.
///
/// Whitespace between tags is dropped and leading/trailing whitespace in text is trimmed. In documents where
/// whitespace matters this may look different from the original — accepted, since this is view-only. CDATA, comments, and declarations are not changed by a single character.
pub fn xml(source: &str) -> Result<String, String> {
    let list = pieces(source)?;
    let mut out = String::with_capacity(source.len() + source.len() / 4);
    let mut depth = 0usize;
    let mut i = 0;
    let line = |out: &mut String, depth: usize, text: &str| {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..depth.min(MAX_LEVELS) {
            out.push_str(INDENT);
        }
        out.push_str(text);
    };
    while i < list.len() {
        if out.len() > MAX_OUT {
            return Err(TOO_LARGE.to_owned());
        }
        match &list[i] {
            Piece::Text(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    line(&mut out, depth, trimmed);
                }
            }
            Piece::Verbatim(tag) | Piece::Empty(tag) => line(&mut out, depth, tag),
            Piece::Open(tag) => {
                // `<a>text</a>` and `<a></a>` stay on one line.
                match (list.get(i + 1), list.get(i + 2)) {
                    (Some(Piece::Text(text)), Some(Piece::Close(close))) => {
                        line(&mut out, depth, tag);
                        out.push_str(text.trim());
                        out.push_str(close);
                        i += 3;
                        continue;
                    }
                    (Some(Piece::Close(close)), _) => {
                        line(&mut out, depth, tag);
                        out.push_str(close);
                        i += 2;
                        continue;
                    }
                    _ => {
                        line(&mut out, depth, tag);
                        depth += 1;
                    }
                }
            }
            Piece::Close(tag) => {
                depth = depth.checked_sub(1).ok_or_else(|| format!("unmatched closing tag: {tag}"))?;
                line(&mut out, depth, tag);
            }
        }
        i += 1;
    }
    if depth != 0 {
        return Err("a tag is never closed".to_owned());
    }
    out.push('\n');
    Ok(out)
}

/// Kinds that can be shown pretty. Decided by file name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Json,
    JsonLines,
    Yaml,
    Xml,
}

impl Kind {
    pub fn for_path(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        Some(match ext {
            "json" | "jsonc" | "json5" | "geojson" | "webmanifest" | "ipynb" | "map" | "har" | "tfstate" => Self::Json,
            "jsonl" | "ndjson" => Self::JsonLines,
            "yaml" | "yml" => Self::Yaml,
            "xml" | "svg" | "plist" | "xsd" | "xsl" | "xslt" | "csproj" | "vbproj" | "props" | "targets" | "resx" | "xaml" | "nuspec" | "wsdl"
            | "rss" | "atom" | "kml" | "gpx" | "iml" => Self::Xml,
            _ if name == "pom.xml" => Self::Xml,
            _ if matches!(name.as_str(), ".babelrc" | ".eslintrc" | ".prettierrc" | "composer.lock") => Self::Json,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Json | Self::JsonLines => "json",
            Self::Yaml => "yaml",
            Self::Xml => "xml",
        }
    }

    /// The indented text. YAML is left as is, since its indentation is its syntax — the screen only adds colors and folding.
    pub fn format(self, source: &str) -> Result<String, String> {
        match self {
            Self::Json => json(source),
            Self::JsonLines => json_lines(source),
            Self::Xml => xml(source),
            Self::Yaml => Ok(source.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the non-whitespace characters are equal — meaning nothing changed except indentation.
    fn squeezed(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn json_is_indented_without_touching_values() {
        let source = r#"{"name":"ctxcairn","n":1.0,"big":123456789012345678901234567890,"e":1e5,"list":[1,2,{"a":null}],"empty":{},"none":[],"s":"a \"quoted\" , : { } [ ] \\ \u00e9 한글"}"#;
        let out = json(source).unwrap();
        let expected = r#"{
  "name": "ctxcairn",
  "n": 1.0,
  "big": 123456789012345678901234567890,
  "e": 1e5,
  "list": [
    1,
    2,
    {
      "a": null
    }
  ],
  "empty": {},
  "none": [],
  "s": "a \"quoted\" , : { } [ ] \\ \u00e9 한글"
}
"#;
        assert_eq!(out, expected);
        // Feeding already-indented output back in gives the same result.
        assert_eq!(json(&out).unwrap(), expected);
        assert_eq!(squeezed(&out).replace("\": ", "\":"), squeezed(source));
    }

    #[test]
    fn json_with_comments_and_broken_json() {
        let out = json("{// 설명\n\"a\":1,/* 사이 */\"b\":[\n]}").unwrap();
        assert_eq!(out, "{\n  // 설명\n  \"a\": 1,\n  /* 사이 */\"b\": []\n}\n");
        assert!(json("{\"a\":[1,2}").is_err());
        assert!(json("{\"a\":1").is_err());
        assert!(json("]").is_err());
        assert!(json("{\"a\":\"열린 문자열}").is_err());
        // A single bare value works too.
        assert_eq!(json(" 42 ").unwrap(), "42\n");
        assert_eq!(json("").unwrap(), "\n");
    }

    #[test]
    fn json_lines_are_formatted_one_by_one() {
        let out = json_lines("{\"a\":1}\n\n{\"b\":[1]}\n").unwrap();
        assert_eq!(out, "{\n  \"a\": 1\n}\n\n{\n  \"b\": [\n    1\n  ]\n}\n");
        assert!(json_lines("{\"a\":1}\n{oops\n").unwrap_err().starts_with("line 2"));
    }

    #[test]
    fn xml_is_indented_and_leaves_special_parts_alone() {
        let source = "<?xml version=\"1.0\"?><!-- 설명 --><root a=\"1 > 0\"><item id='x'>글 하나</item><empty/><none></none><group>\n\n<leaf>  둘  </leaf><![CDATA[ <그대로> & ]]></group></root>";
        let out = xml(source).unwrap();
        let expected = "<?xml version=\"1.0\"?>\n<!-- 설명 -->\n<root a=\"1 > 0\">\n  <item id='x'>글 하나</item>\n  <empty/>\n  <none></none>\n  <group>\n    <leaf>둘</leaf>\n    <![CDATA[ <그대로> & ]]>\n  </group>\n</root>\n";
        assert_eq!(out, expected);
        assert_eq!(xml(&out).unwrap(), expected, "feeding it back in gives the same result");
        // Tag names are not checked for matching pairs. Only depth mismatches are caught.
        assert!(xml("<a><b></a>").is_err());
        assert!(xml("<a></b>").is_ok());
        assert!(xml("<a><b>").is_err());
        assert!(xml("</a>").is_err());
        assert!(xml("<a attr=\"열림>").is_err());
        assert!(xml("<!-- 닫히지 않음").is_err());
    }

    #[test]
    fn doctype_with_an_internal_subset_stays_whole() {
        let source = "<!DOCTYPE note [<!ENTITY x \"y > z\">]><note>&x;</note>";
        assert_eq!(xml(source).unwrap(), "<!DOCTYPE note [<!ENTITY x \"y > z\">]>\n<note>&x;</note>\n");
    }

    #[test]
    fn kinds_come_from_the_file_name() {
        assert_eq!(Kind::for_path("a/b/package.json"), Some(Kind::Json));
        assert_eq!(Kind::for_path("logs/events.NDJSON"), Some(Kind::JsonLines));
        assert_eq!(Kind::for_path("k8s/deploy.yml"), Some(Kind::Yaml));
        assert_eq!(Kind::for_path("pom.xml"), Some(Kind::Xml));
        assert_eq!(Kind::for_path("icon.svg"), Some(Kind::Xml));
        assert_eq!(Kind::for_path(".eslintrc"), Some(Kind::Json));
        assert_eq!(Kind::for_path("main.rs"), None);
        // YAML is left as is.
        assert_eq!(Kind::Yaml.format("a:\n  - 1\n").unwrap(), "a:\n  - 1\n");
    }

    #[test]
    fn a_large_minified_json_is_quick() {
        let item = r#"{"id":12345,"name":"항목 이름","tags":["a","b","c"],"nested":{"x":1.5,"y":[true,false,null]}},"#;
        let mut source = String::from("[");
        while source.len() < 2 * 1024 * 1024 {
            source.push_str(item);
        }
        source.pop();
        source.push(']');
        let started = std::time::Instant::now();
        let out = json(&source).unwrap();
        let ms = started.elapsed().as_millis();
        assert!(out.lines().count() > 100_000);
        assert!(ms < 2000, "indenting 2 MB took {ms} ms");
        eprintln!("pretty json 2MB: {ms} ms");
    }

    #[test]
    fn deep_nesting_stays_bounded() {
        let source = format!("{}{}", "[".repeat(50_000), "]".repeat(50_000));
        let out = json(&source).unwrap();
        assert!(out.len() < source.len() * (2 * MAX_LEVELS + 4));
        let xml_source = format!("{}{}", "<a>".repeat(20_000), "</a>".repeat(20_000));
        let out = xml(&xml_source).unwrap();
        assert!(out.len() < xml_source.len() * (2 * MAX_LEVELS + 4));
    }
}
