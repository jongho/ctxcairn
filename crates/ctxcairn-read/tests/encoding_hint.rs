//! The guess leans toward the user's region. One test: the hint is process-wide, so cases run in order here.

use ctxcairn_read::text::{decode, set_languages};

fn guess(encoding: &'static encoding_rs::Encoding, text: &str) -> (&'static str, String) {
    let (bytes, _, lossy) = encoding.encode(text);
    assert!(!lossy, "{text} fits in {}", encoding.name());
    let d = decode(&bytes, None);
    assert!(d.guessed);
    (d.encoding, d.text)
}

#[test]
fn legacy_files_of_each_region_are_read() {
    let cases: [(&[&str], &'static encoding_rs::Encoding, &str); 7] = [
        (&["ko"], encoding_rs::EUC_KR, "// 주석: 사용자 정의 테이블을 만든다\nint 값 = 1;\n"),
        (&["en", "ja-JP"], encoding_rs::SHIFT_JIS, "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。\n"),
        (&["ja"], encoding_rs::EUC_JP, "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。\n"),
        (&["zh-CN"], encoding_rs::GBK, "我能吞下玻璃而不伤身体。这是一个用于测试的简体中文句子。\n"),
        (&["zh-TW"], encoding_rs::BIG5, "我能吞下玻璃而不傷身體。這是一個用於測試的繁體中文句子。\n"),
        (&["ru"], encoding_rs::WINDOWS_1251, "Съешь же ещё этих мягких французских булок, да выпей чаю.\n"),
        (&["fr"], encoding_rs::WINDOWS_1252, "Portez ce vieux whisky au juge blond qui fume. Œuvre élégante, à côté.\n"),
    ];
    for (languages, encoding, text) in cases {
        set_languages(languages);
        let (name, decoded) = guess(encoding, text);
        assert_eq!(name, encoding.name(), "{languages:?}");
        assert_eq!(decoded, text);
    }
    // KOI8-R is told apart from windows-1251 too (named KOI8-U, its superset, which reads it the same).
    set_languages(&["ru"]);
    let text = "Съешь же ещё этих мягких французских булок, да выпей чаю.\n";
    let (name, decoded) = guess(encoding_rs::KOI8_R, text);
    assert!(name.starts_with("KOI8"), "{name}");
    assert_eq!(decoded, text);
}
