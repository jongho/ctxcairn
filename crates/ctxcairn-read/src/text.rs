//! Decodes bytes into text. Guesses the encoding when it isn't UTF-8.
//!
//! Guesses can be wrong, so the caller can reopen a file with an explicit encoding.

pub use encoding_rs::{Encoding, UTF_8};

#[derive(Debug, Clone)]
pub struct Decoded {
    pub text: String,
    /// Standard name such as `UTF-8` or `EUC-KR`.
    pub encoding: &'static str,
    /// Whether it was guessed (may be wrong) or certain.
    pub guessed: bool,
    /// Some characters could not be decoded — the screen suggests trying another encoding.
    pub had_errors: bool,
}

pub fn decode(bytes: &[u8], forced: Option<&str>) -> Decoded {
    if let Some(encoding) = forced.and_then(|label| Encoding::for_label(label.as_bytes())) {
        let (text, _, had_errors) = encoding.decode(bytes);
        return Decoded { text: text.into_owned(), encoding: encoding.name(), guessed: false, had_errors };
    }
    // Follow the BOM if there is one (UTF-8, UTF-16).
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        let (text, had_errors) = encoding.decode_without_bom_handling(&bytes[bom..]);
        return Decoded { text: text.into_owned(), encoding: encoding.name(), guessed: false, had_errors };
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Decoded { text: text.to_owned(), encoding: "UTF-8", guessed: false, had_errors: false };
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    // Looking at the beginning is enough. A large file is never used whole for guessing.
    detector.feed(&bytes[..bytes.len().min(256 * 1024)], bytes.len() <= 256 * 1024);
    let encoding = detector.guess(Some(b"kr"), chardetng::Utf8Detection::Allow);
    let (text, _, had_errors) = encoding.decode(bytes);
    Decoded { text: text.into_owned(), encoding: encoding.name(), guessed: true, had_errors }
}

/// Line start offsets (bytes). Kept to slice out only the visible range.
#[derive(Debug, Clone)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl Default for LineIndex {
    /// Index of empty text. `starts` must always contain one end offset.
    fn default() -> Self {
        Self { starts: vec![0] }
    }
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        Self { starts: crate::diff::line_starts(text.as_bytes()) }
    }

    pub fn len(&self) -> usize {
        self.starts.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Line content without the line ending (`\n`, `\r\n`).
    pub fn line<'a>(&self, text: &'a str, i: usize) -> &'a str {
        text[self.starts[i]..self.starts[i + 1]].trim_end_matches(['\n', '\r'])
    }

    /// Line including its line ending. The syntax parser needs this for its state to stay correct.
    pub fn raw_line<'a>(&self, text: &'a str, i: usize) -> &'a str {
        &text[self.starts[i]..self.starts[i + 1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_is_not_a_guess() {
        let d = decode("한글 abc".as_bytes(), None);
        assert_eq!((d.encoding, d.guessed, d.had_errors), ("UTF-8", false, false));
    }

    #[test]
    fn cp949_korean_is_detected() {
        let (bytes, _, _) = encoding_rs::EUC_KR.encode("// 주석: 사용자 정의 테이블을 만든다\nint 값 = 1;\n");
        let d = decode(&bytes, None);
        assert_eq!(d.encoding, "EUC-KR");
        assert!(d.guessed && !d.had_errors);
        assert!(d.text.contains("사용자 정의 테이블"));
    }

    #[test]
    fn utf16_bom_is_followed() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("가a".encode_utf16().flat_map(u16::to_le_bytes));
        let d = decode(&bytes, None);
        assert_eq!((d.text.as_str(), d.encoding), ("가a", "UTF-16LE"));
    }

    #[test]
    fn forced_encoding_wins() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("日本語");
        assert_eq!(decode(&bytes, Some("shift_jis")).text, "日本語");
    }

    #[test]
    fn line_index_handles_crlf_and_missing_final_newline() {
        let text = "a\r\nb\nc";
        let index = LineIndex::new(text);
        assert_eq!(index.len(), 3);
        assert_eq!((index.line(text, 0), index.line(text, 1), index.line(text, 2)), ("a", "b", "c"));
        assert_eq!(index.raw_line(text, 0), "a\r\n");
    }
}
