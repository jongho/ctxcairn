//! Font files (TrueType, OpenType, WOFF, WOFF2, collections): what they are called, what they cover, and a copy the
//! webview can load.
//!
//! Only the few tables the preview needs are read: `name`, `cmap`, `maxp`, `OS/2`, and `fvar`. None of them is
//! transformed in WOFF2, so the font's outlines never have to be rebuilt. Every read is bounds-checked; a damaged file
//! yields less information, never a panic.

use std::collections::HashMap;
use std::io::Read as _;

/// Fonts larger than this are not passed on for preview. They travel as a `data:` URL, a third larger again; Hangul
/// fonts of 10–20 MB are common, and CJK collections run past 30 MB.
pub const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
/// Upper bound for a decompressed WOFF or WOFF2 font, against a small file that claims to expand without end.
const MAX_UNPACKED: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    TrueType,
    OpenType,
    Woff,
    Woff2,
    Collection,
}

impl Format {
    pub fn mime(self) -> &'static str {
        match self {
            Format::TrueType => "font/ttf",
            Format::OpenType => "font/otf",
            Format::Woff => "font/woff",
            Format::Woff2 => "font/woff2",
            Format::Collection => "font/collection",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::TrueType => "TrueType",
            Format::OpenType => "OpenType (CFF)",
            Format::Woff => "WOFF",
            Format::Woff2 => "WOFF2",
            Format::Collection => "TrueType/OpenType Collection",
        }
    }
}

/// The font format, from the first four bytes. `00 01 00 00` and `true` also begin other files, so they count only
/// under a font extension; the other signatures are distinctive enough on their own.
pub fn format(extension: &str, data: &[u8]) -> Option<Format> {
    let font_extension = matches!(extension, "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2" | "dfont" | "tte");
    match data.get(..4)? {
        b"wOFF" => Some(Format::Woff),
        b"wOF2" => Some(Format::Woff2),
        b"OTTO" => Some(Format::OpenType),
        b"ttcf" => Some(Format::Collection),
        b"\x00\x01\x00\x00" | b"true" if font_extension => Some(Format::TrueType),
        _ => None,
    }
}

/// A font as the webview should load it, with its MIME type. A collection gives its first font, rebuilt as a
/// standalone file, since collections can't be loaded as a web font everywhere. Other formats pass through.
pub fn loadable(format: Format, data: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    match format {
        Format::Collection => {
            be32(data, 8).filter(|&n| n > 0)?;
            let offset = be32(data, 12)? as usize;
            let font = standalone(data, offset)?;
            let mime = if font.starts_with(b"OTTO") { "font/otf" } else { "font/ttf" };
            Some((font, mime))
        }
        _ => Some((data.to_vec(), format.mime())),
    }
}

/// What the preview shows about a font. Strings are empty when the font doesn't say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub format: &'static str,
    pub family: String,
    /// The family name in other languages the font names itself in, when it differs from `family`: language tag
    /// (`ko`, `ja`, `zh-Hans`, `zh-Hant`, `fr`, `de`, `es`, `ru`) and name.
    pub family_local: Vec<(&'static str, String)>,
    pub style: String,
    pub full_name: String,
    pub version: String,
    pub designer: String,
    pub manufacturer: String,
    pub copyright: String,
    pub license: String,
    pub license_url: String,
    pub glyphs: u32,
    /// How many fonts a collection holds; 1 otherwise.
    pub fonts: u32,
    /// `installable`, `restricted`, `preview`, or `editable` (OS/2 `fsType`); empty without an OS/2 table.
    pub embedding: &'static str,
    pub axes: Vec<Axis>,
    pub coverage: Vec<Coverage>,
    /// Characters the font maps to a glyph.
    pub characters: u32,
    /// The code points it maps, as inclusive ranges in order — to tell whether it can show a given text.
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub tag: String,
    pub name: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// How much of a character set the font covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// `latin` · `latin1` · `latinExtA` · `punctuation` · `cyrillic` · `kana` · `jis1` · `jis2` · `gb2312` ·
    /// `big5` · `big5Less` · `jamo` · `ksx1001` · `hangul` · `hanja`
    pub set: &'static str,
    /// The languages that need it (language tags); empty for one every language needs.
    pub langs: &'static [&'static str],
    pub have: u32,
    pub total: u32,
}

pub fn info(format: Format, data: &[u8]) -> Option<Info> {
    let (tables, fonts) = match format {
        Format::TrueType | Format::OpenType => (sfnt_tables(data, 0)?, 1),
        // A collection holding no fonts has no first font's offset to read: damaged, as the file says nothing more.
        Format::Collection => {
            let fonts = be32(data, 8).filter(|&n| n > 0)?;
            (sfnt_tables(data, be32(data, 12)? as usize)?, fonts)
        }
        Format::Woff => (woff_tables(data)?, 1),
        Format::Woff2 => woff2_tables(data)?,
    };
    let names = tables.get(b"name").map(|t| names(t)).unwrap_or_default();
    let name = |id: u16| names.get(&id).map(|n| n.english.clone()).unwrap_or_default();
    let local = |id: u16, lang: &str| names.get(&id).and_then(|n| n.local.get(lang).cloned()).unwrap_or_default();
    // The typographic names (16, 17) group every weight under one family; the older ones (1, 2) are what's left.
    let family = Some(name(16)).filter(|n| !n.is_empty()).unwrap_or_else(|| name(1));
    let family_local = LOCAL_NAMES
        .iter()
        .map(|&(lang, _, _)| (lang, Some(local(16, lang)).filter(|n| !n.is_empty()).unwrap_or_else(|| local(1, lang))))
        .filter(|(_, n)| !n.is_empty() && *n != family)
        .collect();
    let style = Some(name(17)).filter(|n| !n.is_empty()).unwrap_or_else(|| name(2));
    let chars = tables.get(b"cmap").map(|t| cmap_ranges(t)).unwrap_or_default();
    Some(Info {
        format: format.name(),
        family_local,
        family,
        style,
        full_name: name(4),
        version: name(5).trim_start_matches("Version ").to_owned(),
        designer: name(9),
        manufacturer: name(8),
        copyright: name(0),
        license: name(13),
        license_url: name(14),
        glyphs: tables.get(b"maxp").and_then(|t| be16(t, 4)).unwrap_or(0) as u32,
        fonts,
        embedding: tables.get(b"OS/2").and_then(|t| be16(t, 8)).map(embedding).unwrap_or(""),
        axes: tables.get(b"fvar").map(|t| axes(t, &names)).unwrap_or_default(),
        characters: chars.iter().map(|&(a, b)| b - a + 1).sum(),
        coverage: coverage(&chars),
        ranges: chars,
    })
}

// --- Reading -------------------------------------------------------------------------------------------------------

fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn tag(d: &[u8], at: usize) -> Option<[u8; 4]> {
    d.get(at..at.checked_add(4)?)?.try_into().ok()
}

/// Tables the preview reads. The rest are skipped, so a WOFF never inflates the outlines.
const WANTED: [&[u8; 4]; 5] = [b"name", b"cmap", b"maxp", b"OS/2", b"fvar"];

/// The largest a wanted table is taken at, far above real fonts' (a full Unicode `cmap` is under 14 MB): a file
/// claiming more is read without that table, not by holding hundreds of megabytes.
fn table_limit(t: &[u8; 4]) -> usize {
    match t {
        b"cmap" => 16 * 1024 * 1024,
        b"name" => 4 * 1024 * 1024,
        b"fvar" => 256 * 1024,
        _ => 64 * 1024,
    }
}

type Tables = HashMap<[u8; 4], Vec<u8>>;

/// The wanted tables of the font whose table directory starts at `at` (0, or a collection's offset).
fn sfnt_tables(data: &[u8], at: usize) -> Option<Tables> {
    let count = be16(data, at.checked_add(4)?)? as usize;
    let dir = at.checked_add(12)?;
    let mut tables = Tables::new();
    for i in 0..count {
        let record = dir.checked_add(i.checked_mul(16)?)?;
        let t = tag(data, record)?;
        // The first record of a tag counts; a file repeating one (thousands of times) is not copied each time.
        if WANTED.contains(&&t) && !tables.contains_key(&t) {
            let offset = be32(data, record.checked_add(8)?)? as usize;
            let len = be32(data, record.checked_add(12)?)? as usize;
            if len <= table_limit(&t)
                && let Some(body) = data.get(offset..offset.checked_add(len)?)
            {
                tables.insert(t, body.to_vec());
            }
        }
    }
    Some(tables)
}

/// A collection member as a file of its own: its table directory followed by its tables, offsets rewritten.
fn standalone(data: &[u8], at: usize) -> Option<Vec<u8>> {
    let count = be16(data, at.checked_add(4)?)? as usize;
    let dir = at.checked_add(12)?;
    let head = 12usize.checked_add(count.checked_mul(16)?)?;
    let mut out = data.get(at..at.checked_add(head)?)?.to_vec();
    for i in 0..count {
        let record = dir.checked_add(i.checked_mul(16)?)?;
        let offset = be32(data, record.checked_add(8)?)? as usize;
        let len = be32(data, record.checked_add(12)?)? as usize;
        let body = data.get(offset..offset.checked_add(len)?)?;
        // Tables may all point at the same bytes: the copy is bounded, not the sum of what they claim.
        if out.len() + len > MAX_FONT_BYTES {
            return None;
        }
        let new_offset = u32::try_from(out.len()).ok()?;
        out[12 + i * 16 + 8..12 + i * 16 + 12].copy_from_slice(&new_offset.to_be_bytes());
        out.extend_from_slice(body);
        // Tables start on four-byte boundaries.
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// WOFF 1.0: a directory of tables, each zlib-compressed unless that wouldn't make it smaller.
fn woff_tables(data: &[u8]) -> Option<Tables> {
    let count = be16(data, 12)? as usize;
    let mut tables = Tables::new();
    // What all tables together may unpack to — each one's own limit alone would allow many times that.
    let mut budget = MAX_UNPACKED;
    for i in 0..count {
        let record = 44 + i * 20;
        let t = tag(data, record)?;
        if !WANTED.contains(&&t) || tables.contains_key(&t) {
            continue;
        }
        let offset = be32(data, record + 4)? as usize;
        let packed = be32(data, record + 8)? as usize;
        let full = be32(data, record + 12)? as usize;
        let Some(body) = data.get(offset..offset.checked_add(packed)?) else { continue };
        if full > budget || full > table_limit(&t) {
            continue;
        }
        if packed == full {
            // Stored as is: copied, so it counts against the budget too.
            budget -= full;
            tables.insert(t, body.to_vec());
        } else {
            budget -= full;
            // Grown as data actually comes, not reserved up front from the size the file claims.
            let mut out = Vec::new();
            if flate2::read::ZlibDecoder::new(body).take(full as u64).read_to_end(&mut out).is_ok() && out.len() == full {
                tables.insert(t, out);
            }
        }
    }
    Some(tables)
}

/// The table tags WOFF2 abbreviates to an index (WOFF2 spec, 5.1).
const WOFF2_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca", b"prep",
    b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE",
    b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt",
    b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty", b"just", b"lcar",
    b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat", b"Gloc", b"Feat", b"Sill",
];

/// WOFF2: one Brotli stream holding every table back to back. Returns the wanted tables and how many fonts the file
/// holds. For a collection, the first table of each tag is taken.
fn woff2_tables(data: &[u8]) -> Option<(Tables, u32)> {
    let flavor = tag(data, 4)?;
    let count = be16(data, 12)? as usize;
    let packed = be32(data, 20)? as usize;
    let mut at = 48;
    // Tag, where the table starts in the stream, and its length there.
    let mut entries = Vec::with_capacity(count);
    let mut stream_at = 0usize;
    for _ in 0..count {
        let flags = *data.get(at)?;
        at += 1;
        let t = match flags & 0x3f {
            0x3f => {
                let t = tag(data, at)?;
                at += 4;
                t
            }
            i => **WOFF2_TAGS.get(i as usize)?,
        };
        let full = base128(data, &mut at)?;
        let version = flags >> 6;
        // glyf and loca are transformed unless the version says otherwise (3); every other table only when it isn't 0.
        let transformed = if &t == b"glyf" || &t == b"loca" { version != 3 } else { version != 0 };
        let len = if transformed { base128(data, &mut at)? } else { full };
        entries.push((t, stream_at, len as usize));
        stream_at = stream_at.checked_add(len as usize)?;
    }
    let mut fonts = 1;
    if &flavor == b"ttcf" {
        // Version (4 bytes), then the font count; the per-font table lists that follow aren't needed.
        fonts = read_255_u16(data, &mut (at + 4)).filter(|&n| n > 0)? as u32;
        at = skip_collection_directory(data, at)?;
    }
    let body = data.get(at..at.checked_add(packed)?)?;
    // Only the wanted tables are kept as the stream goes by (the first of each tag, within its limit); the rest,
    // outlines and all, are read through and dropped. The stream stops after the last of them.
    let mut wanted: Vec<([u8; 4], usize, usize)> = Vec::new();
    for (t, start, len) in entries {
        if WANTED.contains(&&t) && len <= table_limit(&t) && !wanted.iter().any(|(w, _, _)| *w == t) {
            wanted.push((t, start, len));
        }
    }
    let end = wanted.iter().map(|&(_, start, len)| start + len).max().unwrap_or(0).min(MAX_UNPACKED);
    let mut parts: Vec<Vec<u8>> = wanted.iter().map(|&(_, _, len)| Vec::with_capacity(len.min(1024 * 1024))).collect();
    let mut reader = brotli_decompressor::Decompressor::new(body, 4096).take(end as u64);
    let mut chunk = vec![0u8; 64 * 1024];
    let mut pos = 0usize;
    while pos < end {
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return None,
        };
        for (i, &(_, start, len)) in wanted.iter().enumerate() {
            let (from, to) = (start.max(pos), (start + len).min(pos + n));
            if from < to {
                parts[i].extend_from_slice(&chunk[from - pos..to - pos]);
            }
        }
        pos += n;
    }
    let mut tables = Tables::new();
    for ((t, _, len), part) in wanted.into_iter().zip(parts) {
        if part.len() == len {
            tables.insert(t, part);
        }
    }
    Some((tables, fonts))
}

/// Skips a WOFF2 collection directory (version, font count, then for each font its table count, flavor, and indexes).
fn skip_collection_directory(data: &[u8], mut at: usize) -> Option<usize> {
    at += 4;
    let fonts = read_255_u16(data, &mut at)?;
    for _ in 0..fonts {
        let tables = read_255_u16(data, &mut at)?;
        at += 4;
        for _ in 0..tables {
            read_255_u16(data, &mut at)?;
        }
    }
    Some(at)
}

/// WOFF2's UIntBase128: seven bits per byte, high bit set on all but the last, at most five bytes.
fn base128(data: &[u8], at: &mut usize) -> Option<u32> {
    let mut value: u32 = 0;
    for i in 0..5 {
        let byte = *data.get(*at)?;
        *at += 1;
        if i == 0 && byte == 0x80 {
            return None;
        }
        value = value.checked_mul(128)? | (byte & 0x7f) as u32;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// WOFF2's 255UInt16: one byte, or a marker byte and one or two more.
fn read_255_u16(data: &[u8], at: &mut usize) -> Option<u16> {
    let code = *data.get(*at)?;
    *at += 1;
    match code {
        253 => {
            let v = be16(data, *at)?;
            *at += 2;
            Some(v)
        }
        255 => {
            let v = *data.get(*at)? as u16 + 253;
            *at += 1;
            Some(v)
        }
        254 => {
            let v = *data.get(*at)? as u16 + 506;
            *at += 1;
            Some(v)
        }
        c => Some(c as u16),
    }
}

// --- Tables --------------------------------------------------------------------------------------------------------

/// Languages a font's names are shown in besides English: tag, Windows language IDs, Macintosh language IDs.
const LOCAL_NAMES: [(&str, &[u16], &[u16]); 8] = [
    ("ko", &[0x0412], &[23]),
    ("ja", &[0x0411], &[11]),
    ("zh-Hans", &[0x0804, 0x1004], &[33]),
    ("zh-Hant", &[0x0404, 0x0C04, 0x1404], &[19]),
    ("fr", &[0x040C, 0x080C, 0x0C0C, 0x100C], &[1]),
    ("de", &[0x0407, 0x0807, 0x0C07], &[2]),
    ("es", &[0x0C0A, 0x040A, 0x080A], &[6]),
    ("ru", &[0x0419], &[32]),
];

#[derive(Default)]
struct Name {
    english: String,
    /// The same name in the languages of `LOCAL_NAMES`, by tag.
    local: HashMap<&'static str, String>,
    /// How well `english` fits: Windows US English beats other English, which beats anything.
    rank: u8,
}

/// Bytes of name strings decoded at most. Real fonts hold well under 100 KB of names.
const MAX_NAME_BYTES: usize = 4 * 1024 * 1024;
/// Variable-font axes listed at most. Real fonts have a handful; each copies its name.
const MAX_AXES: usize = 64;

/// Name records by ID: the English (or best available) text, and the text in other languages.
fn names(t: &[u8]) -> HashMap<u16, Name> {
    let mut out: HashMap<u16, Name> = HashMap::new();
    let (Some(count), Some(strings)) = (be16(t, 2), be16(t, 4)) else { return out };
    let mut decoded = 0usize;
    for i in 0..count as usize {
        let r = 6 + i * 12;
        let (Some(platform), Some(encoding), Some(language), Some(id), Some(len), Some(offset)) =
            (be16(t, r), be16(t, r + 2), be16(t, r + 4), be16(t, r + 6), be16(t, r + 8), be16(t, r + 10))
        else {
            break;
        };
        let start = strings as usize + offset as usize;
        let Some(bytes) = t.get(start..start + len as usize) else { continue };
        // Records may all point at the same long string; what is decoded in all is bounded.
        decoded += bytes.len();
        if decoded > MAX_NAME_BYTES {
            break;
        }
        let text = match (platform, encoding) {
            // Unicode and Windows (Unicode BMP or full) use UTF-16BE.
            (0, _) | (3, 1) | (3, 10) => {
                String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect::<Vec<_>>())
            }
            // Mac Roman: ASCII is the same; the rest is rare in names and shown as Latin-1. Other Mac scripts (Japanese,
            // Chinese, Korean) need their own legacy encodings and are skipped — fonts carry the Windows names too.
            (1, 0) => bytes.iter().map(|&b| b as char).collect(),
            _ => continue,
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let entry = out.entry(id).or_default();
        let lang = LOCAL_NAMES
            .iter()
            .find(|(_, windows, mac)| (platform == 3 && windows.contains(&language)) || (platform == 1 && mac.contains(&language)))
            .map(|&(tag, _, _)| tag);
        if let Some(tag) = lang {
            entry.local.entry(tag).or_insert_with(|| text.clone());
        }
        let rank = match (platform, language) {
            (3, 0x0409) => 3,
            (3, l) if l & 0xff == 0x09 => 2,
            (1, 0) | (0, _) => 2,
            _ if lang.is_some() => 0,
            _ => 1,
        };
        if entry.english.is_empty() || rank > entry.rank {
            entry.english = text;
            entry.rank = rank;
        }
    }
    out
}

fn embedding(fs_type: u16) -> &'static str {
    match fs_type & 0x000f {
        0 => "installable",
        f if f & 0x0002 != 0 && f & 0x000c == 0 => "restricted",
        f if f & 0x0008 != 0 => "editable",
        _ => "preview",
    }
}

fn axes(t: &[u8], names: &HashMap<u16, Name>) -> Vec<Axis> {
    let fixed = |at: usize| be32(t, at).map(|v| v as i32 as f32 / 65536.0);
    let (Some(first), Some(count), Some(size)) = (be16(t, 4), be16(t, 8), be16(t, 10)) else { return Vec::new() };
    // An axis record is 20 bytes (OpenType `fvar`). A smaller size would read the same record over and over, up to
    // 65,535 times, each with a copy of its name.
    if size < 20 {
        return Vec::new();
    }
    (0..(count as usize).min(MAX_AXES))
        .map_while(|i| {
            let r = first as usize + i * size as usize;
            let tag = String::from_utf8_lossy(&tag(t, r)?).into_owned();
            let name = be16(t, r + 18).and_then(|id| names.get(&id)).map(|n| n.english.clone()).unwrap_or_default();
            Some(Axis { tag, name, min: fixed(r + 4)?, default: fixed(r + 8)?, max: fixed(r + 12)? })
        })
        .collect()
}

/// The characters the font maps to a glyph, as sorted, merged, inclusive ranges. Reads the full-repertoire table
/// (format 12) when there is one, else the BMP table (format 4).
fn cmap_ranges(t: &[u8]) -> Vec<(u32, u32)> {
    let mut best: Option<(u8, usize)> = None;
    for i in 0..be16(t, 2).unwrap_or(0) as usize {
        let r = 4 + i * 8;
        let (Some(platform), Some(encoding), Some(offset)) = (be16(t, r), be16(t, r + 2), be32(t, r + 4)) else { break };
        let offset = offset as usize;
        let rank = match (be16(t, offset), platform, encoding) {
            (Some(12), 3, 10) | (Some(12), 0, _) => 3,
            (Some(4), 3, 1) | (Some(4), 0, _) => 2,
            _ => 0,
        };
        if rank > 0 && best.is_none_or(|(b, _)| rank > b) {
            best = Some((rank, offset));
        }
    }
    let mut ranges = match best {
        Some((3, at)) => format12(t, at),
        Some((_, at)) => format4(t, at),
        None => Vec::new(),
    };
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match merged.last_mut() {
            Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

fn format4(t: &[u8], at: usize) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let Some(segments) = be16(t, at + 6).map(|n| n as usize / 2) else { return out };
    let ends = at + 14;
    let starts = ends + segments * 2 + 2;
    let deltas = starts + segments * 2;
    let range_offsets = deltas + segments * 2;
    // Segments should not overlap, but a crafted table can repeat the whole range in each of its 32k segments. The
    // BMP holds 65,536 code points: once that many have been looked at, the rest can only repeat them.
    let mut budget = 0x1_0000u32;
    for s in 0..segments {
        let (Some(end), Some(start), Some(delta), Some(range_offset)) =
            (be16(t, ends + s * 2), be16(t, starts + s * 2), be16(t, deltas + s * 2), be16(t, range_offsets + s * 2))
        else {
            break;
        };
        if start > end || start == 0xffff {
            continue;
        }
        let span = u32::from(end - start) + 1;
        if span > budget {
            break;
        }
        budget -= span;
        let mut run: Option<(u32, u32)> = None;
        for c in start..=end {
            let glyph = if range_offset == 0 {
                c.wrapping_add(delta)
            } else {
                let at = range_offsets + s * 2 + range_offset as usize + (c - start) as usize * 2;
                match be16(t, at) {
                    Some(0) | None => 0,
                    Some(g) => g.wrapping_add(delta),
                }
            };
            let c = c as u32;
            match (glyph != 0, &mut run) {
                (true, Some((_, last))) if *last + 1 == c => *last = c,
                (true, _) => {
                    out.extend(run.take());
                    run = Some((c, c));
                }
                (false, _) => out.extend(run.take()),
            }
        }
        out.extend(run);
    }
    out
}

fn format12(t: &[u8], at: usize) -> Vec<(u32, u32)> {
    let Some(groups) = be32(t, at + 12) else { return Vec::new() };
    // Each group covers at least one of Unicode's 0x110000 code points: more than that many is a broken count.
    (0..(groups as usize).min(0x11_0000))
        .map_while(|i| {
            let g = at + 16 + i * 12;
            let (start, end, glyph) = (be32(t, g)?, be32(t, g + 4)?, be32(t, g + 8)?);
            Some((start, end.min(0x10ffff), glyph))
        })
        .filter(|&(start, end, _)| start <= end)
        // A group whose first glyph is 0 (the missing-glyph box) maps its first character to nothing.
        .filter_map(|(start, end, glyph)| if glyph == 0 { (start < end).then_some((start + 1, end)) } else { Some((start, end)) })
        .collect()
}

fn covered(ranges: &[(u32, u32)], c: u32) -> bool {
    let i = ranges.partition_point(|&(_, end)| end < c);
    ranges.get(i).is_some_and(|&(start, _)| start <= c)
}

fn count_in(ranges: &[(u32, u32)], lo: u32, hi: u32) -> u32 {
    ranges.iter().map(|&(a, b)| (b.min(hi) + 1).saturating_sub(a.max(lo))).sum()
}

/// Characters of a two-byte legacy encoding: lead bytes `leads`, trail bytes `trails`, decoded with `encoding`. Byte
/// pairs it leaves unassigned, or maps to the Private Use Area, are not characters of the set.
fn legacy(
    encoding: &'static encoding_rs::Encoding,
    leads: std::ops::RangeInclusive<u8>,
    trails: &[std::ops::RangeInclusive<u8>],
) -> Vec<u32> {
    let mut out = Vec::new();
    for lead in leads {
        for trail in trails.iter().cloned().flatten() {
            let bytes = [lead, trail];
            let (text, bad) = encoding.decode_without_bom_handling(&bytes);
            let mut chars = text.chars();
            if let (false, Some(c), None) = (bad, chars.next(), chars.next())
                && !('\u{E000}'..='\u{F8FF}').contains(&c)
            {
                out.push(c as u32);
            }
        }
    }
    out
}

/// The sets, the languages that need them, and their characters (`None` for a plain range, counted from the ranges).
fn sets() -> &'static [(&'static str, &'static [&'static str], Set)] {
    use std::sync::OnceLock;
    static SETS: OnceLock<Vec<(&'static str, &'static [&'static str], Set)>> = OnceLock::new();
    const EUROPE: &[&str] = &["en", "fr", "de", "es"];
    SETS.get_or_init(|| {
        let euc = 0xa1..=0xfeu8;
        // Big5 codes `from..=to`; trail bytes run 0x40–0x7E and 0xA1–0xFE.
        let big5 = |from: u16, to: u16| -> Vec<u32> {
            (from..=to)
                .filter(|code| matches!(code & 0xff, 0x40..=0x7e | 0xa1..=0xfe))
                .filter_map(|code| {
                    let bytes = code.to_be_bytes();
                    let (text, bad) = encoding_rs::BIG5.decode_without_bom_handling(&bytes);
                    let c = text.chars().next()?;
                    (!bad && text.chars().count() == 1 && !('\u{E000}'..='\u{F8FF}').contains(&c)).then_some(c as u32)
                })
                .collect()
        };
        vec![
            ("latin", &[][..], Set::Range(0x20, 0x7e)),
            ("latin1", EUROPE, Set::Range(0xa0, 0xff)),
            ("latinExtA", EUROPE, Set::Range(0x100, 0x17f)),
            ("punctuation", EUROPE, Set::Chars("€–—‘’“”«»„…".chars().map(|c| c as u32).collect())),
            ("cyrillic", &["ru"][..], Set::Chars((0x410..=0x44f).chain([0x401, 0x451]).collect())),
            ("kana", &["ja"][..], Set::Chars((0x3041..=0x3096).chain(0x30a1..=0x30fa).collect())),
            ("jis1", &["ja"][..], Set::Chars(legacy(encoding_rs::EUC_JP, 0xb0..=0xcf, std::slice::from_ref(&euc)))),
            ("jis2", &["ja"][..], Set::Chars(legacy(encoding_rs::EUC_JP, 0xd0..=0xf4, std::slice::from_ref(&euc)))),
            ("gb2312", &["zh-Hans"][..], Set::Chars(legacy(encoding_rs::GBK, 0xb0..=0xf7, std::slice::from_ref(&euc)))),
            ("big5", &["zh-Hant"][..], Set::Chars(big5(0xa440, 0xc67e))),
            ("big5Less", &["zh-Hant"][..], Set::Chars(big5(0xc940, 0xf9d5))),
            ("jamo", &["ko"][..], Set::Range(0x3131, 0x3163)),
            ("ksx1001", &["ko"][..], Set::Chars(legacy(encoding_rs::EUC_KR, 0xb0..=0xc8, std::slice::from_ref(&euc)))),
            ("hangul", &["ko"][..], Set::Range(0xac00, 0xd7a3)),
            ("hanja", &["ko"][..], Set::Chars(legacy(encoding_rs::EUC_KR, 0xca..=0xfd, std::slice::from_ref(&euc)))),
        ]
    })
}

enum Set {
    Range(u32, u32),
    Chars(Vec<u32>),
}

fn coverage(ranges: &[(u32, u32)]) -> Vec<Coverage> {
    sets()
        .iter()
        .map(|(set, langs, chars)| {
            let (have, total) = match chars {
                Set::Range(lo, hi) => (count_in(ranges, *lo, *hi), hi - lo + 1),
                Set::Chars(all) => (all.iter().filter(|&&c| covered(ranges, c)).count() as u32, all.len() as u32),
            };
            Coverage { set, langs, have, total }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal TrueType file holding the given tables.
    fn sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = b"\x00\x01\x00\x00".to_vec();
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut offset = 12 + tables.len() * 16;
        for (t, body) in tables {
            out.extend_from_slice(*t);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(offset as u32).to_be_bytes());
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            offset += body.len().next_multiple_of(4);
        }
        for (_, body) in tables {
            out.extend_from_slice(body);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    fn name_table(records: &[(u16, u16, u16, &str)]) -> Vec<u8> {
        let mut head = vec![0, 0];
        head.extend_from_slice(&(records.len() as u16).to_be_bytes());
        head.extend_from_slice(&((6 + records.len() * 12) as u16).to_be_bytes());
        let mut strings = Vec::new();
        for &(platform, language, id, text) in records {
            let bytes: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
            for v in [platform, 1, language, id, bytes.len() as u16, strings.len() as u16] {
                head.extend_from_slice(&v.to_be_bytes());
            }
            strings.extend(bytes);
        }
        head.extend(strings);
        head
    }

    /// A format 12 cmap mapping each range to glyphs from 1.
    fn cmap12(ranges: &[(u32, u32)]) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12];
        let mut sub = vec![0, 12, 0, 0];
        sub.extend_from_slice(&((16 + ranges.len() * 12) as u32).to_be_bytes());
        sub.extend_from_slice(&[0; 4]);
        sub.extend_from_slice(&(ranges.len() as u32).to_be_bytes());
        for &(a, b) in ranges {
            for v in [a, b, 1] {
                sub.extend_from_slice(&v.to_be_bytes());
            }
        }
        out.extend(sub);
        out
    }

    #[test]
    fn formats_by_signature() {
        assert_eq!(format("ttf", b"\x00\x01\x00\x00\x00\x10"), Some(Format::TrueType));
        assert_eq!(format("bin", b"\x00\x01\x00\x00\x00\x10"), None);
        assert_eq!(format("font", b"OTTO\x00\x0a"), Some(Format::OpenType));
        assert_eq!(format("woff", b"wOFF\x00\x01"), Some(Format::Woff));
        assert_eq!(format("woff2", b"wOF2\x00\x01"), Some(Format::Woff2));
        assert_eq!(format("ttc", b"ttcf\x00\x01"), Some(Format::Collection));
        assert_eq!(format("ttf", b"<html>"), None);
    }

    #[test]
    fn reads_names_glyphs_and_coverage() {
        let mut maxp = vec![0, 0, 0x50, 0];
        maxp.extend_from_slice(&1234u16.to_be_bytes());
        let mut os2 = vec![0; 10];
        os2[9] = 0x08;
        let font = sfnt(&[
            (b"OS/2", os2),
            (
                b"cmap",
                cmap12(&[(0x20, 0x7e), (0x3131, 0x3163), (0xac00, 0xac00 + 99)]),
            ),
            (
                b"name",
                name_table(&[
                    (3, 0x0409, 1, "Sample Sans"),
                    (3, 0x0412, 1, "샘플 산스"),
                    (3, 0x0409, 2, "Bold"),
                    (3, 0x0409, 5, "Version 1.020"),
                    (3, 0x0409, 13, "SIL Open Font License 1.1"),
                ]),
            ),
            (b"maxp", maxp),
        ]);
        let info = info(Format::TrueType, &font).unwrap();
        assert_eq!(info.family, "Sample Sans");
        assert_eq!(info.family_local, [("ko", "샘플 산스".to_owned())]);
        assert_eq!(info.style, "Bold");
        assert_eq!(info.version, "1.020");
        assert_eq!(info.license, "SIL Open Font License 1.1");
        assert_eq!(info.glyphs, 1234);
        assert_eq!(info.embedding, "editable");
        assert_eq!(info.characters, 95 + 51 + 100);
        let of = |set: &str| info.coverage.iter().find(|c| c.set == set).map(|c| (c.have, c.total)).unwrap();
        assert_eq!(of("latin"), (95, 95));
        assert_eq!(of("jamo"), (51, 51));
        assert_eq!(of("hangul"), (100, 11_172));
        // Only some of the first 100 syllables (가 to 겷) are among the 2,350 common ones.
        assert_eq!(of("ksx1001").1, 2350);
        assert!(of("ksx1001").0 > 0 && of("ksx1001").0 < 100);
        assert_eq!(of("hanja").1, 4888);
        assert_eq!(info.ranges, [(0x20, 0x7e), (0x3131, 0x3163), (0xac00, 0xac00 + 99)]);
    }

    #[test]
    fn character_sets_have_their_published_sizes() {
        let total = |set: &str| coverage(&[]).into_iter().find(|c| c.set == set).unwrap().total;
        assert_eq!(total("latin1"), 96);
        assert_eq!(total("latinExtA"), 128);
        assert_eq!(total("punctuation"), 11);
        assert_eq!(total("cyrillic"), 66);
        assert_eq!(total("kana"), 176);
        assert_eq!(total("jis1"), 2965);
        assert_eq!(total("jis2"), 3390);
        assert_eq!(total("gb2312"), 6763);
        assert_eq!(total("big5"), 5401);
        assert_eq!(total("big5Less"), 7652);
        assert_eq!(total("ksx1001"), 2350);
    }

    #[test]
    fn names_in_each_language_are_kept() {
        let font = sfnt(&[(
            b"name",
            name_table(&[
                (3, 0x0409, 1, "Sample Gothic"),
                (3, 0x0411, 1, "サンプルゴシック"),
                (3, 0x0804, 1, "示例黑体"),
                (3, 0x0404, 1, "示例黑體"),
                (3, 0x0407, 1, "Sample Gothic"),
            ]),
        )]);
        let info = info(Format::TrueType, &font).unwrap();
        assert_eq!(info.family, "Sample Gothic");
        let names: Vec<(&str, &str)> = info.family_local.iter().map(|(l, n)| (*l, n.as_str())).collect();
        assert_eq!(names, [("ja", "サンプルゴシック"), ("zh-Hans", "示例黑体"), ("zh-Hant", "示例黑體")], "the same name as in English is left out");
    }

    #[test]
    fn a_collection_yields_its_first_font_whole() {
        let member = sfnt(&[(b"name", name_table(&[(3, 0x0409, 1, "First")]))]);
        let mut ttc = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01\x00\x00\x00\x10".to_vec();
        ttc.extend_from_slice(&member);
        // The member's table offsets count from the start of the collection.
        let shift = 16u32;
        let at = 16 + 12 + 8;
        let old = u32::from_be_bytes(ttc[at..at + 4].try_into().unwrap());
        ttc[at..at + 4].copy_from_slice(&(old + shift).to_be_bytes());
        let info = info(Format::Collection, &ttc).unwrap();
        assert_eq!((info.family.as_str(), info.fonts), ("First", 1));
        let (alone, mime) = loadable(Format::Collection, &ttc).unwrap();
        assert_eq!(mime, "font/ttf");
        assert_eq!(super::info(Format::TrueType, &alone).unwrap().family, "First");
    }

    #[test]
    fn damaged_fonts_give_what_they_can() {
        assert_eq!(info(Format::TrueType, b"\x00\x01\x00\x00"), None);
        let cut = sfnt(&[(b"name", name_table(&[(3, 0x0409, 1, "Cut")]))]);
        let info = info(Format::TrueType, &cut[..cut.len() - 8]).unwrap();
        assert_eq!(info.family, "");
        assert!(super::info(Format::Woff2, b"wOF2\x00\x01\x00\x00\xff\xff").is_none());
        assert!(super::info(Format::Woff, b"wOFF").is_none());
    }

    #[test]
    fn base128_rejects_leading_zeros_and_overflow() {
        let read = |b: &[u8]| base128(b, &mut 0);
        assert_eq!(read(&[0x3f]), Some(63));
        assert_eq!(read(&[0x81, 0x00]), Some(128));
        assert_eq!(read(&[0x80, 0x01]), None);
        assert_eq!(read(&[0xff, 0xff, 0xff, 0xff, 0x7f]), None);
    }

    /// Real fonts in every format, when the test environment provides them (`CTXCAIRN_FONT_DIR`).
    #[test]
    fn real_fonts_when_available() {
        let Ok(dir) = std::env::var("CTXCAIRN_FONT_DIR") else { return };
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let data = std::fs::read(&path).unwrap();
            let Some(format) = format(&ext, &data) else { continue };
            let info = info(format, &data).unwrap_or_else(|| panic!("{}: no info", path.display()));
            assert!(!info.family.is_empty() && info.glyphs > 0, "{}: {info:?}", path.display());
            eprintln!("{}: {} / {:?} / {} / {} glyphs", path.display(), info.family, info.family_local, info.style, info.glyphs);
            for c in &info.coverage {
                eprintln!("  {:<12} {:>6} / {:<6} {:?}", c.set, c.have, c.total, c.langs);
            }
        }
    }
}
